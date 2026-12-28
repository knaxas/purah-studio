use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use build::{Options, Severity};
use eframe::egui::{
    Button, Context, Event, Id, Key, Modal, Modifiers, RichText, ScrollArea, TextEdit, Ui,
    WidgetText,
};
use egui_dock::{DockArea, DockState, NodeIndex, NodePath, TabViewer, tab_viewer::OnCloseResponse};
use formats::edit::Codec;
use project::easy::{HEADER, MAIN, Place, VERSIONS, insert_code};
use project::{GamePath, Mod, ModKind, Workspace, create_mod};

use symbols::{Hook, HookKind, Signature};

use crate::{
    code::{CodeHelp, Found, apply_edits},
    document::{Document, Loaded, Source, View, load},
    easy_page::Easy,
    editor::{Buffer, CodeEditor},
    forms::{Forms, Request},
    hex::HexView,
    jobs::Job,
    knowledge::Knowledge,
    live::Wish,
    map_view::MapView,
    panels::{Command, GameFiles, Live, Output, ProjectFiles, Search, is_archive, jump, reveal},
    recovery::{Draft, Recovery, Session},
    shared::{BAD, Shared, WARNING, title},
    testing::Testing,
    workshop::{Outcome, Workshop},
    world::WorldView,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Document(u64),
    Project,
    Easy,
    Workshop,
    Values,
    Map,
    World,
    Game,
    Search,
    Output,
    Symbols,
    Testing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Build { deploy: bool, clean: bool },
    CloseTab(u64),
    Quit,
}

enum Dialog {
    NewMod {
        name: String,
        parent: String,
        kind: ModKind,
        error: String,
    },
    GoTo(String),
    RenameSymbol(String, String),
    QuickOpen(String),
    NewFile(PathBuf, String, String),
    Rename(PathBuf, String, String),
    CloseTab(u64),
    Reset(GamePath),
    Duplicate(GamePath, String, String),
    NewHook(HookForm),
}

fn symbol_name(name: &str) -> bool {
    let word = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    word && name.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

struct HookForm {
    kind: HookKind,
    name: String,
    offset: String,
    version: String,
    error: String,
}

type Position = (usize, usize);

type Loading = (Source, Option<Position>, Job<Result<Loaded, String>>);

struct Saving {
    id: u64,
    revision: u64,
    job: Job<Result<Option<SystemTime>, String>>,
}

/// Datei, die gerade in einem fremden Programm offen ist
struct External {
    source: Source,
    copy: PathBuf,
    time: Option<SystemTime>,
}

pub struct Workbench {
    pub project: Option<Mod>,
    pub workspace: Option<Arc<Workspace>>,
    tried_dump: Option<PathBuf>,
    pub documents: HashMap<u64, Document>,
    /// Bleiben offen, weil bearbeitet. Alles andere macht der nächsten Datei Platz.
    kept: HashSet<u64>,
    pinned: HashSet<u64>,
    /// Werden angepinnt, sobald sie geladen sind
    pin_next: Vec<Source>,
    next_id: u64,
    pub active: Option<u64>,
    dock: DockState<Tab>,
    files: ProjectFiles,
    easy: Easy,
    /// Der nächste neue Mod kommt aus dem Easy Mode
    easy_mod: bool,
    pub game: GameFiles,
    pub search: Search,
    pub output: Output,
    pub knowledge: Knowledge,
    code: CodeHelp,
    pub testing: Testing,
    loading: Vec<Loading>,
    saving: Vec<Saving>,
    after_save: Option<After>,
    pub workshop: Workshop,
    forms: Forms,
    pub map: MapView,
    pub world: WorldView,
    outcome: Option<Outcome>,
    /// Offene Spieldateien neu laden
    stale: bool,
    pub quit_now: bool,
    pub needs_tools: bool,
    pub commands: Vec<Command>,
    dialog: Option<Dialog>,
    external: Vec<External>,
    recovery: Option<Recovery>,
    stored: Vec<(u64, u64)>,
    last_change: Instant,
    last_check: Instant,
    pub status: String,
}

fn start_layout() -> DockState<Tab> {
    let mut dock = DockState::new(Vec::new());
    let tree = dock.main_surface_mut();
    tree.push_to_first_leaf(Tab::Output);
    tree.push_to_first_leaf(Tab::Symbols);
    tree.push_to_first_leaf(Tab::Testing);
    let [main, _] = tree.split_left(
        NodeIndex::root(),
        0.3,
        vec![
            Tab::Project,
            Tab::Easy,
            Tab::Workshop,
            Tab::Game,
            Tab::Search,
        ],
    );
    let _ = main;
    dock
}

pub fn pressed(ui: &Ui, modifiers: Modifiers, key: Key) -> bool {
    ui.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|e| {
            !matches!(e, Event::Key { key: k, pressed: true, modifiers: m, .. }
                if *k == key
                    && (m.ctrl, m.shift, m.alt) == (modifiers.ctrl, modifiers.shift, modifiers.alt))
        });
        i.events.len() != before
    })
}

impl Workbench {
    pub fn new(ctx: &Context, shared: &mut Shared) -> Self {
        let (recovery, sessions) = Recovery::open(&shared.folders.data);
        let mut bench = Self {
            project: None,
            workspace: None,
            tried_dump: None,
            documents: HashMap::new(),
            kept: HashSet::new(),
            pinned: HashSet::new(),
            pin_next: Vec::new(),
            next_id: 1,
            active: None,
            dock: start_layout(),
            files: ProjectFiles::default(),
            easy: Easy::default(),
            easy_mod: false,
            game: GameFiles::default(),
            search: Search::default(),
            output: Output::default(),
            knowledge: Knowledge::default(),
            code: CodeHelp::default(),
            testing: Testing::default(),
            loading: Vec::new(),
            saving: Vec::new(),
            after_save: None,
            workshop: Workshop::default(),
            forms: Forms::default(),
            map: MapView::default(),
            world: WorldView::default(),
            outcome: None,
            stale: false,
            quit_now: false,
            needs_tools: false,
            commands: Vec::new(),
            dialog: None,
            external: Vec::new(),
            recovery,
            stored: Vec::new(),
            last_change: Instant::now(),
            last_check: Instant::now(),
            status: String::new(),
        };
        bench.open_workspace(shared);
        for session in sessions {
            bench.restore(ctx, shared, session);
        }
        bench.store_drafts();
        bench
    }

    fn restore(&mut self, ctx: &Context, shared: &mut Shared, session: Session) {
        if let Some(project) = &session.project {
            self.open_project(shared, project);
        }
        for draft in session.drafts {
            let source = match (draft.file, draft.game) {
                (Some(path), _) => Source::File(path),
                (_, Some(path)) => Source::Game(GamePath(path)),
                _ => continue,
            };
            let name = source.full();
            let id = match load(&source, self.workspace.as_ref()) {
                Ok(loaded) => {
                    let mut document = Document::new(ctx, source, loaded);
                    if let Some(bytes) = draft.bytes {
                        document.restore_bytes(bytes);
                    } else if let Some(editor) = document.editor_mut() {
                        let end = editor.buffer.rope().len_chars();
                        editor.buffer.replace(0..end, &draft.text);
                        editor.buffer.mark_unsaved();
                    }
                    self.add_document(document)
                }
                // die datei ist weg, der text soll trotzdem nicht verloren gehen
                Err(_) => {
                    let title = format!("Recovered: {name}");
                    let mut document = Document::note(ctx, &title, &draft.text);
                    if let Some(bytes) = draft.bytes {
                        document.restore_bytes(bytes);
                    }
                    self.add_document(document)
                }
            };
            self.active = Some(id);
            shared
                .notices
                .push(format!("{name}: Unsaved changes from last time are back."));
        }
    }

    pub fn finish(&mut self) {
        if let Some(recovery) = &mut self.recovery {
            recovery.finish();
        }
    }

    fn open_workspace(&mut self, shared: &mut Shared) {
        self.workspace = None;
        self.tried_dump = shared.settings.game().map(|g| g.romfs.clone());
        if let Some(game) = shared.settings.game().filter(|g| g.is_available()) {
            let overlay = self.project.as_ref().map(Mod::romfs);
            match Workspace::open(&game.romfs, overlay) {
                Ok(workspace) => self.workspace = Some(Arc::new(workspace)),
                Err(e) => shared.notices.push(e),
            }
        }
    }

    /// Wenn an den Einstellungen gedreht wurde, zum Beispiel andere Spielversion
    pub fn update_game(&mut self, shared: &mut Shared) {
        // klappts einmal nicht, bringt der nächste versuch im nächsten bild auch nix
        if shared.settings.game().map(|g| &g.romfs) != self.tried_dump.as_ref() {
            self.open_workspace(shared);
            self.game.reset();
        }
    }

    pub fn open_project(&mut self, shared: &mut Shared, root: &Path) -> bool {
        match Mod::open(root) {
            Ok(project) => {
                shared.settings.remember(root);
                shared.save();
                self.project = Some(project);
                self.files = ProjectFiles::default();
                self.easy = Easy::default();
                self.workshop.reset();
                self.forms = Forms::default();
                self.map.reset();
                self.game.refresh();
                self.open_workspace(shared);
                self.show(Tab::Project);
                true
            }
            Err(e) => {
                shared.notices.push(e);
                false
            }
        }
    }

    pub fn show_map(&mut self, ctx: &Context, path: &str) {
        if let Some(workspace) = self.workspace.clone() {
            self.map.open_file(ctx, &workspace, &GamePath(path.into()));
            self.show(Tab::Map);
        }
    }

    pub fn show(&mut self, tab: Tab) {
        let path = self.dock.find_tab(&tab).or_else(|| {
            // neue dokumente neben offene dokumente, sonst über die ausgabe
            let next_to = self.dock.iter_all_tabs().find_map(|(path, t)| {
                let same = matches!(
                    (t, tab),
                    (
                        Tab::Document(_) | Tab::Values | Tab::Map | Tab::World,
                        Tab::Document(_) | Tab::Values | Tab::Map | Tab::World
                    )
                );
                let side = |t: &Tab| {
                    matches!(
                        t,
                        Tab::Project | Tab::Easy | Tab::Workshop | Tab::Game | Tab::Search
                    )
                };
                let below = |t: &Tab| matches!(t, Tab::Output | Tab::Symbols | Tab::Testing);
                (same || side(t) && side(&tab) || below(t) && below(&tab)).then_some(path)
            });
            match next_to {
                Some(path) => self.dock.set_focused_node_and_surface(path.node_path()),
                None if matches!(tab, Tab::Document(_) | Tab::Map | Tab::World) => {
                    let output = self.dock.find_tab(&Tab::Output);
                    let node = output.map_or(NodeIndex::root(), |p| p.node);
                    let main = self.dock.main_surface_mut();
                    if output.is_some_and(|p| p.surface.is_main()) {
                        main.split_above(node, 0.72, vec![tab]);
                    } else {
                        main.split_right(NodeIndex::root(), 0.24, vec![tab]);
                    }
                    return self.dock.find_tab(&tab);
                }
                None => {}
            }
            self.dock.push_to_focused_leaf(tab);
            self.dock.find_tab(&tab)
        });
        if let Some(path) = path {
            let _ = self.dock.set_active_tab(path);
            self.dock.set_focused_node_and_surface(path.node_path());
        }
        if let Tab::Document(id) = tab {
            self.active = Some(id);
        }
    }

    pub fn add_document(&mut self, document: Document) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let is_note = |d: &Document| matches!(d.source, Source::Note(_));
        let note = is_note(&document);
        if let Some(i) = self.pin_next.iter().position(|s| *s == document.source) {
            self.pin_next.remove(i);
            self.pinned.insert(id);
        }
        self.documents.insert(id, document);
        self.show(Tab::Document(id));
        // ergebnislisten und dateien haben je ihren eigenen platz, sonst wär die liste nach einem klick weg
        let old = self.documents.iter().filter(|(other, d)| {
            let busy = d.is_busy() || self.saving.iter().any(|s| s.id == **other);
            **other != id && is_note(d) == note && !self.stays(**other) && !d.is_modified() && !busy
        });
        let old: Vec<u64> = old.map(|(other, _)| *other).collect();
        if !old.is_empty() {
            old.into_iter().for_each(|other| self.close(other));
            self.show(Tab::Document(id));
        }
        id
    }

    fn stays(&self, id: u64) -> bool {
        self.kept.contains(&id) || self.pinned.contains(&id)
    }

    fn pin(&mut self, ctx: &Context, source: Source) {
        let known = self.documents.iter().find(|(_, d)| d.source == source);
        match known.map(|(id, _)| *id) {
            Some(id) => _ = self.pinned.insert(id),
            None => self.pin_next.push(source.clone()),
        }
        self.open(ctx, source, None);
    }

    pub fn document(&self) -> Option<&Document> {
        self.documents.get(&self.active?)
    }

    pub fn document_mut(&mut self) -> Option<&mut Document> {
        self.documents.get_mut(&self.active?)
    }

    pub fn is_busy(&self) -> bool {
        !self.loading.is_empty()
            || !self.saving.is_empty()
            || self.output.job.is_some()
            || self.knowledge.is_busy()
            || self.testing.is_busy()
            || self.workshop.is_busy()
            || self.forms.is_busy()
            || self.map.is_busy()
            || self.code.is_starting()
            || self.documents.values().any(Document::is_busy)
    }

    pub fn is_saving(&self) -> bool {
        !self.saving.is_empty()
    }

    pub fn is_modified(&self) -> bool {
        self.documents.values().any(Document::is_modified)
            || self.forms.is_modified()
            || self.map.is_modified()
    }

    /// Liegt die Datei in einem Dump, wird sie als Spieldatei geöffnet statt direkt.
    fn resolve(&self, shared: &Shared, path: &Path) -> Source {
        let relative = |root: &Path| {
            let rest = path.strip_prefix(root).ok()?;
            let parts: Vec<_> = rest.iter().map(|p| p.to_string_lossy()).collect();
            Some(Source::Game(GamePath(parts.join("/"))))
        };
        let own = self.project.as_ref().map(Mod::romfs);
        if let Some(source) = own.as_deref().and_then(relative)
            && self.workspace.is_some()
        {
            return source;
        }
        let game = shared.settings.game().map(|g| g.romfs.as_path());
        let source = game.and_then(relative);
        source.unwrap_or_else(|| Source::File(path.to_owned()))
    }

    pub fn open_path(&mut self, ctx: &Context, shared: &mut Shared, path: &Path) {
        if path.is_dir() {
            self.open_project(shared, path);
            return;
        }
        let source = self.resolve(shared, path);
        self.open(ctx, source, None);
    }

    pub fn open(&mut self, ctx: &Context, source: Source, target: Option<Position>) {
        // archive sind ordner, als datei sieht man da nur hex
        if let Source::Game(path) = &source
            && is_archive(&path.0)
        {
            self.game.reveal(path);
            self.show(Tab::Game);
            return;
        }
        let known = self.documents.iter().find(|(_, d)| d.source == source);
        if let Some((id, _)) = known {
            let id = *id;
            self.show(Tab::Document(id));
            self.go_to(id, target);
            return;
        }
        if self.loading.iter().any(|(s, ..)| *s == source) {
            return;
        }
        let workspace = self.workspace.clone();
        let wanted = source.clone();
        let job = Job::start(ctx, move |_| load(&wanted, workspace.as_ref()));
        self.loading.push((source, target, job));
    }

    fn go_to(&mut self, id: u64, target: Option<Position>) {
        if let (Some((line, column)), Some(document)) = (target, self.documents.get_mut(&id))
            && let Some(editor) = document.editor_mut()
        {
            editor.go_to(line, column);
        }
    }

    pub fn save(&mut self, ctx: &Context, id: u64) {
        let Some(document) = self.documents.get_mut(&id) else {
            return;
        };
        if self.saving.iter().any(|s| s.id == id) || !document.is_modified() {
            return;
        }
        if document.changed_on_disk {
            document.error = Some("The file was changed outside the editor, see above.".into());
            self.after_save = None;
            return;
        }
        if let Some(reason) = &document.read_only {
            document.error = Some(reason.clone());
            self.after_save = None;
            return;
        }
        let work = document.save_work();
        let revision = work.revision;
        let workspace = self.workspace.clone();
        let job = Job::start(ctx, move |_| work.run(workspace.as_deref()));
        self.saving.push(Saving { id, revision, job });
    }

    pub fn save_all(&mut self, ctx: &Context, after: Option<After>) {
        self.after_save = after;
        if let Some(workspace) = &self.workspace
            && let Err(e) = self.forms.save(workspace)
        {
            self.status = e;
            self.after_save = None;
            return;
        }
        if self.map.is_modified() {
            if let Err(e) = self.map.save() {
                self.status = e;
                self.after_save = None;
                self.show(Tab::Map);
                return;
            }
            self.game.refresh();
        }
        let mut ids: Vec<u64> = self.documents.keys().copied().collect();
        ids.sort_unstable();
        // zwei dateien im selben archiv gleichzeitig speichern würde eine davon verlieren
        for id in ids {
            self.save(ctx, id);
            self.wait_for_archive(id);
        }
    }

    fn wait_for_archive(&mut self, id: u64) {
        let in_archive = |d: &Document| matches!(&d.source, Source::Game(p) if p.0.contains("//"));
        if self.documents.get(&id).is_some_and(in_archive) {
            while let Some(i) = self.saving.iter().position(|s| s.id == id) {
                match self.saving[i].job.poll() {
                    Some(result) => {
                        let saving = self.saving.swap_remove(i);
                        self.saved(&saving, result.unwrap_or(Err("Crashed".into())));
                    }
                    None => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        }
    }

    fn saved(&mut self, saving: &Saving, result: Result<Option<SystemTime>, String>) {
        let Some(document) = self.documents.get_mut(&saving.id) else {
            return;
        };
        match result {
            Ok(time) => {
                document.mark_saved(saving.revision);
                document.disk_time = time.or(document.disk_time);
                document.error = None;
                self.status = format!("{} saved", document.source.name());
                if matches!(document.source, Source::Game(_)) {
                    self.game.refresh();
                }
            }
            Err(e) => {
                document.error = Some(e);
                self.after_save = None;
                self.show(Tab::Document(saving.id));
            }
        }
    }

    pub fn build(&mut self, ctx: &Context, shared: &mut Shared, deploy: bool, clean: bool) {
        if self.project.is_none() {
            shared.notices.push("Open a mod first, then build.".into());
        } else if self.output.job.is_none() {
            let unsaved = self.unsaved_easy();
            if let Some(project) = &self.project
                && let Err(e) = self.easy.flush(project, unsaved)
            {
                shared.notices.push(e);
                return;
            }
            self.save_all(ctx, Some(After::Build { deploy, clean }));
        }
    }

    /// Ist noch offen und nicht gespeichert, und genau da will der Easy Mode reinschreiben
    fn unsaved_easy(&self) -> Option<&'static str> {
        let root = &self.project.as_ref()?.root;
        let is_open = |file: &str| {
            let source = Source::File(root.join(file));
            let mut all = self.documents.values();
            all.any(|d| d.source == source && d.is_modified())
        };
        [(HEADER, "easy.hpp"), (MAIN, "main.cpp")]
            .into_iter()
            .find(|(file, _)| is_open(file))
            .map(|(_, name)| name)
    }

    fn start_build(&mut self, ctx: &Context, shared: &mut Shared, deploy: bool, clean: bool) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        // der name kann sich gerade in der setting.hpp geändert haben
        let project = match Mod::open(&root) {
            Ok(project) => project,
            Err(e) => {
                shared.notices.push(e);
                return;
            }
        };
        self.project = Some(project.clone());
        if project.has_code() && !Path::new(r"C:\devkitPro\msys2\usr\bin\bash.exe").is_file() {
            shared
                .notices
                .push("Building needs devkitPro. You can install it here.".into());
            self.needs_tools = true;
            return;
        }
        let settings = &shared.settings;
        let options = Options {
            clean,
            ryujinx: deploy && settings.deploy_ryujinx,
            copy_to: if deploy && settings.deploy_eden {
                build::eden_mods().into_iter().collect()
            } else {
                Vec::new()
            },
        };
        let lines: Live<build::Line> = Live::default();
        if let (Some(game), Some(targets)) = (settings.game(), shared.targets(&root))
            && !targets.contains(&game.version)
            && let Ok(mut lines) = lines.lock()
        {
            let text = format!(
                "Careful: version {} is selected, but the mod is for {}.",
                game.version,
                targets.join(", ")
            );
            lines.push(build::Line {
                text,
                diagnostic: None,
            });
        }
        let (sink, workspace) = (lines.clone(), self.workspace.clone());
        let job = Job::start(ctx, move |control| {
            let emit = |line| {
                if let Ok(mut lines) = sink.lock() {
                    lines.push(line);
                }
            };
            build::build(&project, workspace.as_deref(), &options, control, emit)
                .map_err(|e| e.to_string())
        });
        self.output.start(job, lines);
        self.show(Tab::Output);
    }

    pub fn next_problem(&mut self) {
        let Ok(lines) = self.output.lines.lock() else {
            return;
        };
        let problems: Vec<_> = lines
            .iter()
            .filter_map(|l| l.diagnostic.as_ref())
            .filter(|d| d.severity != Severity::Note)
            .collect();
        let here = self.active.and_then(|id| {
            let document = self.documents.get(&id)?;
            let editor = document.editor()?;
            let (line, _) = editor.buffer.position(editor.buffer.selection().head);
            problems
                .iter()
                .position(|d| Source::File(d.file.clone()) == document.source && d.line == line + 1)
        });
        let next = here.map_or(0, |i| (i + 1) % problems.len());
        if let Some(d) = problems.get(next) {
            self.commands.push(jump(d));
        }
    }

    /// PNG oder WAV auf eine passende offene Datei gezogen
    pub fn drop_file(&mut self, ctx: &Context, path: &Path) -> bool {
        let is_model = Workshop::accepts(path) && self.project.is_some();
        if is_model && self.workshop.wants_model(ctx) {
            self.workshop.use_model(path);
            return true;
        }
        let used = self.drop_on_document(ctx, path);
        if !used && is_model {
            self.workshop.use_model(path);
            self.show(Tab::Workshop);
        }
        used || is_model
    }

    fn drop_on_document(&mut self, ctx: &Context, path: &Path) -> bool {
        match self.document_mut().map(|d| &mut d.view) {
            Some(View::Media(media)) => {
                let fits = media.accepts(path) && !media.read_only && !media.is_busy();
                if fits {
                    media.replace_shown(ctx, path.to_owned());
                }
                fits
            }
            Some(View::Model(model)) => {
                let fits = model.accepts(path) && !model.read_only && !model.is_busy();
                if fits {
                    model.import(ctx, path.to_owned());
                }
                fits
            }
            _ => false,
        }
    }

    fn store_drafts(&mut self) {
        let mut state: Vec<(u64, u64)> = self
            .documents
            .iter()
            .filter(|(_, d)| d.is_modified())
            .map(|(id, d)| (*id, d.revision()))
            .collect();
        state.sort_unstable();
        if state == self.stored {
            return;
        }
        let drafts = state.iter().filter_map(|(id, _)| {
            let document = &self.documents[id];
            let text = document.editor().map(|e| e.buffer.rope().to_string());
            let (file, game) = match &document.source {
                Source::File(path) => (Some(path.clone()), None),
                Source::Game(path) => (None, Some(path.0.clone())),
                Source::Note(_) => return None,
            };
            Some(Draft {
                file,
                game,
                text: text.unwrap_or_default(),
                bytes: document.bytes(),
            })
        });
        if let Some(recovery) = &self.recovery {
            recovery.store(Session {
                project: self.project.as_ref().map(|p| p.root.clone()),
                drafts: drafts.collect(),
            });
        }
        self.stored = state;
    }

    /// Einmal pro Bild: Hintergrund-Arbeit einsammeln
    pub fn update(&mut self, ctx: &Context, shared: &mut Shared) {
        let mut i = 0;
        while i < self.loading.len() {
            let Some(result) = self.loading[i].2.poll() else {
                i += 1;
                continue;
            };
            let (source, target, _) = self.loading.remove(i);
            let wanted = source.clone();
            match result.unwrap_or(Err("Something crashed while opening.".into())) {
                Ok(loaded) => {
                    let id = self.add_document(Document::new(ctx, source, loaded));
                    self.go_to(id, target);
                }
                Err(e) => {
                    self.pin_next.retain(|s| *s != wanted);
                    shared.notices.push(e);
                }
            }
        }
        let edited = self.documents.iter().filter(|(_, d)| d.is_modified());
        self.kept.extend(edited.map(|(id, _)| *id));
        while let Some((i, result)) = self
            .saving
            .iter()
            .enumerate()
            .find_map(|(i, s)| Some((i, s.job.poll()?)))
        {
            let saving = self.saving.swap_remove(i);
            let crashed = Err("Something crashed while saving.".into());
            self.saved(&saving, result.unwrap_or(crashed));
        }
        if self.saving.is_empty()
            && let Some(after) = self.after_save.take()
        {
            match after {
                After::Build { deploy, clean } => self.start_build(ctx, shared, deploy, clean),
                After::CloseTab(id) => self.close(id),
                After::Quit => self.quit_now = true,
            }
        }
        self.search.poll();
        if let Some(outcome) = self.workshop.poll().or(self.outcome.take()) {
            self.finish_outcome(ctx, outcome);
        }
        if std::mem::take(&mut self.stale) {
            let open: Vec<u64> = self
                .documents
                .iter()
                .filter(|(_, d)| matches!(d.source, Source::Game(_)) && !d.is_modified())
                .map(|(id, _)| *id)
                .collect();
            for id in open {
                self.reload(ctx, shared, id);
            }
        }
        self.knowledge.update(ctx, shared);
        self.testing.update(ctx, shared);
        let found = self.code.update(
            ctx,
            shared,
            self.project.as_ref(),
            &mut self.documents,
            &self.knowledge,
        );
        match found {
            Some(Found::Definition(places)) if places.len() == 1 => {
                let at = places[0].range.start;
                let source = Source::File(places[0].path.clone());
                self.commands
                    .push(Command::Open(source, Some((at.line, at.column))));
            }
            Some(Found::Definition(places) | Found::References(places)) if !places.is_empty() => {
                let name = self.word().unwrap_or_default();
                self.search.show_places(&name, &places);
                self.show(Tab::Search);
            }
            Some(Found::Edits(edits)) => self.apply_edits(edits),
            Some(Found::Failed(text)) => self.status = text,
            Some(_) => self.status = "Nothing found".into(),
            None => {}
        }
        if self.output.poll() {
            self.game.refresh();
            self.files.tree.refresh();
            if let Some(d) = self.output.first_error() {
                self.commands.push(jump(&d));
            }
        }
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_change = Instant::now();
            ctx.request_repaint_after(Duration::from_millis(1100));
        }
        if self.last_change.elapsed() > Duration::from_secs(1) {
            self.store_drafts();
        }
        if self.last_check.elapsed() > Duration::from_secs(1) {
            self.last_check = Instant::now();
            self.easy.refresh();
            for document in self.documents.values_mut() {
                document.check_disk();
            }
            let unchanged: Vec<u64> = self
                .documents
                .iter()
                .filter(|(_, d)| d.changed_on_disk && !d.is_modified())
                .map(|(id, _)| *id)
                .collect();
            for id in unchanged {
                self.reload(ctx, shared, id);
            }
        }
        for command in std::mem::take(&mut self.commands) {
            self.run(ctx, shared, command);
        }
    }

    fn reload(&mut self, ctx: &Context, shared: &mut Shared, id: u64) {
        let Some(old) = self.documents.get(&id) else {
            return;
        };
        let line = old.editor().map(|e| {
            let (line, column) = e.buffer.position(e.buffer.selection().head);
            (line, column)
        });
        match load(&old.source, self.workspace.as_ref()) {
            Ok(loaded) => {
                let document = Document::new(ctx, old.source.clone(), loaded);
                self.documents.insert(id, document);
                self.go_to(id, line);
            }
            Err(e) => shared.notices.push(e),
        }
    }

    pub fn close(&mut self, id: u64) {
        self.documents.remove(&id);
        self.kept.remove(&id);
        self.pinned.remove(&id);
        self.dock.retain_tabs(|t| *t != Tab::Document(id));
        if self.active == Some(id) {
            self.active = self.dock.iter_all_tabs().find_map(|(_, t)| match t {
                Tab::Document(id) => Some(*id),
                _ => None,
            });
        }
    }

    pub fn request_close(&mut self, id: u64) {
        if self.documents.get(&id).is_some_and(Document::is_modified) {
            self.dialog = Some(Dialog::CloseTab(id));
        } else {
            self.close(id);
        }
    }

    fn run(&mut self, ctx: &Context, shared: &mut Shared, command: Command) {
        let workspace = self.workspace.clone();
        let result = match command {
            Command::Open(Source::File(path), target) => {
                let source = self.resolve(shared, &path);
                self.open(ctx, source, target);
                Ok(())
            }
            Command::Open(source, target) => {
                self.open(ctx, source, target);
                Ok(())
            }
            Command::Pin(source) => {
                let source = match source {
                    Source::File(path) => self.resolve(shared, &path),
                    other => other,
                };
                self.pin(ctx, source);
                Ok(())
            }
            Command::ShowHex(path) => workspace
                .ok_or_else(|| "No game version is set up.".to_owned())
                .and_then(|w| Ok((w.read(&path)?, w.overlay.is_some())))
                .map(|(data, writable)| {
                    let mut hex = HexView::new(data);
                    hex.read_only = !writable;
                    let mut document = Document::note(ctx, "", "");
                    document.source = Source::Game(path);
                    document.view = View::Hex(hex);
                    self.add_document(document);
                }),
            Command::OpenWith(source, program) => self.open_with(shared, source, &program),
            Command::SwitchGame(i) => {
                shared.settings.active_game = i;
                shared.save();
                self.update_game(shared);
                Ok(())
            }
            Command::NewFile(folder) => {
                self.dialog = Some(Dialog::NewFile(folder, String::new(), String::new()));
                Ok(())
            }
            Command::Rename(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.dialog = Some(Dialog::Rename(path.clone(), name.into(), String::new()));
                Ok(())
            }
            Command::Reveal(path) => {
                reveal(&path);
                Ok(())
            }
            Command::Reset(path) => {
                self.dialog = Some(Dialog::Reset(path));
                Ok(())
            }
            Command::Code(version, offset) => {
                self.knowledge.source(&version, offset).map(|(name, code)| {
                    let source = Source::Note(format!("{name}.c"));
                    let known = self.documents.iter().find(|(_, d)| d.source == source);
                    match known.map(|(id, _)| *id) {
                        Some(id) => self.show(Tab::Document(id)),
                        None => {
                            let title = source.full();
                            self.add_document(Document::note(ctx, &title, &code));
                        }
                    }
                })
            }
            Command::NewHook(version, offset) => {
                self.new_hook(version, Some(offset));
                Ok(())
            }
            Command::ReplaceOffsets(id, pairs) => {
                if let Some(editor) = self.documents.get_mut(&id).and_then(Document::editor_mut) {
                    replace_offsets(editor, &pairs);
                }
                Ok(())
            }
            Command::NewEasyMod => {
                self.new_mod(shared);
                self.easy_mod = true;
                Ok(())
            }
            Command::Build => {
                self.build(ctx, shared, true, false);
                Ok(())
            }
            Command::Map(path) => {
                if let Some(workspace) = self.workspace.clone() {
                    self.map.open_file(ctx, &workspace, &path);
                    self.show(Tab::Map);
                }
                Ok(())
            }
            Command::Form(path) => {
                self.outcome = Some(Outcome::Open(Request::File(path)));
                Ok(())
            }
            Command::NewActor(name) => {
                self.workshop.copy_actor(&name);
                self.show(Tab::Workshop);
                Ok(())
            }
            Command::Duplicate(path) => {
                let name = path.name().to_owned();
                self.dialog = Some(Dialog::Duplicate(path, name, String::new()));
                Ok(())
            }
            Command::Compare(path) => self.compare(ctx, &path),
            Command::Extract(path) => self.extract(&path),
            Command::Replace(path) => self.replace(&path),
            Command::AddFile(archive) => self.add_file(&archive),
            Command::Remove(path) => match workspace {
                Some(workspace) => workspace.remove(&path),
                None => Ok(()),
            },
        };
        self.game.refresh();
        if let Err(e) = result {
            shared.notices.push(e);
        }
    }

    fn word(&self) -> Option<String> {
        let editor = self.document()?.editor()?;
        let at = |pos| {
            let word = editor.buffer.word_at(pos).range();
            editor.buffer.rope().slice(word).to_string()
        };
        let head = editor.buffer.selection().head;
        let word = at(head);
        // gleich hinter dem wort zählt auch noch
        let before = editor.buffer.position(head).1 > 0 && !symbol_name(&word);
        Some(if before { at(head - 1) } else { word })
    }

    /// Offset unter dem Cursor
    fn offset(&self) -> Option<u32> {
        let editor = self.document()?.editor()?;
        let (line, column) = editor.buffer.position(editor.buffer.selection().head);
        let offsets = symbols::offsets_in(&editor.buffer.line_text(line));
        let found = offsets
            .iter()
            .find(|(r, _)| (r.start..=r.end).contains(&column));
        found.map(|(_, offset)| *offset)
    }

    pub fn go_to_definition(&mut self, shared: &Shared) {
        match self.offset() {
            Some(offset) => {
                let version = self.target_version(shared);
                self.commands.push(Command::Code(version, offset));
            }
            None => self
                .code
                .request(lsp::Request::Definition, &self.documents, self.active),
        }
    }

    pub fn find_references(&mut self) {
        self.code
            .request(lsp::Request::References, &self.documents, self.active);
    }

    pub fn format_code(&mut self) {
        self.code.format(&self.documents, self.active);
    }

    pub fn find_fixes(&mut self) {
        self.code.find_fixes(&self.documents, self.active);
    }

    pub fn rename_symbol(&mut self) {
        let word = self.word().filter(|w| symbol_name(w));
        if let Some(word) = word {
            self.dialog = Some(Dialog::RenameSymbol(word.clone(), word));
        }
    }

    /// Offene Dateien ändert es im Editor, da geht Strg+Z. Der Rest wird gleich gespeichert.
    fn apply_edits(&mut self, edits: lsp::Edits) {
        let edits: lsp::Edits = edits.into_iter().filter(|e| !e.1.is_empty()).collect();
        let Some(root) = self.project.as_ref().map(|p| p.root.join("code")) else {
            return;
        };
        if edits.is_empty() {
            self.status = "Nothing to change".into();
            return;
        }
        let open = |path: &Path| {
            let source = Source::File(path.to_owned());
            let found = self.documents.iter().find(|(_, d)| d.source == source);
            found.map(|(id, d)| (*id, d))
        };
        let mut closed = Vec::new();
        for (path, list) in &edits {
            if !path.starts_with(&root) {
                self.status = format!("{} is not part of your mod", path.display());
                return;
            }
            match open(path) {
                Some((_, document)) => {
                    if !self.code.is_current(path, document) {
                        self.status = "The code has changed meanwhile, please try again".into();
                        return;
                    }
                }
                None => match std::fs::read_to_string(path) {
                    Ok(text) => {
                        let mut buffer = Buffer::new(&text);
                        apply_edits(&mut buffer, list);
                        closed.push((path, buffer.rope().to_string()));
                    }
                    Err(e) => {
                        self.status = format!("{}: {e}", path.display());
                        return;
                    }
                },
            }
        }
        let ids: Vec<Option<u64>> = edits.iter().map(|e| open(&e.0).map(|f| f.0)).collect();
        for (path, text) in closed {
            if let Err(e) = project::write_atomic(path, text.as_bytes()) {
                self.status = format!("{}: {e}", path.display());
                return;
            }
        }
        for ((_, list), id) in edits.iter().zip(ids) {
            let document = id.and_then(|id| self.documents.get_mut(&id));
            if let Some(editor) = document.and_then(Document::editor_mut) {
                let head = editor.buffer.position(editor.buffer.selection().head);
                apply_edits(&mut editor.buffer, list);
                let head = editor.buffer.offset(head.0, head.1);
                editor.buffer.move_to(head, false);
                editor.touched();
            }
        }
        let places: usize = edits.iter().map(|e| e.1.len()).sum();
        self.status = format!("Changed {places} places in {} files", edits.len());
    }

    /// Öffnet die Patch-Datei vom Mod, beim ersten Mal mit Beispielen drin.
    pub fn open_patches(&mut self, ctx: &Context, shared: &mut Shared, cheats: bool) {
        let version = self.target_version(shared);
        let Some(project) = &self.project else { return };
        match build::patch::create(project, cheats, &version) {
            Ok(path) => {
                self.files.tree.refresh();
                self.open(ctx, Source::File(path), None);
            }
            Err(e) => shared.notices.push(e),
        }
    }

    fn target_version(&self, shared: &Shared) -> String {
        let own = self.project.as_ref().and_then(|p| shared.targets(&p.root));
        let game = shared.settings.game().map(|g| g.version.clone());
        match own {
            Some(own) if !game.as_ref().is_some_and(|g| own.contains(g)) => own.first().cloned(),
            _ => game,
        }
        .unwrap_or_default()
    }

    fn new_hook(&mut self, version: String, offset: Option<u32>) {
        let known = self.knowledge.find(&version);
        let name = offset.and_then(|o| known?.name_at(o)).unwrap_or_default();
        // aus sead::Foo::bar_ wird FooBar
        let parts: Vec<&str> = name.split("::").collect();
        let parts = &parts[parts.len().saturating_sub(2)..];
        let mut short = String::new();
        for part in parts {
            let part: String = part.chars().filter(char::is_ascii_alphanumeric).collect();
            let mut chars = part.chars();
            short.extend(chars.next().map(|c| c.to_ascii_uppercase()));
            short += chars.as_str();
        }
        self.dialog = Some(Dialog::NewHook(HookForm {
            kind: HookKind::Trampoline,
            name: short,
            offset: offset.map(|o| format!("{o:#010x}")).unwrap_or_default(),
            version,
            error: String::new(),
        }));
    }

    pub fn start_hook(&mut self, shared: &Shared) {
        let version = self.target_version(shared);
        self.new_hook(version, self.offset());
    }

    fn main_editor(
        &mut self,
        ctx: &Context,
        root: &Path,
    ) -> Result<(u64, &mut CodeEditor), String> {
        let source = Source::File(root.join("code/source/program/main.cpp"));
        let open = self.documents.iter().find(|(_, d)| d.source == source);
        let id = match open.map(|(id, _)| *id) {
            Some(id) => id,
            None => {
                let loaded = load(&source, None)?;
                self.add_document(Document::new(ctx, source, loaded))
            }
        };
        let editor = self.documents.get_mut(&id).and_then(Document::editor_mut);
        Ok((id, editor.ok_or("main.cpp is not a text file.")?))
    }

    pub fn code_root(&self) -> Result<PathBuf, String> {
        let project = self.project.as_ref().ok_or(
            "Open or create a mod first. In Easy mode there is a button for a new one with code.",
        )?;
        if !project.root.join(project::easy::MAIN).is_file() {
            return Err(format!(
                "The mod “{}” only has game files and no main.cpp. Create a new mod with code for this.",
                project.name
            ));
        }
        Ok(project.root.clone())
    }

    pub fn open_main(&mut self, ctx: &Context) -> Result<(), String> {
        let root = self.code_root()?;
        let (id, _) = self.main_editor(ctx, &root)?;
        self.show(Tab::Document(id));
        Ok(())
    }

    /// Beispiel aus der Doku in die main.cpp setzen, gespeichert wird noch nicht.
    pub fn insert_example(
        &mut self,
        ctx: &Context,
        place: Place,
        code: &str,
    ) -> Result<(), String> {
        let root = self.code_root()?;
        let (id, editor) = self.main_editor(ctx, &root)?;
        let old = editor.buffer.rope().to_string();
        let (new, line) = insert_code(&old, place, code)?;
        replace_changed(editor, &old, &new);
        editor.go_to(line, 0);
        self.show(Tab::Document(id));
        self.status = "Example added to main.cpp, not saved yet".into();
        Ok(())
    }

    /// Schreibt den Hook in die main.cpp, gespeichert wird noch nicht.
    fn insert_hook(&mut self, ctx: &Context, form: &HookForm) -> Result<(), String> {
        let project = self.project.as_ref().ok_or("Please open a mod first.")?;
        let root = project.root.clone();
        let offset = form.offset.trim().trim_start_matches("0x");
        let offset = u32::from_str_radix(offset, 16).map_err(|_| "The offset is invalid.")?;
        if offset == 0 || offset % 4 != 0 {
            return Err(
                "The offset must point to an instruction, so it has to be divisible by 4.".into(),
            );
        }
        let known = self.knowledge.find(&form.version);
        let code = known.and_then(|v| v.source(offset));
        let hook = Hook {
            kind: form.kind,
            name: form.name.trim().to_owned(),
            offset,
            signature: code
                .and_then(|c| Signature::from_code(&c))
                .unwrap_or_default(),
            note: known
                .and_then(|v| v.name_at(offset))
                .unwrap_or_default()
                .into(),
        };
        let (id, editor) = self.main_editor(ctx, &root)?;
        let old = editor.buffer.rope().to_string();
        let new = hook.insert(&old)?;
        replace_changed(editor, &old, &new);
        let line = new
            .lines()
            .position(|l| l.contains("HOOK_DEFINE_") && l.contains(&format!("({})", hook.name)));
        editor.go_to(line.unwrap_or(0) + 2, 12);
        self.show(Tab::Document(id));
        Ok(())
    }

    fn finish_outcome(&mut self, ctx: &Context, outcome: Outcome) {
        match outcome {
            Outcome::Open(request) => {
                if let Some(workspace) = &self.workspace {
                    self.forms.open(ctx, workspace, request);
                    self.show(Tab::Values);
                }
            }
            Outcome::Report(title, text, wrote) => {
                let mut document = Document::note(ctx, &title, &text);
                if let Some(editor) = document.editor_mut() {
                    editor.links = true;
                }
                self.add_document(document);
                if wrote {
                    self.game.refresh();
                    self.files.tree.refresh();
                    self.stale = true;
                }
            }
        }
    }

    fn need_workspace(&self) -> Result<Arc<Workspace>, String> {
        let workspace = self.workspace.clone();
        workspace.ok_or_else(|| "No game version is set up.".into())
    }

    fn extract(&self, path: &GamePath) -> Result<(), String> {
        let data = self.need_workspace()?.read(path)?;
        let name = path.name().trim_end_matches(".zs");
        let Some(target) = rfd::FileDialog::new().set_file_name(name).save_file() else {
            return Ok(());
        };
        project::write_atomic(&target, &data).map_err(|e| e.to_string())
    }

    fn replace(&self, path: &GamePath) -> Result<(), String> {
        let workspace = self.need_workspace()?;
        let Some(file) = rfd::FileDialog::new().pick_file() else {
            return Ok(());
        };
        let data = read_plain(&workspace, &file)?;
        workspace.write(path, data)
    }

    fn add_file(&self, archive: &GamePath) -> Result<(), String> {
        let workspace = self.need_workspace()?;
        let Some(file) = rfd::FileDialog::new().pick_file() else {
            return Ok(());
        };
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        // in denselben unterordner wie dateien mit gleicher endung
        let extension = name.rsplit('.').next().unwrap_or_default();
        let folder = workspace.list_archive(archive)?.into_iter().find_map(|p| {
            let inner = p.0.rsplit("//").next()?.to_owned();
            let (folder, _) = inner.rsplit_once('/')?;
            inner.ends_with(extension).then(|| format!("{folder}/"))
        });
        let target = archive.join(&format!("{}{name}", folder.unwrap_or_default()));
        workspace.write(&target, read_plain(&workspace, &file)?)
    }

    fn compare(&mut self, ctx: &Context, path: &GamePath) -> Result<(), String> {
        let workspace = self.need_workspace()?;
        let text = |data: Vec<u8>| match Codec::open(&data) {
            Some(Ok((_, text))) => Ok(text),
            _ => String::from_utf8(data),
        };
        let old = workspace.read_original(path)?;
        let new = workspace.read(path)?;
        let report = if old == new {
            "No difference to the original.".to_owned()
        } else {
            match (text(old.clone()), text(new.clone())) {
                (Ok(old), Ok(new)) => similar::TextDiff::from_lines(&old, &new)
                    .unified_diff()
                    .context_radius(3)
                    .header("Original", "Mod")
                    .to_string(),
                _ => {
                    let pairs = old.iter().zip(&new).enumerate();
                    let different = pairs.filter(|(_, (a, b))| a != b);
                    let rows: Vec<String> = different
                        .take(5000)
                        .map(|(i, (a, b))| format!("{i:08x}: {a:02x} → {b:02x}"))
                        .collect();
                    let (a, b) = (old.len(), new.len());
                    format!("Size: {a} → {b} bytes\n\n{}", rows.join("\n"))
                }
            }
        };
        let title = format!("Compare: {}", path.name());
        self.add_document(Document::note(ctx, &title, &report));
        Ok(())
    }

    fn open_with(&mut self, shared: &Shared, source: Source, program: &Path) -> Result<(), String> {
        let Source::Game(path) = &source else {
            return Ok(());
        };
        let data = self.need_workspace()?.read(path)?;
        let folder = shared
            .folders
            .data
            .join("extern")
            .join(self.next_id.to_string());
        self.next_id += 1;
        let copy = folder.join(path.name().trim_end_matches(".zs"));
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&copy, data))
            .and_then(|()| std::process::Command::new(program).arg(&copy).spawn())
            .map_err(|e| format!("{} does not start: {e}", program.display()))?;
        let time = std::fs::metadata(&copy).and_then(|m| m.modified()).ok();
        self.external.push(External { source, copy, time });
        Ok(())
    }

    fn external_bar(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let mut done = None;
        for (i, file) in self.external.iter_mut().enumerate() {
            let now = std::fs::metadata(&file.copy)
                .and_then(|m| m.modified())
                .ok();
            let changed = now != file.time;
            ui.horizontal_wrapped(|ui| {
                let name = file.source.name();
                if !changed {
                    ui.weak(format!("{name} is open in another program."));
                } else {
                    ui.colored_label(WARNING, format!("{name} was changed there."));
                    if ui.button("Copy into the mod").clicked()
                        && let (Some(workspace), Source::Game(path)) =
                            (&self.workspace, &file.source)
                    {
                        let data = std::fs::read(&file.copy).map_err(|e| e.to_string());
                        match data.and_then(|d| workspace.write(path, d)) {
                            Ok(()) => file.time = now,
                            Err(e) => shared.notices.push(e),
                        }
                        self.game.refresh();
                    }
                }
                if ui.button("Done").clicked() {
                    done = Some(i);
                }
            });
        }
        if !self.external.is_empty() {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if let Some(i) = done {
            self.external.remove(i);
        }
    }

    fn shortcuts(&mut self, ui: &Ui, shared: &mut Shared) {
        let ctx = ui.ctx().clone();
        let (none, ctrl) = (Modifiers::NONE, Modifiers::CTRL);
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        if self.dialog.is_some() {
            return;
        }
        if pressed(ui, none, Key::F5) {
            self.build(&ctx, shared, true, false);
        }
        if pressed(ui, ctrl_shift, Key::B) {
            self.build(&ctx, shared, false, false);
        }
        if pressed(ui, ctrl, Key::S)
            && let Some(id) = self.active
        {
            self.save(&ctx, id);
        }
        if pressed(ui, ctrl_shift, Key::S) {
            self.save_all(&ctx, None);
        }
        if pressed(ui, ctrl, Key::W)
            && let Some(id) = self.active
        {
            self.request_close(id);
        }
        if pressed(ui, ctrl, Key::Tab) {
            self.cycle(1);
        }
        if pressed(ui, ctrl_shift, Key::Tab) {
            self.cycle(-1);
        }
        if pressed(ui, ctrl, Key::G) && self.document().is_some() {
            self.dialog = Some(Dialog::GoTo(String::new()));
        }
        if pressed(ui, ctrl, Key::P) {
            self.dialog = Some(Dialog::QuickOpen(String::new()));
        }
        if pressed(ui, ctrl_shift, Key::F) {
            self.show(Tab::Search);
            self.search.focus = true;
        }
        if pressed(ui, ctrl_shift, Key::E) {
            self.show(Tab::Project);
        }
        if pressed(ui, none, Key::F12) {
            self.go_to_definition(shared);
        }
        if pressed(ui, Modifiers::SHIFT, Key::F12) {
            self.find_references();
        }
        if pressed(ui, none, Key::F2) {
            self.rename_symbol();
        }
        if pressed(ui, Modifiers::ALT | Modifiers::SHIFT, Key::F) {
            self.format_code();
        }
        if pressed(ui, ctrl, Key::Period) {
            self.find_fixes();
        }
        if pressed(ui, ctrl_shift, Key::Space) {
            self.code
                .request(lsp::Request::Signature, &self.documents, self.active);
        }
        if pressed(ui, ctrl, Key::Space) {
            self.code
                .request(lsp::Request::Completion, &self.documents, self.active);
        }
        if pressed(ui, ctrl, Key::T) {
            self.show(Tab::Symbols);
        }
        if pressed(ui, none, Key::F8) {
            self.next_problem();
        }
        let find = pressed(ui, ctrl, Key::F) || pressed(ui, ctrl, Key::H);
        let comment = pressed(ui, ctrl, Key::Slash) || pressed(ui, ctrl_shift, Key::Num7);
        let up = pressed(ui, Modifiers::ALT, Key::ArrowUp);
        let down = pressed(ui, Modifiers::ALT, Key::ArrowDown);
        if let Some(document) = self.document_mut() {
            if find {
                document.find.is_open = true;
                document.find.focus = true;
            }
            if document.find.is_open && pressed(ui, none, Key::Escape) {
                document.find.is_open = false;
            }
            if let Some(editor) = document.editor_mut().filter(|e| !e.read_only) {
                if comment {
                    let yaml = editor.language() == crate::editor::Language::Yaml;
                    editor.buffer.toggle_comment(if yaml { "#" } else { "//" });
                }
                if up || down {
                    editor.buffer.move_lines(up);
                    editor.touched();
                }
            }
        }
    }

    fn cycle(&mut self, step: isize) {
        let tabs = self.dock.iter_all_tabs();
        let ids: Vec<u64> = tabs
            .filter_map(|(_, t)| match t {
                Tab::Document(id) => Some(*id),
                _ => None,
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let at = ids
            .iter()
            .position(|id| Some(*id) == self.active)
            .unwrap_or(0) as isize;
        let next = (at + step).rem_euclid(ids.len() as isize) as usize;
        self.show(Tab::Document(ids[next]));
    }

    pub fn new_mod(&mut self, shared: &Shared) {
        self.easy_mod = false;
        let recent = shared.settings.recent.first().and_then(|p| p.parent());
        self.dialog = Some(Dialog::NewMod {
            name: String::new(),
            parent: recent.map(|p| p.display().to_string()).unwrap_or_default(),
            kind: ModKind::Both,
            error: String::new(),
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, shared: &mut Shared) {
        self.shortcuts(ui, shared);
        self.external_bar(ui, shared);
        let active = self.active.and_then(|id| self.documents.get_mut(&id));
        self.code.before_editor(ui, active);
        let mut dock = std::mem::replace(&mut self.dock, DockState::new(Vec::new()));
        let mut closing = Vec::new();
        DockArea::new(&mut dock)
            .show_leaf_close_all_buttons(false)
            .show_leaf_collapse_buttons(false)
            .show_inside(
                ui,
                &mut Viewer {
                    bench: self,
                    shared,
                    closing: &mut closing,
                },
            );
        if let Some((_, Tab::Document(id))) = dock.find_active_focused() {
            self.active = Some(*id);
        }
        self.dock = dock;
        self.code
            .after_editor(ui, &mut self.documents, self.active, &self.knowledge)
            .into_iter()
            .for_each(|edits| self.apply_edits(edits));
        for id in closing {
            self.request_close(id);
        }
    }

    pub fn dialogs(&mut self, ctx: &Context, shared: &mut Shared) -> bool {
        let Some(mut dialog) = self.dialog.take() else {
            return false;
        };
        let mut keep = true;
        let mut opened = false;
        let response = Modal::new(Id::unique("arbeitsdialog")).show(ctx, |ui| {
            ui.set_width(520.0);
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            match &mut dialog {
                Dialog::NewMod {
                    name,
                    parent,
                    kind,
                    error,
                } => {
                    title(ui, "New mod");
                    ui.horizontal(|ui| {
                        let label = ui.label("Name");
                        ui.add_sized([300.0, 22.0], TextEdit::singleline(name))
                            .labelled_by(label.id);
                    });
                    ui.horizontal(|ui| {
                        let label = ui.label("Folder");
                        ui.add_sized([360.0, 22.0], TextEdit::singleline(parent))
                            .labelled_by(label.id);
                        if ui.button("…").clicked()
                            && let Some(path) = rfd::FileDialog::new().pick_folder()
                        {
                            *parent = path.display().to_string();
                        }
                    });
                    ui.radio_value(kind, ModKind::Both, "Code and game files");
                    ui.radio_value(kind, ModKind::Exefs, "Code only (ExeFS)");
                    ui.radio_value(kind, ModKind::Romfs, "Game files only (RomFS), no compiler");
                    if *kind != ModKind::Romfs {
                        match shared.template() {
                            Some(path) => ui.weak(format!("Template: {}", path.display())),
                            None => ui.colored_label(BAD, "The template is missing, see Settings."),
                        };
                        if shared.text_files().is_none() {
                            ui.weak("Text on the screen is off until you add the font, see Settings.");
                        }
                        if shared.settings.game().is_some_and(|g| !VERSIONS.contains(&&*g.version)) {
                            ui.colored_label(
                                WARNING,
                                format!(
                                    "The template works with {}. For other versions you have to transfer its offsets.",
                                    VERSIONS.join(", ")
                                ),
                            );
                        }
                    }
                    if !error.is_empty() {
                        ui.colored_label(BAD, error.as_str());
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() {
                            let folder = Path::new(parent.trim_matches('"'));
                            if !folder.is_dir() {
                                *error = "Please choose an existing folder.".into();
                                return;
                            }
                            let template = shared.template();
                            match create_mod(folder, name.trim(), *kind, template.as_deref()) {
                                Ok(project) => {
                                    if *kind == ModKind::Both
                                        && let Err(e) = shared.add_text_files(&project.romfs())
                                    {
                                        shared.notices.push(e);
                                    }
                                    let game = shared.settings.game().map(|g| g.version.clone());
                                    // die vorlage kann alle versionen auf einmal
                                    let all = || VERSIONS.map(str::to_owned).to_vec();
                                    let targets = match game {
                                        Some(v) if *kind == ModKind::Romfs => vec![v],
                                        Some(v) if !self.easy_mod && !VERSIONS.contains(&&*v) => {
                                            vec![v]
                                        }
                                        _ => all(),
                                    };
                                    shared.set_targets(&project.root, targets);
                                    opened = self.open_project(shared, &project.root);
                                    let main = project.root.join("code/source/program/main.cpp");
                                    if self.easy_mod {
                                        self.show(Tab::Easy);
                                    } else if main.is_file() {
                                        self.open(ctx, Source::File(main), None);
                                    }
                                    keep = false;
                                }
                                Err(e) => *error = e,
                            }
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::NewHook(form) => {
                    title(ui, "Create hook");
                    ui.horizontal(|ui| {
                        let label = ui.label("Name");
                        ui.add_sized([260.0, 22.0], TextEdit::singleline(&mut form.name))
                            .labelled_by(label.id);
                    });
                    ui.horizontal(|ui| {
                        let label = ui.label(format!("Offset in {}", form.version));
                        ui.add_sized([160.0, 22.0], TextEdit::singleline(&mut form.offset))
                            .labelled_by(label.id);
                    });
                    for (kind, text) in [
                        (HookKind::Trampoline, "Trampoline: your code before or after the original"),
                        (HookKind::Replace, "Replace: replaces the whole function"),
                        (HookKind::Inline, "Inline: hooks into the middle of a function"),
                    ] {
                        ui.radio_value(&mut form.kind, kind, text);
                    }
                    ui.weak("Types and parameters are guessed from the Ghidra analysis. Please check them.");
                    ui.colored_label(BAD, form.error.as_str());
                    ui.horizontal(|ui| {
                        if ui.button("Insert into main.cpp").clicked() {
                            match self.insert_hook(ctx, form) {
                                Ok(()) => {
                                    keep = false;
                                    opened = true;
                                }
                                Err(e) => form.error = e,
                            }
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::GoTo(text) => {
                    ui.label("Go to line or offset");
                    ui.add(TextEdit::singleline(text)).request_focus();
                    if enter {
                        keep = false;
                        let number = match text.trim().strip_prefix("0x") {
                            Some(hex) => usize::from_str_radix(hex, 16).ok(),
                            None => text.trim().parse().ok(),
                        };
                        if let (Some(number), Some(document)) = (number, self.document_mut()) {
                            match &mut document.view {
                                View::Text { editor, .. } => {
                                    editor.go_to(number.saturating_sub(1), 0);
                                }
                                View::Hex(hex) => hex.go_to(number),
                                View::Media(_) | View::Model(_) | View::Links(_) | View::Cave(_) => {}
                            }
                        }
                    }
                }
                Dialog::RenameSymbol(old, name) => {
                    let label = ui.label(format!("New name for {old}"));
                    let field = ui.add(TextEdit::singleline(name)).labelled_by(label.id);
                    field.request_focus();
                    let valid = symbol_name(name);
                    let ok = ui.add_enabled(valid, Button::new("Rename")).clicked();
                    if ok || enter && valid {
                        keep = false;
                        self.code.rename(&self.documents, self.active, name);
                    }
                }
                Dialog::QuickOpen(text) => {
                    ui.label("Open file (mod and game)");
                    ui.add_sized([500.0, 22.0], TextEdit::singleline(text)).request_focus();
                    if text.trim().is_empty() {
                        return;
                    }
                    if let Some(workspace) = self.workspace.clone() {
                        self.game.update_index(ctx, &workspace);
                    }
                    let mut found = self.own_files(text);
                    let game = self.game.search(text).into_iter().take(200);
                    found.extend(game.map(|n| (n.clone(), Source::Game(GamePath(n)))));
                    let mut chosen = enter.then(|| found.first().cloned()).flatten();
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (name, source) in &found {
                            if ui.selectable_label(false, name).clicked() {
                                chosen = Some((name.clone(), source.clone()));
                            }
                        }
                    });
                    if let Some((_, source)) = chosen {
                        self.open(ctx, source, None);
                        keep = false;
                    }
                }
                Dialog::NewFile(_, name, error) | Dialog::Rename(_, name, error) => {
                    ui.label("File name");
                    ui.add(TextEdit::singleline(name)).request_focus();
                    ui.colored_label(BAD, error.as_str());
                    if ui.button("OK").clicked() || enter {
                        let valid = !name.trim().is_empty() && !name.contains(['/', '\\', ':']);
                        keep = !valid;
                        *error = "This name does not work.".into();
                    }
                    if ui.button("Cancel").clicked() {
                        name.clear();
                        keep = false;
                    }
                }
                Dialog::CloseTab(id) => {
                    let name = self.documents.get(id).map(|d| d.source.name());
                    ui.label(format!(
                        "{} has unsaved changes.",
                        name.unwrap_or_default()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            self.after_save = Some(After::CloseTab(*id));
                            self.save(ctx, *id);
                            keep = false;
                        }
                        if ui.button("Discard").clicked() {
                            self.close(*id);
                            keep = false;
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Duplicate(path, name, error) => {
                    let label = ui.label("Name of the copy");
                    ui.add_sized([500.0, 22.0], TextEdit::singleline(name))
                        .labelled_by(label.id);
                    ui.colored_label(BAD, error.as_str());
                    ui.horizontal(|ui| {
                        if ui.button("Copy").clicked() || enter {
                            let end = path.0.len() - path.name().len();
                            let target = GamePath(format!("{}{}", &path.0[..end], name.trim()));
                            match self.need_workspace().and_then(|w| w.copy(path, &target)) {
                                Ok(()) => {
                                    self.game.refresh();
                                    keep = false;
                                }
                                Err(e) => *error = e,
                            }
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Reset(path) => {
                    let outer = GamePath(path.outer().to_owned());
                    ui.label(format!(
                        "Discard all changes your mod made to {}? This cannot be undone.",
                        path.name()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Reset").clicked() {
                            keep = false;
                            let reset = |w: Arc<Workspace>| w.reset(path).or_else(|e| w.delete_own(path).map_err(|_| e));
                            match self.need_workspace().and_then(reset) {
                                Ok(()) => {
                                    let inside = |s: &Source| {
                                        matches!(s, Source::Game(p) if p.outer() == outer.0
                                            && (p == path || p.0.starts_with(&format!("{path}//"))))
                                    };
                                    let ids: Vec<u64> = self
                                        .documents
                                        .iter()
                                        .filter(|(_, d)| inside(&d.source))
                                        .map(|(id, _)| *id)
                                        .collect();
                                    ids.into_iter().for_each(|id| self.close(id));
                                    self.game.refresh();
                                }
                                Err(e) => shared.notices.push(e),
                            }
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
            }
        });
        if keep && !response.should_close() {
            self.dialog = Some(dialog);
            return opened;
        }
        if !keep {
            self.finish_name_dialog(ctx, shared, dialog);
        }
        opened
    }

    fn finish_name_dialog(&mut self, ctx: &Context, shared: &mut Shared, dialog: Dialog) {
        let result = match dialog {
            Dialog::NewFile(folder, name, _) if !name.is_empty() => {
                let path = folder.join(name.trim());
                let made = std::fs::File::create_new(&path).map(|_| ());
                if made.is_ok() {
                    self.open_path(ctx, shared, &path);
                }
                made
            }
            Dialog::Rename(old, name, _) if !name.is_empty() => {
                let new = old.with_file_name(name.trim());
                if new.exists() {
                    Err(std::io::Error::other("That name already exists."))
                } else {
                    let renamed = std::fs::rename(&old, &new);
                    if renamed.is_ok() {
                        for document in self.documents.values_mut() {
                            if let Source::File(path) = &mut document.source
                                && let Ok(rest) = path.strip_prefix(&old)
                            {
                                *path = if rest.as_os_str().is_empty() {
                                    new.clone()
                                } else {
                                    new.join(rest)
                                };
                            }
                        }
                    }
                    renamed
                }
            }
            _ => return,
        };
        self.files.tree.refresh();
        if let Err(e) = result {
            shared.notices.push(e.to_string());
        }
    }

    fn own_files(&self, text: &str) -> Vec<(String, Source)> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let words: Vec<String> = text
            .to_lowercase()
            .split_whitespace()
            .map(Into::into)
            .collect();
        let code = project.root.join("code/source");
        let names = project::index(&code).unwrap_or_default().into_iter();
        names
            .filter(|n| words.iter().all(|w| n.to_lowercase().contains(w)))
            .take(50)
            .map(|n| (n.clone(), Source::File(code.join(n))))
            .collect()
    }
}

/// Ersetzt nur den Teil, der sich geändert hat, damit Rückgängig und Cursor normal funktionieren.
fn replace_changed(editor: &mut CodeEditor, old: &str, new: &str) {
    let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let same = |(a, b): &(&char, &char)| a == b;
    let start = old.iter().zip(&new).take_while(same).count();
    let most = old.len().min(new.len()) - start;
    let end = old.iter().rev().zip(new.iter().rev()).take(most);
    let end = end.take_while(same).count();
    let text: String = new[start..new.len() - end].iter().collect();
    editor.buffer.replace(start..old.len() - end, &text);
}

fn replace_offsets(editor: &mut CodeEditor, pairs: &[(u32, u32)]) {
    let old = editor.buffer.rope().to_string();
    let mut new = String::with_capacity(old.len());
    for line in old.split_inclusive('\n') {
        let chars: Vec<char> = line.chars().collect();
        let mut done = 0;
        for (range, offset) in symbols::offsets_in(line) {
            if let Some((_, to)) = pairs.iter().find(|(from, _)| *from == offset) {
                new.extend(&chars[done..range.start]);
                new += &format!("0x{to:0width$x}", width = range.len() - 2);
                done = range.end;
            }
        }
        new.extend(&chars[done..]);
    }
    replace_changed(editor, &old, &new);
}

fn read_plain(workspace: &Workspace, file: &Path) -> Result<Vec<u8>, String> {
    let data = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if formats::zs::is_compressed(&data) {
        let plain = workspace.dictionaries.decompress(&data);
        return plain.map_err(|e| e.to_string());
    }
    Ok(data)
}

struct Viewer<'a> {
    bench: &'a mut Workbench,
    shared: &'a mut Shared,
    closing: &'a mut Vec<u64>,
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> Id {
        Id::unique(format!("{tab:?}"))
    }

    fn title(&mut self, tab: &mut Tab) -> WidgetText {
        match tab {
            Tab::Project => "Mod".into(),
            Tab::Easy => "Easy mode".into(),
            Tab::Workshop => "Workshop".into(),
            Tab::Values => if self.bench.forms.is_modified() {
                "Values *"
            } else {
                "Values"
            }
            .into(),
            Tab::Map => if self.bench.map.is_modified() {
                "Map *"
            } else {
                "Map"
            }
            .into(),
            Tab::World => if self.bench.map.is_modified() {
                "3D map *"
            } else {
                "3D map"
            }
            .into(),
            Tab::Game => "Game files".into(),
            Tab::Search => "Search".into(),
            Tab::Output => "Output".into(),
            Tab::Symbols => "Symbols".into(),
            Tab::Testing => "Testing".into(),
            Tab::Document(id) => match self.bench.documents.get(id) {
                Some(d) => {
                    let mark = if d.is_modified() { " *" } else { "" };
                    let pin = if self.bench.pinned.contains(id) {
                        "• "
                    } else {
                        ""
                    };
                    let text = RichText::new(format!("{pin}{}{mark}", d.source.name()));
                    // schräg heißt: nur angeschaut, die nächste datei nimmt den platz
                    match self.bench.stays(*id) || d.is_modified() {
                        true => text.into(),
                        false => text.italics().into(),
                    }
                }
                None => "".into(),
            },
        }
    }

    fn context_menu(&mut self, ui: &mut Ui, tab: &mut Tab, _: NodePath) {
        let Tab::Document(id) = tab else { return };
        let bench = &mut *self.bench;
        let pinned = bench.pinned.contains(id);
        if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
            if pinned {
                bench.pinned.remove(id);
            } else {
                bench.pinned.insert(*id);
            }
        }
        if ui.button("Close all others").clicked() {
            let others = bench.documents.iter().filter(|(other, d)| {
                *other != id && !bench.pinned.contains(other) && !d.is_modified()
            });
            self.closing.extend(others.map(|(other, _)| *other));
        }
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &eframe::egui::Response) {
        if let Tab::Document(id) = tab {
            if let Some(document) = self.bench.documents.get(id) {
                response.clone().on_hover_text(document.source.full());
            }
            if response.middle_clicked() {
                self.closing.push(*id);
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let bench = &mut *self.bench;
        match tab {
            Tab::Project => bench
                .files
                .ui(ui, bench.project.as_ref(), &mut bench.commands),
            Tab::Easy => {
                let unsaved = bench.unsaved_easy();
                bench.easy.ui(
                    ui,
                    self.shared,
                    bench.project.as_ref(),
                    unsaved,
                    &mut bench.commands,
                );
            }
            Tab::Workshop => {
                let unsaved = bench.is_modified();
                let outcome = bench.workshop.ui(
                    ui,
                    self.shared,
                    bench.project.as_ref(),
                    bench.workspace.as_ref(),
                    unsaved,
                );
                if outcome.is_some() {
                    bench.outcome = outcome;
                }
            }
            Tab::Values => {
                if bench.forms.ui(ui, self.shared, bench.workspace.as_ref()) {
                    bench.game.refresh();
                    bench.stale = true;
                }
            }
            Tab::Map | Tab::World => {
                bench.map.is_live = bench.testing.is_live();
                bench.map.link = bench.testing.link();
                if let Some(place) = bench.map.teleport.take() {
                    bench.testing.wish(Wish::Teleport(place));
                }
                let workspace = bench.workspace.as_ref();
                let wrote = match tab {
                    Tab::World => bench.world.ui(ui, &mut bench.map, workspace),
                    _ => bench.map.ui(ui, workspace),
                };
                if wrote {
                    bench.game.refresh();
                    bench.stale = true;
                }
            }
            Tab::Game => bench.game.ui(
                ui,
                self.shared,
                bench.workspace.as_ref(),
                &mut bench.commands,
            ),
            Tab::Search => bench.search.ui(
                ui,
                bench.project.as_ref(),
                bench.workspace.as_ref(),
                &mut bench.commands,
            ),
            Tab::Output => bench.output.ui(ui, &mut bench.commands),
            Tab::Symbols => {
                let active = bench.active.and_then(|id| {
                    let document = bench.documents.get(&id)?;
                    let text = document.editor()?.buffer.rope().to_string();
                    let writable = matches!(document.source, Source::File(_));
                    writable.then(|| (id, document.source.name(), text))
                });
                bench
                    .knowledge
                    .ui(ui, self.shared, active, &mut bench.commands);
            }
            Tab::Testing => bench.testing.ui(
                ui,
                self.shared,
                bench.project.as_ref(),
                &bench.knowledge,
                &mut bench.commands,
            ),
            Tab::Document(id) => {
                let Some(document) = bench.documents.get_mut(id) else {
                    return;
                };
                let mut reload = false;
                if document.changed_on_disk && document.is_modified() {
                    ui.horizontal(|ui| {
                        ui.colored_label(WARNING, "The file was changed outside the editor.");
                        reload = ui.button("Reload, discard my changes").clicked();
                        if ui.button("Keep my version").clicked() {
                            document.disk_time = match &document.source {
                                Source::File(p) => {
                                    std::fs::metadata(p).and_then(|m| m.modified()).ok()
                                }
                                _ => None,
                            };
                            document.changed_on_disk = false;
                            document.error = None;
                        }
                    });
                }
                document.ui(ui);
                let link = document.editor_mut().and_then(|e| e.clicked_link.take());
                if let Some((path, line)) = link {
                    let source = Source::Game(GamePath(path));
                    let target = line.map(|l| (l.saturating_sub(1), 0));
                    bench.commands.push(Command::Open(source, target));
                    ui.ctx().request_repaint();
                }
                if reload {
                    let ctx = ui.ctx().clone();
                    bench.reload(&ctx, self.shared, *id);
                }
            }
        }
    }

    fn on_close(&mut self, tab: &mut Tab) -> OnCloseResponse {
        match tab {
            Tab::Document(id) => {
                self.closing.push(*id);
                OnCloseResponse::Ignore
            }
            _ => OnCloseResponse::Close,
        }
    }

    fn scroll_bars(&self, _: &Tab) -> [bool; 2] {
        [false, false]
    }
}
