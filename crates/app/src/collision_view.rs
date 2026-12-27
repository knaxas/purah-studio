//! Kollision zum Anschauen und Austauschen
use std::{path::PathBuf, sync::Arc};

use eframe::egui::{self, Color32, ColorImage, Context, Sense, TextureHandle, TextureOptions, Ui};
use formats::havok::{self, Collision};
use model::{
    collision, gltf,
    render::{self, Camera},
};

use crate::{jobs::Job, model_view::steer, shared::BAD};

enum Done {
    New(Vec<u8>),
    Saved(PathBuf),
}

pub struct CollisionView {
    data: Arc<Vec<u8>>,
    /// Gibt es nur bei Dateien, die man auch neu bauen kann
    own: Option<Arc<Collision>>,
    meshes: Vec<render::Mesh>,
    triangles: usize,
    camera: Camera,
    texture: Option<(Camera, [usize; 2], TextureHandle)>,
    old: Vec<Arc<Vec<u8>>>,
    job: Option<Job<Result<Done, String>>>,
    message: Option<Result<String, String>>,
}

impl CollisionView {
    pub fn new(data: Vec<u8>) -> Self {
        let mut view = Self {
            data: Arc::default(),
            own: None,
            meshes: Vec::new(),
            triangles: 0,
            camera: Camera::around([-1.0; 3], [1.0; 3]),
            texture: None,
            old: Vec::new(),
            job: None,
            message: None,
        };
        view.show(Arc::new(data));
        let (low, high) = collision::bounds(&view.meshes);
        view.camera = Camera::around(low, high);
        view
    }

    pub fn update(&mut self, data: Vec<u8>) {
        if *self.data != data {
            self.old.clear();
            self.show(Arc::new(data));
        }
    }

    pub fn fail(&mut self, error: String) {
        self.message = Some(Err(error));
    }

    fn show(&mut self, data: Arc<Vec<u8>>) {
        self.data = data;
        self.own = havok::collision(&self.data).ok().map(Arc::new);
        let all = match &self.own {
            Some(own) => collision::preview(std::slice::from_ref(&**own)),
            None => collision::preview(&havok::meshes(&self.data)),
        };
        self.triangles = all.iter().map(|m| m.triangles.len() / 3).sum();
        self.meshes = all;
        self.texture = None;
    }

    pub fn ui(&mut self, ui: &mut Ui, read_only: bool) -> Option<Arc<Vec<u8>>> {
        let mut changed = false;
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            let result = result.unwrap_or_else(|_| Err("Something crashed while working".into()));
            self.message = Some(match result {
                Ok(Done::New(data)) => {
                    self.old.push(self.data.clone());
                    self.show(Arc::new(data));
                    changed = true;
                    Ok("The collision was replaced".into())
                }
                Ok(Done::Saved(path)) => Ok(format!("Saved to {}", path.display())),
                Err(e) => Err(e),
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} triangles", self.triangles));
            let ready = self.job.is_none() && self.own.is_some();
            if ui
                .add_enabled(ready, egui::Button::new("Export glTF …"))
                .clicked()
            {
                self.export(ui.ctx());
            }
            let replace = egui::Button::new("Replace from glTF …");
            let hint = "Name your meshes Material_0, Material_1 … to choose the material";
            let replace = ui
                .add_enabled(ready && !read_only, replace)
                .on_hover_text(hint);
            if replace.clicked() {
                self.replace(ui.ctx());
            }
            let undo = egui::Button::new("Undo");
            if ui.add_enabled(!self.old.is_empty(), undo).clicked()
                && let Some(data) = self.old.pop()
            {
                self.show(data);
                changed = true;
            }
            if self.job.is_some() {
                ui.spinner();
            }
            if self.own.is_none() {
                ui.weak("Only for viewing, this file has no single mesh");
            }
        });
        match &self.message {
            Some(Ok(text)) => _ = ui.weak(text),
            Some(Err(e)) => _ = ui.colored_label(BAD, e),
            None => {}
        }
        self.canvas(ui);
        changed.then(|| self.data.clone())
    }

    fn export(&mut self, ctx: &Context) {
        let Some(own) = self.own.clone() else { return };
        let dialog = rfd::FileDialog::new().add_filter("glTF", &["glb"]);
        if let Some(path) = dialog.set_file_name("collision.glb").save_file() {
            self.job = Some(Job::start(ctx, move |_| {
                let data = collision::export(&own);
                std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(Done::Saved(path))
            }));
        }
    }

    fn replace(&mut self, ctx: &Context) {
        let dialog = rfd::FileDialog::new().add_filter("glTF", &["glb", "gltf"]);
        if let Some(path) = dialog.pick_file() {
            self.import(ctx, path);
        }
    }

    pub fn import(&mut self, ctx: &Context, path: PathBuf) {
        let Some(own) = self.own.clone() else { return };
        let data = self.data.clone();
        self.job = Some(Job::start(ctx, move |_| {
            let scene = gltf::read(&path).map_err(|e| e.to_string())?;
            let new = collision::import(&scene.meshes, &own.materials);
            let new = new.map_err(|e| e.to_string())?;
            let data = havok::with_collision(&data, &new).map_err(|e| e.to_string())?;
            Ok(Done::New(data))
        }));
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        steer(ui, &response, &mut self.camera);
        let size = [
            area.width().max(1.0) as usize,
            area.height().max(1.0) as usize,
        ];
        if self
            .texture
            .as_ref()
            .is_none_or(|t| (t.0, t.1) != (self.camera, size))
        {
            let pixels = render::draw(&self.meshes, &[], &self.camera, size);
            let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
            let options = TextureOptions::LINEAR;
            let handle = ui.ctx().load_texture("kollision", image, options);
            self.texture = Some((self.camera, size, handle));
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, Color32::from_gray(48));
        if let Some((_, _, handle)) = &self.texture {
            let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(handle.id(), area, all, Color32::WHITE);
        }
    }
}
