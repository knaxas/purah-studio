use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use build::Severity;
use eframe::egui::{
    ComboBox, Context, Label, RichText, ScrollArea, Sense, TextEdit, TextStyle, Ui,
};
use formats::{edit::Codec, sarc::Sarc, zs};
use memchr::memmem;
pub use project::is_archive;
use project::{GamePath, Mod, Workspace, index};

use crate::{
    document::Source,
    jobs::Job,
    shared::{BAD, GOOD, Shared, WARNING},
    tree::{Item, Tree},
};

/// Was ein Bereich gern hätte, gemacht wird es erst nach dem Zeichnen
#[derive(Clone, Debug)]
pub enum Command {
    Open(Source, Option<(usize, usize)>),
    /// Öffnen und offen lassen
    Pin(Source),
    OpenWith(Source, PathBuf),
    Extract(GamePath),
    Replace(GamePath),
    AddFile(GamePath),
    Remove(GamePath),
    Reset(GamePath),
    Compare(GamePath),
    Form(GamePath),
    Map(GamePath),
    NewActor(String),
    Duplicate(GamePath),
    ShowHex(GamePath),
    SwitchGame(usize),
    NewFile(PathBuf),
    Rename(PathBuf),
    Reveal(PathBuf),
    /// Dekompilierter Code zu Version und Offset
    Code(String, u32),
    NewHook(String, u32),
    NewEasyMod,
    /// Bauen und kopieren wie F5
    Build,
    ReplaceOffsets(u64, Vec<(u32, u32)>),
}

/// Zwischenstand: der Hintergrund schreibt rein, die Oberfläche zeigt ihn an
pub type Live<T> = Arc<Mutex<Vec<T>>>;

pub fn clickable(ui: &mut Ui, text: RichText) -> bool {
    ui.add(
        Label::new(text)
            .selectable(false)
            .extend()
            .sense(Sense::click()),
    )
    .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
    .clicked()
}

#[derive(Default)]
pub struct ProjectFiles {
    pub tree: Tree,
}

impl ProjectFiles {
    pub fn ui(&mut self, ui: &mut Ui, project: Option<&Mod>, commands: &mut Vec<Command>) {
        let Some(project) = project else {
            ui.weak("No mod open.");
            return;
        };
        ui.horizontal(|ui| {
            ui.strong(&project.name);
            if ui.small_button("Reload").clicked() {
                self.tree.refresh();
            }
        });
        let root = &project.root;
        let load = |id: &str| {
            let entries = fs::read_dir(root.join(id)).map_err(|e| e.to_string())?;
            let mut items: Vec<Item> = entries
                .flatten()
                .map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    Item {
                        id: if id.is_empty() {
                            name.clone()
                        } else {
                            format!("{id}/{name}")
                        },
                        is_container: e.path().is_dir(),
                        name,
                        color: None,
                    }
                })
                .filter(|i| !matches!(i.id.as_str(), ".git" | "code/build"))
                .collect();
            items.sort_by_key(|i| (!i.is_container, i.name.to_lowercase()));
            Ok(items)
        };
        let clicked = self.tree.ui(ui, load, |response, item| {
            let path = root.join(&item.id);
            response.context_menu(|ui| {
                let folder = if item.is_container {
                    path.clone()
                } else {
                    path.parent().unwrap_or(root).to_owned()
                };
                if !item.is_container && ui.button("Open and pin").clicked() {
                    commands.push(Command::Pin(Source::File(path.clone())));
                }
                if ui.button("New file …").clicked() {
                    commands.push(Command::NewFile(folder));
                }
                if ui.button("Rename …").clicked() {
                    commands.push(Command::Rename(path.clone()));
                }
                if ui.button("Show in Explorer").clicked() {
                    commands.push(Command::Reveal(path.clone()));
                }
            });
        });
        if let Some(item) = clicked {
            commands.push(Command::Open(Source::File(root.join(item.id)), None));
        }
    }
}

struct FileIndex {
    names: Vec<String>,
    lower: Vec<String>,
}

#[derive(Default)]
pub struct GameFiles {
    pub tree: Tree,
    /// Suchtreffer und geänderte Dateien, Archive lassen sich darin aufklappen
    found: Tree,
    index: Option<Arc<FileIndex>>,
    indexing: Option<Job<Result<FileIndex, String>>>,
    query: String,
    results: Vec<String>,
    /// Dateien, die es nur im Mod gibt, sonst findet man seine eigenen Sachen nicht
    own: Option<Vec<String>>,
    searched: String,
    pub search_time: Duration,
    only_changed: bool,
    changed: Vec<String>,
    message: String,
}

impl GameFiles {
    pub fn reset(&mut self) {
        *self = Self {
            query: std::mem::take(&mut self.query),
            ..Default::default()
        };
    }

    pub fn refresh(&mut self) {
        self.tree.refresh();
        self.found.refresh();
        self.changed.clear();
        self.own = None;
    }

    /// Zeigt ein Archiv aufgeklappt in den Suchtreffern.
    pub fn reveal(&mut self, path: &GamePath) {
        self.query = path.outer().to_owned();
        self.only_changed = false;
        self.found.expand(path.outer());
        self.found.expand(&path.0);
    }

    pub fn look_for(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.only_changed = false;
    }

    pub fn is_indexed(&self) -> bool {
        self.index.is_some()
    }

    pub fn search(&mut self, query: &str) -> Vec<String> {
        let Some(index) = &self.index else {
            return Vec::new();
        };
        let start = Instant::now();
        query.clone_into(&mut self.searched);
        self.found.refresh();
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(Into::into)
            .collect();
        let matches = |name: &str| words.iter().all(|w| name.contains(w.as_str()));
        let own = self.own.iter().flatten();
        let own = own.filter(|n| matches(&n.to_lowercase())).cloned();
        let found = index.lower.iter().zip(&index.names);
        let found = found.filter(|(n, _)| matches(n)).map(|(_, n)| n.clone());
        self.results = own.chain(found).take(20_000).collect();
        self.search_time = start.elapsed();
        self.results.clone()
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        workspace: Option<&Arc<Workspace>>,
        commands: &mut Vec<Command>,
    ) {
        let settings = &shared.settings;
        let current = settings.game().map_or("none", |g| g.version.as_str());
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("version")
                .selected_text(format!("Version {current}"))
                .show_ui(ui, |ui| {
                    for (i, game) in settings.games.iter().enumerate() {
                        let active = i == settings.active_game;
                        if ui.selectable_label(active, &game.version).clicked() {
                            commands.push(Command::SwitchGame(i));
                        }
                    }
                });
            if ui
                .checkbox(&mut self.only_changed, "Only changed")
                .changed()
            {
                self.found.refresh();
            }
        });
        let Some(workspace) = workspace else {
            ui.weak("No game version set up yet.");
            return;
        };
        self.update_index(ui.ctx(), workspace);
        let field = ui.add(
            TextEdit::singleline(&mut self.query)
                .desired_width(f32::INFINITY)
                .hint_text("Search files"),
        );
        if field.changed() {
            self.found.refresh();
        }
        if self.indexing.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Reading files …");
            });
        }
        if !self.message.is_empty() {
            ui.colored_label(BAD, &self.message);
        }
        if self.only_changed {
            self.update_changed(ui, workspace);
        } else if !self.query.trim().is_empty() {
            self.update_results(ui);
            if self.index.is_none() {
                return;
            }
        }
        let searching = self.only_changed || !self.query.trim().is_empty();
        let results = &self.results;
        let (changed, only_changed) = (&self.changed, self.only_changed);
        let query = self.query.to_lowercase();
        let load = |id: &str| {
            if searching && id.is_empty() {
                let row = |name: &String| Item {
                    id: name.clone(),
                    name: name.clone(),
                    is_container: is_archive(name),
                    color: workspace
                        .is_modified(&GamePath(name.clone()))
                        .then_some(GOOD),
                };
                if only_changed {
                    let fits = |n: &&String| n.to_lowercase().contains(&query);
                    return Ok(changed.iter().filter(fits).map(row).collect());
                }
                return Ok(results.iter().map(row).collect());
            }
            let is_file = is_archive(id) || id.contains("//");
            let entry = |path: GamePath, name: String, is_container, modified| Item {
                is_container,
                color: if modified { Some(GOOD) } else { None },
                id: path.0,
                name,
            };
            if is_file {
                let path = GamePath(id.to_owned());
                let modified = workspace.is_modified(&path);
                let files = workspace.list_archive(&path)?;
                return Ok(files
                    .into_iter()
                    .map(|p| {
                        let name = p.0.rsplit("//").next().unwrap_or_default().to_owned();
                        let nested = is_archive(&name);
                        entry(p, name, nested, modified)
                    })
                    .collect());
            }
            Ok(workspace
                .list(id)?
                .into_iter()
                .map(|e| {
                    let name = e.path.name().to_owned();
                    let container = e.is_container || is_archive(&name);
                    entry(e.path, name, container, e.modified)
                })
                .collect())
        };
        let tree = if searching {
            &mut self.found
        } else {
            &mut self.tree
        };
        let shown = ui.push_id(searching, |ui| {
            tree.ui(ui, load, |response, item| {
                let path = GamePath(item.id.clone());
                let is_folder = item.is_container && !is_archive(&item.id);
                if !is_folder && !item.id.is_empty() {
                    response.context_menu(|ui| {
                        game_menu(ui, &path, item.color.is_some(), settings, commands);
                    });
                }
            })
        });
        if let Some(item) = shown.inner {
            commands.push(Command::Open(Source::Game(GamePath(item.id)), None));
        }
    }

    pub fn update_index(&mut self, ctx: &Context, workspace: &Arc<Workspace>) {
        if self.index.is_none() && self.indexing.is_none() && self.message.is_empty() {
            let dump = workspace.dump.clone();
            self.indexing = Some(Job::start(ctx, move |_| {
                let names = index(&dump).map_err(|e| e.to_string())?;
                let lower = names.iter().map(|n| n.to_lowercase()).collect();
                Ok(FileIndex { names, lower })
            }));
        }
        if let Some(result) = self.indexing.as_ref().and_then(Job::poll) {
            self.indexing = None;
            match result {
                Ok(Ok(index)) => self.index = Some(Arc::new(index)),
                Ok(Err(e)) => self.message = e,
                Err(_) => self.message = "Reading the files crashed.".into(),
            }
            self.own = None;
        }
        if self.own.is_none()
            && let Some(known) = &self.index
        {
            let mut own = workspace
                .overlay
                .as_ref()
                .and_then(|o| index(o).ok())
                .unwrap_or_default();
            own.retain(|n| known.names.binary_search(n).is_err());
            self.own = Some(own);
            self.searched.clear();
        }
    }

    fn update_results(&mut self, ui: &mut Ui) {
        if self.searched != self.query && self.index.is_some() {
            let query = self.query.clone();
            self.search(&query);
        }
        if self.index.is_some() {
            ui.weak(format!(
                "{} matches in {:.0} ms",
                self.results.len(),
                self.search_time.as_secs_f64() * 1000.0
            ));
        }
    }

    fn update_changed(&mut self, ui: &mut Ui, workspace: &Workspace) {
        if self.changed.is_empty()
            && let Some(overlay) = &workspace.overlay
        {
            self.changed = index(overlay).unwrap_or_default();
        }
        if self.changed.is_empty() {
            ui.weak("The mod does not change any game files.");
        }
    }
}

fn game_menu(
    ui: &mut Ui,
    path: &GamePath,
    modified: bool,
    settings: &project::Settings,
    commands: &mut Vec<Command>,
) {
    if ui.button("Open").clicked() {
        commands.push(Command::Open(Source::Game(path.clone()), None));
    }
    if !is_archive(&path.0) && ui.button("Open and pin").clicked() {
        commands.push(Command::Pin(Source::Game(path.clone())));
    }
    if ui.button("Open in hex editor").clicked() {
        commands.push(Command::ShowHex(path.clone()));
    }
    let name = path.name().trim_end_matches(".zs").to_lowercase();
    if (name.ends_with(".byml") || name.ends_with(".bgyml")) && ui.button("Open as form").clicked()
    {
        commands.push(Command::Form(path.clone()));
    }
    if name.ends_with(".bcett.byml") && ui.button("Open on the map").clicked() {
        commands.push(Command::Map(path.clone()));
    }
    let fits = |p: &&project::Program| {
        p.extensions
            .iter()
            .any(|e| name.ends_with(&format!(".{e}")))
    };
    for program in settings.programs.iter().filter(fits) {
        if ui.button(format!("Open with {}", program.name)).clicked() {
            let source = Source::Game(path.clone());
            commands.push(Command::OpenWith(source, program.path.clone()));
        }
    }
    ui.separator();
    let actor = path.0.strip_prefix("Pack/Actor/");
    if let Some(actor) = actor.and_then(|a| a.strip_suffix(".pack.zs"))
        && ui.button("New actor from this …").clicked()
    {
        commands.push(Command::NewActor(actor.to_owned()));
    }
    if ui.button("Duplicate …").clicked() {
        commands.push(Command::Duplicate(path.clone()));
    }
    if ui.button("Save unpacked …").clicked() {
        commands.push(Command::Extract(path.clone()));
    }
    if ui.button("Replace with file …").clicked() {
        commands.push(Command::Replace(path.clone()));
    }
    if is_archive(&path.0) && ui.button("Add file to archive …").clicked() {
        commands.push(Command::AddFile(path.clone()));
    }
    if path.0.contains("//") && ui.button("Delete from archive").clicked() {
        commands.push(Command::Remove(path.clone()));
    }
    if modified {
        ui.separator();
        if ui.button("Compare with original").clicked() {
            commands.push(Command::Compare(path.clone()));
        }
        let text = format!("Reset {} …", path.name());
        if ui.button(text).clicked() {
            commands.push(Command::Reset(path.clone()));
        }
    }
}

struct Hit {
    source: Source,
    line: usize,
    text: String,
}

/// Suche im ganzen Mod oder im Inhalt aller BYML-Dateien des Spiels
#[derive(Default)]
pub struct Search {
    pub query: String,
    filter: String,
    in_game: bool,
    pub focus: bool,
    hits: Live<Hit>,
    progress: Arc<(AtomicUsize, AtomicUsize)>,
    job: Option<Job<()>>,
}

const MAX_HITS: usize = 2000;

impl Search {
    fn start(&mut self, ui: &Ui, project: Option<&Mod>, workspace: Option<&Arc<Workspace>>) {
        self.hits = Live::default();
        self.progress = Arc::default();
        let (hits, progress) = (self.hits.clone(), self.progress.clone());
        let query = self.query.clone();
        if self.in_game {
            let Some(workspace) = workspace.cloned() else {
                return;
            };
            let filter = self.filter.to_lowercase();
            self.job = Some(Job::start(ui.ctx(), move |control| {
                let mut names = index(&workspace.dump).unwrap_or_default();
                let own = workspace.overlay.as_ref().and_then(|o| index(o).ok());
                let known: BTreeSet<String> = names.iter().cloned().collect();
                names.extend(own.into_iter().flatten().filter(|n| !known.contains(n)));
                names.retain(|n| is_searchable(n) && n.to_lowercase().contains(&filter));
                progress.1.store(names.len(), Ordering::Relaxed);
                std::thread::scope(|s| {
                    for _ in 0..4 {
                        s.spawn(|| {
                            while !control.is_cancelled() {
                                let i = progress.0.fetch_add(1, Ordering::Relaxed);
                                let Some(name) = names.get(i) else { break };
                                if hits.lock().map_or(0, |h| h.len()) >= MAX_HITS {
                                    break;
                                }
                                let path = GamePath(name.clone());
                                if let Ok(data) = workspace.read(&path) {
                                    search_data(&workspace, &path, &data, &query, &hits);
                                }
                            }
                        });
                    }
                });
            }));
        } else if let Some(project) = project {
            let root = project.root.clone();
            self.job = Some(Job::start(ui.ctx(), move |control| {
                let names = index(&root).unwrap_or_default();
                let skip = [
                    ".git/",
                    "code/build/",
                    "dist/",
                    "ghidra/",
                    ".venv/",
                    "code/deploy/",
                ];
                let query = query.to_lowercase();
                for name in names
                    .iter()
                    .filter(|n| !skip.iter().any(|s| n.starts_with(s)))
                {
                    if control.is_cancelled() {
                        return;
                    }
                    let path = root.join(name);
                    let small = fs::metadata(&path).is_ok_and(|m| m.len() < 20_000_000);
                    let text = small.then(|| fs::read(&path).ok()).flatten();
                    if let Some(text) = text.and_then(|t| String::from_utf8(t).ok()) {
                        collect(&Source::File(path), &text, &query, &hits);
                    }
                }
            }));
        }
    }

    /// Zeigt die Fundstellen von clangd als Trefferliste.
    pub fn show_places(&mut self, name: &str, places: &[lsp::Location]) {
        self.job = None;
        self.in_game = false;
        self.query = name.to_owned();
        let mut texts: std::collections::HashMap<&Path, String> = Default::default();
        let hits = places.iter().map(|place| {
            let line = place.range.start.line;
            let text = texts
                .entry(&place.path)
                .or_insert_with(|| fs::read_to_string(&place.path).unwrap_or_default());
            Hit {
                source: Source::File(place.path.clone()),
                line,
                text: text.lines().nth(line).unwrap_or_default().trim().into(),
            }
        });
        self.hits = Arc::new(Mutex::new(hits.collect()));
    }

    pub fn poll(&mut self) {
        if self.job.as_ref().is_some_and(|j| j.poll().is_some()) {
            self.job = None;
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: Option<&Mod>,
        workspace: Option<&Arc<Workspace>>,
        commands: &mut Vec<Command>,
    ) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.in_game, false, "In the mod");
            ui.selectable_value(&mut self.in_game, true, "In game files");
        });
        let mut go = false;
        ui.horizontal(|ui| {
            let field = ui.add(TextEdit::singleline(&mut self.query).hint_text("Search text"));
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            go = field.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
            if self.job.is_some() {
                if ui.button("Cancel").clicked() {
                    self.job = None;
                }
            } else {
                go |= ui.button("Find").clicked();
            }
        });
        if self.in_game {
            ui.add(
                TextEdit::singleline(&mut self.filter)
                    .hint_text("Only files whose name contains this, e.g. Pack/Actor"),
            );
            ui.weak("Values, texts, AI, events and animations. Case-sensitive. Without a name filter this takes a few minutes.");
        }
        if go && !self.query.is_empty() {
            self.start(ui, project, workspace);
        }
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui.horizontal(|ui| {
                ui.spinner();
                let (done, all) = &*self.progress;
                let all = all.load(Ordering::Relaxed);
                if all > 0 {
                    ui.weak(format!(
                        "{} of {all} files",
                        done.load(Ordering::Relaxed).min(all)
                    ));
                }
            });
        }
        let Ok(hits) = self.hits.lock() else { return };
        ui.weak(if hits.len() >= MAX_HITS {
            format!("The first {} matches", hits.len())
        } else {
            format!("{} matches", hits.len())
        });
        let height = ui.text_style_height(&TextStyle::Body);
        ScrollArea::both().auto_shrink([false, false]).show_rows(
            ui,
            height,
            hits.len(),
            |ui, range| {
                for hit in &hits[range] {
                    let name = match &hit.source {
                        Source::File(path) => project
                            .and_then(|p| path.strip_prefix(&p.root).ok())
                            .unwrap_or(path)
                            .display()
                            .to_string(),
                        other => other.full(),
                    };
                    let text = format!("{name}:{}  {}", hit.line + 1, hit.text);
                    if clickable(ui, RichText::new(text)) {
                        let target = Some((hit.line, 0));
                        commands.push(Command::Open(hit.source.clone(), target));
                    }
                }
            },
        );
    }
}

fn collect(source: &Source, text: &str, query: &str, hits: &Live<Hit>) {
    for (line, content) in text.lines().enumerate() {
        let found = match source {
            Source::Game(_) => content.contains(query),
            _ => content.to_lowercase().contains(query),
        };
        if found && let Ok(mut hits) = hits.lock() {
            if hits.len() >= MAX_HITS {
                return;
            }
            hits.push(Hit {
                source: source.clone(),
                line,
                text: content.trim().chars().take(160).collect(),
            });
        }
    }
}

fn is_searchable(name: &str) -> bool {
    let plain = name.strip_suffix(".zs").unwrap_or(name);
    let kinds = [
        ".byml", ".bgyml", ".pack", ".sarc", ".msbt", ".ainb", ".asb", ".baev", ".bfevfl", ".genvb",
    ];
    kinds.iter().any(|k| plain.ends_with(k))
}

fn search_data(workspace: &Workspace, path: &GamePath, data: &[u8], query: &str, hits: &Live<Hit>) {
    // namen und texte stehen in den dateien am stück drin, also erst grob schauen und nur bei treffern parsen
    let contains = |data: &[u8]| {
        let name = query.split(": ").next().unwrap_or(query);
        if data.starts_with(b"MsgStdBn") {
            let little = data.get(8) == Some(&0xff);
            let wide = |c: u16| {
                if little {
                    c.to_le_bytes()
                } else {
                    c.to_be_bytes()
                }
            };
            let wanted: Vec<u8> = name.encode_utf16().flat_map(wide).collect();
            return memmem::find(data, &wanted).is_some()
                || memmem::find(data, name.as_bytes()).is_some();
        }
        memmem::find(data, name.as_bytes()).is_some()
    };
    if data.starts_with(b"SARC") {
        let Ok(sarc) = Sarc::parse(data) else { return };
        for file in sarc.files {
            let inner = path.join(&file.name);
            if zs::is_compressed(&file.data) {
                if let Ok(data) = workspace.dictionaries.decompress(&file.data) {
                    search_data(workspace, &inner, &data, query, hits);
                }
            } else {
                search_data(workspace, &inner, &file.data, query, hits);
            }
        }
    } else if contains(data)
        && let Some(Ok((_, text))) = Codec::open(data)
    {
        collect(&Source::Game(path.clone()), &text, query, hits);
    }
}

#[derive(Default)]
pub struct Output {
    pub lines: Live<build::Line>,
    pub job: Option<Job<Result<(), String>>>,
    pub result: Option<Result<(), String>>,
    started: Option<Instant>,
    took: Duration,
}

impl Output {
    pub fn start(&mut self, job: Job<Result<(), String>>, lines: Live<build::Line>) {
        self.lines = lines;
        self.job = Some(job);
        self.result = None;
        self.started = Some(Instant::now());
    }

    /// Genau einmal `true`, wenn gerade was fertig gebaut wurde
    pub fn poll(&mut self) -> bool {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.job = None;
        self.took = self.started.map_or(Duration::ZERO, |s| s.elapsed());
        self.result = Some(result.unwrap_or(Err("The build crashed.".into())));
        true
    }

    pub fn first_error(&self) -> Option<build::Diagnostic> {
        let lines = self.lines.lock().ok()?;
        let mut found = lines.iter().filter_map(|l| l.diagnostic.as_ref());
        found.find(|d| d.severity == Severity::Error).cloned()
    }

    pub fn ui(&mut self, ui: &mut Ui, commands: &mut Vec<Command>) {
        ui.horizontal(|ui| match (&self.job, &self.result) {
            (Some(job), _) => {
                ui.ctx().request_repaint_after(Duration::from_millis(60));
                ui.spinner();
                ui.label("Building …");
                if ui.button("Cancel").clicked() {
                    job.control.cancel();
                }
            }
            (None, Some(Ok(()))) => {
                ui.colored_label(GOOD, format!("Done in {:.1} s", self.took.as_secs_f32()));
            }
            (None, Some(Err(e))) => _ = ui.colored_label(BAD, e),
            (None, None) => _ = ui.weak("F5 builds and copies the mod, Ctrl+Shift+B only builds."),
        });
        let Ok(lines) = self.lines.lock() else { return };
        // die wichtigen zeilen oben anpinnen, make schreibt danach noch ne menge müll
        let errors = lines.iter().filter_map(|l| l.diagnostic.as_ref());
        let errors = errors.filter(|d| d.severity == Severity::Error);
        for d in errors.take(5) {
            let name = d.file.file_name().unwrap_or_default().to_string_lossy();
            let text = format!("{name}, line {}: {}", d.line, d.message);
            if clickable(ui, RichText::new(text).color(BAD).underline()) {
                commands.push(jump(d));
            }
        }
        let height = ui.text_style_height(&TextStyle::Monospace);
        ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_rows(ui, height, lines.len(), |ui, range| {
                for line in &lines[range] {
                    let text = RichText::new(&line.text).monospace();
                    match &line.diagnostic {
                        None => _ = ui.add(Label::new(text).extend()),
                        Some(d) => {
                            let color = match d.severity {
                                Severity::Error => BAD,
                                Severity::Warning => WARNING,
                                Severity::Note => ui.visuals().text_color(),
                            };
                            if clickable(ui, text.color(color).underline()) {
                                commands.push(jump(d));
                            }
                        }
                    }
                }
            });
    }
}

pub fn jump(d: &build::Diagnostic) -> Command {
    let target = (d.line.saturating_sub(1), d.column.saturating_sub(1));
    Command::Open(Source::File(d.file.clone()), Some(target))
}

pub fn reveal(path: &Path) {
    let _ = std::process::Command::new("explorer")
        .arg("/select,")
        .arg(path)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_search_reaches_into_packs() {
        let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
            eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
            return;
        };
        let romfs = Path::new(&root).join("Dump_1.2.1/romfs");
        let workspace = Workspace::open(&romfs, None).unwrap();
        let path = GamePath("Pack/Actor/Enemy_Bokoblin_Junior.pack.zs".into());
        let hits = Live::default();
        let data = workspace.read(&path).unwrap();
        search_data(&workspace, &path, &data, "MaxLife", &hits);
        let hits = hits.lock().unwrap();
        let hit = hits.iter().find(|h| h.text == "MaxLife: 25").unwrap();
        assert!(
            hit.source
                .full()
                .ends_with("Bokoblin_Junior.game__life__LifeParameters.bgyml"),
            "{}",
            hit.source.full()
        );
        assert_eq!(hit.line, 1);
    }

    #[test]
    fn content_search_finds_texts_and_logic() {
        let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
            eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
            return;
        };
        let romfs = Path::new(&root).join("Dump_1.0.0/romfs");
        let workspace = Workspace::open(&romfs, None).unwrap();
        for (file, query) in [
            ("Mals/USen.Product.100.sarc.zs", "New Game"),
            (
                "AI/Assassin_Senior.action.interuptlargedamage.module.ainb",
                "Assassin_Senior",
            ),
            (
                "Event/EventFlow/Access_KorokForestColosseum.bfevfl.zs",
                "Access_KorokForestColosseum",
            ),
        ] {
            assert!(is_searchable(file));
            let path = GamePath(file.into());
            let hits = Live::default();
            let data = workspace.read(&path).unwrap();
            search_data(&workspace, &path, &data, query, &hits);
            assert!(!hits.lock().unwrap().is_empty(), "{file}");
        }
    }
}
