//! Karteneditor: von oben oder in 3D, Objekte anklicken, schieben, kopieren
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use eframe::egui::{
    self, Color32, ColorImage, ComboBox, Context, DragValue, Key, Modifiers, Pos2, Rect,
    ScrollArea, Sense, Stroke, TextEdit, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use formats::byml::Node;
use project::{
    GamePath, Workspace,
    actor::pack,
    create::Goods,
    map::{self, Ground, Id, Item, Map, Rail, Vec3, section},
};

use crate::{
    ground_tool::Shaper,
    jobs::Job,
    shared::{BAD, GOOD},
    workshop::pick,
};

struct Loaded {
    map: Map,
    error: Option<String>,
    ground: Option<(char, Result<Ground, String>)>,
}

/// Welche Objekte aus welcher Datei kommen, und welcher Stand das ist
pub struct Group {
    pub stamps: [u64; 2],
    pub items: std::ops::Range<usize>,
    pub parent: Option<Id>,
}

#[derive(PartialEq)]
enum Drag {
    Nothing,
    Box(Pos2),
    /// Schon um so viel verschoben
    Move(Vec3),
    Point(Id, usize, Vec3),
}

/// Inhalt einer Truhe und was daran klebt
const CHEST: [&str; 2] = ["Drop__DropActor", "Drop__DropActor_Attachment"];

pub struct MapView {
    /// Verbindung zum laufenden Spiel: wo Link steht, und wo er hin soll
    pub is_live: bool,
    pub link: Option<[f32; 3]>,
    pub teleport: Option<[f32; 3]>,
    pub workspace: Option<Arc<Workspace>>,
    pub all: Vec<String>,
    pub folder: String,
    filter: String,
    pub map: Map,
    pub items: Vec<Item>,
    pub groups: Vec<Group>,
    rails: Vec<Rail>,
    revision: u64,
    job: Option<Job<Loaded>>,
    pub message: Option<Result<String, String>>,
    ground: Option<(char, Result<Ground, String>)>,
    backdrop: Option<TextureHandle>,
    /// Weltkoordinate in der Bildmitte und Pixel pro Meter
    center: [f32; 2],
    zoom: f32,
    fit: bool,
    pub selected: BTreeSet<Id>,
    drag: Drag,
    menu_at: Vec3,
    /// Da kommt Neues hin, wenn die 3D-Ansicht offen ist
    pub middle: Option<Vec3>,
    /// Hier soll die 3D-Ansicht hin fliegen.
    pub jump: Option<Vec3>,
    /// So oft wurde der Boden schon umgeformt.
    pub shaped: u64,
    pub query: String,
    names: bool,
    pub follow: bool,
    show_rails: bool,
    pub only: String,
    pub new_name: String,
    pub actors: Vec<String>,
    goods: Option<Arc<Goods>>,
    loading_goods: Option<Job<Arc<Goods>>>,
    /// Was gerade bei der ausgewählten Truhe eingetippt ist
    chest: Option<(Id, u64, [String; 2])>,
    pub link_from: Option<Id>,
    link_name: String,
    text: Option<(Id, u64, String)>,
    text_error: String,
    shaper: Shaper,
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            is_live: false,
            link: None,
            teleport: None,
            workspace: None,
            all: Vec::new(),
            folder: "Banc/MainField".into(),
            filter: String::new(),
            map: Map::default(),
            items: Vec::new(),
            groups: Vec::new(),
            rails: Vec::new(),
            revision: 0,
            job: None,
            message: None,
            ground: None,
            backdrop: None,
            center: [0.0, 0.0],
            zoom: 0.08,
            fit: false,
            selected: BTreeSet::new(),
            drag: Drag::Nothing,
            menu_at: [0.0; 3],
            middle: None,
            jump: None,
            shaped: 0,
            query: String::new(),
            names: true,
            follow: true,
            show_rails: false,
            only: String::new(),
            new_name: String::new(),
            actors: Vec::new(),
            goods: None,
            loading_goods: None,
            chest: None,
            link_from: None,
            link_name: "BasicSig".into(),
            text: None,
            text_error: String::new(),
            shaper: Shaper::default(),
        }
    }
}

pub fn color(name: &str) -> Color32 {
    let kinds = [
        ("Enemy_", (240, 90, 80)),
        ("Npc_", (90, 160, 250)),
        ("Animal_", (120, 200, 110)),
        ("TBox_", (250, 210, 70)),
        ("Item_", (190, 230, 120)),
        ("Weapon_", (240, 160, 70)),
        ("Obj_", (190, 150, 230)),
        ("DgnObj_", (110, 210, 210)),
        ("SpObj_", (110, 230, 170)),
    ];
    let kind = kinds.iter().find(|(start, _)| name.starts_with(start));
    let (r, g, b) = kind.map_or((170, 170, 180), |k| k.1);
    Color32::from_rgb(r, g, b)
}

fn layer(folder: &str) -> Option<char> {
    match folder {
        _ if folder.starts_with("Banc/MinusField") => Some('U'),
        "Banc/MainField/Sky" => Some('S'),
        _ if folder.starts_with("Banc/MainField") => Some('G'),
        _ => None,
    }
}

/// Welches Gelände unter diesem Kartenordner liegt
pub fn ground_name(folder: &str) -> Option<&'static str> {
    match layer(folder)? {
        'U' => Some("MinusField"),
        _ => Some("MainField"),
    }
}

fn field(folder: &str) -> Option<&'static str> {
    match layer(folder)? {
        'U' => Some("MinusField"),
        'G' => Some("MainField"),
        _ => None,
    }
}

pub fn model_path(workspace: &Workspace, actor: &str) -> Option<GamePath> {
    let mut pack = pack(actor);
    let files = workspace.list_archive(&pack).ok()?;
    let find = |part: &str| files.iter().find(|f| f.0.contains(part));
    let info = workspace
        .read_byml(find("Component/ModelInfo/")?)
        .ok()?
        .root;
    let text = |name: &str| info.get(name).and_then(Node::text).map(str::to_owned);
    let (folder, name) = (text("ModelProjectName")?, text("FmdbName")?);
    pack.0 = format!("Model/{folder}.{name}.bfres.mc");
    Some(pack)
}

impl MapView {
    pub fn is_modified(&self) -> bool {
        self.map.is_changed()
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.shaper.is_busy()
    }

    pub fn reset(&mut self) {
        if !self.is_modified() {
            *self = Self::default();
        }
    }

    pub fn save(&mut self) -> Result<Vec<String>, String> {
        let workspace = self.workspace.clone();
        let workspace = workspace.ok_or("No game version is set up.")?;
        if workspace.overlay.is_none() {
            return Err("Open a mod to make changes.".into());
        }
        let written = self.map.save(&workspace)?;
        let solid = written.iter().any(|f| f.ends_with("(collision)"));
        let more = if solid { ", collision included" } else { "" };
        self.message = Some(Ok(format!("{} files saved{more}", written.len())));
        Ok(written)
    }

    /// Öffnet eine Kartendatei, die woanders angeklickt wurde.
    pub fn open_file(&mut self, ctx: &Context, workspace: &Arc<Workspace>, path: &GamePath) {
        self.set_workspace(workspace);
        if let Some((folder, _)) = path.0.rsplit_once('/') {
            self.folder = folder.into();
        }
        self.load(ctx, vec![path.clone()]);
        self.fit = true;
    }

    pub fn set_workspace(&mut self, workspace: &Arc<Workspace>) {
        let same = |w: &Arc<Workspace>| w.dump == workspace.dump && w.overlay == workspace.overlay;
        if self.workspace.as_ref().is_some_and(same) {
            return;
        }
        if self.is_modified() || self.shaper.is_busy() {
            return;
        }
        *self = Self {
            all: map_files(workspace),
            actors: workspace.actors().unwrap_or_default(),
            workspace: Some(workspace.clone()),
            ..Self::default()
        };
    }

    pub fn load(&mut self, ctx: &Context, paths: Vec<GamePath>) {
        let Some(workspace) = self.workspace.clone().filter(|_| self.job.is_none()) else {
            return;
        };
        // vielleicht gibt es inzwischen eigene waffen
        self.goods = None;
        let mut map = std::mem::take(&mut self.map);
        let wanted = layer(&self.folder);
        let ground = wanted.filter(|l| self.ground.as_ref().is_none_or(|g| g.0 != *l));
        self.message = None;
        self.job = Some(Job::start(ctx, move |_| {
            let error = map.open(&workspace, &paths).err();
            let ground = ground.map(|layer| (layer, Ground::read(&workspace, layer)));
            // die karte kommt auch bei einem fehler zurück, sonst sind änderungen weg
            Loaded { map, error, ground }
        }));
    }

    pub fn poll(&mut self, ctx: &Context) {
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            match result {
                Ok(loaded) => {
                    self.map = loaded.map;
                    self.message = loaded.error.map(Err);
                    if let Some((layer, ground)) = loaded.ground {
                        self.backdrop = ground.as_ref().ok().map(|ground| {
                            let size = [Ground::WIDTH, Ground::HEIGHT];
                            let image = ColorImage::from_rgba_unmultiplied(size, &ground.picture());
                            ctx.load_texture("gelände", image, TextureOptions::LINEAR)
                        });
                        self.ground = Some((layer, ground));
                    }
                }
                Err(_) => {
                    let text = "Something crashed while loading the map.";
                    self.message = Some(Err(text.into()));
                }
            }
        }
        self.catch_up();
    }

    pub fn catch_up(&mut self) {
        if self.map.revision != self.revision && self.job.is_none() {
            self.revision = self.map.revision;
            self.refresh();
            self.rails = self.map.rails();
            let map = &self.map;
            self.selected.retain(|id| map.item(*id).is_some());
            if std::mem::take(&mut self.fit) && !self.items.is_empty() {
                let mut low = [f32::MAX; 2];
                let mut high = [f32::MIN; 2];
                for item in &self.items {
                    for (k, v) in [item.position[0], item.position[2]].into_iter().enumerate() {
                        low[k] = low[k].min(v);
                        high[k] = high[k].max(v);
                    }
                }
                self.center = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
                let span = (high[0] - low[0]).max(high[1] - low[1]).max(5.0);
                self.zoom = 700.0 / span;
            }
        }
    }

    /// Liest nur die Dateien neu, die sich geändert haben. Ganz Hyrule dauert sonst jedes mal.
    fn refresh(&mut self) {
        let old = std::mem::take(&mut self.items);
        let mut items = Vec::with_capacity(old.len());
        let mut old = old.into_iter();
        let mut groups = Vec::with_capacity(self.map.files.len());
        for (index, file) in self.map.files.iter().enumerate() {
            let above = file.parent.map_or(0, |p| self.map.files[p.file].stamp);
            let start = items.len();
            let known = self.groups.get(index);
            let before = old.by_ref().take(known.map_or(0, |g| g.items.len()));
            if known.is_some_and(|g| g.stamps == [file.stamp, above]) {
                items.extend(before);
            } else {
                before.for_each(drop);
                items.extend(self.map.items_in(index));
            }
            groups.push(Group {
                stamps: [file.stamp, above],
                items: start..items.len(),
                parent: file.parent,
            });
        }
        self.items = items;
        self.groups = groups;
    }

    /// `true`, wenn etwas in den Mod geschrieben wurde
    pub fn ui(&mut self, ui: &mut Ui, workspace: Option<&Arc<Workspace>>) -> bool {
        let Some(workspace) = workspace else {
            ui.weak("Set up the game files first.");
            return false;
        };
        self.set_workspace(workspace);
        self.poll(ui.ctx());
        self.middle = None;
        let mut wrote = self.shaper.poll();
        if wrote && self.job.is_none() {
            // der boden sieht jetzt anders aus
            self.shaped += 1;
            self.ground = None;
            self.load(ui.ctx(), Vec::new());
        }
        ui.horizontal_wrapped(|ui| wrote = self.toolbar(ui));
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
        egui::Panel::left("kartenteile")
            .resizable(true)
            .default_size(210.0)
            .show(ui, |ui| self.sections(ui));
        egui::Panel::right("kartenobjekt")
            .resizable(true)
            .default_size(290.0)
            .show(ui, |ui| {
                if let Some(field) = field(&self.folder) {
                    self.shaper.ui(ui, workspace, field, self.center);
                    ui.separator();
                }
                self.properties(ui);
            });
        if ui.memory(|m| m.focused().is_none()) {
            wrote |= self.keys(ui);
        }
        self.plan(ui);
        wrote
    }

    pub fn save_button(&mut self, ui: &mut Ui) -> bool {
        let mut wrote = false;
        let can_write = self.workspace.as_ref().is_some_and(|w| w.overlay.is_some());
        let save = ui
            .add_enabled(
                self.is_modified() && can_write,
                egui::Button::new("Save map"),
            )
            .on_disabled_hover_text(if can_write {
                "Nothing has changed"
            } else {
                "Open a mod to make changes."
            });
        if save.clicked() {
            match self.save() {
                Ok(_) => wrote = true,
                Err(e) => self.message = Some(Err(e)),
            }
        }
        wrote
    }

    fn toolbar(&mut self, ui: &mut Ui) -> bool {
        let wrote = self.save_button(ui);
        ui.checkbox(&mut self.names, "Names");
        ui.checkbox(&mut self.show_rails, "Rails");
        ui.checkbox(&mut self.follow, "Follow the ground")
            .on_hover_text("Moved objects keep their height above the ground");
        ui.label("Show");
        ui.add(
            TextEdit::singleline(&mut self.only)
                .hint_text("all")
                .desired_width(110.0),
        );
        let label = ui.label("Find");
        let find = ui
            .add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("name or hash")
                    .desired_width(150.0),
            )
            .labelled_by(label.id);
        if find.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.find();
        }
        if self.is_live {
            if let Some([x, _, z]) = self.link
                && ui.button("Go to Link").clicked()
            {
                self.center = [x, z];
            }
            let there = self.selected_items().first().map(|i| i.position);
            let [x, z] = self.center;
            let there = there.or_else(|| Some([x, self.ground_at(x, z)?, z]));
            let send = ui.add_enabled(there.is_some(), egui::Button::new("Send Link here"));
            let hint = "To the selected object, or to the middle of the map";
            if send.on_hover_text(hint).clicked()
                && let Some([x, y, z]) = there
            {
                // lieber kurz fallen als im boden stecken
                self.teleport = Some([x, y + 1.5, z]);
            }
        }
        if self.job.is_some() {
            ui.weak("One moment …");
        } else {
            ui.weak(format!("{} objects", self.items.len()));
        }
        wrote
    }

    pub fn matches(query: &str, item: &Item) -> bool {
        item.name.to_lowercase().contains(query) || item.id.hash.to_string() == query
    }

    /// Springt zum nächsten Treffer hinter der jetzigen Auswahl.
    pub fn find(&mut self) {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let last = self.selected.first().copied();
        let start = self.items.iter().position(|i| Some(i.id) == last);
        let count = self.items.len();
        let from = start.map_or(0, |i| i + 1);
        let found = (0..count)
            .map(|i| &self.items[(from + i) % count])
            .find(|item| Self::matches(&query, item));
        match found.map(|item| item.id) {
            Some(id) => self.go_to(id),
            None => {
                self.message = Some(Err(
                    "Nothing found in the loaded parts of the map".to_owned()
                ));
            }
        }
    }

    pub fn go_to(&mut self, id: Id) {
        let Some(item) = self.items.iter().find(|i| i.id == id) else {
            return;
        };
        self.message = None;
        self.center = [item.position[0], item.position[2]];
        self.jump = Some(item.position);
        self.zoom = self.zoom.max(4.0);
        self.selected = BTreeSet::from([id]);
    }

    fn sections(&mut self, ui: &mut Ui) {
        let folders: BTreeSet<&str> = self
            .all
            .iter()
            .filter_map(|f| Some(f.rsplit_once('/')?.0))
            .collect();
        let title = |folder: &str| match folder {
            "Banc/MainField" => "Surface".to_owned(),
            "Banc/MainField/Sky" => "Sky islands".into(),
            "Banc/MainField/Cave" => "Caves".into(),
            "Banc/MinusField" => "Depths".into(),
            "Banc/SmallDungeon" => "Shrines".into(),
            _ => folder.trim_start_matches("Banc/").to_owned(),
        };
        let mut chosen = self.folder.clone();
        ComboBox::from_id_salt("gebiet")
            .selected_text(title(&chosen))
            .width(190.0)
            .show_ui(ui, |ui| {
                let first = [
                    "Banc/MainField",
                    "Banc/MainField/Sky",
                    "Banc/MainField/Cave",
                    "Banc/MinusField",
                    "Banc/SmallDungeon",
                ];
                let rest = folders.iter().filter(|f| !first.contains(f));
                for folder in first.iter().filter(|f| folders.contains(*f)).chain(rest) {
                    ui.selectable_value(&mut chosen, (*folder).to_owned(), title(folder));
                }
            });
        self.folder = chosen;
        ui.add(
            TextEdit::singleline(&mut self.filter)
                .hint_text("Filter, like G-5")
                .desired_width(f32::INFINITY),
        );
        let filter = self.filter.to_lowercase();
        let prefix = format!("{}/", self.folder);
        let shown: Vec<String> = self
            .all
            .iter()
            .filter(|f| {
                let name = f.strip_prefix(&prefix);
                name.is_some_and(|n| !n.contains('/') && n.to_lowercase().contains(&filter))
            })
            .cloned()
            .collect();
        let open: HashMap<GamePath, (usize, bool)> = self
            .map
            .files
            .iter()
            .map(|f| (f.path.clone(), (f.count(), f.changed)))
            .collect();
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let idle = self.job.is_none();
            if ui
                .add_enabled(idle && !shown.is_empty(), egui::Button::new("Load all"))
                .clicked()
            {
                self.fit = self.items.is_empty();
                self.load(&ctx, shown.iter().cloned().map(GamePath).collect());
            }
            let close = ui.add_enabled(
                idle && !open.is_empty() && !self.is_modified(),
                egui::Button::new("Close all"),
            );
            if close
                .on_disabled_hover_text("Save or undo your changes first")
                .clicked()
            {
                self.map.close(|_| false);
            }
        });
        let height = ui.spacing().interact_size.y;
        let mut load = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, height, shown.len(), |ui, range| {
                for name in &shown[range] {
                    let path = GamePath(name.clone());
                    let state = open.get(&path);
                    let short = path.name().trim_end_matches(".bcett.byml.zs");
                    let text = match state {
                        Some((count, true)) => format!("{short} ({count}) *"),
                        Some((count, false)) => format!("{short} ({count})"),
                        None => short.to_owned(),
                    };
                    if ui.selectable_label(state.is_some(), text).clicked() && state.is_none() {
                        load = Some(path);
                    }
                }
            });
        if let Some(path) = load {
            self.fit = true;
            self.load(&ctx, vec![path]);
        }
    }

    pub fn selected_items(&self) -> Vec<&Item> {
        let chosen = |i: &&Item| self.selected.contains(&i.id);
        self.items.iter().filter(chosen).collect()
    }

    pub fn properties(&mut self, ui: &mut Ui) {
        self.adding(ui);
        ui.separator();
        let ids: Vec<Id> = self.selected.iter().copied().collect();
        if ids.len() != 1 {
            match ids.len() {
                0 => ui.weak("Click an object to select it. Hold Ctrl for several."),
                count => ui.label(format!("{count} objects selected")),
            };
            self.many(ui, &ids);
            return;
        }
        let id = ids[0];
        let Some(item) = self.items.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.strong(&item.name);
                ui.horizontal(|ui| {
                    ui.weak(format!("Hash {}", id.hash));
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(id.hash.to_string());
                    }
                });
                let whole = self.map.files.get(id.file).and_then(|f| f.parent);
                if let Some(whole) = whole {
                    let hint = "This is one part of a group that the game loads together";
                    let button = ui.button("Select the whole group").on_hover_text(hint);
                    if button.clicked() {
                        self.selected = BTreeSet::from([whole]);
                    }
                }
                if let Some(file) = self.map.files.get(id.file) {
                    ui.weak(file.path.name().trim_end_matches(".bcett.byml.zs"));
                }
                let (mut position, mut scale) = (item.position, item.scale);
                let mut rotation = item.rotation.map(f32::to_degrees);
                let mut changed = row(ui, "Position", &mut position, 0.1);
                let turned = row(ui, "Rotation °", &mut rotation, 1.0);
                changed |= turned;
                changed |= row(ui, "Scale", &mut scale, 0.01);
                if changed {
                    let rotation = if turned {
                        rotation.map(f32::to_radians)
                    } else {
                        item.rotation
                    };
                    let ids = self.chosen();
                    let all = ids.iter().map(|id| (*id, position, rotation, scale));
                    self.map.place_all(&all.collect::<Vec<_>>());
                }
                self.many(ui, &ids);
                ui.separator();
                if item.name.starts_with("TBox") {
                    self.chest(ui, id);
                    ui.separator();
                }
                self.links(ui, &item);
                ui.separator();
                self.entry_text(ui, id);
            });
    }

    fn chest(&mut self, ui: &mut Ui, id: Id) {
        if let Some(goods) = self.loading_goods.as_ref().and_then(Job::poll) {
            self.loading_goods = None;
            self.goods = Some(goods.unwrap_or_default());
        }
        if let Some(workspace) = &self.workspace
            && self.goods.is_none()
            && self.loading_goods.is_none()
        {
            let workspace = workspace.clone();
            let work = move |_: &_| Arc::new(Goods::read(&workspace));
            self.loading_goods = Some(Job::start(ui.ctx(), work));
        }
        ui.strong("Chest");
        let Some(goods) = &self.goods else {
            ui.spinner();
            return;
        };
        let old = CHEST.map(|key| self.map.dynamic(id, key).unwrap_or_default().to_owned());
        let current = (id, self.map.revision);
        if self.chest.as_ref().is_none_or(|c| (c.0, c.1) != current) {
            self.chest = Some((id, self.map.revision, old.clone()));
        }
        let Some((_, _, new)) = &mut self.chest else {
            return;
        };
        let holds_weapon = new[0].starts_with("Weapon_");
        let lines = [("Inside", &goods.items), ("Fused to it", &goods.parts)];
        let mut is_ready = true;
        for (i, (title, all)) in lines.into_iter().enumerate() {
            if i == 1 && !holds_weapon {
                continue;
            }
            let value = &mut new[i];
            let edit = ui.horizontal(|ui| {
                let label = ui.label(title);
                let edit = TextEdit::singleline(value).hint_text("nothing");
                ui.add(edit.desired_width(f32::INFINITY))
                    .labelled_by(label.id)
            });
            pick(ui, value, Some(all), Some(&goods.names), |_| true);
            is_ready &= if value.is_empty() {
                // sonst ist die truhe schon leer, während man noch den neuen namen tippt
                !edit.inner.has_focus()
            } else {
                *value == old[i] || all.contains(value)
            };
        }
        if !is_ready {
            ui.weak("Type a name like diamond and pick it from the list.");
        } else if *new != old {
            // ohne waffe gibt es auch nichts, woran etwas kleben kann
            let part = if holds_weapon { new[1].as_str() } else { "" };
            let values = [(CHEST[0], new[0].as_str()), (CHEST[1], part)];
            self.map.set_dynamic(id, &values);
        }
    }

    fn many(&mut self, ui: &mut Ui, ids: &[Id]) {
        if ids.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Duplicate").on_hover_text("Ctrl+D").clicked() {
                self.duplicate();
            }
            if ui.button("Delete").on_hover_text("Del").clicked() {
                self.delete();
            }
            if ui.button("Put on the ground").clicked() {
                self.drop_down(ids);
            }
        });
    }

    /// Die Auswahl, dazu die groben Modelle für die Ferne
    pub fn chosen(&self) -> Vec<Id> {
        let ids: Vec<Id> = self.selected.iter().copied().collect();
        self.map.with_far(&ids)
    }

    pub fn delete(&mut self) {
        self.map.delete(&self.chosen());
    }

    pub fn duplicate(&mut self) {
        let ids = self.chosen();
        self.selected = self
            .map
            .duplicate(&ids, [2.0, 0.0, 2.0])
            .into_iter()
            .collect();
    }

    pub fn ground_at(&self, x: f32, z: f32) -> Option<f32> {
        self.ground.as_ref()?.1.as_ref().ok()?.at(x, z)
    }

    fn drop_down(&mut self, ids: &[Id]) {
        let mut moves = Vec::new();
        for item in self.items.iter().filter(|i| ids.contains(&i.id)) {
            let [x, y, z] = item.position;
            if let Some(height) = self.ground_at(x, z) {
                moves.push((item.id, height - y));
            }
        }
        if moves.is_empty() {
            self.message = Some(Err("The height of the ground is not known here".into()));
        }
        for (id, way) in moves {
            self.map.move_by(&[id], [0.0, way, 0.0]);
        }
    }

    fn links(&mut self, ui: &mut Ui, item: &Item) {
        ui.strong("Links");
        let mut go = None;
        let mut remove = None;
        for (i, (target, name)) in item.links.iter().enumerate() {
            let other = self.items.iter().find(|o| o.id.hash == *target);
            ui.horizontal(|ui| {
                ui.label(format!("{name} to"));
                match other {
                    Some(other) if ui.link(&other.name).clicked() => go = Some(other.id),
                    Some(_) => {}
                    None => _ = ui.weak("not loaded"),
                }
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        for other in self.items.iter().filter(|o| o.id != item.id) {
            for (_, name) in other.links.iter().filter(|l| l.0 == item.id.hash) {
                ui.horizontal(|ui| {
                    ui.label(format!("{name} from"));
                    if ui.link(&other.name).clicked() {
                        go = Some(other.id);
                    }
                });
            }
        }
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.link_name).desired_width(110.0));
            if self.link_from == Some(item.id) {
                ui.label("Now click the target");
                if ui.button("Cancel").clicked() {
                    self.link_from = None;
                }
            } else if ui.button("New link …").clicked() {
                self.link_from = Some(item.id);
            }
        });
        if let Some(i) = remove {
            self.map.unlink(item.id, i);
        }
        if let Some(id) = go {
            self.go_to(id);
        }
    }

    fn entry_text(&mut self, ui: &mut Ui, id: Id) {
        let current = (id, self.map.revision);
        if self.text.as_ref().is_none_or(|t| (t.0, t.1) != current) {
            let text = self.map.text(id).unwrap_or_default();
            self.text = Some((current.0, current.1, text));
            self.text_error.clear();
        }
        let Some((_, _, text)) = &mut self.text else {
            return;
        };
        ui.horizontal(|ui| {
            ui.strong("Everything");
            if ui.button("Apply").clicked() {
                match self.map.set_text(id, text) {
                    Ok(()) => self.text_error.clear(),
                    Err(e) => self.text_error = e,
                }
            }
        });
        if !self.text_error.is_empty() {
            ui.colored_label(BAD, &self.text_error);
        }
        ui.add(
            TextEdit::multiline(text)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(12),
        );
    }

    fn adding(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.new_name)
                    .hint_text("New object, like Enemy_Bokoblin_Junior")
                    .desired_width(ui.available_width() - 50.0),
            );
            let known = self.actors.binary_search(&self.new_name).is_ok()
                || self.actors.contains(&self.new_name);
            let can = known && !self.map.files.is_empty();
            if ui
                .add_enabled(can, egui::Button::new("Add"))
                .on_hover_text("Puts it in the middle of the view")
                .on_disabled_hover_text("Load a part of the map and enter an existing actor")
                .clicked()
            {
                let [x, z] = self.center;
                let ground = self.ground_at(x, z).unwrap_or(0.0);
                self.add_at(self.middle.unwrap_or([x, ground, z]));
            }
        });
        if self.new_name.len() > 2 && !self.actors.contains(&self.new_name) {
            let query = self.new_name.to_lowercase();
            let hits = self.actors.iter();
            let hits = hits.filter(|a| a.to_lowercase().contains(&query)).take(6);
            let mut chosen = None;
            for name in hits {
                if ui.small_button(name).clicked() {
                    chosen = Some(name.clone());
                }
            }
            if let Some(name) = chosen {
                self.new_name = name;
            }
        }
    }

    /// Neues kommt in die Datei, die an der Stelle zuständig ist, am liebsten `_Dynamic`.
    pub fn add_at(&mut self, at: Vec3) {
        let name = section(at[0], at[2]).filter(|_| layer(&self.folder).is_some());
        let rank = |path: &GamePath| {
            let own = name
                .as_ref()
                .is_some_and(|n| path.name().starts_with(&format!("{n}_")));
            (own, path.name().contains("Dynamic"))
        };
        let files = self.map.files.iter().enumerate();
        let best = files.max_by_key(|(_, f)| rank(&f.path)).map(|(i, _)| i);
        if let Some(file) = best
            && let Some(id) = self.map.add(file, &self.new_name, at)
        {
            self.selected = BTreeSet::from([id]);
        }
    }

    pub fn keys(&mut self, ui: &Ui) -> bool {
        let pressed =
            |modifiers: Modifiers, key: Key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::CTRL, Key::Y) {
            self.map.redo();
        }
        if pressed(Modifiers::CTRL, Key::Z) {
            self.map.undo();
        }
        if pressed(Modifiers::CTRL, Key::D) {
            self.duplicate();
        }
        if pressed(Modifiers::NONE, Key::Delete) {
            self.delete();
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            self.link_from = None;
            self.selected.clear();
        }
        if self.is_modified() && pressed(Modifiers::CTRL, Key::S) {
            match self.save() {
                Ok(_) => return true,
                Err(e) => self.message = Some(Err(e)),
            }
        }
        false
    }

    pub fn filter(&self) -> impl Fn(&Item) -> bool + use<> {
        let only = self.only.trim().to_lowercase();
        move |item| only.is_empty() || Self::matches(&only, item)
    }

    /// Klick auf ein Objekt, mit Strg oder Umschalt zur Auswahl dazu
    pub fn click(&mut self, hit: Option<Id>, more: bool) {
        if let (Some(from), Some(to)) = (self.link_from, hit) {
            self.map.link(from, to.hash, &self.link_name);
            self.link_from = None;
            return;
        }
        if !more {
            self.selected.clear();
        }
        if let Some(id) = hit
            && !self.selected.remove(&id)
        {
            self.selected.insert(id);
        }
    }

    pub fn finish_move(&mut self, mut way: Vec3) {
        if way == [0.0; 3] {
            return;
        }
        let ids = self.chosen();
        if !self.follow || way[1] != 0.0 {
            self.map.move_by(&ids, way);
            return;
        }
        // alle gleich viel hoch oder runter, damit häuser und so ganz bleiben
        if let Some(first) = self.items.iter().find(|i| self.selected.contains(&i.id)) {
            let [x, _, z] = first.position;
            let (old, new) = (self.ground_at(x, z), self.ground_at(x + way[0], z + way[2]));
            if let (Some(old), Some(new)) = (old, new) {
                way[1] = new - old;
            }
        }
        self.map.move_by(&ids, way);
    }

    fn plan(&mut self, ui: &mut Ui) {
        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, Color32::from_gray(28));
        let modifiers = ui.input(|i| i.modifiers);
        if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let way = response.drag_delta() / self.zoom;
            self.center = [self.center[0] - way.x, self.center[1] - way.y];
        }
        if let Some(mouse) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            if scroll != 0.0 {
                let before = self.world(area, mouse);
                self.zoom = (self.zoom * (scroll * 0.004).exp()).clamp(0.02, 200.0);
                let after = self.world(area, mouse);
                for k in 0..2 {
                    self.center[k] += before[k] - after[k];
                }
            }
        }
        let zoom = self.zoom;
        let center = self.center;
        let place = move |x: f32, z: f32| -> Pos2 {
            area.center() + vec2((x - center[0]) * zoom, (z - center[1]) * zoom)
        };
        if let Some(handle) = &self.backdrop
            && layer(&self.folder).is_some()
        {
            let [x, z] = Ground::START;
            let size = vec2(Ground::WIDTH as f32, Ground::HEIGHT as f32) * Ground::STEP;
            let rect = Rect::from_min_max(place(x, z), place(x + size.x, z + size.y));
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(handle.id(), rect, all, Color32::WHITE);
            self.grid(&painter, &place);
        }
        if self.show_rails {
            self.plan_rails(ui, &painter, &response, area, &place);
        }

        let moved = match &self.drag {
            Drag::Move(way) => *way,
            _ => [0.0; 3],
        };
        let mouse = response.interact_pointer_pos().or(response.hover_pos());
        let mut hit: Option<(f32, Id)> = None;
        let mut dots = egui::Mesh::default();
        let mut labels = Vec::new();
        let size = (zoom * 0.8).clamp(1.5, 6.0);
        let visible = area.expand(20.0);
        let is_shown = self.filter();
        // von ganz weit weg liegen tausende auf dem gleichen pixel
        let wide = (area.width() / 2.0) as usize + 1;
        let mut taken = vec![false; wide * ((area.height() / 2.0) as usize + 1)];
        for item in self.items.iter().filter(|i| is_shown(i)) {
            let chosen = self.selected.contains(&item.id);
            let way = if chosen { moved } else { [0.0; 3] };
            let at = place(item.position[0] + way[0], item.position[2] + way[2]);
            if !visible.contains(at) {
                continue;
            }
            if let Some(mouse) = mouse {
                let distance = mouse.distance(at);
                if distance < size + 5.0 && hit.is_none_or(|h| distance < h.0) {
                    hit = Some((distance, item.id));
                }
            }
            if !chosen && area.contains(at) && self.items.len() > 20_000 {
                let cell = (at - area.min) / 2.0;
                let cell = taken.get_mut(cell.y as usize * wide + cell.x as usize);
                if cell.is_some_and(|c| std::mem::replace(c, true)) {
                    continue;
                }
            }
            let rect = Rect::from_center_size(at, Vec2::splat(size * 2.0));
            if chosen {
                dots.add_colored_rect(rect.expand(2.5), Color32::WHITE);
                if self.selected.len() < 20 {
                    self.arrows(&painter, item, at, &place);
                }
            }
            dots.add_colored_rect(rect, color(&item.name));
            if (self.names && zoom > 3.0 || chosen) && labels.len() < 400 {
                labels.push((at, item));
            }
        }
        painter.add(dots);
        if let Some([x, _, z]) = self.link {
            let at = place(x, z);
            painter.circle(at, 7.0, GOOD, Stroke::new(2.0, Color32::BLACK));
            let font = egui::FontId::proportional(13.0);
            let side = egui::Align2::LEFT_CENTER;
            painter.text(at + vec2(10.0, 0.0), side, "Link", font, Color32::WHITE);
        }
        for (at, item) in labels {
            painter.text(
                at + vec2(size + 3.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &item.name,
                egui::FontId::proportional(12.0),
                Color32::from_gray(230),
            );
        }
        let hit = hit.map(|h| h.1);
        let shaping = field(&self.folder).filter(|_| self.shaper.active);
        if let Some(field) = shaping {
            if let Some(mouse) = response.hover_pos() {
                self.shaper.draw(&painter, mouse, zoom);
            }
            if response.clicked()
                && let Some(mouse) = response.interact_pointer_pos()
                && let Some(workspace) = &self.workspace
            {
                let at = self.world(area, mouse);
                self.shaper.click(ui.ctx(), workspace, field, at);
            }
        } else {
            self.drags(ui, &response, area, hit, modifiers);
        }
        if response.clicked() && shaping.is_none() {
            self.click(hit, modifiers.command || modifiers.shift);
        }
        if response.double_clicked()
            && shaping.is_none()
            && hit.is_none()
            && let Some(mouse) = response.interact_pointer_pos()
        {
            let [x, z] = self.world(area, mouse);
            self.load_section(ui.ctx(), x, z);
        }
        if response.secondary_clicked()
            && let Some(mouse) = response.interact_pointer_pos()
        {
            let [x, z] = self.world(area, mouse);
            self.menu_at = [x, self.ground_at(x, z).unwrap_or(0.0), z];
        }
        response.context_menu(|ui| {
            let at = self.menu_at;
            let name = self.new_name.clone();
            let can = self.actors.contains(&name) && !self.map.files.is_empty();
            let label = if can {
                format!("Add {name} here")
            } else {
                "Add a new object here (enter its name on the right first)".into()
            };
            if ui.add_enabled(can, egui::Button::new(label)).clicked() {
                self.add_at(at);
            }
            if ui.button("Copy position").clicked() {
                ui.ctx()
                    .copy_text(format!("{:.2}, {:.2}, {:.2}", at[0], at[1], at[2]));
            }
        });
        if let Some(mouse) = response.hover_pos() {
            let [x, z] = self.world(area, mouse);
            let height = self.ground_at(x, z);
            let height = height.map_or(String::new(), |h| format!(", height {h:.0}"));
            let name = section(x, z).filter(|_| layer(&self.folder).is_some());
            let text = format!("{x:.0}, {z:.0}{height}   {}", name.unwrap_or_default());
            painter.text(
                area.left_bottom() + vec2(8.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                text,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
        }
        if self.items.is_empty() && self.job.is_none() {
            painter.text(
                area.center_top() + vec2(0.0, 24.0),
                egui::Align2::CENTER_TOP,
                "Double-click the map or choose a part on the left",
                egui::FontId::proportional(15.0),
                Color32::WHITE,
            );
        }
    }

    fn world(&self, area: Rect, at: Pos2) -> [f32; 2] {
        let way = (at - area.center()) / self.zoom;
        [self.center[0] + way.x, self.center[1] + way.y]
    }

    fn grid(&self, painter: &egui::Painter, place: &impl Fn(f32, f32) -> Pos2) {
        let line = Stroke::new(1.0, Color32::from_white_alpha(35));
        for x in -5..=5 {
            let x = x as f32 * 1000.0;
            painter.line_segment([place(x, -4000.0), place(x, 4000.0)], line);
        }
        for z in -4..=4 {
            let z = z as f32 * 1000.0;
            painter.line_segment([place(-5000.0, z), place(5000.0, z)], line);
        }
        if self.zoom < 0.05 {
            return;
        }
        for x in -5..5 {
            for z in -4..4 {
                let (x, z) = (x as f32 * 1000.0, z as f32 * 1000.0);
                painter.text(
                    place(x, z) + vec2(5.0, 4.0),
                    egui::Align2::LEFT_TOP,
                    section(x + 1.0, z + 1.0).unwrap_or_default(),
                    egui::FontId::proportional(12.0),
                    Color32::from_white_alpha(130),
                );
            }
        }
    }

    fn arrows(
        &self,
        painter: &egui::Painter,
        item: &Item,
        at: Pos2,
        place: &impl Fn(f32, f32) -> Pos2,
    ) {
        for (target, _) in &item.links {
            if let Some(other) = self.items.iter().find(|o| o.id.hash == *target) {
                let to = place(other.position[0], other.position[2]);
                painter.arrow(at, to - at, (1.5, Color32::from_rgb(255, 200, 90)));
            }
        }
        for other in &self.items {
            if other.links.iter().any(|l| l.0 == item.id.hash) {
                let from = place(other.position[0], other.position[2]);
                painter.arrow(from, at - from, (1.5, Color32::from_rgb(120, 200, 255)));
            }
        }
    }

    fn plan_rails(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        response: &egui::Response,
        area: Rect,
        place: &impl Fn(f32, f32) -> Pos2,
    ) {
        let line = Stroke::new(1.5, Color32::from_rgb(120, 220, 255));
        let mouse = response.interact_pointer_pos().or(response.hover_pos());
        let mut hit = None;
        for rail in &self.rails {
            let points: Vec<Pos2> = rail
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| match &self.drag {
                    Drag::Point(id, point, way) if *id == rail.id && *point == i => {
                        place(p[0] + way[0], p[2] + way[2])
                    }
                    _ => place(p[0], p[2]),
                })
                .collect();
            for pair in points.windows(2) {
                painter.line_segment([pair[0], pair[1]], line);
            }
            if rail.closed
                && let (Some(first), Some(last)) = (points.first(), points.last())
            {
                painter.line_segment([*last, *first], line);
            }
            for (i, point) in points.iter().enumerate() {
                painter.circle_filled(*point, 3.0, line.color);
                if mouse.is_some_and(|m| m.distance(*point) < 7.0) {
                    hit = Some((rail.id, i));
                }
            }
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some((id, point)) = hit
        {
            self.drag = Drag::Point(id, point, [0.0; 3]);
        }
        if let Drag::Point(_, _, way) = &mut self.drag {
            let delta = response.drag_delta() / self.zoom;
            way[0] += delta.x;
            way[2] += delta.y;
            ui.ctx().request_repaint();
        }
        if response.drag_stopped()
            && let Drag::Point(id, point, way) = self.drag
        {
            self.map.move_rail_point(id, point, way);
            self.drag = Drag::Nothing;
        }
        let _ = area;
    }

    fn drags(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        area: Rect,
        hit: Option<Id>,
        modifiers: Modifiers,
    ) {
        if response.drag_started_by(egui::PointerButton::Primary) && self.drag == Drag::Nothing {
            let start = ui.input(|i| i.pointer.press_origin());
            match hit {
                Some(id) => {
                    if !self.selected.contains(&id) {
                        self.click(Some(id), modifiers.command || modifiers.shift);
                    }
                    self.drag = Drag::Move([0.0; 3]);
                }
                None => self.drag = start.map_or(Drag::Nothing, Drag::Box),
            }
        }
        let zoom = self.zoom;
        match &mut self.drag {
            Drag::Move(way) if response.dragged_by(egui::PointerButton::Primary) => {
                let delta = response.drag_delta() / zoom;
                way[0] += delta.x;
                way[2] += delta.y;
            }
            Drag::Box(from) => {
                if let Some(to) = response.interact_pointer_pos() {
                    let rect = Rect::from_two_pos(*from, to);
                    let painter = ui.painter_at(area);
                    let fill = Color32::from_rgba_unmultiplied(120, 180, 255, 40);
                    painter.rect_filled(rect, 0.0, fill);
                }
            }
            _ => {}
        }
        if !response.drag_stopped() {
            return;
        }
        match std::mem::replace(&mut self.drag, Drag::Nothing) {
            Drag::Move(way) => self.finish_move(way),
            Drag::Box(from) => {
                let to = response
                    .interact_pointer_pos()
                    .or(ui.input(|i| i.pointer.latest_pos()));
                let Some(to) = to else { return };
                let rect = Rect::from_two_pos(from, to);
                let (a, b) = (self.world(area, rect.min), self.world(area, rect.max));
                let inside = |i: &&Item| {
                    (a[0]..=b[0]).contains(&i.position[0]) && (a[1]..=b[1]).contains(&i.position[2])
                };
                let is_shown = self.filter();
                let ids: Vec<Id> = self
                    .items
                    .iter()
                    .filter(inside)
                    .filter(|i| is_shown(i))
                    .map(|i| i.id)
                    .collect();
                if !modifiers.command && !modifiers.shift {
                    self.selected.clear();
                }
                self.selected.extend(ids);
            }
            Drag::Point(..) | Drag::Nothing => {}
        }
    }

    fn load_section(&mut self, ctx: &Context, x: f32, z: f32) {
        let Some(name) = section(x, z) else { return };
        let prefix = format!("{}/{name}_", self.folder);
        let paths: Vec<GamePath> = self
            .all
            .iter()
            .filter(|f| f.starts_with(&prefix))
            .cloned()
            .map(GamePath)
            .collect();
        if !paths.is_empty() {
            self.load(ctx, paths);
        }
    }
}

fn row(ui: &mut Ui, name: &str, values: &mut Vec3, speed: f64) -> bool {
    let mut done = false;
    ui.label(name);
    ui.horizontal(|ui| {
        for (k, value) in values.iter_mut().enumerate() {
            let id = ui.scope_id().with((name, k));
            let mut shown = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(*value);
            let response = ui.add(DragValue::new(&mut shown).speed(speed).max_decimals(3));
            // erst beim loslassen übernehmen, sonst wird jeder pixel ein rückgängig-schritt
            if response.drag_stopped() || response.lost_focus() {
                ui.data_mut(|d| d.remove::<f32>(id));
                done |= shown != *value;
                *value = shown;
            } else if response.dragged() || response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, shown));
            } else if response.changed() {
                done = true;
                *value = shown;
            }
        }
    });
    done
}

fn map_files(workspace: &Workspace) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec!["Banc".to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in workspace.list(&folder).unwrap_or_default() {
            if entry.path.0.ends_with(".bcett.byml.zs") {
                found.push(entry.path.0);
            } else if entry.is_container
                && !entry.path.0.contains('.')
                && !project::connect::is_merged(&entry.path)
            {
                folders.push(entry.path.0);
            }
        }
    }
    map::files(found)
}
