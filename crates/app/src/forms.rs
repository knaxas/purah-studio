//! Werte als Formular statt als Text: Zahlen, Häkchen und Listen zum Anklicken
use std::sync::Arc;

use eframe::egui::{
    CollapsingHeader, Context, DragValue, RichText, ScrollArea, TextEdit, Ui, UiBuilder,
};
use formats::byml::{Byml, Node};
use project::{GamePath, Workspace};

use crate::{
    jobs::Job,
    shared::{BAD, Shared, WARNING},
};

pub struct Sheet {
    path: GamePath,
    title: String,
    byml: Byml,
    /// Nur diese Zeile einer Tabelle zeigen
    row: Option<usize>,
    changed: bool,
}

type Loaded = Result<Vec<Sheet>, String>;

#[derive(Default)]
pub struct Forms {
    name: String,
    filter: String,
    sheets: Vec<Sheet>,
    job: Option<Job<Loaded>>,
    error: String,
    discard: Option<Request>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Actor(String),
    File(GamePath),
}

/// Was man an einem Actor normalerweise ändern will
const USEFUL: [&str; 13] = [
    "Life/",
    "Drop/",
    "GameParameter/",
    "GameBalance/",
    "Component/WeaponParam/",
    "Component/ArmorParam/",
    "Component/ShieldParam/",
    "Component/BowParam/",
    "Component/ShooterParam/",
    "Component/DropParam/",
    "Component/AttachmentParam/",
    "Component/ShopParam/",
    "Component/EquipmentUserParam/",
];

const TABLES: [&str; 3] = ["PouchActorInfo", "AttachmentActorInfo", "GameActorInfo"];

fn load(workspace: &Workspace, request: &Request) -> Loaded {
    let actor = match request {
        Request::File(path) => {
            return Ok(vec![Sheet {
                byml: workspace.read_byml(path)?,
                title: path.name().to_owned(),
                path: path.clone(),
                row: None,
                changed: false,
            }]);
        }
        Request::Actor(actor) => actor,
    };
    let mut sheets = Vec::new();
    for table in TABLES {
        let path = workspace.table(table)?;
        let byml = workspace.read_byml(&path)?;
        let Node::Array(rows) = &byml.root else {
            continue;
        };
        let row = rows
            .iter()
            .position(|r| r.get("__RowId").and_then(Node::text) == Some(actor));
        if row.is_some() {
            sheets.push(Sheet {
                title: format!("Table {table}"),
                path,
                byml,
                row,
                changed: false,
            });
        }
    }
    for path in workspace.list_archive(&project::actor::pack(actor))? {
        let inner = path.0.split_once("//").map_or("", |p| p.1);
        if inner.ends_with(".bgyml") && USEFUL.iter().any(|u| inner.starts_with(u)) {
            let (folder, file) = inner.rsplit_once('/').unwrap_or(("", inner));
            let folder = folder.rsplit('/').next().unwrap_or(folder);
            let file = file.split('.').next().unwrap_or(file);
            sheets.push(Sheet {
                title: format!("{folder}: {file}"),
                byml: workspace.read_byml(&path)?,
                path: path.clone(),
                row: None,
                changed: false,
            });
        }
    }
    Ok(sheets)
}

impl Forms {
    pub fn is_modified(&self) -> bool {
        self.sheets.iter().any(|s| s.changed)
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn open(&mut self, ctx: &Context, workspace: &Arc<Workspace>, request: Request) {
        if self.is_modified() {
            self.discard = Some(request);
            return;
        }
        self.name = match &request {
            Request::Actor(name) => name.clone(),
            Request::File(path) => path.name().to_owned(),
        };
        self.sheets.clear();
        self.error.clear();
        let workspace = workspace.clone();
        self.job = Some(Job::start(ctx, move |_| load(&workspace, &request)));
    }

    pub fn save(&mut self, workspace: &Workspace) -> Result<(), String> {
        for sheet in self.sheets.iter_mut().filter(|s| s.changed) {
            workspace.write_byml(&sheet.path, &sheet.byml)?;
            sheet.changed = false;
        }
        Ok(())
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        workspace: Option<&Arc<Workspace>>,
    ) -> bool {
        let mut saved = false;
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            match result.unwrap_or(Err("Something crashed while opening.".into())) {
                Ok(sheets) if sheets.is_empty() => self.error = "Nothing to edit here.".into(),
                Ok(sheets) => self.sheets = sheets,
                Err(e) => self.error = e,
            }
        }
        if let Some(request) = self.discard.clone() {
            ui.colored_label(WARNING, "Your changes here are not saved yet.");
            ui.horizontal(|ui| {
                if ui.button("Discard and open").clicked() {
                    self.sheets.clear();
                    self.discard = None;
                    if let Some(workspace) = workspace {
                        self.open(ui.ctx(), workspace, request);
                    }
                }
                if ui.button("Keep editing").clicked() {
                    self.discard = None;
                }
            });
        }
        if self.name.is_empty() {
            ui.weak(
                "Choose something in the Workshop, or right-click a file and pick “Open as form”.",
            );
            return false;
        }
        ui.horizontal(|ui| {
            ui.strong(&self.name);
            let can_save = self.is_modified();
            if ui
                .add_enabled(can_save, eframe::egui::Button::new("Save values"))
                .clicked()
                && let Some(workspace) = workspace
            {
                match self.save(workspace) {
                    Ok(()) => saved = true,
                    Err(e) => shared.notices.push(e),
                }
            }
            let label = ui.label("Filter");
            ui.add(TextEdit::singleline(&mut self.filter).desired_width(180.0))
                .labelled_by(label.id);
        });
        if self.job.is_some() {
            ui.spinner();
        }
        if !self.error.is_empty() {
            ui.colored_label(BAD, &self.error);
        }
        let filter = self.filter.to_lowercase();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let single = self.sheets.len() == 1;
                for (i, sheet) in self.sheets.iter_mut().enumerate() {
                    let row = sheet.row;
                    let node = match (row, &mut sheet.byml.root) {
                        (Some(row), Node::Array(rows)) => &mut rows[row],
                        (_, root) => root,
                    };
                    if !contains(node, &sheet.title, &filter) {
                        continue;
                    }
                    let filter = if sheet.title.to_lowercase().contains(&filter) {
                        ""
                    } else {
                        &filter
                    };
                    CollapsingHeader::new(RichText::new(&sheet.title).strong())
                        .id_salt(i)
                        .default_open(i < 4 || single || !filter.is_empty())
                        .show(ui, |ui| sheet.changed |= children(ui, node, filter));
                }
            });
        saved
    }
}

fn contains(node: &Node, name: &str, filter: &str) -> bool {
    if filter.is_empty() || name.to_lowercase().contains(filter) {
        return true;
    }
    match node {
        Node::Map(items) => items.iter().any(|(k, v)| contains(v, k, filter)),
        Node::Array(items) => items.iter().any(|v| contains(v, "", filter)),
        Node::String(s) => s.to_lowercase().contains(filter),
        _ => false,
    }
}

fn children(ui: &mut Ui, node: &mut Node, filter: &str) -> bool {
    match node {
        Node::Map(items) => {
            let mut changed = false;
            for (name, value) in items {
                if contains(value, name, filter) {
                    let inner = if name.to_lowercase().contains(filter) {
                        ""
                    } else {
                        filter
                    };
                    changed |= entry(ui, name, value, inner);
                }
            }
            changed
        }
        Node::Array(items) => list(ui, items, filter),
        node => entry(ui, "Value", node, filter),
    }
}

/// Nur was sichtbar ist zeichnen, manche Tabellen haben tausende Zeilen
fn list(ui: &mut Ui, items: &mut Vec<Node>, filter: &str) -> bool {
    let mut changed = false;
    let (mut copy, mut remove) = (None, None);
    let shown: Vec<usize> = (0..items.len())
        .filter(|i| contains(&items[*i], "", filter))
        .collect();
    const MOST: usize = 300;
    for i in shown.iter().copied().take(MOST) {
        ui.push_id(i, |ui| {
            let title = format!("{} {}", i + 1, summary(&items[i]));
            ui.horizontal_top(|ui| {
                if ui
                    .small_button("+")
                    .on_hover_text("Duplicate this entry")
                    .clicked()
                {
                    copy = Some(i);
                }
                if ui
                    .small_button("−")
                    .on_hover_text("Delete this entry")
                    .clicked()
                {
                    remove = Some(i);
                }
                ui.scope_builder(UiBuilder::new(), |ui| {
                    ui.vertical(|ui| changed |= entry(ui, &title, &mut items[i], filter));
                });
            });
        });
    }
    if shown.len() > MOST {
        ui.weak(format!(
            "{} more entries. Use the filter to see them.",
            shown.len() - MOST
        ));
    }
    if let Some(i) = copy {
        items.insert(i + 1, items[i].clone());
        changed = true;
    }
    if let Some(i) = remove {
        items.remove(i);
        changed = true;
    }
    changed
}

fn summary(node: &Node) -> String {
    let names = [
        "ResultActorName",
        "DropActorName",
        "__RowId",
        "Name",
        "ActorName",
        "Id",
    ];
    let found = names.iter().find_map(|n| node.get(n)?.text());
    let text = found.unwrap_or_default();
    text.trim_start_matches("Work/Actor/")
        .trim_end_matches(".engine__actor__ActorParam.gyml")
        .to_owned()
}

fn entry(ui: &mut Ui, name: &str, node: &mut Node, filter: &str) -> bool {
    if matches!(node, Node::Map(_) | Node::Array(_)) {
        if matches!(node, Node::Array(items) if items.is_empty()) {
            ui.weak(format!("{name}: empty list"));
            return false;
        }
        let small = matches!(node, Node::Map(items) if items.len() <= 4);
        let shown = CollapsingHeader::new(name)
            .default_open(small || !filter.is_empty())
            .show(ui, |ui| children(ui, node, filter));
        return shown.body_returned.unwrap_or(false);
    }
    ui.horizontal(|ui| {
        let label = ui.label(name);
        let response = match node {
            Node::Bool(v) => ui.checkbox(v, ""),
            Node::S32(v) => ui.add(DragValue::new(v)),
            Node::U32(v) => ui.add(DragValue::new(v)),
            Node::S64(v) => ui.add(DragValue::new(v)),
            Node::U64(v) => ui.add(DragValue::new(v)),
            Node::F32(bits) => {
                let mut value = f32::from_bits(*bits);
                let response = ui.add(DragValue::new(&mut value).speed(0.05));
                if response.changed() {
                    *bits = value.to_bits();
                }
                response
            }
            Node::F64(bits) => {
                let mut value = f64::from_bits(*bits);
                let response = ui.add(DragValue::new(&mut value).speed(0.05));
                if response.changed() {
                    *bits = value.to_bits();
                }
                response
            }
            Node::String(s) => ui.add(TextEdit::singleline(s).desired_width(420.0)),
            _ => ui.weak("only editable as text"),
        };
        response.labelled_by(label.id).changed()
    })
    .inner
}
