//! Die ganze Karte in 3D. Die Objekte gehören dem Karteneditor, hier wird nur gezeichnet, geflogen
//! und mit der Maus geschoben.
mod camera;
mod gpu;
mod load;
mod scene;

use std::sync::{Arc, Mutex};

use eframe::{
    egui::{
        self, Align2, Button, Color32, ComboBox, Context, CursorIcon, FontId, Key, Modifiers,
        PaintCallback, PointerButton, Pos2, Rect, Role, ScrollArea, Sense, Stroke, TextEdit, Ui,
        WidgetInfo, pos2, vec2,
    },
    egui_glow::CallbackFn,
};
use formats::msbt::Msbt;
use model::math::{self, Vec3};
use project::{GamePath, Workspace, connect::Pose, map::Id};

use crate::{
    map_view::MapView,
    shared::{BAD, GOOD},
};
use camera::Camera;
use gpu::{Frame, Gpu};
use scene::Scene;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Move,
    Turn,
    Size,
}

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    /// Rutscht über alles, was unter der Maus liegt. Dabei: wo die Maus am Anfang hin zeigte
    Surface(Vec3),
    /// Nur hoch und runter
    Height,
    /// Entlang einer Achse, dabei der Startpunkt darauf
    Axis(usize, f32),
    /// Um eine Achse, dabei der Startwinkel
    Ring(usize, f32),
    Size,
}

/// Was gerade mit der Auswahl passiert, noch nicht übernommen
#[derive(Clone, Copy)]
struct Drag {
    grip: Grip,
    start: Pos2,
    middle: Vec3,
    way: Vec3,
    turn: [f32; 4],
    size: f32,
}

impl Drag {
    fn apply(&self, own: &Pose) -> Pose {
        let whole = Pose {
            position: camera::add(self.middle, self.way, 1.0),
            rotation: self.turn,
            scale: [self.size; 3],
        };
        whole.with(&Pose {
            position: math::sub(own.position, self.middle),
            ..*own
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Area {
    Hyrule,
    Depths,
    /// Zwei Dateien, `_Static` und `_Dynamic`, das hier ist der Anfang davon.
    Single(String),
}

/// Diese Ordner gehören alle zu einer Welt.
const HYRULE: [&str; 6] = ["", "/Sky", "/Cave", "/Castle", "/DeepHole", "/LargeDungeon"];

pub struct WorldView {
    camera: Camera,
    area: Area,
    /// Schreine und Dungeons: Anfang vom Dateinamen und wie sie im Spiel heißen
    places: Vec<(String, String)>,
    places_of: Option<Arc<Workspace>>,
    place_filter: String,
    scene: Scene,
    gpu: Arc<Mutex<Gpu>>,
    tool: Tool,
    drag: Option<Drag>,
    placing: bool,
    markers: bool,
    water: bool,
    speed: f32,
    fit: bool,
    hover: Option<Id>,
    hover_at: Option<Vec3>,
    menu_at: Option<Vec3>,
    found: (String, u64, Vec<(Id, String)>),
}

impl Default for WorldView {
    fn default() -> Self {
        Self {
            camera: Camera {
                eye: [-300.0, 700.0, 900.0],
                yaw: 0.0,
                pitch: -0.45,
            },
            area: Area::Hyrule,
            places: Vec::new(),
            places_of: None,
            place_filter: String::new(),
            scene: Scene::default(),
            gpu: Arc::default(),
            tool: Tool::Move,
            drag: None,
            placing: false,
            markers: true,
            water: true,
            speed: 1.0,
            fit: false,
            hover: None,
            hover_at: None,
            menu_at: None,
            found: (String::new(), 0, Vec::new()),
        }
    }
}

const AXES: [Vec3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const COLORS: [Color32; 3] = [
    Color32::from_rgb(240, 80, 80),
    Color32::from_rgb(110, 220, 90),
    Color32::from_rgb(90, 140, 255),
];

fn names(workspace: &Workspace, all: &[String]) -> Vec<(String, String)> {
    let mut texts = std::collections::HashMap::new();
    let mals = workspace.list("Mals").unwrap_or_default();
    let mals = mals.iter().map(|e| &e.path);
    let english = |p: &&GamePath| p.name().starts_with("USen") || p.name().starts_with("EUen");
    if let Some(path) = mals.clone().find(english).or(mals.clone().next()) {
        let inner = GamePath(format!("{}//LocationMsg/Dungeon.msbt", path.0));
        let data = workspace.read(&inner).ok();
        for message in data
            .and_then(|d| Msbt::parse(&d).ok())
            .into_iter()
            .flat_map(|m| m.messages)
        {
            texts.insert(message.label, message.text);
        }
    }
    let mut out: Vec<(String, String)> = all
        .iter()
        .filter(|f| !f.starts_with("Banc/MainField") && !f.starts_with("Banc/MinusField"))
        .filter_map(|f| f.strip_suffix("_Static.bcett.byml.zs"))
        .map(|start| {
            let short = start.rsplit('/').next().unwrap_or(start);
            // bei schreinen steht nur die nummer, vierstellig
            let number = short.strip_prefix("Dungeon").map(|n| format!("{n:0>4}"));
            let name = texts.get(number.as_deref().unwrap_or(short));
            let name = name.map(|t| t.lines().next().unwrap_or(t));
            let title = match name {
                Some(name) if !name.is_empty() => format!("{name} ({short})"),
                _ => short.to_owned(),
            };
            (start.to_owned(), title)
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

impl WorldView {
    /// `true`, wenn etwas in den Mod geschrieben wurde
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        map: &mut MapView,
        workspace: Option<&Arc<Workspace>>,
    ) -> bool {
        let Some(workspace) = workspace else {
            ui.weak("Set up the game files first.");
            return false;
        };
        map.set_workspace(workspace);
        map.poll(ui.ctx());
        if self
            .places_of
            .as_ref()
            .is_none_or(|w| !Arc::ptr_eq(w, workspace))
        {
            self.places = names(workspace, &map.all);
            self.places_of = Some(workspace.clone());
        }
        let mut wrote = false;
        ui.horizontal_wrapped(|ui| wrote = self.toolbar(ui, map));
        match &map.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
        egui::Panel::left("weltteile")
            .resizable(true)
            .default_size(220.0)
            .show(ui, |ui| self.areas(ui, map));
        egui::Panel::right("weltobjekt")
            .resizable(true)
            .default_size(290.0)
            .show(ui, |ui| map.properties(ui));
        if ui.memory(|m| m.focused().is_none()) {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.placing = false;
                self.drag = None;
            }
            wrote |= map.keys(ui);
        }
        self.scene.follow(ui.ctx(), map, workspace);
        if let Some(target) = map.jump.take() {
            let distance = self.scene.size_at(map).clamp(6.0, 400.0);
            self.camera.look_at(target, distance);
        }
        if self.fit && !map.items.is_empty() && !map.is_busy() {
            self.fit = false;
            if let Some((middle, reach)) = self.scene.bounds() {
                self.camera.pitch = -0.5;
                self.camera
                    .look_at(middle, (reach * 1.2).clamp(10.0, 900.0));
            }
        }
        self.view(ui, map);
        wrote
    }

    fn toolbar(&mut self, ui: &mut Ui, map: &mut MapView) -> bool {
        let wrote = map.save_button(ui);
        for (tool, name, key) in [
            (Tool::Move, "Move", "1"),
            (Tool::Turn, "Turn", "2"),
            (Tool::Size, "Resize", "3"),
        ] {
            ui.selectable_value(&mut self.tool, tool, name)
                .on_hover_text(format!("Key {key}. Hold Ctrl for even steps"));
        }
        let can = map.actors.contains(&map.new_name) && !map.map.files.is_empty();
        let place = ui.add_enabled(can, Button::selectable(self.placing && can, "Place"));
        let place = place
            .on_hover_text("Every click puts a new object there. Esc stops.")
            .on_disabled_hover_text("Load a map and enter the name of a new object on the right");
        if place.clicked() {
            self.placing = !self.placing;
        }
        self.placing &= can;
        ui.checkbox(&mut map.follow, "Follow the ground")
            .on_hover_text("Dragged objects slide over whatever is below the mouse");
        ui.checkbox(&mut self.markers, "Invisible things")
            .on_hover_text(
                "Small cubes for areas, spawn points and everything else without a model",
            );
        ui.checkbox(&mut self.water, "Water");
        ui.label("Show");
        ui.add(
            TextEdit::singleline(&mut map.only)
                .hint_text("all")
                .desired_width(110.0),
        );
        if map.is_live
            && let Some(link) = map.link
            && ui.button("Go to Link").clicked()
        {
            self.camera.look_at(link, 12.0);
        }
        if map.is_busy() {
            ui.weak("One moment …");
        } else if self.scene.is_loading() {
            ui.weak(format!("{} objects, loading models …", map.items.len()));
        } else {
            ui.weak(format!("{} objects", map.items.len()));
        }
        if let Some(trouble) = self.scene.trouble() {
            ui.colored_label(BAD, format!("Some models cannot be shown: {trouble}"));
        }
        wrote
    }

    fn areas(&mut self, ui: &mut Ui, map: &mut MapView) {
        let title = match &self.area {
            Area::Hyrule => "All of Hyrule",
            Area::Depths => "The Depths",
            Area::Single(start) => {
                let place = self.places.iter().find(|p| p.0 == *start);
                place.map_or(start.as_str(), |p| &p.1)
            }
        };
        ComboBox::from_id_salt("welt")
            .selected_text(title.to_owned())
            .width(ui.available_width() - 8.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.area, Area::Hyrule, "All of Hyrule");
                ui.selectable_value(&mut self.area, Area::Depths, "The Depths");
                ui.separator();
                ui.add(
                    TextEdit::singleline(&mut self.place_filter)
                        .hint_text("Filter shrines and dungeons"),
                );
                let filter = self.place_filter.to_lowercase();
                for (start, title) in &self.places {
                    if title.to_lowercase().contains(&filter) {
                        ui.selectable_value(&mut self.area, Area::Single(start.clone()), title);
                    }
                }
            });
        let idle = !map.is_busy();
        ui.horizontal(|ui| {
            let load = ui.add_enabled(idle && !map.is_modified(), Button::new("Load in 3D"));
            if load
                .on_disabled_hover_text("Save or undo your changes first")
                .clicked()
            {
                self.open(ui.ctx(), map);
            }
        });
        ui.separator();
        let label = ui.label("Find");
        ui.add(
            TextEdit::singleline(&mut map.query)
                .hint_text("name or hash")
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
        let query = map.query.trim().to_lowercase();
        if (&self.found.0, self.found.1) != (&query, map.map.revision) {
            let mut hits: Vec<(f32, Id, String)> = Vec::new();
            if !query.is_empty() {
                let hit = map.items.iter().filter(|i| MapView::matches(&query, i));
                hits.extend(hit.map(|i| {
                    let far = math::distance(i.position, self.camera.eye);
                    (far, i.id, i.name.clone())
                }));
                hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            let hits = hits.into_iter().map(|(_, id, name)| (id, name)).collect();
            self.found = (query, map.map.revision, hits);
        }
        let hits = &self.found.2;
        if !self.found.0.is_empty() {
            ui.weak(format!("{} found, nearest first", hits.len()));
        }
        let mut go = None;
        let height = ui.spacing().interact_size.y;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, height, hits.len(), |ui, range| {
                for (id, name) in &hits[range] {
                    let chosen = map.selected.contains(id);
                    if ui.selectable_label(chosen, name).clicked() {
                        go = Some(*id);
                    }
                }
            });
        if let Some(id) = go {
            map.go_to(id);
        }
    }

    fn open(&mut self, ctx: &Context, map: &mut MapView) {
        let folders: Vec<String> = match &self.area {
            Area::Hyrule => HYRULE
                .iter()
                .map(|f| format!("Banc/MainField{f}"))
                .collect(),
            Area::Depths => ["", "/LargeDungeon"]
                .map(|f| format!("Banc/MinusField{f}"))
                .into(),
            Area::Single(start) => {
                let folder = start.rsplit_once('/').map_or("Banc", |f| f.0);
                vec![folder.to_owned()]
            }
        };
        let wanted = |file: &&String| match &self.area {
            Area::Single(start) => {
                let rest = file.strip_prefix(start.as_str());
                rest.is_some_and(|r| r.starts_with("_Static.") || r.starts_with("_Dynamic."))
            }
            _ => file
                .rsplit_once('/')
                .is_some_and(|f| folders.iter().any(|w| w == f.0)),
        };
        let paths: Vec<GamePath> = map
            .all
            .iter()
            .filter(wanted)
            .cloned()
            .map(GamePath)
            .collect();
        map.map.close(|_| false);
        map.selected.clear();
        map.folder = folders[0].clone();
        map.load(ctx, paths);
        self.drag = None;
        let base = Self::default().camera;
        match self.area {
            Area::Hyrule => self.camera = base,
            Area::Depths => {
                let eye = [base.eye[0], -250.0, base.eye[2]];
                self.camera = Camera { eye, ..base };
            }
            Area::Single(_) => self.fit = true,
        }
        // damit beim speichern keiner warten muss
        if let Some(workspace) = map.workspace.clone() {
            std::thread::spawn(move || project::connect::warm_up(&workspace));
        }
    }

    fn view(&mut self, ui: &mut Ui, map: &mut MapView) {
        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "3D view"));
        let size = [area.width().max(1.0), area.height().max(1.0)];
        self.fly(ui, &response, area);
        let modifiers = ui.input(|i| i.modifiers);
        let ray = |camera: &Camera, at: Pos2| {
            let at = at - area.min;
            camera.ray(size, at.x, at.y)
        };
        let mouse = response.interact_pointer_pos().or(response.hover_pos());

        // die griffe liegen über allem, auch wenn das objekt gerade verdeckt ist
        let middle = self.middle(map);
        let grip = match (middle, mouse) {
            (Some(middle), Some(mouse)) if !self.placing => self.grip(area, middle, mouse),
            _ => None,
        };
        let moves = ui.input(|i| i.pointer.is_moving() || i.pointer.any_pressed());
        if let Some(at) = mouse
            && self.drag.is_none()
            && (moves || response.clicked() || response.secondary_clicked())
        {
            let way = ray(&self.camera, at);
            let hit = self
                .scene
                .pick(map, &self.camera, size[1], way, self.markers, false);
            self.hover = hit.as_ref().and_then(|h| h.1);
            self.hover_at = hit.map(|h| camera::add(self.camera.eye, way, h.0));
        }
        if response.hover_pos().is_none() && self.drag.is_none() {
            self.hover = None;
        }

        let pressed = response.drag_started_by(PointerButton::Primary);
        if pressed && let Some(mouse) = ui.input(|i| i.pointer.press_origin()) {
            let grip = middle.and_then(|m| self.grip(area, m, mouse));
            self.start_drag(map, area, mouse, grip, modifiers);
        }
        if let (Some(drag), Some(mouse)) = (self.drag, response.interact_pointer_pos()) {
            self.drag = Some(self.pull(map, area, mouse, drag, modifiers));
        }
        if response.drag_stopped()
            && let Some(drag) = self.drag.take()
        {
            Self::finish(map, &drag);
            self.scene.follow_items(map);
        }
        if response.clicked() && grip.is_none() {
            match self.hover_at {
                Some(at) if self.placing => map.add_at(at),
                _ => map.click(self.hover, modifiers.command || modifiers.shift),
            }
        }
        if response.secondary_clicked() {
            self.menu_at = self.hover_at;
            if let Some(id) = self.hover
                && !map.selected.contains(&id)
            {
                map.click(Some(id), false);
            }
        }
        map.middle = self.hover_at.or_else(|| {
            let way = self.camera.forward();
            let far = self.scene.hit_ground(self.camera.eye, way);
            let far = far.map_or(20.0, |far| far.min(200.0));
            Some(camera::add(self.camera.eye, way, far))
        });
        self.menu(&response, map);

        let ghost = self
            .hover_at
            .filter(|_| self.placing)
            .map(|at| (map.new_name.clone(), at));
        let frame = self.scene.frame(
            map,
            &self.camera,
            size,
            &scene::Look {
                drag: self.drag,
                hover: self.hover,
                ghost,
                markers: self.markers,
                water: self.water,
            },
        );
        self.paint(ui, area, frame);
        self.overlay(ui, area, map, grip);
        if self.scene.is_loading() {
            // neue Teile sollen auch auftauchen, wenn die maus still steht
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    fn fly(&mut self, ui: &Ui, response: &egui::Response, area: Rect) {
        let looks = response.dragged_by(PointerButton::Secondary);
        let height = self.scene.height_over_ground(self.camera.eye);
        let pace = height.unwrap_or(40.0).abs().clamp(8.0, 600.0) * self.speed;
        if looks {
            let way = response.drag_delta();
            self.camera.turn(way.x, way.y);
        }
        if response.dragged_by(PointerButton::Middle) {
            let way = response.drag_delta() * pace / Camera::focal(area.height()) * 1.5;
            let eye = camera::add(self.camera.eye, self.camera.right(), -way.x);
            self.camera.eye = camera::add(eye, self.camera.up(), way.y);
        }
        if let Some(mouse) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            if scroll != 0.0 && looks {
                self.speed = (self.speed * (scroll * 0.004).exp()).clamp(0.05, 20.0);
            } else if scroll != 0.0 {
                let at = mouse - area.min;
                let way = self.camera.ray([area.width(), area.height()], at.x, at.y);
                let far = self.hover_at.map(|p| math::distance(p, self.camera.eye));
                let step =
                    far.unwrap_or(pace).clamp(2.0, 3000.0) * (scroll * 0.003).clamp(-0.5, 0.5);
                self.camera.eye = camera::add(self.camera.eye, way, step);
            }
        }
        if !looks && !response.contains_pointer() || ui.memory(|m| m.focused().is_some()) {
            return;
        }
        let (keys, fast, time) = ui.input(|i| {
            let down = |key: Key| f32::from(u8::from(i.key_down(key) && !i.modifiers.command));
            let keys = [
                down(Key::D) - down(Key::A),
                down(Key::E) - down(Key::Q),
                down(Key::W) - down(Key::S),
            ];
            (keys, i.modifiers.shift, i.stable_dt.min(0.1))
        });
        for (key, tool) in [
            (Key::Num1, Tool::Move),
            (Key::Num2, Tool::Turn),
            (Key::Num3, Tool::Size),
        ] {
            if ui.input(|i| i.key_pressed(key)) {
                self.tool = tool;
            }
        }
        if keys != [0.0; 3] {
            let step = pace * time * if fast { 4.0 } else { 1.0 };
            let ways = [self.camera.right(), [0.0, 1.0, 0.0], self.camera.forward()];
            for (way, key) in ways.into_iter().zip(keys) {
                self.camera.eye = camera::add(self.camera.eye, way, key * step);
            }
            ui.ctx().request_repaint();
        }
    }

    /// Mitte der Auswahl, da sitzen die Griffe.
    fn middle(&self, map: &MapView) -> Option<Vec3> {
        let mut sum = [0.0; 3];
        let mut count = 0.0;
        for item in map.selected.iter().filter_map(|id| map.map.item(*id)) {
            sum = camera::add(sum, item.position, 1.0);
            count += 1.0;
        }
        (count > 0.0).then(|| sum.map(|v| v / count))
    }

    /// Punkte der drei Griffe im Bild, Pfeile oder Ringe
    fn grips(&self, area: Rect, middle: Vec3) -> Vec<Vec<Pos2>> {
        let size = [area.width(), area.height()];
        let Some([_, _, far]) = self.camera.project(size, middle) else {
            return Vec::new();
        };
        let long = far * 90.0 / Camera::focal(size[1]);
        let place = |p: Vec3| {
            let [x, y, _] = self.camera.project(size, p)?;
            Some(area.min + vec2(x, y))
        };
        let line = |axis: usize| -> Vec<Pos2> {
            match self.tool {
                Tool::Size => Vec::new(),
                Tool::Move => [0.15, 1.0]
                    .iter()
                    .filter_map(|t| place(camera::add(middle, AXES[axis], long * t)))
                    .collect(),
                Tool::Turn => (0..=48)
                    .filter_map(|i| {
                        let (s, c) = (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos();
                        let p = camera::add(middle, AXES[(axis + 1) % 3], c * long);
                        place(camera::add(p, AXES[(axis + 2) % 3], s * long))
                    })
                    .collect(),
            }
        };
        (0..3).map(line).collect()
    }

    fn grip(&self, area: Rect, middle: Vec3, mouse: Pos2) -> Option<usize> {
        let grips = self.grips(area, middle);
        let far = |line: &Vec<Pos2>| {
            let parts = line.windows(2).map(|w| {
                let way = w[1] - w[0];
                let t = ((mouse - w[0]).dot(way) / way.length_sq().max(0.01)).clamp(0.0, 1.0);
                mouse.distance(w[0] + way * t)
            });
            parts.fold(f32::MAX, f32::min)
        };
        let near = grips.iter().map(far).enumerate().filter(|g| g.1 < 8.0);
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|g| g.0)
    }

    /// Wo auf der Achse der Mausstrahl am nächsten vorbei kommt
    fn along(&self, area: Rect, middle: Vec3, axis: usize, mouse: Pos2) -> Option<f32> {
        let at = mouse - area.min;
        let ray = self.camera.ray([area.width(), area.height()], at.x, at.y);
        let way = math::sub(self.camera.eye, middle);
        let dot = math::dot(ray, AXES[axis]);
        let bottom = 1.0 - dot * dot;
        let top = math::dot(way, AXES[axis]) - dot * math::dot(way, ray);
        (bottom > 1e-4).then_some(top / bottom)
    }

    /// Winkel der Maus auf dem Ring
    fn angle(&self, area: Rect, middle: Vec3, axis: usize, mouse: Pos2) -> Option<f32> {
        let at = mouse - area.min;
        let ray = self.camera.ray([area.width(), area.height()], at.x, at.y);
        let t = (middle[axis] - self.camera.eye[axis]) / ray[axis];
        if !t.is_finite() || t <= 0.0 {
            return None;
        }
        let way = math::sub(camera::add(self.camera.eye, ray, t), middle);
        Some(way[(axis + 2) % 3].atan2(way[(axis + 1) % 3]))
    }

    fn start_drag(
        &mut self,
        map: &mut MapView,
        area: Rect,
        mouse: Pos2,
        grip: Option<usize>,
        modifiers: Modifiers,
    ) {
        if self.placing {
            return;
        }
        if grip.is_none() {
            // ohne griff muss man das objekt selbst erwischen
            let at = mouse - area.min;
            let size = [area.width(), area.height()];
            let way = self.camera.ray(size, at.x, at.y);
            let hit = self
                .scene
                .pick(map, &self.camera, size[1], way, self.markers, false);
            let Some(id) = hit.and_then(|h| h.1) else {
                return;
            };
            let parent = map.map.files.get(id.file).and_then(|f| f.parent);
            if !map.selected.contains(&id) && parent.is_none_or(|p| !map.selected.contains(&p)) {
                map.click(Some(id), modifiers.command);
            }
        }
        let Some(middle) = self.middle(map) else {
            return;
        };
        let grip = match (self.tool, grip) {
            (Tool::Move, Some(axis)) => {
                Grip::Axis(axis, self.along(area, middle, axis, mouse).unwrap_or(0.0))
            }
            (Tool::Turn, Some(axis)) => {
                Grip::Ring(axis, self.angle(area, middle, axis, mouse).unwrap_or(0.0))
            }
            (Tool::Size, _) => Grip::Size,
            _ if modifiers.shift => Grip::Height,
            _ => match self.under(map, area, mouse, middle) {
                Some(at) => Grip::Surface(at),
                None => return,
            },
        };
        self.drag = Some(Drag {
            grip,
            start: mouse,
            middle,
            way: [0.0; 3],
            turn: [0.0, 0.0, 0.0, 1.0],
            size: 1.0,
        });
    }

    /// Was unter der Maus liegt, ohne die Auswahl. Ohne „Follow the ground“ eine waagrechte Ebene.
    fn under(&self, map: &MapView, area: Rect, mouse: Pos2, middle: Vec3) -> Option<Vec3> {
        let at = mouse - area.min;
        let size = [area.width(), area.height()];
        let way = self.camera.ray(size, at.x, at.y);
        let eye = self.camera.eye;
        let far = if map.follow {
            self.scene
                .pick(map, &self.camera, size[1], way, false, true)?
                .0
        } else {
            (middle[1] - eye[1]) / way[1]
        };
        (far > 0.0 && far < 12_000.0).then(|| camera::add(eye, way, far))
    }

    fn pull(&self, map: &MapView, area: Rect, mouse: Pos2, old: Drag, keys: Modifiers) -> Drag {
        let mut drag = old;
        let snap = |v: f32, step: f32| {
            if keys.command {
                (v / step).round() * step
            } else {
                v
            }
        };
        let up = drag.start.y - mouse.y;
        match drag.grip {
            Grip::Surface(from) => {
                if let Some(at) = self.under(map, area, mouse, drag.middle) {
                    drag.way = math::sub(at, from);
                    drag.way[0] = snap(drag.way[0], 1.0);
                    drag.way[2] = snap(drag.way[2], 1.0);
                }
            }
            Grip::Height => {
                let far = math::distance(self.camera.eye, drag.middle);
                drag.way[1] = snap(up * far / Camera::focal(area.height()), 0.5);
            }
            Grip::Axis(axis, from) => {
                if let Some(at) = self.along(area, drag.middle, axis, mouse) {
                    drag.way = AXES[axis].map(|v| v * snap(at - from, 0.5));
                }
            }
            Grip::Ring(axis, from) => {
                if let Some(at) = self.angle(area, drag.middle, axis, mouse) {
                    let half = snap(at - from, 15f32.to_radians()) / 2.0;
                    let [x, y, z] = AXES[axis].map(|v| v * half.sin());
                    drag.turn = [x, y, z, half.cos()];
                }
            }
            Grip::Size => drag.size = snap((up * 0.006).exp(), 0.1).max(0.01),
        }
        drag
    }

    fn finish(map: &mut MapView, drag: &Drag) {
        let ids = map.chosen();
        let turned = drag.turn[3] < 0.999_999 || drag.size != 1.0;
        if !turned {
            if drag.way != [0.0; 3] {
                map.map.move_by(&ids, drag.way);
            }
            return;
        }
        // teile von etwas ausgewähltem ziehen von allein mit
        let alone = |id: &&Id| {
            let parent = map.map.files.get(id.file).and_then(|f| f.parent);
            parent.is_none_or(|p| !ids.contains(&p))
        };
        let all: Vec<_> = ids
            .iter()
            .filter(alone)
            .filter_map(|id| {
                let item = map.map.item(*id)?;
                let new = drag.apply(&scene::pose(&item));
                Some((*id, new.position, math::to_euler(new.rotation), new.scale))
            })
            .collect();
        map.map.place_all(&all);
    }

    fn menu(&mut self, response: &egui::Response, map: &mut MapView) {
        response.context_menu(|ui| {
            let Some(at) = self.menu_at else {
                ui.weak("There is nothing here");
                return;
            };
            let name = map.new_name.clone();
            let can = map.actors.contains(&name) && !map.map.files.is_empty();
            let label = if can {
                format!("Add {name} here")
            } else {
                "Add a new object here (enter its name on the right first)".into()
            };
            if ui.add_enabled(can, Button::new(label)).clicked() {
                map.add_at(at);
            }
            let any = !map.selected.is_empty();
            if ui.add_enabled(any, Button::new("Duplicate")).clicked() {
                map.duplicate();
            }
            if ui.add_enabled(any, Button::new("Delete")).clicked() {
                map.delete();
            }
            if ui.button("Fly here").clicked() {
                self.camera.look_at(at, 15.0);
            }
            if ui.button("Copy position").clicked() {
                let [x, y, z] = at;
                ui.ctx().copy_text(format!("{x:.2}, {y:.2}, {z:.2}"));
            }
            if map.is_live && ui.button("Send Link here").clicked() {
                map.teleport = Some([at[0], at[1] + 1.5, at[2]]);
            }
        });
    }

    fn paint(&self, ui: &Ui, area: Rect, frame: Frame) {
        let gpu = self.gpu.clone();
        let frame = Mutex::new(frame);
        let draw = CallbackFn::new(move |info, painter| {
            let gpu = gpu.lock();
            let mut gpu = gpu.unwrap_or_else(|e| e.into_inner());
            let mut frame = frame.lock().unwrap_or_else(|e| e.into_inner());
            gpu.paint(&info, painter, &mut frame);
        });
        ui.painter_at(area).add(PaintCallback {
            rect: area,
            callback: Arc::new(draw),
        });
    }

    fn overlay(&self, ui: &Ui, area: Rect, map: &MapView, grip: Option<usize>) {
        let painter = ui.painter_at(area);
        let size = [area.width(), area.height()];
        let place = |p: Vec3| {
            let [x, y, _] = self.camera.project(size, p)?;
            Some(area.min + vec2(x, y))
        };
        let shift = self.drag.map_or([0.0; 3], |d| d.way);
        if let Some(middle) = self.middle(map)
            && !self.placing
        {
            let middle = camera::add(middle, shift, 1.0);
            let held = match self.drag.map(|d| d.grip) {
                Some(Grip::Axis(axis, _) | Grip::Ring(axis, _)) => Some(axis),
                Some(_) => None,
                None => grip,
            };
            for (axis, line) in self.grips(area, middle).into_iter().enumerate() {
                let wide = if held == Some(axis) { 5.0 } else { 2.5 };
                if self.tool == Tool::Move
                    && let [from, to] = line[..]
                {
                    painter.arrow(from, to - from, Stroke::new(wide, COLORS[axis]));
                } else {
                    painter.add(egui::Shape::line(line, Stroke::new(wide, COLORS[axis])));
                }
            }
            if self.tool == Tool::Size
                && let Some(at) = place(middle)
            {
                painter.circle_stroke(at, 9.0, Stroke::new(2.5, Color32::WHITE));
            }
        }
        let label = |at: Pos2, text: &str| {
            let font = FontId::proportional(13.0);
            let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
            let rect = Rect::from_min_size(at, galley.size()).expand(3.0);
            painter.rect_filled(rect, 3.0, Color32::from_black_alpha(150));
            painter.galley(at, galley, Color32::WHITE);
        };
        if let Some(link) = map.link.filter(|_| map.is_live)
            && let Some(at) = place(camera::add(link, AXES[1], 1.0))
        {
            painter.circle(at, 7.0, GOOD, Stroke::new(2.0, Color32::BLACK));
            label(at + vec2(12.0, -8.0), "Link");
        }
        let hover = self.hover.filter(|_| self.drag.is_none());
        if let Some(item) = hover.and_then(|id| map.map.item(id))
            && let Some(mouse) = ui.input(|i| i.pointer.hover_pos())
        {
            label(mouse + vec2(16.0, 14.0), &item.name);
            if !self.placing {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
        }
        if let Some(at) = self.hover_at {
            let text = format!("{:.1}, {:.1}, {:.1}", at[0], at[1], at[2]);
            label(area.left_bottom() + vec2(10.0, -24.0), &text);
        }
        let error = self.gpu.lock().ok().and_then(|g| g.error.clone());
        let hint = match &error {
            Some(error) => error.as_str(),
            None if map.items.is_empty() && !map.is_busy() => {
                "Choose a world on the left and press “Load in 3D”"
            }
            None if map.is_busy() => "Loading the map …",
            None => {
                let text = "Right mouse: look   WASD, Q, E: fly   Shift: faster   Wheel: closer   \
                            Drag: move   Shift + drag: up and down";
                let font = FontId::proportional(12.0);
                let at = pos2(area.right() - 10.0, area.bottom() - 10.0);
                let color = Color32::from_white_alpha(200);
                painter.text(at, Align2::RIGHT_BOTTOM, text, font, color);
                return;
            }
        };
        let font = FontId::proportional(18.0);
        painter.text(
            area.center(),
            Align2::CENTER_CENTER,
            hint,
            font,
            Color32::WHITE,
        );
    }
}
