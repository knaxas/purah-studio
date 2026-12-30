//! Werkstatt: hier ändert ein Klick gleich mehrere Dateien
use std::{
    collections::BTreeMap, path::PathBuf, process::Command as Process, sync::Arc, time::Duration,
};

use eframe::egui::{
    self, Button, CollapsingHeader, Color32, ColorImage, ComboBox, Context, DragValue, ProgressBar,
    ScrollArea, Sense, TextEdit, TextureHandle, TextureOptions, Ui, vec2,
};
use model::{
    animation::Animation,
    figure::{ENDINGS, Fit},
    preview::Body,
    render::{self, Camera, Levels},
    rig::{self, Rig},
};
use project::{
    Mod, Workspace,
    actor::{NewActor, pack},
    check::Change,
    combine::find_romfs,
    create::{Effect, Facts, Kind, Own, Spot, Wish, enemies_vanish, own_actors, shown_names},
    info::{self, Info},
    shell::{Move, Shell, clips_of},
};
use toolchain::Control;

use crate::{
    forms::Request,
    jobs::Job,
    shared::{BAD, GOOD, Shared},
};

struct Done {
    title: String,
    text: String,
    wrote: bool,
}

pub enum Outcome {
    /// Zeigt, was rauskam. Bei `true` haben sich Dateien geändert
    Report(String, String, bool),
    Open(Request),
}

type Names = Arc<BTreeMap<String, String>>;

/// Alles, was man bei „Create something new“ einstellt
struct Plan {
    kind: Kind,
    actor: NewActor,
    /// Zu welchem Actor die Werte gerade gehören
    facts: Option<(String, Result<Facts, String>)>,
    plain: bool,
    own_look: bool,
    look: String,
    /// 3D-Datei von außen, leer heißt keine
    file: String,
    fit: Fit,
    moves: Vec<Move>,
    no_horns: bool,
    on_map: bool,
    /// So wie die Karte im Spiel zählt: Osten, Norden, Höhe
    place: [f32; 3],
    ground: bool,
    content: String,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            kind: Kind::default(),
            actor: NewActor::default(),
            facts: None,
            plain: true,
            own_look: true,
            look: String::new(),
            file: String::new(),
            fit: Fit::OWN,
            moves: Vec::new(),
            no_horns: true,
            on_map: false,
            place: [-178.0, -91.0, 19.0],
            ground: true,
            content: String::new(),
        }
    }
}

type Outfit = (String, Shell);

struct Fitting {
    body: Body,
    bones: Vec<model::Bone>,
    motions: Arc<Vec<Animation>>,
    clips: Vec<String>,
    /// Die Figur in T-Pose, wenn das Skelett selbst gebaut ist
    rig: Option<(render::Mesh, Rig)>,
    levels: Levels,
    rigged: bool,
    notes: Vec<String>,
    camera: Camera,
    /// Wo die Figur steht, wenn sie sich nicht bewegt
    middle: [f32; 3],
    texture: Option<(Drawn, TextureHandle)>,
}

/// Was gerade auf dem Bild ist: Blick, Bild der Bewegung und ob die Gelenke dran sind
type Drawn = (Camera, Option<(String, u32)>, bool);

/// Was man an der Anprobe einstellt, ohne dass sich am Ergebnis was ändert
struct Look {
    motion: String,
    joints: bool,
    both: bool,
    /// Welches Gelenk gerade gezogen wird und wie weit schon
    pulled: Option<(usize, [f32; 3])>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            motion: "Walk".into(),
            joints: false,
            both: true,
            pulled: None,
        }
    }
}

/// Der Durchschnitt von allen Punkten. Der wackelt nicht, nur weil ein Arm ausholt.
fn middle(meshes: &[render::Mesh]) -> [f32; 3] {
    let points = || meshes.iter().flat_map(|m| &m.points);
    let count = points().count().max(1) as f32;
    [0, 1, 2].map(|k| points().map(|p| p[k]).sum::<f32>() / count)
}

impl Fitting {
    fn show(&mut self, ui: &mut Ui, plan: &mut Plan, look: &mut Look) {
        // sonst liegen die knöpfe darunter bei kleinen fenstern draußen
        let most = (ui.ctx().content_rect().height() * 0.4).clamp(320.0, 480.0);
        let size = ui.available_width().clamp(320.0, most).floor();
        let (area, drag) = ui.allocate_exact_size(vec2(size, size), Sense::drag());
        let joints = look.joints && self.rig.is_some();
        let camera = match &self.rig {
            Some(_) if joints => Camera {
                yaw: self.camera.yaw,
                pitch: 0.0,
                ..Camera::around([-0.45, 0.0, -0.1], [0.45, 1.0, 0.1])
            },
            _ => self.camera,
        };
        let pixels = [size as usize; 2];
        let mut spots = Vec::new();
        if let Some((_, rig)) = self.rig.as_ref().filter(|_| joints) {
            for (i, joint) in rig.joints.iter().enumerate() {
                let mut at = *joint;
                if let Some((own, way)) = look.pulled {
                    let sign = if own == i { 1.0 } else { -1.0 };
                    if own == i || look.both && rig::mirrored(own) == i {
                        at = [at[0] + way[0] * sign, at[1] + way[1], at[2] + way[2]];
                    }
                }
                let spot = camera.project(pixels, at).unwrap_or_default();
                spots.push(area.min + vec2(spot[0], spot[1]));
            }
        }
        if drag.drag_started()
            && let Some(at) = ui.input(|i| i.pointer.press_origin())
        {
            let near = |i: &usize| spots[*i].distance(at);
            let best = (0..spots.len()).min_by(|a, b| near(a).total_cmp(&near(b)));
            look.pulled = best.filter(|i| near(i) < 10.0).map(|i| (i, [0.0; 3]));
        }
        match &mut look.pulled {
            Some((joint, way)) if joints => {
                let delta = drag.drag_delta();
                let view = camera.view();
                let one = 2.0 * camera.distance * (0.35f32).tan() / size;
                for k in 0..3 {
                    way[k] += (view[0][k] * delta.x - view[1][k] * delta.y) * one;
                }
                if drag.drag_stopped() {
                    let other = rig::mirrored(*joint);
                    let moved = &mut plan.fit.moved;
                    for k in 0..3 {
                        moved[*joint][k] += way[k];
                    }
                    if look.both && other != *joint {
                        moved[other] = {
                            let [x, y, z] = moved[other];
                            [x - way[0], y + way[1], z + way[2]]
                        };
                    }
                }
            }
            _ => self.camera.yaw -= drag.drag_delta().x * 0.01,
        }
        let (dragged, hover) = (drag.dragged(), drag.hover_pos());
        drag.on_hover_text(if joints {
            "Drag a dot to move the joint, drag next to it to turn the view"
        } else {
            "Drag to turn the view"
        });

        let motion = self.motions.iter().find(|m| m.name == look.motion);
        let motion = motion.filter(|_| self.rigged && !joints);
        let frame = motion.map(|m| {
            let time = ui.input(|i| i.time) * 30.0;
            (time as u32) % (m.frames as u32).max(1)
        });
        let wanted: Drawn = (
            camera,
            motion.zip(frame).map(|(m, f)| (m.name.clone(), f)),
            joints,
        );
        if self.texture.as_ref().is_none_or(|t| t.0 != wanted) {
            let sharp = [size as usize * 3 / 2; 2];
            let drawn = match &self.rig {
                Some((mesh, _)) if joints => {
                    render::draw(std::slice::from_ref(mesh), &[], &camera, sharp)
                }
                _ => {
                    self.body
                        .pose(&self.bones, motion.zip(frame.map(|f| f as f32)));
                    // manche angriffe springen meterweit, da muss die kamera mit
                    let now = middle(&self.body.meshes);
                    let mut camera = camera;
                    for k in 0..3 {
                        camera.target[k] += now[k] - self.middle[k];
                    }
                    let levels = std::slice::from_ref(&self.levels);
                    render::draw(&self.body.meshes, levels, &camera, sharp)
                }
            };
            let image = ColorImage::from_rgba_unmultiplied(sharp, &drawn);
            let options = TextureOptions::LINEAR;
            match &mut self.texture {
                Some((old, handle)) => {
                    handle.set(image, options);
                    *old = wanted;
                }
                None => {
                    let handle = ui.ctx().load_texture("anprobe", image, options);
                    self.texture = Some((wanted, handle));
                }
            }
        }
        if frame.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 4.0, Color32::from_gray(48));
        if let Some((_, handle)) = &self.texture {
            let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(handle.id(), area, all, Color32::WHITE);
        }
        for (i, spot) in spots.iter().enumerate() {
            if let Some(parent) = rig::JOINTS[i].1 {
                painter.line_segment(
                    [spots[parent], *spot],
                    (1.5, Color32::from_white_alpha(120)),
                );
            }
        }
        let near = hover
            .filter(|_| !dragged)
            .and_then(|at| (0..spots.len()).find(|&i| spots[i].distance(at) < 8.0));
        for (i, spot) in spots.iter().enumerate() {
            let hot = near == Some(i) || look.pulled.is_some_and(|p| p.0 == i);
            let color = if hot { GOOD } else { Color32::WHITE };
            painter.circle(*spot, 4.0, color, (1.0, Color32::BLACK));
        }
        if let Some(i) = near.or(look.pulled.map(|p| p.0)).filter(|_| joints) {
            painter.text(
                area.left_top() + vec2(6.0, 6.0),
                egui::Align2::LEFT_TOP,
                rig::JOINTS[i].0,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
        }
    }

    fn settings(&self, ui: &mut Ui, plan: &mut Plan, look: &mut Look) {
        if self.rig.is_some() {
            ui.colored_label(
                GOOD,
                "Your model had no bones, so it got some. It moves like the template.",
            );
        } else if self.rigged {
            ui.colored_label(GOOD, "Arms and legs found, it moves like the template.");
        }
        if self.rigged && !self.motions.is_empty() {
            ui.horizontal(|ui| {
                let label = ui.label("Movement");
                ComboBox::from_id_salt("probe-bewegung")
                    .selected_text(match look.motion.as_str() {
                        "" => "Stand still",
                        name => name,
                    })
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut look.motion, String::new(), "Stand still");
                        for name in sorted(&self.motions) {
                            ui.selectable_value(&mut look.motion, name.to_owned(), name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
        }
        if self.rig.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut look.joints, "Show joints")
                    .on_hover_text("Drag them if an elbow or a knee bends at the wrong place");
                if look.joints {
                    ui.checkbox(&mut look.both, "Both sides");
                    let moved = plan.fit.moved != Fit::OWN.moved;
                    if ui.add_enabled(moved, Button::new("Reset joints")).clicked() {
                        plan.fit.moved = Fit::OWN.moved;
                    }
                }
                if ui
                    .button("Turn around")
                    .on_hover_text("If the face looks backwards")
                    .clicked()
                {
                    plan.fit.flip = !plan.fit.flip;
                    plan.fit.moved = Fit::OWN.moved;
                }
            });
        }
        if self.rig.is_some() || plan.fit.stiff {
            let mut bones = !plan.fit.stiff;
            ui.checkbox(&mut bones, "Give it bones")
                .on_hover_text("Turn it off for things which are not a person, like a car");
            plan.fit.stiff = !bones;
        }
        ui.horizontal_wrapped(|ui| {
            let mut percent = plan.fit.size * 100.0;
            let name = if self.rigged { "Thickness" } else { "Size" };
            let label = ui.label(name);
            let value = DragValue::new(&mut percent)
                .range(10.0..=500.0)
                .suffix(" %");
            if ui.add(value).labelled_by(label.id).changed() {
                plan.fit.size = percent / 100.0;
            }
            if self.rigged {
                ui.checkbox(&mut plan.fit.own_shape, "Own proportions")
                    .on_hover_text(
                        "Arms and legs stay as long as in your model instead of being \
                         stretched to the template",
                    );
            }
            if !self.rigged || self.rig.is_some() {
                for (name, turn) in ["Turn X", "Turn Y", "Turn Z"]
                    .iter()
                    .zip(&mut plan.fit.turn)
                {
                    let label = ui.label(*name);
                    let value = DragValue::new(turn).range(-360.0..=360.0).suffix("°");
                    ui.add(value).labelled_by(label.id);
                }
            }
        });
        if self.rigged && !self.motions.is_empty() {
            CollapsingHeader::new("Own movements").show(ui, |ui| self.own_moves(ui, plan, look));
        }
    }

    fn own_moves(&self, ui: &mut Ui, plan: &mut Plan, look: &mut Look) {
        ui.weak("Replaces a movement of the template with one from an .fbx or .glb file.");
        let mut gone = None;
        for (i, own) in plan.moves.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ComboBox::from_id_salt(("probe-ersatz", i))
                    .selected_text(&own.instead)
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        for name in sorted(&self.motions) {
                            let picked =
                                ui.selectable_value(&mut own.instead, name.to_owned(), name);
                            if picked.clicked() {
                                look.motion = name.to_owned();
                            }
                        }
                    });
                ui.label("→");
                let (clips, place) = if own.file.as_os_str().is_empty() {
                    (self.clips.clone(), "in the model".into())
                } else {
                    let names = clips_of(&own.file)
                        .map(|all| all.iter().map(|c| c.name.clone()).collect())
                        .unwrap_or_default();
                    let name = own.file.file_name().unwrap_or_default();
                    (names, name.to_string_lossy().into_owned())
                };
                ComboBox::from_id_salt(("probe-clip", i))
                    .selected_text(&own.clip)
                    .show_ui(ui, |ui| {
                        for name in clips {
                            ui.selectable_value(&mut own.clip, name.clone(), name);
                        }
                    });
                ui.weak(place);
                if ui.button("Remove").clicked() {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            plan.moves.remove(i);
        }
        let instead = if look.motion.is_empty() {
            "Walk".to_owned()
        } else {
            look.motion.clone()
        };
        ui.horizontal(|ui| {
            let ready = !self.clips.is_empty();
            let add = ui.add_enabled(ready, Button::new("From this model"));
            if add
                .on_disabled_hover_text("There are no movements in your model")
                .clicked()
            {
                plan.moves.push(Move {
                    file: PathBuf::new(),
                    clip: self.clips[0].clone(),
                    instead: instead.clone(),
                });
            }
            if ui.button("From another file …").clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .add_filter("Movements", &["fbx", "glb", "gltf", "vrm"])
                    .pick_file()
            {
                let first = clips_of(&file).ok().and_then(|c| c.first().cloned());
                plan.moves.push(Move {
                    clip: first.map(|c| c.name).unwrap_or_default(),
                    file,
                    instead,
                });
            }
        });
    }
}

/// Was man am ehesten sehen will, steht oben.
fn sorted(motions: &[Animation]) -> Vec<&str> {
    let mut names: Vec<&str> = motions.iter().map(|m| m.name.as_str()).collect();
    let rank = |name: &str| {
        let first = ["Wait", "Walk", "Run", "Attack_Small", "Attack", "Damage"];
        first.iter().position(|f| *f == name).or_else(|| {
            let start = first.iter().position(|f| name.starts_with(f));
            start.map(|i| i + 10)
        })
    };
    names.sort_by_key(|name| (rank(name).unwrap_or(99), *name));
    names
}

/// Um so viel zählt das Spiel die Höhe anders als seine Dateien
const HEIGHT: f32 = 106.0;

#[derive(Default)]
pub struct Workshop {
    plan: Plan,
    names: Option<Names>,
    naming: Option<Job<Names>>,
    own: Option<Result<Vec<Own>, String>>,
    searching: Option<Job<Result<Vec<Own>, String>>>,
    values: String,
    actors: Option<Arc<Vec<String>>>,
    files: String,
    key: String,
    change: String,
    used: String,
    used_in: String,
    import_version: String,
    info: Option<(PathBuf, Info)>,
    group: String,
    option: String,
    job: Option<(String, Job<Result<Done, String>>)>,
    message: Option<Result<String, String>>,
    /// Für welchen Platz gerade nachgesehen wird, und ob Gegner dort verschwinden
    checking: Option<([i32; 2], Job<bool>)>,
    checked: Option<([i32; 2], bool)>,
    fitting: Option<(Outfit, Job<Result<Fitting, String>>)>,
    fitted: Option<(Outfit, Result<Fitting, String>)>,
    look: Look,
    /// Wann zuletzt nach einem Modell gefragt wurde
    asked: Option<u64>,
    unfold: bool,
}

/// Oft gebrauchte Dateien, die man sonst nie findet
const FORMS: [(&str, &str); 3] = [
    ("Recipes", "Cooking/CookingTable.game__cooking__Table.bgyml"),
    ("Quests", "Challenge"),
    ("Places on the map", "Location"),
];

fn field(ui: &mut Ui, name: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let label = ui.label(name);
        ui.add(
            TextEdit::singleline(value)
                // sonst springt der cursor ins nachbarfeld, sobald drüber eine zeile dazukommt
                .id(egui::Id::unique(("werkstatt", name)))
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
    });
}

fn suggestions(ui: &mut Ui, value: &mut String, actors: Option<&Arc<Vec<String>>>) {
    pick(ui, value, actors.map(|a| &**a), None, |_| true);
}

/// Findet auch über den Namen im Spiel, `Weapon_Sword_070` kennt ja keiner auswendig.
pub fn pick(
    ui: &mut Ui,
    value: &mut String,
    actors: Option<&Vec<String>>,
    names: Option<&BTreeMap<String, String>>,
    fits: impl Fn(&str) -> bool,
) {
    let Some(actors) = actors else { return };
    let shown = |actor: &str| names.and_then(|n| n.get(actor)).map(String::as_str);
    if actors.contains(value) {
        if let Some(name) = shown(value) {
            ui.weak(name);
        }
        return;
    }
    if value.len() < 3 {
        return;
    }
    let query = value.to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&query);
    let hits = actors.iter().filter(|a| fits(a));
    let hits = hits.filter(|a| has(a) || shown(a).is_some_and(has));
    // was genau so heißt nach oben, sonst verschwindet der apfel hinter apfelkuchen
    let mut hits: Vec<&String> = hits.collect();
    hits.sort_by_key(|a| {
        let name = shown(a).unwrap_or(a);
        (name.to_lowercase() != query, name.len())
    });
    let mut chosen = None;
    for actor in hits.into_iter().take(8) {
        let text = match shown(actor) {
            Some(name) => format!("{name}  ({actor})"),
            None => actor.clone(),
        };
        if ui.small_button(text).clicked() {
            chosen = Some(actor.clone());
        }
    }
    if let Some(name) = chosen {
        *value = name;
    }
}

impl Workshop {
    pub fn reset(&mut self) {
        self.look_again();
        self.info = None;
    }

    fn look_again(&mut self) {
        self.actors = None;
        (self.names, self.naming) = (None, None);
        (self.own, self.searching) = (None, None);
        (self.checked, self.checking) = (None, None);
    }

    pub fn copy_actor(&mut self, name: &str) {
        self.plan.kind = Kind::of(name);
        name.clone_into(&mut self.plan.actor.from);
    }

    pub fn accepts(path: &std::path::Path) -> bool {
        let ending = path.extension().unwrap_or_default().to_string_lossy();
        ENDINGS.contains(&ending.to_lowercase().as_str())
    }

    /// Gerade ist das Feld für ein 3D-Modell zu sehen
    pub fn wants_model(&self, ctx: &Context) -> bool {
        self.asked
            .is_some_and(|pass| pass + 2 >= ctx.cumulative_pass_nr())
    }

    pub fn use_model(&mut self, path: &std::path::Path) {
        self.unfold = true;
        self.plan.own_look = true;
        self.plan.file = path.display().to_string();
        self.plan.fit = Fit::OWN;
        self.plan.moves.clear();
        if self.plan.actor.from.is_empty() {
            self.plan.kind = Kind::Enemy;
            self.plan.actor.from = "Enemy_Bokoblin_Junior".into();
        }
    }

    /// Bild vom fertigen Modell. `false` heißt, damit lässt sich noch nichts bauen.
    fn try_on(&mut self, ui: &mut Ui, workspace: &Arc<Workspace>) -> bool {
        let plan = &mut self.plan;
        let shell = Shell {
            file: PathBuf::from(plan.file.trim()),
            fit: plan.fit,
            moves: plan.moves.clone(),
        };
        if !shell.file.is_file() {
            ui.colored_label(BAD, "This file does not exist.");
            return false;
        }
        let wanted = (plan.actor.from.clone(), shell);
        if let Some((outfit, job)) = &self.fitting
            && let Some(done) = job.poll()
        {
            let mut done = done.unwrap_or(Err("Something crashed.".into()));
            // beim drehen und strecken soll die ansicht nicht wieder zurückspringen
            if let (Ok(new), Some((old, Ok(before)))) = (&mut done, &self.fitted)
                && old.1.file == outfit.1.file
            {
                new.camera.yaw = before.camera.yaw;
                self.look.pulled = None;
            }
            self.fitted = Some((outfit.clone(), done));
            self.fitting = None;
        }
        let current = self.fitted.as_ref().is_some_and(|f| f.0 == wanted);
        if !current && self.fitting.is_none() {
            let (workspace, (from, shell)) = (workspace.clone(), wanted.clone());
            let job = Job::start(ui.ctx(), move |_| {
                let preview = workspace.shell_preview(&from, &shell)?;
                let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &preview.mesh.points {
                    for k in 0..3 {
                        low[k] = low[k].min(p[k]);
                        high[k] = high[k].max(p[k]);
                    }
                }
                let mut camera = Camera::around(low, high);
                camera.pitch = 0.1;
                camera.distance *= 0.85;
                Ok(Fitting {
                    middle: middle(std::slice::from_ref(&preview.mesh)),
                    body: Body::single(preview.mesh, preview.weights),
                    bones: preview.bones,
                    motions: preview.motions,
                    clips: preview.clips,
                    rig: preview.rig,
                    levels: Levels::new(preview.picture),
                    rigged: preview.rigged,
                    notes: preview.notes,
                    camera,
                    texture: None,
                })
            });
            self.fitting = Some((wanted, job));
        }
        if self.fitting.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Trying it on …");
            });
        }
        let fitting = match &mut self.fitted {
            Some((outfit, Ok(fitting))) if *outfit.1.file == *plan.file.trim() => fitting,
            Some((_, Err(e))) if current => {
                ui.colored_label(BAD, e.as_str());
                return false;
            }
            _ => return false,
        };
        fitting.show(ui, plan, &mut self.look);
        fitting.settings(ui, plan, &mut self.look);
        for note in &fitting.notes {
            ui.weak(note);
        }
        current
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn poll(&mut self) -> Option<Outcome> {
        let result = self.job.as_ref()?.1.poll()?;
        self.job = None;
        match result.unwrap_or(Err("Something crashed.".into())) {
            Ok(done) => {
                self.message = Some(Ok(format!("{}: done", done.title)));
                if done.wrote {
                    self.look_again();
                }
                Some(Outcome::Report(done.title, done.text, done.wrote))
            }
            Err(e) => {
                self.message = Some(Err(e));
                None
            }
        }
    }

    fn start(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        title: &str,
        wrote: bool,
        work: impl FnOnce(&Workspace) -> Result<String, String> + Send + 'static,
    ) {
        self.start_long(ctx, workspace, title, wrote, move |ws, _| work(ws));
    }

    fn start_long(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        title: &str,
        wrote: bool,
        work: impl FnOnce(&Workspace, &Control) -> Result<String, String> + Send + 'static,
    ) {
        let (workspace, name) = (workspace.clone(), title.to_owned());
        let job = Job::start(ctx, move |control| {
            work(&workspace, control).map(|text| Done {
                title: name,
                text,
                wrote,
            })
        });
        self.message = None;
        self.job = Some((title.to_owned(), job));
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        workspace: Option<&Arc<Workspace>>,
        unsaved: bool,
    ) -> Option<Outcome> {
        let Some(workspace) = workspace else {
            ui.weak("No game version is set up.");
            return None;
        };
        if self.actors.is_none() {
            self.actors = workspace.actors().ok().map(Arc::new);
        }
        let mut outcome = None;
        if let Some((title, job)) = &self.job {
            let progress = job.control.progress();
            match progress.fraction {
                Some(fraction) => {
                    ui.label(format!("{title} … This can take a while."));
                    ui.add(ProgressBar::new(fraction).show_percentage());
                    ui.horizontal(|ui| {
                        ui.weak(progress.text);
                        if ui.button("Cancel").clicked() {
                            job.control.cancel();
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                None => {
                    _ = ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("{title} …"));
                    })
                }
            }
        }
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
        let can_write = project.is_some() && !unsaved && self.job.is_none();
        if project.is_none() {
            ui.weak("Open a mod to change something.");
        } else if unsaved {
            ui.weak("Save your open files first.");
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if project.is_some()
                && let Some(actor) = self.own_list(ui, workspace)
            {
                self.values.clone_from(&actor);
                outcome = Some(Outcome::Open(Request::Actor(actor)));
            }
            CollapsingHeader::new("Edit values").default_open(true).show(ui, |ui| {
                ui.weak("Damage, life, price, drops and more of a weapon, armor, enemy or item.");
                field(ui, "Actor", &mut self.values, "Weapon_Sword_070");
                suggestions(ui, &mut self.values, self.actors.as_ref());
                let known = self.actors.as_ref().is_some_and(|a| a.contains(&self.values));
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(known, eframe::egui::Button::new("Show values")).clicked() {
                        outcome = Some(Outcome::Open(Request::Actor(self.values.clone())));
                    }
                    for (name, file) in FORMS {
                        if ui.button(name).clicked() {
                            let path = match file.contains('/') {
                                true => Ok(project::GamePath(file.into())),
                                false => workspace.table(file),
                            };
                            match path {
                                Ok(path) => outcome = Some(Outcome::Open(Request::File(path))),
                                Err(e) => self.message = Some(Err(e)),
                            }
                        }
                    }
                });
            });
            let unfold = std::mem::take(&mut self.unfold).then_some(true);
            CollapsingHeader::new("Create something new").open(unfold).show(ui, |ui| {
                self.create(ui, workspace, can_write);
            });
            CollapsingHeader::new("Change many files").show(ui, |ui| {
                ui.weak("Changes one value in all files whose path contains the text.");
                field(ui, "Files", &mut self.files, "Pack/Actor/Enemy_//Life/");
                field(ui, "Value", &mut self.key, "MaxLife");
                field(ui, "Change", &mut self.change, "500, *2, +10 or -10");
                ui.horizontal(|ui| {
                    for (name, title, write) in [
                        ("Preview", "Preview", false),
                        ("Change all", "Change many files", true),
                    ] {
                        let enabled = self.job.is_none() && (can_write || !write);
                        if ui.add_enabled(enabled, eframe::egui::Button::new(name)).clicked() {
                            match self.change.parse::<Change>() {
                                Ok(change) => {
                                    let (files, key) = (self.files.clone(), self.key.clone());
                                    self.start(ui.ctx(), workspace, title, write, move |ws| {
                                        let all = ws.change_all(&files, &key, &change, write)?;
                                        Ok(format!("{} values\n\n{}", all.len(), all.join("\n")))
                                    });
                                }
                                Err(e) => self.message = Some(Err(e)),
                            }
                        }
                    }
                });
            });
            CollapsingHeader::new("Where is it used?").show(ui, |ui| {
                field(ui, "Name", &mut self.used, "Weapon_Sword_070");
                field(ui, "Only in", &mut self.used_in, "empty: all files");
                if ui.add_enabled(self.job.is_none(), eframe::egui::Button::new("Find uses")).clicked() {
                    let (name, part) = (self.used.clone(), self.used_in.clone());
                    self.start_long(ui.ctx(), workspace, "Uses", false, move |ws, control| {
                        control.report("Listing the files …", Some(0.0));
                        let all = ws.users_of(&name, &part, |done, all, hits| {
                            let text = format!("{done} of {all} files, {hits} places found");
                            control.report(text, Some(done as f32 / all.max(1) as f32));
                            !control.is_cancelled()
                        })?;
                        let hint = if all.is_empty() { "" } else { ". Ctrl+click a file to open it" };
                        Ok(format!("{} places{hint}\n\n{}", all.len(), all.join("\n")))
                    });
                }
            });
            CollapsingHeader::new("Check and clean up").show(ui, |ui| {
                ui.add_enabled_ui(can_write, |ui| {
                    if ui.button("Look for mistakes").clicked() {
                        self.start(ui.ctx(), workspace, "Check", false, |ws| {
                            let found = ws.check()?;
                            Ok(match found.len() {
                                0 => "No mistakes found.".into(),
                                _ => found.join("\n"),
                            })
                        });
                    }
                    if ui.button("Remove files without changes").clicked() {
                        self.start(ui.ctx(), workspace, "Clean up", true, |ws| {
                            let all = ws.drop_unchanged()?;
                            Ok(format!("{} files removed\n\n{}", all.len(), all.join("\n")))
                        });
                    }
                });
            });
            CollapsingHeader::new("Import or merge a mod").show(ui, |ui| {
                ui.weak("Takes over only what the other mod really changed, entry by entry. Also moves a mod to another game version.");
                if self.import_version.is_empty()
                    && let Some(game) = shared.settings.game()
                {
                    self.import_version.clone_from(&game.version);
                }
                ui.horizontal(|ui| {
                    ui.label("Made for");
                    ComboBox::from_id_salt("import-version")
                        .selected_text(&self.import_version)
                        .show_ui(ui, |ui| {
                            for game in &shared.settings.games {
                                let value = game.version.clone();
                                ui.selectable_value(&mut self.import_version, value, &game.version);
                            }
                        });
                });
                ui.add_enabled_ui(can_write, |ui| {
                    if ui.button("Choose the mod folder …").clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        self.import(ui.ctx(), shared, workspace, folder);
                    }
                });
            });
            if let Some(project) = project {
                CollapsingHeader::new("About this mod").show(ui, |ui| self.about(ui, project));
                CollapsingHeader::new("Git").show(ui, |ui| {
                    for (name, arguments) in [
                        ("What changed", &["status", "--short", "--branch"][..]),
                        ("Differences", &["diff", "--stat", "-p", "HEAD"][..]),
                        ("History", &["log", "--oneline", "--graph", "-n", "200"][..]),
                    ] {
                        if ui.add_enabled(self.job.is_none(), eframe::egui::Button::new(name)).clicked() {
                            let root = project.root.clone();
                            self.start(ui.ctx(), workspace, name, false, move |_| git(&root, arguments));
                        }
                    }
                });
            }
        });
        outcome
    }

    fn load_names(&mut self, ctx: &Context, workspace: &Arc<Workspace>) {
        if self.names.is_none() && self.naming.is_none() {
            let workspace = workspace.clone();
            self.naming = Some(Job::start(ctx, move |_| Arc::new(shown_names(&workspace))));
        }
        if let Some(names) = self.naming.as_ref().and_then(Job::poll) {
            self.naming = None;
            self.names = Some(names.unwrap_or_default());
        }
    }

    /// Alles, was es im Spiel nicht gibt. Zurück kommt der Actor, den man ändern will.
    fn own_list(&mut self, ui: &mut Ui, workspace: &Arc<Workspace>) -> Option<String> {
        if self.own.is_none() && self.searching.is_none() {
            let workspace = workspace.clone();
            self.searching = Some(Job::start(ui.ctx(), move |_| own_actors(&workspace)));
        }
        if let Some(found) = self.searching.as_ref().and_then(Job::poll) {
            self.searching = None;
            self.own = Some(found.unwrap_or(Err("Something crashed.".into())));
        }
        if matches!(&self.own, Some(Ok(list)) if !list.is_empty()) {
            self.load_names(ui.ctx(), workspace);
        }
        let title = match &self.own {
            Some(Ok(list)) => format!("Your actors ({})", list.len()),
            _ => "Your actors".into(),
        };
        let mut chosen = None;
        let header = CollapsingHeader::new(title)
            .id_salt("own")
            .default_open(true);
        header.show(ui, |ui| {
            let list = match &self.own {
                Some(Ok(list)) => list,
                Some(Err(e)) => {
                    ui.colored_label(BAD, e);
                    return;
                }
                None => {
                    ui.spinner();
                    return;
                }
            };
            if list.is_empty() {
                ui.weak("Nothing yet. Make one with “Create something new”.");
            }
            for own in list {
                ui.horizontal_wrapped(|ui| {
                    if ui.link(&own.actor).on_hover_text("Edit values").clicked() {
                        chosen = Some(own.actor.clone());
                    }
                    let mut about = Kind::of(&own.actor).name().to_owned();
                    if let Some(name) = self.names.as_ref().and_then(|n| n.get(&own.actor)) {
                        about = format!("{name}, {about}");
                    }
                    match own.places[..] {
                        [] => about += ", not on the map",
                        [[east, north]] => about += &format!(", on the map at {east}, {north}"),
                        _ => about += &format!(", {} times on the map", own.places.len()),
                    }
                    ui.weak(about);
                });
            }
            if ui.small_button("Refresh").clicked() {
                self.look_again();
            }
        });
        chosen
    }

    fn create(&mut self, ui: &mut Ui, workspace: &Arc<Workspace>, can_write: bool) {
        self.load_names(ui.ctx(), workspace);
        let (actors, names) = (self.actors.as_ref(), self.names.as_ref());
        let plan = &mut self.plan;
        ui.weak("Takes something from the game as a template and makes your own version of it.");
        ui.horizontal_wrapped(|ui| {
            for kind in Kind::ALL {
                ui.selectable_value(&mut plan.kind, kind, kind.name());
            }
        });
        let kind = plan.kind;
        let fits = |actor: &str| Kind::of(actor) == kind;
        field(ui, "Copy of", &mut plan.actor.from, kind.example());
        pick(
            ui,
            &mut plan.actor.from,
            actors.map(|a| &**a),
            names.map(|n| &**n),
            fits,
        );
        field(ui, "New name", &mut plan.actor.name, "Weapon_Sword_Mine");
        let exists = workspace.read(&pack(&plan.actor.name)).is_ok();
        if exists && !plan.actor.name.is_empty() {
            ui.colored_label(BAD, "This name is already taken.");
        }
        field(
            ui,
            "Shown name",
            &mut plan.actor.title,
            "empty: like the original",
        );
        field(
            ui,
            "Description",
            &mut plan.actor.caption,
            "empty: like the original",
        );

        let from = plan.actor.from.clone();
        let known = actors.is_some_and(|a| a.contains(&from));
        if !known {
            plan.facts = None;
        } else if plan.facts.as_ref().is_none_or(|f| f.0 != from) {
            plan.kind = Kind::of(&from);
            plan.facts = Some((from.clone(), workspace.facts(&from)));
        }
        let facts = match &mut plan.facts {
            Some((_, Ok(facts))) => facts,
            Some((_, Err(e))) => {
                ui.colored_label(BAD, e.as_str());
                return;
            }
            None => {
                ui.weak("Choose a template first.");
                return;
            }
        };
        for (value, number) in &mut facts.values {
            ui.horizontal(|ui| {
                let label = ui.label(value.name(facts.kind));
                ui.add(DragValue::new(number).range(0..=1_000_000))
                    .labelled_by(label.id);
            });
        }
        if let Some(effect) = &mut facts.effect {
            ui.horizontal(|ui| {
                let label = ui.label("Special effect");
                let list = ComboBox::from_id_salt("effect").selected_text(effect.text());
                let list = list.show_ui(ui, |ui| {
                    for one in Effect::ALL {
                        ui.selectable_value(effect, one, one.text());
                    }
                });
                list.response.labelled_by(label.id);
            });
        }
        if !facts.special.is_empty() {
            let texts: Vec<&str> = facts.special.iter().map(|s| s.text()).collect();
            ui.checkbox(&mut plan.plain, texts.join(", "));
        }
        if facts.has_model {
            ui.checkbox(&mut plan.own_look, "Own model and textures")
                .on_hover_text("You can change them without changing the original");
            if plan.own_look {
                if plan.file.is_empty() {
                    field(ui, "Looks like", &mut plan.look, "empty: like the original");
                    pick(
                        ui,
                        &mut plan.look,
                        actors.map(|a| &**a),
                        names.map(|n| &**n),
                        fits,
                    );
                }
                self.asked = Some(ui.ctx().cumulative_pass_nr());
                let hint = "drop a 3D model or a .zip here";
                field(ui, "3D model", &mut plan.file, hint);
                ui.horizontal(|ui| {
                    if ui.button("Choose a 3D model …").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("3D model", &ENDINGS)
                            .pick_file()
                    {
                        plan.file = path.display().to_string();
                        plan.fit = Fit::OWN;
                        plan.moves.clear();
                    }
                    if !plan.file.is_empty() && ui.button("Remove").clicked() {
                        plan.file.clear();
                    }
                });
            }
        }
        let has_shell = facts.has_model && plan.own_look && !plan.file.trim().is_empty();
        let fits_on = !has_shell || self.try_on(ui, workspace);
        let (actors, names) = (self.actors.as_ref(), self.names.as_ref());
        let plan = &mut self.plan;
        let Some((_, Ok(facts))) = &mut plan.facts else {
            return;
        };
        let horns = facts.horns && has_shell;
        if horns {
            ui.checkbox(&mut plan.no_horns, "Remove the horns")
                .on_hover_text("Horns are not part of the model, the game puts them on the head.");
        }
        ui.checkbox(&mut plan.on_map, "Put it on the map");
        if plan.on_map {
            ui.horizontal(|ui| {
                for (name, value) in ["East", "North"].into_iter().zip(&mut plan.place) {
                    let label = ui.label(name);
                    ui.add(DragValue::new(value).max_decimals(1))
                        .labelled_by(label.id);
                }
                ui.checkbox(&mut plan.ground, "On the ground");
                if !plan.ground {
                    let label = ui.label("Height");
                    ui.add(DragValue::new(&mut plan.place[2]).max_decimals(1))
                        .labelled_by(label.id);
                }
            });
            ui.weak("The same numbers as on the map in the game, on the surface.");
            if facts.kind == Kind::Enemy {
                let place = [plan.place[0] as i32, plan.place[1] as i32];
                if let Some((place, job)) = &self.checking
                    && let Some(found) = job.poll()
                {
                    self.checked = Some((*place, found.unwrap_or(false)));
                    self.checking = None;
                }
                let current = self.checked.filter(|c| c.0 == place);
                if current.is_none() && self.checking.is_none() {
                    let workspace = workspace.clone();
                    let job = Job::start(ui.ctx(), move |_| {
                        let [east, north] = place.map(|v| v as f32);
                        enemies_vanish(&workspace, east, -north).unwrap_or(false)
                    });
                    self.checking = Some((place, job));
                }
                if current.is_some_and(|c| c.1) {
                    ui.colored_label(
                        BAD,
                        "Enemies vanish here, it is too close to a village. Pick another place.",
                    );
                }
            }
            if facts.kind == Kind::Chest {
                field(ui, "Inside", &mut plan.content, "Weapon_Sword_070");
                pick(
                    ui,
                    &mut plan.content,
                    actors.map(|a| &**a),
                    names.map(|n| &**n),
                    |_| true,
                );
            }
        }
        let ready = can_write && fits_on && !exists && !plan.actor.name.is_empty();
        if ui.add_enabled(ready, Button::new("Create")).clicked() {
            let [east, north, height] = plan.place;
            let wish = Wish {
                actor: plan.actor.clone(),
                values: facts.values.clone(),
                plain: plan.plain,
                effect: facts.effect,
                look: (facts.has_model && plan.own_look).then(|| {
                    let look = if plan.look.is_empty() {
                        &from
                    } else {
                        &plan.look
                    };
                    look.clone()
                }),
                shell: has_shell.then(|| Shell {
                    file: PathBuf::from(plan.file.trim()),
                    fit: plan.fit,
                    moves: plan.moves.clone(),
                }),
                no_horns: horns && plan.no_horns,
                spot: plan.on_map.then_some(Spot {
                    x: east,
                    z: -north,
                    height: (!plan.ground).then_some(height + HEIGHT),
                }),
                content: if plan.on_map && facts.kind == Kind::Chest {
                    plan.content.clone()
                } else {
                    String::new()
                },
            };
            self.values.clone_from(&wish.actor.name);
            self.start(ui.ctx(), workspace, "Create", true, move |ws| {
                let done = ws.create(&wish)?.join("\n");
                Ok(format!(
                    "{}\n\n{done}\n\nCtrl+click a file to open it. More values: Workshop, Edit values.",
                    wish.actor.name
                ))
            });
        }
    }

    pub fn import(
        &mut self,
        ctx: &Context,
        shared: &Shared,
        workspace: &Arc<Workspace>,
        folder: PathBuf,
    ) {
        let games = &shared.settings.games;
        let base = games.iter().find(|g| g.version == self.import_version);
        let base = base.map_or_else(|| workspace.dump.clone(), |g| g.romfs.clone());
        self.start(ctx, workspace, "Import", true, move |ws| {
            let romfs = find_romfs(&folder).ok_or("There is no romfs folder in this mod.")?;
            let base = Workspace::open(&base, None)?;
            Ok(ws.take_over(&romfs, &base)?.text())
        });
    }

    fn about(&mut self, ui: &mut Ui, project: &Mod) {
        if self
            .info
            .as_ref()
            .is_none_or(|(root, _)| *root != project.root)
        {
            match Info::load(project) {
                Ok(info) => self.info = Some((project.root.clone(), info)),
                Err(e) => _ = ui.colored_label(BAD, e),
            }
        }
        let Some((_, info)) = &mut self.info else {
            return;
        };
        field(ui, "Title", &mut info.name, "");
        field(ui, "Author", &mut info.author, "");
        field(ui, "Version", &mut info.version, "");
        ui.label("What it does");
        ui.add(TextEdit::multiline(&mut info.description).desired_width(f32::INFINITY));
        if ui.button("Save details").clicked() {
            self.message = Some(info.save(project).map(|()| "Saved".into()));
        }
        match info::picture(project) {
            Some(path) => ui.weak(format!("Picture: {}", path.display())),
            None => ui.weak("For a picture, put a thumbnail.png into the mod folder."),
        };
        ui.separator();
        ui.label("Options players can switch on");
        for choice in info::choices(project) {
            ui.weak(format!("{}: {}", choice.group, choice.name));
        }
        field(ui, "Group", &mut self.group, "Difficulty");
        field(ui, "Option", &mut self.option, "Hard");
        if ui.button("Add option").clicked() {
            let made = info::add_choice(project, &self.group, &self.option);
            self.message =
                Some(made.map(|p| format!("Put its files into {}", p.join("romfs").display())));
        }
    }
}

fn git(root: &std::path::Path, arguments: &[&str]) -> Result<String, String> {
    let mut command = Process::new("git");
    command
        .arg("-C")
        .arg(root)
        .arg("--no-pager")
        .args(arguments);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let out = command
        .output()
        .map_err(|e| format!("Git does not start: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(if text.trim().is_empty() {
        "Nothing.".into()
    } else {
        text
    })
}
