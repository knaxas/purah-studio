use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{
    Align2, Area, Context, Event, Frame, Id, Key, Modifiers, Order, Pos2, RichText, Ui, vec2,
};
use lsp::{Client, Completion, Edits, Fix, Position, Problem, Request, Signature};
use project::Mod;
use toolchain::{Detector, ToolId};

use crate::{
    document::{Document, Source},
    editor::{Buffer, CodeEditor, Language, Mark},
    jobs::Job,
    knowledge::Knowledge,
    shared::{BAD, Shared, WARNING},
    workbench::pressed,
};

const PAUSE: Duration = Duration::from_millis(250);

struct Popup {
    items: Vec<Completion>,
    selected: usize,
}

#[derive(Default)]
struct Hover {
    document: u64,
    word: std::ops::Range<usize>,
    since: Option<Instant>,
    request: Option<u64>,
    asked: bool,
    text: Option<String>,
    at: Pos2,
}

struct Opened {
    revision: u64,
    version: u64,
}

pub enum Found {
    Definition(Vec<lsp::Location>),
    References(Vec<lsp::Location>),
    Edits(Edits),
    Failed(String),
}

/// Alles, was clangd zum Editor beiträgt
#[derive(Default)]
pub struct CodeHelp {
    client: Option<Client>,
    starting: Option<Job<Result<PathBuf, String>>>,
    root: Option<PathBuf>,
    opened: HashMap<PathBuf, Opened>,
    problems: HashMap<PathBuf, Vec<Problem>>,
    marked: HashMap<u64, u64>,
    popup: Option<Popup>,
    completion: Option<u64>,
    signature: Option<Signature>,
    signature_request: Option<u64>,
    fixes: Option<Vec<Fix>>,
    fixes_request: Option<u64>,
    lookup: Option<(u64, Request)>,
    hover: Hover,
    last_typing: Option<Instant>,
    typed: bool,
    pub status: String,
}

fn code_path(document: &Document) -> Option<&PathBuf> {
    match (&document.source, document.editor()) {
        (Source::File(path), Some(editor)) if editor.language() == Language::Cpp => Some(path),
        _ => None,
    }
}

fn cursor(editor: &CodeEditor) -> Position {
    let (line, column) = editor.buffer.position(editor.buffer.selection().head);
    Position { line, column }
}

fn selected(editor: &CodeEditor) -> lsp::Range {
    let range = editor.buffer.selection().range();
    let place = |at: usize| {
        let (line, column) = editor.buffer.position(at);
        Position { line, column }
    };
    lsp::Range {
        start: place(range.start),
        end: place(range.end),
    }
}

pub fn apply_edits(buffer: &mut Buffer, edits: &[lsp::TextEdit]) {
    let at = |p: Position| buffer.offset(p.line, p.column);
    let edits = edits
        .iter()
        .map(|e| (at(e.range.start)..at(e.range.end), e.text.clone()));
    let edits = edits.collect();
    buffer.apply_edits(edits);
}

/// Anfang des Wortes links vom Cursor
fn word_start(editor: &CodeEditor) -> (usize, String) {
    let head = editor.buffer.selection().head;
    let rope = editor.buffer.rope();
    let part = |c: &char| c.is_alphanumeric() || *c == '_';
    let len = rope.chars_at(head).reversed().take_while(part).count();
    (head - len, rope.slice(head - len..head).to_string())
}

fn is_typing(editor: &CodeEditor) -> bool {
    let (start, word) = word_start(editor);
    let rope = editor.buffer.rope();
    let before: String = rope.slice(start.saturating_sub(2)..start).to_string();
    if word.is_empty() {
        before.ends_with('.') || before.ends_with("->") || before.ends_with("::")
    } else {
        word.chars().count() >= 2 && !word.starts_with(|c: char| c.is_ascii_digit())
    }
}

fn filtered<'a>(items: &'a [Completion], word: &str) -> Vec<&'a Completion> {
    let word = word.to_lowercase();
    let mut out: Vec<_> = items
        .iter()
        .filter(|c| c.insert.to_lowercase().starts_with(&word))
        .collect();
    out.extend(items.iter().filter(|c| {
        let name = c.insert.to_lowercase();
        !name.starts_with(&word) && name.contains(&word)
    }));
    out
}

impl CodeHelp {
    pub fn is_starting(&self) -> bool {
        self.starting.is_some()
    }

    /// Nach einem Projektwechsel oder wenn clangd neu installiert wurde
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    fn start(&mut self, ctx: &Context, shared: &Shared, project: &Mod) {
        self.root = Some(project.root.clone());
        let detector = Detector {
            folders: shared.folders.clone(),
            overrides: shared.settings.tool_paths.clone(),
            tested: shared.settings.tested_tools.clone(),
        };
        let clangd = shared.tools.get(ToolId::Clangd).cloned();
        let devkit = shared.tools.get(ToolId::Devkitpro).cloned();
        let (root, cache) = (project.root.clone(), self.cache(shared, project));
        self.starting = Some(Job::start(ctx, move |_| {
            let find = |tool: Option<toolchain::Tool>| detector.detect(&tool?).path;
            let clangd = find(clangd).ok_or("clangd is missing, see Tools")?;
            let devkit = find(devkit).ok_or("devkitPro is missing, see Tools")?;
            lsp::write_compile_commands(&root, &devkit, &cache).map_err(|e| e.to_string())?;
            Ok(clangd)
        }));
    }

    fn cache(&self, shared: &Shared, project: &Mod) -> PathBuf {
        // ein ordner je mod, der name allein kann doppelt sein
        let path = project.root.display().to_string();
        let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        let folder = shared.folders.data.join("clangd");
        folder.join(format!("{hash:016x}"))
    }

    /// Einmal pro Bild. Liefert gefundene Stellen, wenn eine Suche fertig ist.
    pub fn update(
        &mut self,
        ctx: &Context,
        shared: &Shared,
        project: Option<&Mod>,
        documents: &mut HashMap<u64, Document>,
        knowledge: &Knowledge,
    ) -> Option<Found> {
        let project = project.filter(|p| p.has_code());
        if self.root.as_deref() != project.map(|p| p.root.as_path()) {
            self.restart();
            if let Some(project) = project {
                self.start(ctx, shared, project);
            }
        }
        if let Some(result) = self.starting.as_ref().and_then(Job::poll) {
            self.starting = None;
            let started = match (result, project) {
                (Ok(Ok(clangd)), Some(project)) => {
                    let wake = ctx.clone();
                    let cache = self.cache(shared, project);
                    Client::start(&clangd, &project.root, &cache, move || {
                        wake.request_repaint()
                    })
                    .map_err(|e| e.to_string())
                }
                (Ok(Err(e)), _) => Err(e),
                _ => Err("clangd could not be started".into()),
            };
            match started {
                Ok(client) => self.client = Some(client),
                Err(e) => self.status = format!("No C++ help: {e}"),
            }
        }
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, Event::Text(_) | Event::Key { .. }))
        }) {
            self.last_typing = Some(Instant::now());
            ctx.request_repaint_after(PAUSE + Duration::from_millis(20));
        }
        if self.last_typing.is_none_or(|t| t.elapsed() > PAUSE) {
            self.sync(documents);
        }
        let found = self.events(documents);
        self.mark(shared, project, documents, knowledge);
        found
    }

    /// Schickt geänderte Texte an clangd.
    fn sync(&mut self, documents: &HashMap<u64, Document>) {
        let (Some(client), Some(root)) = (&mut self.client, &self.root) else {
            return;
        };
        let code = root.join("code");
        let open: HashMap<&PathBuf, &Document> = documents
            .values()
            .filter_map(|d| Some((code_path(d)?, d)))
            .filter(|(p, _)| p.starts_with(&code))
            .collect();
        self.opened.retain(|path, _| {
            let keep = open.contains_key(path);
            if !keep {
                client.close(path);
                self.problems.remove(path);
            }
            keep
        });
        for (path, document) in open {
            let revision = document.revision();
            let text = || document.editor().map(|e| e.buffer.rope().to_string());
            match self.opened.get_mut(path) {
                Some(known) if known.revision == revision => {}
                Some(known) => {
                    known.revision = revision;
                    known.version += 1;
                    client.change(path, known.version, &text().unwrap_or_default());
                }
                None => {
                    client.open(path, &text().unwrap_or_default());
                    let version = 0;
                    self.opened
                        .insert(path.clone(), Opened { revision, version });
                }
            }
        }
    }

    fn events(&mut self, documents: &HashMap<u64, Document>) -> Option<Found> {
        let events = self.client.as_mut()?.poll();
        let mut found = None;
        for event in events {
            match event {
                lsp::Event::Problems { path, problems } => {
                    let ids = documents
                        .iter()
                        .filter(|(_, d)| code_path(d) == Some(&path));
                    for (id, _) in ids {
                        self.marked.remove(id);
                    }
                    self.problems.insert(path, problems);
                }
                lsp::Event::Completions(id, items) if self.completion == Some(id) => {
                    self.completion = None;
                    self.popup = (!items.is_empty()).then_some(Popup { items, selected: 0 });
                }
                lsp::Event::Hover(id, text) if self.hover.request == Some(id) => {
                    self.hover.request = None;
                    self.hover.text = text;
                }
                lsp::Event::Locations(id, places) => {
                    if let Some((_, kind)) = self.lookup.take_if(|(i, _)| *i == id) {
                        found = Some(match kind {
                            Request::References => Found::References(places),
                            _ => Found::Definition(places),
                        });
                    }
                }
                lsp::Event::Edits(edits) => found = Some(Found::Edits(edits)),
                lsp::Event::Failed(text) => found = Some(Found::Failed(text)),
                lsp::Event::Signature(id, help) if self.signature_request == Some(id) => {
                    self.signature_request = None;
                    self.signature = help;
                }
                lsp::Event::Fixes(id, fixes) if self.fixes_request == Some(id) => {
                    self.fixes_request = None;
                    if fixes.is_empty() {
                        found = Some(Found::Failed("clangd knows no fix for this".into()));
                    } else {
                        self.fixes = Some(fixes);
                    }
                }
                lsp::Event::Stopped => {
                    self.client = None;
                    self.opened.clear();
                    self.status = "clangd has stopped. Reopen the mod to restart it.".into();
                }
                _ => {}
            }
        }
        found
    }

    /// Unterstreicht Fehler von clangd und Offsets, die zu einer anderen Version gehören.
    fn mark(
        &mut self,
        shared: &Shared,
        project: Option<&Mod>,
        documents: &mut HashMap<u64, Document>,
        knowledge: &Knowledge,
    ) {
        let typing = self.last_typing.is_some_and(|t| t.elapsed() < PAUSE);
        self.marked.retain(|id, _| documents.contains_key(id));
        for (id, document) in documents.iter_mut() {
            let revision = document.revision() + (knowledge.generation << 40);
            if typing || self.marked.get(id) == Some(&revision) {
                continue;
            }
            let Some(path) = code_path(document).cloned() else {
                continue;
            };
            let known = self.opened.get(&path).map(|o| o.revision);
            let current = known == Some(document.revision());
            let targets = project
                .map(|p| targets(shared, p, &path))
                .unwrap_or_default();
            let Some(editor) = document.editor_mut() else {
                continue;
            };
            let mut marks = Vec::new();
            for problem in self.problems.get(&path).into_iter().flatten() {
                let at = |p: Position| editor.buffer.offset(p.line, p.column);
                let (start, end) = (at(problem.range.start), at(problem.range.end));
                marks.push(Mark {
                    range: start..end.max(start + 1),
                    color: if problem.is_error { BAD } else { WARNING },
                    message: problem.message.clone(),
                });
            }
            if !knowledge.versions.is_empty() {
                offset_marks(editor, knowledge, &targets, &mut marks);
            }
            editor.marks = marks;
            if current || self.client.is_none() {
                self.marked.insert(*id, revision);
            }
        }
    }

    pub fn request(&mut self, kind: Request, documents: &HashMap<u64, Document>, id: Option<u64>) {
        self.sync(documents);
        let document = id.and_then(|id| documents.get(&id));
        if let (Some(client), Some(document)) = (&mut self.client, document)
            && let (Some(path), Some(editor)) = (code_path(document), document.editor())
            && self.opened.contains_key(path)
        {
            let request = client.request(kind, path, cursor(editor));
            match kind {
                Request::Completion => self.completion = Some(request),
                Request::Signature => self.signature_request = Some(request),
                _ => self.lookup = Some((request, kind)),
            }
        }
    }

    /// Der offene Code und clangd dazu, mit frischem Text
    fn ready<'a>(
        &mut self,
        documents: &'a HashMap<u64, Document>,
        id: Option<u64>,
    ) -> Option<(&mut Client, &'a Path, &'a CodeEditor)> {
        self.sync(documents);
        let document = documents.get(&id?)?;
        let (path, editor) = (code_path(document)?, document.editor()?);
        let known = self.opened.contains_key(path);
        let client = self.client.as_mut().filter(|_| known)?;
        Some((client, path, editor))
    }

    /// Falsch, wenn seit der letzten Nachricht an clangd weitergetippt wurde
    pub fn is_current(&self, path: &Path, document: &Document) -> bool {
        let known = self.opened.get(path);
        known.is_some_and(|o| o.revision == document.revision())
    }

    pub fn rename(&mut self, documents: &HashMap<u64, Document>, id: Option<u64>, name: &str) {
        if let Some((client, path, editor)) = self.ready(documents, id) {
            client.rename(path, cursor(editor), name);
        }
    }

    /// Räumt die Auswahl auf, ohne Auswahl die ganze Datei.
    pub fn format(&mut self, documents: &HashMap<u64, Document>, id: Option<u64>) {
        if let Some((client, path, editor)) = self.ready(documents, id) {
            let selection = editor.buffer.selection();
            let range = (!selection.is_empty()).then(|| selected(editor));
            client.format(path, range);
        }
    }

    pub fn find_fixes(&mut self, documents: &HashMap<u64, Document>, id: Option<u64>) {
        let known = id.and_then(|id| code_path(documents.get(&id)?));
        let problems = known.and_then(|p| self.problems.get(p)).cloned();
        let Some((client, path, editor)) = self.ready(documents, id) else {
            return;
        };
        let range = selected(editor);
        let near = problems.unwrap_or_default().into_iter().filter(|p| {
            p.range.start.line <= range.end.line && p.range.end.line >= range.start.line
        });
        let near: Vec<Problem> = near.collect();
        // direkt auf dem fehler findet clangd am meisten
        let range = near.first().map_or(range, |p| p.range);
        let request = client.fixes(path, range, &near);
        self.fixes_request = Some(request);
    }

    /// Liste mit Korrekturen neben dem Cursor
    fn show_fixes(
        &mut self,
        ui: &Ui,
        documents: &HashMap<u64, Document>,
        id: u64,
    ) -> Option<Edits> {
        let editor = documents.get(&id).and_then(Document::editor);
        let cursor = editor.and_then(|e| e.cursor_rect);
        let (Some(fixes), Some(cursor)) = (&self.fixes, cursor) else {
            return None;
        };
        let mut chosen = None;
        let area = Area::new(Id::unique("korrekturen"))
            .order(Order::Foreground)
            .fixed_pos(cursor.left_bottom() + vec2(0.0, 2.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    for fix in fixes.iter().take(20) {
                        if ui.selectable_label(false, &fix.title).clicked() {
                            chosen = Some(fix.clone());
                        }
                    }
                });
            });
        let away = ui.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer();
        if away || chosen.is_some() || pressed(ui, Modifiers::NONE, Key::Escape) {
            self.fixes = None;
        }
        self.client.as_mut()?.apply(chosen?)
    }

    fn show_signature(&mut self, ui: &Ui, editor: &CodeEditor) {
        let (Some(help), Some(cursor)) = (&self.signature, editor.cursor_rect) else {
            return;
        };
        if pressed(ui, Modifiers::NONE, Key::Escape) {
            self.signature = None;
            return;
        }
        let cut = |from: usize, to: usize| -> String {
            help.label
                .chars()
                .skip(from)
                .take(to.saturating_sub(from))
                .collect()
        };
        let (from, to) = help.active.unwrap_or_default();
        Area::new(Id::unique("parameter"))
            .order(Order::Tooltip)
            .interactable(false)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(cursor.left_top() - vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(700.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.monospace(cut(0, from));
                        ui.label(RichText::new(cut(from, to)).monospace().strong());
                        ui.monospace(cut(to, usize::MAX));
                    });
                });
            });
    }

    /// Tasten für die Vorschlagsliste, bevor der Editor sie bekommt
    pub fn before_editor(&mut self, ui: &Ui, document: Option<&mut Document>) {
        self.typed = ui.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, Event::Text(_))
                    || matches!(
                        e,
                        Event::Key {
                            key: Key::Backspace,
                            pressed: true,
                            ..
                        }
                    )
            })
        });
        let Some(popup) = &mut self.popup else { return };
        let Some(editor) = document.and_then(Document::editor_mut) else {
            self.popup = None;
            return;
        };
        let (_, word) = word_start(editor);
        let count = filtered(&popup.items, &word).len();
        let none = Modifiers::NONE;
        if count == 0 || pressed(ui, none, Key::Escape) {
            self.popup = None;
            return;
        }
        popup.selected = popup.selected.min(count - 1);
        if pressed(ui, none, Key::ArrowDown) {
            popup.selected = (popup.selected + 1) % count;
        }
        if pressed(ui, none, Key::ArrowUp) {
            popup.selected = (popup.selected + count - 1) % count;
        }
        if pressed(ui, none, Key::Enter) || pressed(ui, none, Key::Tab) {
            self.accept(editor);
        }
    }

    fn accept(&mut self, editor: &mut CodeEditor) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        let (start, word) = word_start(editor);
        if let Some(item) = filtered(&popup.items, &word).get(popup.selected) {
            let head = editor.buffer.selection().head;
            editor.buffer.replace(start..head, &item.insert);
            let end = start + item.insert.chars().count();
            editor.buffer.move_to(end, false);
            editor.touched();
        }
    }

    pub fn after_editor(
        &mut self,
        ui: &Ui,
        documents: &mut HashMap<u64, Document>,
        active: Option<u64>,
        knowledge: &Knowledge,
    ) -> Option<Edits> {
        let id = active?;
        if self.typed {
            let editor = documents.get(&id).and_then(Document::editor);
            let writable = editor.filter(|e| e.language() == Language::Cpp && !e.read_only);
            if writable.is_some_and(is_typing) {
                self.request(Request::Completion, documents, active);
            } else {
                self.popup = None;
                self.completion = None;
            }
            let before = editor.map(|e| {
                let head = e.buffer.selection().head;
                head.checked_sub(1)
                    .and_then(|i| e.buffer.rope().get_char(i))
            });
            let opens = matches!(before, Some(Some('(' | ',')));
            if writable.is_some() && (opens || self.signature.is_some()) {
                self.request(Request::Signature, documents, active);
            }
        }
        if ui.input(|i| i.pointer.any_pressed() && !i.pointer.any_down()) {
            self.popup = None;
            self.signature = None;
        }
        let editor = documents.get_mut(&id).and_then(Document::editor_mut)?;
        self.show_signature(ui, editor);
        self.show_popup(ui, editor);
        self.show_hover(ui, documents, id, knowledge);
        self.show_fixes(ui, documents, id)
    }

    fn show_popup(&mut self, ui: &Ui, editor: &mut CodeEditor) {
        let (Some(popup), Some(cursor)) = (&mut self.popup, editor.cursor_rect) else {
            return;
        };
        let (_, word) = word_start(editor);
        let items = filtered(&popup.items, &word);
        let first = popup.selected.saturating_sub(9);
        let mut clicked = false;
        Area::new(Id::unique("vorschläge"))
            .order(Order::Foreground)
            .fixed_pos(cursor.left_bottom() + vec2(0.0, 2.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(620.0);
                    for (i, item) in items.iter().enumerate().skip(first).take(10) {
                        let label = RichText::new(&item.label).monospace();
                        let row = ui.horizontal(|ui| {
                            let hit = ui.selectable_label(i == popup.selected, label).clicked();
                            ui.weak(&item.detail);
                            hit
                        });
                        if row.inner {
                            popup.selected = i;
                            clicked = true;
                        }
                    }
                });
            });
        if clicked {
            self.accept(editor);
        }
    }

    fn show_hover(
        &mut self,
        ui: &Ui,
        documents: &HashMap<u64, Document>,
        id: u64,
        knowledge: &Knowledge,
    ) {
        let Some(document) = documents.get(&id) else {
            return;
        };
        let Some((editor, at)) = document.editor().and_then(|e| Some((e, e.hovered?))) else {
            self.hover = Hover::default();
            return;
        };
        let word = editor.buffer.word_at(at).range();
        if self.hover.document != id || self.hover.word != word {
            self.hover = Hover {
                document: id,
                word,
                since: Some(Instant::now()),
                at: ui.input(|i| i.pointer.hover_pos()).unwrap_or_default(),
                ..Default::default()
            };
        }
        let since = self.hover.since.get_or_insert_with(Instant::now).elapsed();
        if since < Duration::from_millis(400) || self.popup.is_some() || self.hover.word.is_empty()
        {
            ui.ctx().request_repaint_after(Duration::from_millis(420));
            return;
        }
        let (line, column) = editor.buffer.position(at);
        let text = editor.buffer.line_text(line);
        let offsets = symbols::offsets_in(&text);
        let offset = offsets.iter().find(|(r, _)| r.contains(&column));
        if offset.is_none() && !std::mem::replace(&mut self.hover.asked, true) {
            let position = Position { line, column };
            if let (Some(client), Some(path)) = (&mut self.client, code_path(document))
                && self.opened.contains_key(path)
            {
                self.hover.request = Some(client.request(Request::Hover, path, position));
            }
        }
        let marks = editor.marks.iter().filter(|m| m.range.contains(&at));
        let marks: Vec<&Mark> = marks.collect();
        let known = offset.map(|(_, o)| knowledge.describe(*o));
        if marks.is_empty() && self.hover.text.is_none() && known.is_none() {
            return;
        }
        Area::new(Id::unique("erklärung"))
            .order(Order::Tooltip)
            .interactable(false)
            .fixed_pos(self.hover.at + vec2(12.0, 18.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(640.0);
                    for mark in marks {
                        ui.colored_label(mark.color, &mark.message);
                    }
                    if let Some(known) = &known {
                        ui.label(known);
                    }
                    if let Some(text) = &self.hover.text {
                        // manche doku ist ein roman
                        let short: String = text.lines().take(25).collect::<Vec<_>>().join("\n");
                        ui.label(RichText::new(short).monospace());
                    }
                });
            });
    }
}

/// `offsets_121.h` gilt für 1.2.1, sonst zählen die Zielversionen des Mods.
fn targets(shared: &Shared, project: &Mod, path: &Path) -> Vec<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let code = shared
        .versions
        .versions
        .iter()
        .find(|v| name.contains(&v.name.replace('.', "")));
    if let Some(version) = code {
        return vec![version.name.clone()];
    }
    let own = shared.targets(&project.root).cloned();
    let game = || shared.settings.game().map(|g| vec![g.version.clone()]);
    own.or_else(game).unwrap_or_default()
}

fn offset_marks(
    editor: &CodeEditor,
    knowledge: &Knowledge,
    targets: &[String],
    marks: &mut Vec<Mark>,
) {
    let rope = editor.buffer.rope();
    for line in 0..rope.len_lines() {
        let text = editor.buffer.line_text(line);
        if !text.contains("0x") {
            continue;
        }
        let start = rope.line_to_char(line);
        for (range, offset) in symbols::offsets_in(&text) {
            let wrong = symbols::wrong_version(&knowledge.versions, targets, offset);
            if let Some((version, name)) = wrong {
                marks.push(Mark {
                    range: start + range.start..start + range.end,
                    color: WARNING,
                    message: format!(
                        "{offset:#010x} is {name} in version {version}, but the mod is for {}.",
                        targets.join(", ")
                    ),
                });
            }
        }
    }
}
