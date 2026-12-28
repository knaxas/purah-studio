use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Color32, ColorImage, ComboBox, Context, DragValue, Key, Modifiers, ScrollArea, TextEdit,
    TextureHandle, TextureOptions, Ui, vec2,
};
use formats::mcpk;
use model::{
    Model,
    animation::{self, Animation},
    figure, gltf,
    material::{self, Entry, Kind, Names, Sheet, Value},
    math::Matrix,
    preview::{Body, Textures},
    render::{self, Camera, Levels},
    scene,
};
use project::{GamePath, Workspace};

use crate::{
    jobs::Job,
    shared::{BAD, GOOD},
};

struct Prepared {
    models: Vec<Arc<Model>>,
    sheets: Vec<Vec<Sheet>>,
    names: Names,
    /// Benutzte Texturen und wann der Mod sie zuletzt geändert hat
    used: Vec<(String, Option<SystemTime>)>,
    meshes: Vec<Body>,
    textures: Vec<Levels>,
    missing: Vec<String>,
}

enum Done {
    Prepared(u64, Box<Prepared>),
    File(Vec<u8>, String),
    Animations(PathBuf, Vec<Animation>),
    Saved(PathBuf),
}

type Version = (u64, Arc<Vec<u8>>);

#[derive(Clone, Copy, PartialEq)]
struct Shown {
    revision: u64,
    model: usize,
    size: [usize; 2],
    camera: Camera,
    frame: f32,
    wire: bool,
    hidden: u64,
}

pub struct ModelView {
    now: Version,
    undo: Vec<Version>,
    saved: u64,
    counter: u64,
    pub read_only: bool,
    source: Option<GamePath>,
    workspace: Option<Arc<Workspace>>,
    prepared: Option<(u64, Prepared)>,
    job: Option<Job<Result<Done, String>>>,
    message: Option<Result<String, String>>,
    tried: Option<u64>,
    preparing: bool,
    renew: bool,
    /// Zu welchem Stand die Materialliste gehört
    sheets_of: u64,
    looked: Instant,
    model: usize,
    hidden: BTreeSet<usize>,
    camera: Option<Camera>,
    texture: Option<(Shown, TextureHandle)>,
    wire: bool,
    sheet: usize,
    filter: String,
    /// Dateien mit Bewegungen, die vom Namen her passen
    files: Option<Vec<GamePath>>,
    file: Option<PathBuf>,
    animations: Vec<Animation>,
    animation: Option<usize>,
    frame: f32,
    playing: Option<Instant>,
}

pub fn detect(data: &[u8]) -> bool {
    if mcpk::is_mcpk(data) {
        return true;
    }
    // ohne modelle drin ist die textansicht nützlicher
    data.starts_with(b"FRES")
        && data
            .get(0x28..0x30)
            .is_some_and(|p| p.iter().any(|&b| b != 0))
}

fn body(data: &[u8]) -> Result<Vec<u8>, String> {
    if mcpk::is_mcpk(data) {
        let package = mcpk::Package::parse(data).map_err(|e| e.to_string())?;
        return Ok(package.body);
    }
    Ok(data.to_vec())
}

fn changed_at(workspace: Option<&Workspace>, name: &str) -> Option<SystemTime> {
    workspace?.changed_at(&GamePath(format!("TexToGo/{name}.txtg")))
}

pub fn picture(workspace: &Workspace, name: &str) -> Option<media::image::Image> {
    let data = workspace
        .read(&GamePath(format!("TexToGo/{name}.txtg")))
        .ok()?;
    let mut image = media::texture::Textures::open(&data)
        .ok()?
        .image(0, 0, 0)
        .ok()?;
    while image.width.max(image.height) > 1024 {
        image = image.half();
    }
    Some(image)
}

fn prepare(data: &[u8], workspace: Option<&Workspace>) -> Result<Prepared, String> {
    let models = Model::open(data).map_err(|e| e.to_string())?;
    let names = workspace
        .and_then(|w| w.read(&GamePath(material::NAMES.into())).ok())
        .and_then(|data| Names::read(&data).ok())
        .unwrap_or_default();
    let sheets = material::read(&body(data)?, &names).map_err(|e| e.to_string())?;
    let mut textures = Textures::default();
    let mut out = Prepared {
        models: Vec::new(),
        meshes: Vec::new(),
        textures: Vec::new(),
        missing: Vec::new(),
        sheets,
        names,
        used: Vec::new(),
    };
    for (index, model) in models.into_iter().enumerate() {
        let sheets = out.sheets.get(index).map_or(&[][..], Vec::as_slice);
        let used = &mut out.used;
        let mut load = |name: &str| {
            used.push((name.to_owned(), changed_at(workspace, name)));
            let image = picture(workspace?, name)?;
            Some(render::Texture {
                width: image.width,
                height: image.height,
                rgba: image.rgba,
            })
        };
        let body = Body::new(&model, sheets, &mut textures, &mut load);
        out.meshes.push(body);
        out.models.push(Arc::new(model));
    }
    (out.textures, out.missing) = (textures.levels, textures.missing);
    Ok(out)
}

fn replace_motions(
    workspace: &Workspace,
    file: &GamePath,
    path: &Path,
    selected: Option<&str>,
    model: Option<&Model>,
) -> Result<Done, String> {
    let mut data = workspace.read(file)?;
    let known = animation::read(&data).map_err(|e| e.to_string())?;
    let known: Vec<&str> = known.iter().map(|a| a.name.as_str()).collect();
    let new = scene::motions_for(path, &known, selected, model).map_err(|e| e.to_string())?;
    for (name, motions) in new {
        data = animation::replace(&data, &name, &motions).map_err(|e| e.to_string())?;
    }
    let list = animation::read(&data).map_err(|e| e.to_string())?;
    workspace.write(file, data)?;
    Ok(Done::Animations(PathBuf::from(&file.0), list))
}

/// `Model/Enemy_X.Enemy_X.bfres.mc` hat seine Bewegungen in `Model/Enemy_X….anim.bfres.zs`.
fn animation_files(source: &GamePath, workspace: &Workspace) -> Vec<GamePath> {
    let name = source.name();
    let base = name.split('.').next().unwrap_or(name);
    // varianten wie _A oder _Black teilen sich die bewegungen mit dem grundmodell
    let mut starts = vec![base.to_owned()];
    while let Some((shorter, _)) = starts.last().and_then(|s| s.rsplit_once('_')) {
        if !shorter.contains('_') {
            break;
        }
        starts.push(shorter.to_owned());
    }
    let list = workspace.list("Model").unwrap_or_default();
    let mut files: Vec<(usize, GamePath)> = list
        .into_iter()
        .filter(|entry| entry.path.name().contains(".anim.bfres"))
        .filter_map(|entry| {
            let own = entry.path.name().split('.').next()?;
            let own = own.strip_suffix("_Animation").unwrap_or(own);
            let rank = starts.iter().position(|s| s == own)?;
            Some((rank, entry.path))
        })
        .collect();
    files.sort_by(|a, b| (a.0, &a.1.0).cmp(&(b.0, &b.1.0)));
    files.into_iter().map(|f| f.1).collect()
}

impl ModelView {
    pub fn new(data: Vec<u8>, source: Option<GamePath>, workspace: Option<Arc<Workspace>>) -> Self {
        Self {
            now: (0, data.into()),
            undo: Vec::new(),
            saved: 0,
            counter: 0,
            read_only: false,
            source,
            workspace,
            prepared: None,
            job: None,
            message: None,
            tried: None,
            preparing: false,
            renew: false,
            sheets_of: 0,
            looked: Instant::now(),
            model: 0,
            hidden: BTreeSet::new(),
            camera: None,
            texture: None,
            wire: false,
            sheet: 0,
            filter: String::new(),
            files: None,
            file: None,
            animations: Vec::new(),
            animation: None,
            frame: 0.0,
            playing: None,
        }
    }

    pub fn data(&self) -> &Arc<Vec<u8>> {
        &self.now.1
    }

    pub fn is_modified(&self) -> bool {
        self.now.0 != self.saved
    }

    pub fn revision(&self) -> u64 {
        self.now.0
    }

    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn status(&self) -> String {
        let Some((_, prepared)) = &self.prepared else {
            return "BFRES".into();
        };
        let Some(model) = prepared.models.get(self.model) else {
            return "BFRES   no models".into();
        };
        let points: usize = model.shapes.iter().map(|s| s.vertices).sum();
        let triangles = prepared.meshes[self.model].meshes.iter();
        let triangles: usize = triangles.map(|m| m.triangles.len() / 3).sum();
        format!(
            "BFRES   {} meshes, {points} vertices, {triangles} triangles, {} bones",
            model.shapes.len(),
            model.bones.len()
        )
    }

    pub fn change(&mut self, data: Vec<u8>) -> Result<(), String> {
        if !detect(&data) {
            return Err("The result is unusable".into());
        }
        self.counter += 1;
        let old = std::mem::replace(&mut self.now, (self.counter, data.into()));
        self.undo.push(old);
        if self.undo.len() > 30 {
            self.undo.remove(0);
        }
        Ok(())
    }

    pub fn accepts(&self, path: &Path) -> bool {
        let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
        figure::ENDINGS.iter().any(|e| extension == **e)
    }

    pub fn import(&mut self, ctx: &Context, path: PathBuf) {
        if self.read_only {
            self.message = Some(Err("Open a mod to make changes.".into()));
            return;
        }
        let Some(model) = self
            .prepared
            .as_ref()
            .and_then(|(_, p)| p.models.get(self.model))
            .cloned()
        else {
            return;
        };
        self.start(ctx, move || {
            let meshes = scene::meshes_for(&path, &model).map_err(|e| e.to_string())?;
            let (data, report) = model.replace_meshes(&meshes).map_err(|e| e.to_string())?;
            let mut text = format!("Replaced: {}.", report.replaced.join(", "));
            for note in report.notes {
                text += "\n";
                text += &note;
            }
            Ok(Done::File(data, text))
        });
    }

    fn start(
        &mut self,
        ctx: &Context,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        self.message = None;
        self.preparing = false;
        self.job = Some(Job::start(ctx, move |_| work()));
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            let crashed = Err("Something crashed, the file is probably damaged.".into());
            match result.unwrap_or(crashed) {
                // inzwischen wurde schon wieder was geändert
                Ok(Done::Prepared(revision, _)) if revision != self.now.0 => {}
                Ok(Done::Prepared(revision, prepared)) => {
                    self.sheets_of = revision;
                    self.texture = None;
                    let count = prepared.models.len();
                    self.model = self.model.min(count.max(1) - 1);
                    self.prepared = Some((revision, *prepared));
                }
                Ok(Done::File(data, text)) => self.message = Some(self.change(data).map(|()| text)),
                Ok(Done::Animations(path, list)) => {
                    self.file = Some(path);
                    self.animation = (!list.is_empty()).then_some(0);
                    self.animations = list;
                    self.frame = 0.0;
                }
                Ok(Done::Saved(path)) => {
                    self.message = Some(Ok(format!("{} written", path.display())));
                }
                Err(e) => self.message = Some(Err(e)),
            }
        }
        // ohne den blick auf die texturen bleibt ein neues bild unsichtbar
        if self.job.is_none() && self.looked.elapsed() > Duration::from_millis(500) {
            self.looked = Instant::now();
            let workspace = self.workspace.as_deref();
            let old = |(name, time): &(String, _)| changed_at(workspace, name) != *time;
            if let Some((_, prepared)) = &self.prepared
                && prepared.used.iter().any(old)
            {
                self.renew = true;
            }
        }
        let current = !self.renew && self.prepared.as_ref().is_some_and(|p| p.0 == self.now.0);
        if !current && self.job.is_none() && (self.renew || self.tried != Some(self.now.0)) {
            self.renew = false;
            self.tried = Some(self.now.0);
            let ((revision, data), workspace) = (self.now.clone(), self.workspace.clone());
            let message = self.message.take();
            self.start(ctx, move || {
                let prepared = prepare(&data, workspace.as_deref())?;
                Ok(Done::Prepared(revision, Box::new(prepared)))
            });
            self.message = message;
            self.preparing = true;
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll(ui.ctx());
        let free = ui.memory(|m| m.focused().is_none());
        if free
            && !self.read_only
            && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z))
            && let Some(old) = self.undo.pop()
        {
            self.now = old;
            self.tried = None;
            self.message = None;
        }
        let count = self.prepared.as_ref().map_or(0, |p| p.1.models.len());
        ui.horizontal_wrapped(|ui| self.toolbar(ui, count));
        ui.scope(|ui| match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        });
        if count == 0 {
            ui.weak(match (&self.prepared, &self.job) {
                (_, Some(_)) => "One moment …",
                (Some(_), _) => "This file contains no models.",
                _ => "",
            });
            return;
        }
        egui::Panel::right("materialien")
            .resizable(true)
            .default_size(320.0)
            .show(ui, |ui| self.side(ui));
        self.motion_bar(ui);
        self.canvas(ui);
    }

    fn toolbar(&mut self, ui: &mut Ui, count: usize) {
        let ctx = ui.ctx().clone();
        let idle = self.job.is_none() && count > 0;
        if count > 1 {
            let (_, prepared) = self.prepared.as_ref().expect("ist gezählt");
            let names: Vec<String> = prepared.models.iter().map(|m| m.name.clone()).collect();
            let before = self.model;
            ComboBox::from_id_salt("modell")
                .selected_text(&names[self.model])
                .width(220.0)
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut self.model, i, name);
                    }
                });
            if before != self.model {
                self.camera = None;
                self.hidden.clear();
                self.sheet = 0;
            }
        }
        if ui
            .add_enabled(idle, egui::Button::new("As glTF …"))
            .on_hover_text("For Blender and other 3D programs, with textures and skeleton")
            .clicked()
            && let Some((_, prepared)) = &self.prepared
        {
            let model = prepared.models[self.model].clone();
            let name = format!("{}.glb", model.name);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("glTF", &["glb"])
                .set_file_name(name)
                .save_file()
            {
                let (animations, workspace) = (self.animations.clone(), self.workspace.clone());
                self.start(&ctx, move || {
                    let picture = |name: &str| picture(workspace.as_ref()?, name)?.to_png().ok();
                    let data =
                        gltf::export(&model, &animations, picture).map_err(|e| e.to_string())?;
                    project::write_atomic(&path, &data)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    Ok(Done::Saved(path))
                });
            }
        }
        let can = idle && !self.read_only && mcpk::is_mcpk(&self.now.1);
        let button = ui
            .add_enabled(can, egui::Button::new("Replace …"))
            .on_hover_text("Meshes with the same names as in the model are replaced")
            .on_disabled_hover_text("Open a mod to make changes.");
        if button.clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("3D model", &figure::ENDINGS)
                .pick_file()
        {
            self.import(&ctx, path);
        }
        if ui.button("Reset view").clicked() {
            self.camera = None;
        }
        ui.checkbox(&mut self.wire, "Skeleton");
        if self.job.is_some() {
            ui.weak("One moment …");
        }
    }

    fn motion_bar(&mut self, ui: &mut Ui) {
        if self.files.is_none() {
            self.files = Some(match (&self.source, &self.workspace) {
                (Some(source), Some(workspace)) => animation_files(source, workspace),
                _ => Vec::new(),
            });
        }
        let ctx = ui.ctx().clone();
        let mut open = None;
        let mut replace = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Animation");
            let files = self.files.clone().unwrap_or_default();
            if !files.is_empty() {
                ComboBox::from_id_salt("bewegungsdatei")
                    .selected_text(match &self.file {
                        Some(path) => path.file_name().unwrap_or_default().to_string_lossy(),
                        None => "none".into(),
                    })
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for file in &files {
                            if ui.selectable_label(false, file.name()).clicked() {
                                open = Some(file.clone());
                            }
                        }
                    });
            } else {
                ui.weak("no matching file found");
            }
            if self.animations.is_empty() {
                return;
            }
            let can = self.job.is_none() && !self.read_only;
            replace = ui
                .add_enabled(can, egui::Button::new("Replace …"))
                .on_hover_text(
                    "Animations with the same names are replaced and saved in the mod right away",
                )
                .clicked();
            let selected = self.animation.map(|i| self.animations[i].name.clone());
            ComboBox::from_id_salt("bewegung")
                .selected_text(selected.unwrap_or_else(|| "Rest pose".into()))
                .width(220.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.animation, None, "Rest pose");
                    for (i, animation) in self.animations.iter().enumerate() {
                        ui.selectable_value(&mut self.animation, Some(i), &animation.name);
                    }
                });
            let Some(animation) = self.animation.and_then(|i| self.animations.get(i)) else {
                return;
            };
            let end = animation.frames as f32;
            let label = if self.playing.is_some() {
                "Pause"
            } else {
                "Play"
            };
            if ui.button(label).clicked() {
                self.playing = match self.playing {
                    Some(_) => None,
                    None => Some(Instant::now()),
                };
            }
            if let Some(last) = &mut self.playing {
                let step = last.elapsed().as_secs_f32();
                *last = Instant::now();
                self.frame += step * animation::RATE;
                if self.frame > end {
                    self.frame = if end > 0.0 { self.frame % end } else { 0.0 };
                }
                ui.ctx().request_repaint();
            }
            self.frame = self.frame.min(end);
            ui.add(egui::Slider::new(&mut self.frame, 0.0..=end).fixed_decimals(0));
        });
        if replace
            && let (Some(file), Some(workspace)) = (self.file.clone(), self.workspace.clone())
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Animation", &scene::MOVES)
                .pick_file()
        {
            let selected = self.animation.and_then(|i| self.animations.get(i));
            let selected = selected.map(|a| a.name.clone());
            let models = self.prepared.as_ref().map(|(_, p)| &p.models);
            let model = models.and_then(|m| m.get(self.model)).cloned();
            let file = GamePath(file.to_string_lossy().into_owned());
            self.start(&ctx, move || {
                let model = model.as_deref();
                replace_motions(&workspace, &file, &path, selected.as_deref(), model)
            });
        }
        if let (Some(file), Some(workspace), true) =
            (open, self.workspace.clone(), self.job.is_none())
        {
            self.start(&ctx, move || {
                let data = workspace.read(&file)?;
                let list = animation::read(&data).map_err(|e| e.to_string())?;
                Ok(Done::Animations(PathBuf::from(file.0), list))
            });
        }
    }

    fn side(&mut self, ui: &mut Ui) {
        let Some((_, prepared)) = &self.prepared else {
            return;
        };
        let model = &prepared.models[self.model];
        ui.collapsing(format!("Meshes ({})", model.shapes.len()), |ui| {
            ScrollArea::vertical()
                .id_salt("netze")
                .max_height(180.0)
                .show(ui, |ui| {
                    for (i, shape) in model.shapes.iter().enumerate() {
                        let mut shown = !self.hidden.contains(&i);
                        let text = format!("{} ({} vertices)", shape.name, shape.vertices);
                        if ui.checkbox(&mut shown, text).changed() {
                            if shown {
                                self.hidden.remove(&i);
                            } else {
                                self.hidden.insert(i);
                            }
                        }
                    }
                });
        });
        // immer ein kasten, auch leer: sonst rutschen darunter alle ids weiter und der fokus ist weg
        ui.scope(|ui| {
            if !prepared.missing.is_empty() {
                ui.weak(format!(
                    "Textures not found: {}",
                    prepared.missing.join(", ")
                ));
            }
        });
        let Some(sheets) = prepared.sheets.get(self.model).filter(|s| !s.is_empty()) else {
            return;
        };
        self.sheet = self.sheet.min(sheets.len() - 1);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Material");
            ComboBox::from_id_salt("material")
                .selected_text(&sheets[self.sheet].material)
                .width(200.0)
                .show_ui(ui, |ui| {
                    for (i, sheet) in sheets.iter().enumerate() {
                        ui.selectable_value(&mut self.sheet, i, &sheet.material);
                    }
                });
        });
        ui.add(
            TextEdit::singleline(&mut self.filter)
                .id_salt("filter")
                .hint_text("Filter")
                .desired_width(f32::INFINITY),
        );
        let filter = self.filter.to_lowercase();
        let enabled = !self.read_only
            && self.sheets_of == self.now.0
            && (self.job.is_none() || self.preparing);
        let mut change: Option<(Entry, Value)> = None;
        ScrollArea::vertical()
            .id_salt("werte")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut last = None;
                for (i, entry) in sheets[self.sheet].entries.iter().enumerate() {
                    if !entry.name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    if last != Some(entry.kind) {
                        last = Some(entry.kind);
                        ui.strong(match entry.kind {
                            Kind::Texture => "Textures",
                            Kind::Parameter => "Shader parameters",
                            Kind::Setting => "Render settings",
                        });
                    }
                    // gleiche id nach jeder änderung, sonst geht der nächste klick verloren
                    let id = (self.model, self.sheet, i);
                    ui.push_id(id, |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            if let Some(value) = edit(ui, entry) {
                                change = Some((entry.clone(), value));
                            }
                        });
                    });
                }
            });
        if let Some((entry, value)) = change {
            let mut fresh = None;
            let result = body(&self.now.1).and_then(|mut body| {
                material::set(&mut body, &entry, &value).map_err(|e| e.to_string())?;
                fresh = material::read(&body, &prepared.names).ok();
                if mcpk::is_mcpk(&self.now.1) {
                    mcpk::with_body(&self.now.1, &body).map_err(|e| e.to_string())
                } else {
                    Ok(body)
                }
            });
            match result.and_then(|data| self.change(data)) {
                Ok(()) => {
                    if let (Some(sheets), Some((_, prepared))) = (fresh, &mut self.prepared) {
                        prepared.sheets = sheets;
                        self.sheets_of = self.now.0;
                    }
                }
                Err(e) => self.message = Some(Err(e)),
            }
        }
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let (area, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let Some((revision, prepared)) = &mut self.prepared else {
            return;
        };
        let model = prepared.models[self.model].clone();
        let camera = self.camera.get_or_insert_with(|| {
            let (low, high) = prepared.meshes[self.model].bounds();
            Camera::around(low, high)
        });
        steer(ui, &response, camera);
        let points = ui.ctx().pixels_per_point();
        // beim bewegen reicht die halbe auflösung
        let moving = self.playing.is_some() || response.dragged();
        let sharp = if moving { points.min(1.0) } else { points };
        let size = [
            (area.width() * sharp).max(1.0) as usize,
            (area.height() * sharp).max(1.0) as usize,
        ];
        let shown = Shown {
            revision: *revision,
            model: self.model,
            size,
            camera: *camera,
            frame: self.animation.map_or(-1.0, |i| self.frame + i as f32 * 1e5),
            wire: self.wire,
            hidden: self.hidden.iter().fold(0, |h, i| h ^ 1 << (i % 64)),
        };
        if self.texture.as_ref().is_none_or(|t| t.0 != shown) {
            let animation = self.animation.and_then(|i| self.animations.get(i));
            let body = &mut prepared.meshes[self.model];
            body.pose(&model.bones, animation.map(|a| (a, self.frame)));
            let mut hidden = Vec::new();
            for &i in self.hidden.iter() {
                if let Some(mesh) = body.meshes.get_mut(i) {
                    hidden.push((i, std::mem::take(&mut mesh.triangles)));
                }
            }
            let pixels = render::draw(&body.meshes, &prepared.textures, camera, size);
            for (i, triangles) in hidden {
                body.meshes[i].triangles = triangles;
            }
            let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
            match &mut self.texture {
                Some((old, handle)) => {
                    handle.set(image, TextureOptions::LINEAR);
                    *old = shown;
                }
                None => {
                    let handle = ui
                        .ctx()
                        .load_texture("modell", image, TextureOptions::LINEAR);
                    self.texture = Some((shown, handle));
                }
            }
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, Color32::from_gray(48));
        if let Some((_, handle)) = &self.texture {
            let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(handle.id(), area, all, Color32::WHITE);
        }
        if self.wire {
            let animation = self.animation.and_then(|i| self.animations.get(i));
            let world: Vec<Matrix> = match animation {
                Some(animation) => animation.world(&model.bones, self.frame),
                None => model.bones.iter().map(|b| b.world).collect(),
            };
            let place = |i: usize| {
                let p = [world[i][0][3], world[i][1][3], world[i][2][3]];
                let [x, y, _] = camera.project(size, p)?;
                Some(area.min + vec2(x, y) / sharp)
            };
            for (i, bone) in model.bones.iter().enumerate() {
                let Some(at) = place(i) else { continue };
                if let Some(from) = bone.parent.and_then(place) {
                    painter.line_segment([from, at], (1.5, Color32::from_rgb(255, 190, 60)));
                }
                painter.circle_filled(at, 2.5, Color32::from_rgb(255, 120, 60));
                if response.hover_pos().is_some_and(|p| p.distance(at) < 6.0) {
                    painter.text(
                        at + vec2(8.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        &bone.name,
                        egui::FontId::proportional(14.0),
                        Color32::WHITE,
                    );
                }
            }
        }
    }
}

/// Links drehen, rechts oder Mitte schieben, Mausrad zoomen
pub fn steer(ui: &Ui, response: &egui::Response, camera: &mut Camera) {
    let way = response.drag_delta();
    if response.dragged_by(egui::PointerButton::Primary) {
        camera.yaw -= way.x * 0.01;
        camera.pitch = (camera.pitch + way.y * 0.01).clamp(-1.55, 1.55);
    } else if response.dragged() {
        camera.pan(response.rect.height(), way.x, way.y);
    }
    if response.contains_pointer() {
        let scroll = ui.input(|i| i.smooth_scroll_delta().y);
        camera.distance = (camera.distance * (-scroll * 0.003).exp()).clamp(0.001, 1e6);
    }
}

/// Gibt den neuen Wert zurück, sobald die Eingabe fertig ist.
fn edit(ui: &mut Ui, entry: &Entry) -> Option<Value> {
    ui.label(&entry.name);
    let id = ui.scope_id().with("entwurf");
    let mut value: Value = ui
        .data(|d| d.get_temp(id))
        .unwrap_or_else(|| entry.value.clone());
    let mut done = false;
    let mut watch = |response: egui::Response| {
        done |= response.drag_stopped() || response.lost_focus();
    };
    match &mut value {
        Value::Text(text) => {
            watch(ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY)));
        }
        Value::Whole(list) => {
            _ = ui.horizontal(|ui| {
                for v in list {
                    watch(ui.add(DragValue::new(v)));
                }
            })
        }
        Value::Real(list) => {
            _ = ui.horizontal(|ui| {
                for v in list {
                    watch(ui.add(DragValue::new(v).speed(0.01).max_decimals(4)));
                }
            })
        }
        Value::Switch(list) => {
            for v in list {
                done |= ui.checkbox(v, "").changed();
            }
        }
        Value::Raw(_) => _ = ui.weak("unknown kind of value"),
    }
    if done && value != entry.value {
        ui.data_mut(|d| d.remove::<Value>(id));
        return Some(value);
    }
    if value == entry.value {
        ui.data_mut(|d| d.remove::<Value>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, value));
    }
    None
}
