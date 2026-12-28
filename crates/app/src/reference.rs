//! Tabellen in der Doku: Offsets, Felder und die Actor-Suche
use std::{collections::HashMap, sync::Arc};

use eframe::egui::{
    Button, CollapsingHeader, Color32, ComboBox, Label, RichText, ScrollArea, TextEdit, Ui, vec2,
};
use formats::msbt::Msbt;
use project::{GamePath, Workspace, easy::VERSIONS};

use crate::{
    docs::{ACCENT, Action, card_frame},
    jobs::Job,
    shared::{BAD, GOOD, WARNING},
};

const OFFSETS: &str = include_str!("../docs/offsets.tsv");
const FIELDS: &str = include_str!("../docs/fields.tsv");

struct Offset {
    group: &'static str,
    name: &'static str,
    kind: &'static str,
    /// Je Spielversion, leer wenn unbekannt
    at: [&'static str; VERSIONS.len()],
    sure: [&'static str; VERSIONS.len()],
    call: &'static str,
    about: &'static str,
}

struct Field {
    thing: &'static str,
    name: &'static str,
    at: [&'static str; VERSIONS.len()],
    kind: &'static str,
    about: &'static str,
}

struct ActorRow {
    id: String,
    name: String,
    lower: String,
}

fn offsets() -> Vec<Offset> {
    let rows = OFFSETS.lines().filter_map(|line| {
        let cells: Vec<&str> = line.split('\t').collect();
        let (&[group, name, kind], rest) = cells.split_first_chunk()?;
        let (&at, rest) = rest.split_first_chunk()?;
        let (&sure, rest) = rest.split_first_chunk()?;
        let &[call, about] = rest else {
            return None;
        };
        Some(Offset {
            group,
            name,
            kind,
            at,
            sure,
            call,
            about,
        })
    });
    rows.collect()
}

fn fields() -> Vec<Field> {
    let rows = FIELDS.lines().filter_map(|line| {
        let cells: Vec<&str> = line.split('\t').collect();
        let (&[thing, name], rest) = cells.split_first_chunk()?;
        let (&at, rest) = rest.split_first_chunk()?;
        let &[kind, about] = rest else {
            return None;
        };
        Some(Field {
            thing,
            name,
            at,
            kind,
            about,
        })
    });
    rows.collect()
}

fn hits(query: &str, texts: &[&str]) -> bool {
    let all = texts.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| all.contains(w))
}

/// Alle Actors mit eigenem Pack, dazu der englische Name aus den Spieltexten
fn read_actors(workspace: &Workspace) -> Result<Vec<ActorRow>, String> {
    let texts = workspace.list("Mals")?;
    let english = |start: &str| {
        let mut files = texts.iter().map(|e| &e.path);
        files.find(|p| p.name().starts_with(start)).cloned()
    };
    let mut names: HashMap<String, String> = HashMap::new();
    if let Some(archive) = english("USen").or_else(|| english("EUen")) {
        for path in workspace.list_archive(&archive)? {
            if !path.0.contains("ActorMsg/") {
                continue;
            }
            let texts = Msbt::parse(&workspace.read(&path)?).map_err(|e| e.to_string())?;
            for message in texts.messages {
                if let Some(id) = message.label.strip_suffix("_Name") {
                    let name = message.text.split("{{").next().unwrap_or_default();
                    names
                        .entry(id.to_owned())
                        .or_insert_with(|| name.trim().to_owned());
                }
            }
        }
    }
    let packs = workspace.list("Pack/Actor")?;
    let rows = packs.iter().filter_map(|entry| {
        let id = entry.path.name().strip_suffix(".pack.zs")?.to_owned();
        let name = names.get(&id).cloned().unwrap_or_default();
        let lower = format!("{id} {name}").to_lowercase();
        Some(ActorRow { id, name, lower })
    });
    let mut rows: Vec<ActorRow> = rows.collect();
    // was einen richtigen namen hat zuerst
    rows.sort_by(|a, b| (a.name.is_empty(), &a.id).cmp(&(b.name.is_empty(), &b.id)));
    Ok(rows)
}

type Actors = Result<Vec<ActorRow>, String>;

#[derive(Default)]
pub struct Reference {
    offsets: Vec<Offset>,
    fields: Vec<Field>,
    version: usize,
    query: String,
    group: &'static str,
    actor_query: String,
    actors: Option<Actors>,
    /// Wovon die Liste stammt, bei anderer Spielversion wird neu gelesen
    source: Option<Arc<Workspace>>,
    job: Option<Job<Actors>>,
}

fn copy_button(ui: &mut Ui, text: &str) {
    let label = RichText::new(text).monospace().color(Color32::WHITE);
    let button = Button::new(label).min_size(vec2(96.0, 0.0));
    if ui.add(button).on_hover_text("Click to copy").clicked() {
        ui.copy_text(text.to_owned());
    }
}

fn sure(kind: &str) -> (Color32, &'static str) {
    match kind {
        "used" => (GOOD, "used: works in a mod we have played"),
        "read" => (
            ACCENT,
            "read: checked in the game's code, not tried in a mod",
        ),
        _ => (WARNING, "not sure: a good guess"),
    }
}

impl Reference {
    pub const NAMES: &[&str] = &["offsets", "fields", "actors"];

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        name: &str,
        workspace: Option<&Arc<Workspace>>,
    ) -> Option<Action> {
        match name {
            "offsets" => self.offsets_ui(ui),
            "fields" => {
                self.fields_ui(ui);
                None
            }
            _ => self.actors_ui(ui, workspace),
        }
    }

    fn search_bar(&mut self, ui: &mut Ui, hint: &str) {
        ui.horizontal(|ui| {
            let search = TextEdit::singleline(&mut self.query);
            ui.add(search.desired_width(260.0).hint_text(hint));
            ui.label("Game version");
            for (i, version) in VERSIONS.iter().enumerate() {
                ui.selectable_value(&mut self.version, i, *version);
            }
        });
    }

    fn offsets_ui(&mut self, ui: &mut Ui) -> Option<Action> {
        if self.offsets.is_empty() {
            self.offsets = offsets();
        }
        self.search_bar(ui, "weather, bow, pause …");
        let mut groups: Vec<&str> = self.offsets.iter().map(|o| o.group).collect();
        groups.dedup();
        let shown = if self.group.is_empty() {
            "All topics"
        } else {
            self.group
        };
        ComboBox::from_id_salt("topic")
            .selected_text(shown)
            .width(260.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.group, "", "All topics");
                for group in groups {
                    ui.selectable_value(&mut self.group, group, group);
                }
            });
        ui.horizontal_wrapped(|ui| {
            for (kind, text) in [
                ("used", "used in a mod"),
                ("read", "read in the code"),
                ("unsure", "not sure"),
            ] {
                dot(ui, kind);
                ui.weak(text);
                ui.add_space(8.0);
            }
        });
        let v = self.version;
        ui.weak("Your mod can run on all of these versions. \"Copy as code\" in the details gives you one line with every address.");
        let mut action = None;
        let mut last = "";
        let mut count = 0;
        for o in &self.offsets {
            let fits = self.group.is_empty() || self.group == o.group;
            let texts = [o.group, o.name, o.about, o.call, o.at[v]];
            if !fits || o.at[v].is_empty() || !hits(&self.query, &texts) {
                continue;
            }
            count += 1;
            if last != o.group {
                last = o.group;
                ui.add_space(12.0);
                ui.label(RichText::new(last).size(18.0).color(Color32::WHITE));
            }
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    dot(ui, o.sure[v]);
                    copy_button(ui, o.at[v]);
                    ui.label(RichText::new(o.name).monospace().size(14.0).color(ACCENT));
                });
                ui.add(Label::new(RichText::new(o.about).size(14.0)).wrap());
                CollapsingHeader::new("Details")
                    .id_salt(o.name)
                    .show(ui, |ui| {
                        if let Some(a) = o.details(ui, v) {
                            action = Some(a);
                        }
                    });
            });
        }
        if count == 0 {
            ui.weak("Nothing found. The Symbols tab knows many more names.");
            if ui.button("Open the Symbols tab").clicked() {
                action = Some(Action::Symbols);
            }
        }
        action
    }

    fn fields_ui(&mut self, ui: &mut Ui) {
        if self.fields.is_empty() {
            self.fields = fields();
        }
        self.search_bar(ui, "hearts, position, clock …");
        let v = self.version;
        if v > 0 {
            ui.colored_label(WARNING, "Name, position, hearts, stamina, clock and camera were tried in every version. Most of the others were only read in the code, so test them before you trust them.");
        }
        let mut last = "";
        for f in &self.fields {
            if f.at[v].is_empty() || !hits(&self.query, &[f.thing, f.name, f.about, f.at[v]]) {
                continue;
            }
            if last != f.thing {
                last = f.thing;
                ui.add_space(12.0);
                ui.label(RichText::new(last).size(18.0).color(Color32::WHITE));
                if last == "Actor components" {
                    ui.weak("Counted from the start of the component list. It's the number of the component times 8.");
                }
            }
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    copy_button(ui, f.at[v]);
                    ui.label(RichText::new(f.name).size(15.0).color(ACCENT));
                    ui.weak(RichText::new(f.kind).monospace());
                });
                ui.add(Label::new(RichText::new(f.about).size(14.0)).wrap());
            });
        }
        if last.is_empty() {
            ui.weak("Nothing found.");
        }
    }

    fn actors_ui(&mut self, ui: &mut Ui, workspace: Option<&Arc<Workspace>>) -> Option<Action> {
        let Some(workspace) = workspace else {
            ui.weak("No game version is set up yet, so there are no files to read.");
            let clicked = ui.button("Open the settings").clicked();
            return clicked.then_some(Action::Settings);
        };
        let same = |s: &Arc<Workspace>| Arc::ptr_eq(s, workspace);
        if !self.source.as_ref().is_some_and(same) {
            self.source = Some(workspace.clone());
            self.actors = None;
            let workspace = workspace.clone();
            self.job = Some(Job::start(ui.ctx(), move |_| read_actors(&workspace)));
        }
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            let crashed = |_| Err("Reading the names failed.".to_owned());
            self.actors = Some(result.unwrap_or_else(crashed));
        }
        let rows = match &self.actors {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading the names from your game files …");
                });
                return None;
            }
            Some(Err(e)) => {
                ui.colored_label(BAD, e);
                return None;
            }
            Some(Ok(rows)) => rows,
        };
        let search = TextEdit::singleline(&mut self.actor_query);
        ui.add(
            search
                .desired_width(320.0)
                .hint_text("Lynel, Kokko, Sword …"),
        );
        let query = self.actor_query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let fits = |r: &&ActorRow| words.iter().all(|w| r.lower.contains(w));
        let found: Vec<&ActorRow> = rows.iter().filter(fits).collect();
        ui.weak(format!("{} of {} actors", found.len(), rows.len()));
        let mut action = None;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt("actors")
                .auto_shrink([false, false])
                .max_height(460.0)
                .show_rows(ui, 24.0, found.len(), |ui, range| {
                    for row in &found[range] {
                        ui.horizontal(|ui| {
                            ui.set_height(24.0);
                            if ui
                                .small_button("Name")
                                .on_hover_text("Copy the name")
                                .clicked()
                            {
                                ui.copy_text(row.id.clone());
                            }
                            let code = ui.small_button("Code");
                            if code.on_hover_text("Copy a line that spawns it").clicked() {
                                let line = format!("game::RequestSpawn(\"{}\", pos, rot);", row.id);
                                ui.copy_text(line);
                            }
                            let files = ui.small_button("Files");
                            if files.on_hover_text("Show its game files").clicked() {
                                let path = GamePath(format!("Pack/Actor/{}.pack.zs", row.id));
                                action = Some(Action::Files(path.0));
                            }
                            ui.label(RichText::new(&row.id).monospace().color(ACCENT));
                            ui.label(&row.name);
                        });
                    }
                });
        });
        action
    }
}

impl Offset {
    fn details(&self, ui: &mut Ui, v: usize) -> Option<Action> {
        let mut action = None;
        ui.label(match self.kind {
            "function" => "A function. You can call it or hook it.",
            "data" => "Data, not a function. Read it, don't call it.",
            "inside" => "A spot in the middle of a function, only for inline hooks.",
            _ => "An AI node. The game calls it with a node, best used with a hook.",
        });
        ui.add(Label::new(RichText::new(self.call).monospace()).wrap());
        let (color, text) = sure(self.sure[v]);
        ui.colored_label(color, text);
        for (i, version) in VERSIONS.iter().enumerate() {
            let at = if self.at[i].is_empty() {
                "unknown"
            } else {
                self.at[i]
            };
            ui.monospace(format!("{version}  {at}"));
        }
        let offset = u32::from_str_radix(self.at[v].trim_start_matches("0x"), 16).ok()?;
        ui.horizontal(|ui| {
            if ui.small_button("Copy as code").clicked() {
                let all = self.at.join(", ");
                ui.copy_text(format!("constexpr totk::ByVersion {}{{{all}}};", self.name));
            }
            if self.kind == "data" {
                return;
            }
            let version = VERSIONS[v].to_owned();
            if ui.small_button("Show the game's code").clicked() {
                action = Some(Action::Code(version.clone(), offset));
            }
            if ui.small_button("Create hook").clicked() {
                action = Some(Action::Hook(version, offset));
            }
        });
        action
    }
}

fn dot(ui: &mut Ui, kind: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(12.0, 16.0), eframe::egui::Sense::hover());
    let (color, text) = sure(kind);
    ui.painter().circle_filled(rect.center(), 4.5, color);
    response.on_hover_text(text);
}

/// Für die Suche in der Seitenleiste
pub fn table_text(name: &str) -> &'static str {
    match name {
        "offsets" => OFFSETS,
        "fields" => FIELDS,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_complete() {
        assert_eq!(offsets().len(), OFFSETS.lines().count());
        assert_eq!(fields().len(), FIELDS.lines().count());
        let mut names: Vec<&str> = offsets().iter().map(|o| o.name).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
        for o in offsets() {
            let kinds = ["function", "data", "inside", "node"];
            assert!(kinds.contains(&o.kind), "{}", o.name);
            for (at, sure) in o.at.iter().zip(o.sure) {
                assert_eq!(at.is_empty(), sure.is_empty(), "{}", o.name);
                assert!(at.is_empty() || at.len() == 10, "{}", o.name);
            }
        }
        for f in fields() {
            let hex = |t: &str| u32::from_str_radix(t.trim_start_matches("0x"), 16).is_ok();
            assert!(f.at.iter().all(|t| t.is_empty() || hex(t)), "{}", f.name);
        }
    }

    /// In der Vorlage stehen dieselben Zahlen, sonst hat sich jemand vertippt.
    #[test]
    fn numbers_match_the_template() {
        let text = include_str!("../../../template/code/source/program/totk.hpp");
        let mut count = 0;
        for o in offsets() {
            let start = format!("constexpr ByVersion {} ", o.name);
            let line = text.lines().find(|l| l.trim().starts_with(&start));
            if let Some(line) = line {
                assert!(o.at.iter().all(|a| line.contains(a)), "{line}");
                count += 1;
            }
        }
        assert!(count > 30, "{count}");
    }

    #[test]
    fn actors_have_english_names() {
        let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
            eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
            return;
        };
        let romfs = std::path::Path::new(&root).join("Dump_1.0.0/romfs");
        let rows = read_actors(&Workspace::open(&romfs, None).unwrap()).unwrap();
        let name = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.name.as_str());
        assert_eq!(name("Enemy_Lynel_Junior"), Some("Lynel"));
        assert_eq!(name("Item_Fruit_A"), Some("Apple"));
        assert!(rows.len() > 10_000);
    }
}
