//! Höhlen zum Anschauen und Exportieren
use std::{path::PathBuf, sync::Arc};

use eframe::egui::{self, Color32, ColorImage, Context, Sense, TextureHandle, TextureOptions, Ui};
use model::{
    cave::{self, Cave},
    collision, figure, gltf,
    render::{self, Camera},
};
use project::{GamePath, Workspace};

use crate::{document::Source, jobs::Job, model_view::steer, shared::BAD};

const TABLE: &str = "C.crbin";

enum Done {
    /// Mit `true` ist es die Untergrundwelt
    Shown(Vec<render::Mesh>, bool),
    Saved(PathBuf),
    Replaced(String),
}

/// Wo die Höhle liegt, und bei `.chunk` welcher Teil davon gemeint ist
#[derive(Clone)]
pub struct Place {
    folder: Source,
    only: Option<usize>,
    workspace: Option<Arc<Workspace>>,
}

impl Place {
    /// `None` heißt, das hier hat nichts mit Höhlen zu tun.
    pub fn of(source: &Source, workspace: Option<&Arc<Workspace>>) -> Option<Self> {
        let up = |s: &Source| match s {
            Source::File(path) => path.parent().map(|p| Source::File(p.into())),
            Source::Game(path) => {
                let (folder, _) = path.0.rsplit_once('/')?;
                Some(Source::Game(GamePath(folder.into())))
            }
            Source::Note(_) => None,
        };
        let name = source.name();
        let folder = up(source)?;
        let (folder, only) = match name.strip_suffix(".chunk").or(name.strip_suffix(".quad")) {
            Some(number) if folder.name().starts_with(TABLE) => {
                (up(&folder)?, Some(number.parse().ok()?))
            }
            Some(_) => return None,
            None => (folder, None),
        };
        Some(Self {
            folder,
            only,
            workspace: workspace.cloned(),
        })
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        match &self.folder {
            Source::File(path) => {
                let path = path.join(name);
                std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
            }
            Source::Game(path) => {
                let workspace = self
                    .workspace
                    .as_ref()
                    .ok_or("No game version is set up.")?;
                workspace.read(&GamePath(format!("{path}/{name}")))
            }
            Source::Note(_) => Err("This cave has no files".into()),
        }
    }

    /// Höhle und alle Netze, die hier gefragt sind
    fn load(&self, all: bool) -> Result<(Cave, Vec<model::Mesh>), String> {
        let cave = Cave::parse(&self.read(TABLE)?).map_err(|e| e.to_string())?;
        let load = |i: usize| {
            let name = format!("{TABLE}.{:08x}/{i:06}.{}", cave.id, cave.ending());
            self.read(&name).map_err(model::Error)
        };
        let meshes = cave.meshes(load, self.only, all);
        let meshes = meshes.map_err(|e| e.to_string())?;
        Ok((cave, meshes))
    }
}

pub struct CaveView {
    data: Arc<Vec<u8>>,
    place: Place,
    meshes: Vec<render::Mesh>,
    triangles: usize,
    /// Die Untergrundwelt kann man nur ansehen
    depths: bool,
    camera: Camera,
    texture: Option<(Camera, [usize; 2], TextureHandle)>,
    started: bool,
    job: Option<Job<Result<Done, String>>>,
    message: Option<Result<String, String>>,
    /// Kommt erst, wenn die neue Höhle zu sehen ist
    after: Option<String>,
    pub read_only: bool,
}

impl CaveView {
    pub fn new(data: Vec<u8>, place: Place) -> Self {
        Self {
            data: Arc::new(data),
            place,
            meshes: Vec::new(),
            triangles: 0,
            depths: false,
            camera: Camera::around([-1.0; 3], [1.0; 3]),
            texture: None,
            started: false,
            job: None,
            message: None,
            after: None,
            read_only: false,
        }
    }

    pub fn data(&self) -> &Arc<Vec<u8>> {
        &self.data
    }

    pub fn status(&self) -> String {
        format!("Cave   {} triangles", self.triangles)
    }

    fn poll(&mut self, ctx: &Context) {
        if !self.started {
            self.started = true;
            let place = self.place.clone();
            self.job = Some(Job::start(ctx, move |_| {
                let (cave, meshes) = place.load(false)?;
                Ok(Done::Shown(cave::preview(&meshes), cave.is_depths()))
            }));
        }
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        let result = result.unwrap_or_else(|_| Err("Something crashed while working".into()));
        self.message = match result {
            Ok(Done::Shown(meshes, depths)) => {
                let (low, high) = collision::bounds(&meshes);
                self.camera = Camera::around(low, high);
                self.triangles = meshes.iter().map(|m| m.triangles.len() / 3).sum();
                (self.meshes, self.depths, self.texture) = (meshes, depths, None);
                self.after.take().map(Ok)
            }
            Ok(Done::Saved(path)) => Some(Ok(format!("Saved to {}", path.display()))),
            Ok(Done::Replaced(text)) => {
                self.started = false;
                ctx.request_repaint();
                self.after = Some(text);
                None
            }
            Err(e) => Some(Err(e)),
        };
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} triangles", self.triangles));
            let ready = self.job.is_none() && !self.meshes.is_empty();
            let export = egui::Button::new("Export glTF …");
            let hint = "Saves the cave in full detail, for example for Blender";
            if ui.add_enabled(ready, export).on_hover_text(hint).clicked() {
                self.export(ui.ctx());
            }
            if !self.depths {
                let game = matches!(self.place.folder, Source::Game(_));
                let can = ready && !self.read_only && game && self.place.only.is_none();
                let button = ui
                    .add_enabled(can, egui::Button::new("Replace …"))
                    .on_hover_text("Export the cave first, change it and load it again here")
                    .on_disabled_hover_text(match self.place.only {
                        Some(_) => "Open C.crbin to replace the cave.",
                        None => "Open a mod to make changes.",
                    });
                if button.clicked() {
                    self.replace(ui.ctx());
                }
            }
            if self.job.is_some() {
                ui.spinner();
            }
            if self.depths && self.place.only.is_none() {
                ui.weak("The Depths can only be viewed. Open a single .quad file to see it in full detail");
            }
        });
        match &self.message {
            Some(Ok(text)) => _ = ui.weak(text),
            Some(Err(e)) => _ = ui.colored_label(BAD, e),
            None => {}
        }
        self.canvas(ui);
    }

    fn export(&mut self, ctx: &Context) {
        let dialog = rfd::FileDialog::new().add_filter("glTF", &["glb"]);
        let name = format!("{}.glb", self.place.folder.name());
        if let Some(path) = dialog.set_file_name(name).save_file() {
            let place = self.place.clone();
            self.job = Some(Job::start(ctx, move |_| {
                let data = gltf::simple(&place.load(true)?.1);
                std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(Done::Saved(path))
            }));
        }
    }

    fn replace(&mut self, ctx: &Context) {
        let dialog = rfd::FileDialog::new().add_filter("3D model", &figure::ENDINGS);
        if let Some(path) = dialog.pick_file() {
            self.import(ctx, path);
        }
    }

    pub fn import(&mut self, ctx: &Context, path: PathBuf) {
        let place = self.place.clone();
        self.job = Some(Job::start(ctx, move |_| {
            let (Source::Game(folder), Some(workspace)) = (&place.folder, &place.workspace) else {
                return Err("Open a mod to make changes.".into());
            };
            project::cave::replace(workspace, &folder.0, &path).map(Done::Replaced)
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
            let handle = ui.ctx().load_texture("hoehle", image, options);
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
