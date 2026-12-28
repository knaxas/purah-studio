use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use eframe::egui::{Context, Key, TextEdit, Ui};
use formats::{edit::Codec, text::Doc, zs};
use project::{GamePath, Workspace, write_atomic};

use crate::{
    cave_view::{CaveView, Place},
    collision_view::CollisionView,
    editor::{CodeEditor, Language},
    graph_view::GraphView,
    hex::HexView,
    link_view::LinkView,
    media_view::MediaView,
    model_view::{self, ModelView},
    shared::{BAD, WARNING},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    Game(GamePath),
    /// Nur zum Anschauen, zum Beispiel ein Vergleich
    Note(String),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Game(path) => path.name().to_owned(),
            Self::Note(name) => name.clone(),
        }
    }

    pub fn full(&self) -> String {
        match self {
            Self::File(path) => path.display().to_string(),
            Self::Game(path) => path.to_string(),
            Self::Note(name) => name.clone(),
        }
    }
}

/// Was beim Laden im Hintergrund rauskam
pub struct Loaded {
    pub content: Content,
    pub read_only: Option<String>,
    /// Wörterbuch für gepackte Dateien, die nicht aus dem Spiel sind
    compression: Option<u32>,
    pub disk_time: Option<SystemTime>,
}

pub enum Content {
    Text(String, Option<Codec>),
    Bytes(Vec<u8>),
    Media(Box<MediaView>),
    Links(Box<LinkView>),
    /// Datei, bei Spieldateien der Pfad, und woher die Texturen kommen
    Model(Vec<u8>, Option<GamePath>, Option<Arc<Workspace>>),
    Cave(Vec<u8>, Place),
}

fn disk_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn load(source: &Source, workspace: Option<&Arc<Workspace>>) -> Result<Loaded, String> {
    let mut loaded = Loaded {
        content: Content::Bytes(Vec::new()),
        read_only: None,
        compression: None,
        disk_time: None,
    };
    let data = match source {
        Source::File(path) => {
            loaded.disk_time = disk_time(path);
            let data =
                fs::read(path).map_err(|e| format!("{} cannot be opened: {e}", path.display()))?;
            if zs::is_compressed(&data) {
                let id = zs::dictionary_id(&data).map_err(|e| e.to_string())?;
                loaded.compression = Some(id);
                let own = zs::Dictionaries::default();
                let dictionaries = workspace.map_or(&own, |w| &w.dictionaries);
                dictionaries.decompress(&data).map_err(|e| e.to_string())?
            } else {
                data
            }
        }
        Source::Game(path) => {
            let workspace = workspace.ok_or("No game version is set up.")?;
            if workspace.overlay.is_none() {
                loaded.read_only = Some("Open a mod to make changes.".into());
            }
            workspace.read(path)?
        }
        Source::Note(_) => return Err("This view cannot be reloaded.".into()),
    };
    let name = source.name();
    if (model::cave::is_cave(&data) || name.ends_with(".chunk") || name.ends_with(".quad"))
        && let Some(place) = Place::of(source, workspace)
    {
        loaded.content = Content::Cave(data, place);
        return Ok(loaded);
    }
    if MediaView::is_drawn(&name, &data)
        && let Some(Ok(view)) = MediaView::new(&name, data.clone())
    {
        loaded.content = Content::Media(Box::new(view));
        return Ok(loaded);
    }
    if formats::xlink::XLink::detect(&data) {
        loaded.content = match LinkView::new(&data, workspace.map(|w| &**w)) {
            Ok(view) => Content::Links(Box::new(view)),
            Err(e) => {
                loaded.read_only = Some(format!("The file could not be read: {e}"));
                Content::Bytes(data)
            }
        };
        return Ok(loaded);
    }
    if model_view::detect(&data) {
        let path = match source {
            Source::Game(path) => Some(path.clone()),
            _ => None,
        };
        loaded.content = Content::Model(data, path, workspace.cloned());
        return Ok(loaded);
    }
    loaded.content = match Codec::open(&data) {
        Some(Ok((codec, text))) => {
            if let Err(e) = codec.check(&text) {
                loaded.read_only = Some(format!("Read only: {e}"));
            }
            Content::Text(text, Some(codec))
        }
        Some(Err(e)) => {
            loaded.read_only = Some(format!("The file could not be read: {e}"));
            Content::Bytes(data)
        }
        None => other(data, &mut loaded.read_only),
    };
    Ok(loaded)
}

fn other(data: Vec<u8>, read_only: &mut Option<String>) -> Content {
    let data = match MediaView::new("", data.clone()) {
        Some(Ok(view)) => return Content::Media(Box::new(view)),
        Some(Err((e, data))) => {
            *read_only = Some(format!("The file could not be read: {e}"));
            data
        }
        None => data,
    };
    match String::from_utf8(data) {
        Ok(text) if !text.contains('\0') => Content::Text(text, None),
        Ok(text) => Content::Bytes(text.into_bytes()),
        Err(e) => Content::Bytes(e.into_bytes()),
    }
}

pub enum View {
    Text {
        editor: Box<CodeEditor>,
        codec: Option<Arc<Codec>>,
        tree: Option<(u64, Result<Doc, String>)>,
        /// Zu welchem Textstand die Knoten gehören
        graph: Option<Box<(u64, Extra)>>,
        /// Nicht mehr die geladene Datei, der Text allein reicht dann nicht
        rebuilt: bool,
    },
    Hex(HexView),
    Media(Box<MediaView>),
    Model(Box<ModelView>),
    Links(Box<LinkView>),
    Cave(Box<CaveView>),
}

#[derive(Default)]
pub struct Find {
    pub is_open: bool,
    pub focus: bool,
    query: String,
    replacement: String,
    match_case: bool,
    searched: Option<(u64, String, bool)>,
}

pub struct Document {
    pub source: Source,
    pub view: View,
    pub read_only: Option<String>,
    compression: Option<u32>,
    pub disk_time: Option<SystemTime>,
    pub changed_on_disk: bool,
    pub error: Option<String>,
    pub find: Find,
}

/// Alles, was zum Speichern im Hintergrund nötig ist
pub struct SaveWork {
    source: Source,
    content: SaveContent,
    compression: Option<u32>,
    pub revision: u64,
}

enum SaveContent {
    Text(String, Option<Arc<Codec>>),
    Bytes(Vec<u8>),
    Shared(Arc<Vec<u8>>),
    /// Ging schon beim Zusammenbauen schief
    Built(Result<Vec<u8>, String>),
}

impl SaveWork {
    pub fn run(self, workspace: Option<&Workspace>) -> Result<Option<SystemTime>, String> {
        let data = match self.content {
            SaveContent::Text(text, None) => text.into_bytes(),
            SaveContent::Text(text, Some(codec)) => {
                codec.encode(&text).map_err(|e| e.to_string())?
            }
            SaveContent::Bytes(data) => data,
            SaveContent::Shared(data) => data.to_vec(),
            SaveContent::Built(data) => data?,
        };
        match &self.source {
            Source::Game(path) => {
                let workspace = workspace.ok_or("No game version is set up.")?;
                workspace.write(path, data)?;
                Ok(None)
            }
            Source::File(path) => {
                let data = match self.compression {
                    None => data,
                    Some(id) => {
                        let own = zs::Dictionaries::default();
                        let dictionaries = workspace.map_or(&own, |w| &w.dictionaries);
                        dictionaries
                            .compress(&data, id)
                            .map_err(|e| e.to_string())?
                    }
                };
                write_atomic(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(disk_time(path))
            }
            Source::Note(_) => Err("This view cannot be saved.".into()),
        }
    }
}

/// Was es statt Text noch zu sehen gibt
pub enum Extra {
    Nodes(GraphView),
    Collision(CollisionView),
}

impl Extra {
    fn update(&mut self, data: Vec<u8>) {
        match self {
            Self::Nodes(v) => v.update(data),
            Self::Collision(v) => v.update(data),
        }
    }

    fn fail(&mut self, error: String) {
        match self {
            Self::Nodes(v) => v.fail(error),
            Self::Collision(v) => v.fail(error),
        }
    }

    fn ui(&mut self, ui: &mut Ui, read_only: bool) -> Option<Arc<Vec<u8>>> {
        match self {
            Self::Nodes(v) => v.ui(ui, read_only),
            Self::Collision(v) => v.ui(ui, read_only),
        }
    }
}

/// Knotenansicht statt Text. Jede Änderung ergibt eine neue Datei, der Text zieht dann nach.
fn nodes(
    ui: &mut Ui,
    editor: &mut Box<CodeEditor>,
    codec: &mut Option<Arc<Codec>>,
    graph: &mut Option<Box<(u64, Extra)>>,
    read_only: bool,
) -> Option<bool> {
    let old = codec
        .clone()
        .filter(|c| c.has_nodes() || c.has_collision())?;
    let mut show = graph.is_some();
    let toggled = ui
        .checkbox(&mut show, if old.has_nodes() { "Nodes" } else { "3D view" })
        .changed();
    if !show {
        *graph = None;
        return None;
    }
    let revision = editor.buffer.revision();
    if toggled || graph.as_ref().is_some_and(|g| g.0 != revision) {
        let data = old.encode(&editor.buffer.rope().to_string());
        match (data, graph.as_mut()) {
            (Ok(data), Some(view)) => {
                view.1.update(data);
                view.0 = revision;
            }
            (Ok(data), None) => {
                let view = if old.has_nodes() {
                    Extra::Nodes(GraphView::new(data))
                } else {
                    Extra::Collision(CollisionView::new(data))
                };
                *graph = Some(Box::new((revision, view)));
            }
            (Err(e), Some(view)) => view.1.fail(e.to_string()),
            (Err(e), None) => {
                ui.colored_label(BAD, e.to_string());
                return None;
            }
        }
    }
    let view = graph.as_mut()?;
    let mut changed = false;
    if let Some(data) = view.1.ui(ui, read_only) {
        match Codec::open(&data) {
            Some(Ok((new, text))) => {
                **editor = CodeEditor::new(ui.ctx(), &text, Language::Yaml);
                editor.buffer.mark_unsaved();
                *codec = Some(Arc::new(new));
                view.0 = editor.buffer.revision();
                changed = true;
            }
            Some(Err(e)) => view.1.fail(e.to_string()),
            None => {}
        }
    }
    Some(changed)
}

fn language(source: &Source, codec: bool) -> Language {
    if codec {
        return Language::Yaml;
    }
    let name = source.name().to_lowercase();
    let extension = name.rsplit('.').next().unwrap_or_default();
    match extension {
        "c" | "h" | "cpp" | "hpp" | "cc" | "hh" | "cxx" | "inc" => Language::Cpp,
        "yml" | "yaml" | "json" => Language::Yaml,
        _ => Language::Plain,
    }
}

impl Document {
    pub fn new(ctx: &Context, source: Source, loaded: Loaded) -> Self {
        let mut view = match loaded.content {
            Content::Text(text, codec) => View::Text {
                editor: Box::new(CodeEditor::new(
                    ctx,
                    &text,
                    language(&source, codec.is_some()),
                )),
                codec: codec.map(Arc::new),
                tree: None,
                graph: None,
                rebuilt: false,
            },
            Content::Bytes(data) => View::Hex(HexView::new(data)),
            Content::Media(media) => View::Media(media),
            Content::Links(links) => View::Links(links),
            Content::Cave(data, place) => View::Cave(Box::new(CaveView::new(data, place))),
            Content::Model(data, path, workspace) => {
                View::Model(Box::new(ModelView::new(data, path, workspace)))
            }
        };
        let locked = loaded.read_only.is_some();
        match &mut view {
            View::Text { editor, .. } => editor.read_only = locked,
            View::Hex(hex) => hex.read_only = locked,
            View::Media(media) => media.read_only = locked,
            View::Model(model) => model.read_only = locked,
            View::Links(links) => links.read_only = locked,
            View::Cave(cave) => cave.read_only = locked,
        }
        Self {
            source,
            view,
            read_only: loaded.read_only,
            compression: loaded.compression,
            disk_time: loaded.disk_time,
            changed_on_disk: false,
            error: None,
            find: Find::default(),
        }
    }

    pub fn note(ctx: &Context, title: &str, text: &str) -> Self {
        let content = Content::Text(text.to_owned(), None);
        let mut document = Self::new(
            ctx,
            Source::Note(title.to_owned()),
            Loaded {
                content,
                read_only: Some(String::new()),
                compression: None,
                disk_time: None,
            },
        );
        document.read_only = None;
        document
    }

    pub fn editor(&self) -> Option<&CodeEditor> {
        match &self.view {
            View::Text { editor, .. } => Some(editor),
            _ => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut CodeEditor> {
        match &mut self.view {
            View::Text { editor, .. } => Some(editor),
            _ => None,
        }
    }

    pub fn is_modified(&self) -> bool {
        match &self.view {
            View::Text { editor, .. } => editor.buffer.is_modified(),
            View::Hex(hex) => hex.is_modified(),
            View::Media(media) => media.is_modified(),
            View::Model(model) => model.is_modified(),
            View::Links(links) => links.is_modified(),
            View::Cave(_) => false,
        }
    }

    pub fn is_busy(&self) -> bool {
        match &self.view {
            View::Media(media) => media.is_busy(),
            View::Model(model) => model.is_busy(),
            _ => false,
        }
    }

    pub fn revision(&self) -> u64 {
        match &self.view {
            View::Text { editor, .. } => editor.buffer.revision(),
            View::Hex(hex) => hex.revision(),
            View::Media(media) => media.revision(),
            View::Model(model) => model.revision(),
            View::Links(links) => links.revision(),
            View::Cave(_) => 0,
        }
    }

    pub fn mark_saved(&mut self, revision: u64) {
        match &mut self.view {
            View::Text { editor, .. } => editor.buffer.mark_saved(revision),
            View::Hex(hex) => hex.mark_saved(revision),
            View::Media(media) => media.mark_saved(revision),
            View::Model(model) => model.mark_saved(revision),
            View::Links(links) => links.mark_saved(revision),
            View::Cave(_) => {}
        }
    }

    pub fn save_work(&self) -> SaveWork {
        SaveWork {
            source: self.source.clone(),
            content: match &self.view {
                View::Text { editor, codec, .. } => {
                    SaveContent::Text(editor.buffer.rope().to_string(), codec.clone())
                }
                View::Hex(hex) => SaveContent::Bytes(hex.data.clone()),
                View::Media(media) => SaveContent::Shared(media.data().clone()),
                View::Model(model) => SaveContent::Shared(model.data().clone()),
                View::Links(links) => SaveContent::Built(links.data()),
                View::Cave(cave) => SaveContent::Shared(cave.data().clone()),
            },
            compression: self.compression,
            revision: self.revision(),
        }
    }

    /// Was nach einem Absturz zurückkommen soll, wenn es kein Text ist
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match &self.view {
            View::Text {
                editor,
                codec: Some(codec),
                rebuilt: true,
                ..
            } => codec.encode(&editor.buffer.rope().to_string()).ok(),
            View::Text { .. } => None,
            View::Hex(hex) => Some(hex.data.clone()),
            View::Media(media) => Some(media.data().to_vec()),
            View::Model(model) => Some(model.data().to_vec()),
            View::Links(links) => links.data().ok(),
            View::Cave(_) => None,
        }
    }

    pub fn restore_bytes(&mut self, data: Vec<u8>) {
        if let View::Media(media) = &mut self.view
            && media.change(data.clone()).is_ok()
        {
            return;
        }
        if let View::Links(links) = &mut self.view
            && links.change(&data).is_ok()
        {
            return;
        }
        if let View::Model(model) = &mut self.view
            && model.change(data.clone()).is_ok()
        {
            return;
        }
        if let View::Text {
            editor,
            codec,
            rebuilt,
            ..
        } = &mut self.view
            && let Some(Ok((new, text))) = Codec::open(&data)
        {
            let all = editor.buffer.rope().len_chars();
            editor.buffer.replace(0..all, &text);
            editor.buffer.mark_unsaved();
            *codec = Some(Arc::new(new));
            *rebuilt = true;
            return;
        }
        let mut hex = HexView::new(data);
        hex.read_only = self.read_only.is_some();
        hex.mark_unsaved();
        self.view = View::Hex(hex);
    }

    pub fn check_disk(&mut self) {
        if let Source::File(path) = &self.source {
            let now = disk_time(path);
            self.changed_on_disk = now.is_some() && now != self.disk_time;
        }
    }

    pub fn status(&self) -> String {
        match &self.view {
            View::Text { editor, codec, .. } => {
                let (line, column) = editor.buffer.position(editor.buffer.selection().head);
                let format = codec.as_ref().map_or("Text", |c| c.name());
                format!(
                    "Line {}, column {}   {} lines   {format}",
                    line + 1,
                    column + 1,
                    editor.buffer.rope().len_lines()
                )
            }
            View::Hex(hex) => {
                let kind = formats::edit::describe(&self.source.name(), &hex.data);
                format!("{}   {kind}", hex.status())
            }
            View::Media(media) => media.status(),
            View::Model(model) => model.status(),
            View::Links(links) => links.status(),
            View::Cave(cave) => cave.status(),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if let Some(reason) = self.read_only.as_ref().filter(|r| !r.is_empty()) {
            ui.colored_label(WARNING, reason);
        }
        if let Some(error) = &self.error {
            ui.colored_label(BAD, format!("Not saved: {error}"));
        }
        self.find_bar(ui);
        match &mut self.view {
            View::Hex(hex) => hex.ui(ui),
            View::Media(media) => media.ui(ui),
            View::Model(model) => model.ui(ui),
            View::Links(links) => links.ui(ui),
            View::Cave(cave) => cave.ui(ui),
            View::Text {
                editor,
                codec,
                tree,
                graph,
                rebuilt,
            } => {
                if let Some(change) = nodes(ui, editor, codec, graph, self.read_only.is_some()) {
                    *rebuilt |= change;
                    return;
                }
                if codec.is_some() {
                    let mut show = tree.is_some();
                    if ui.checkbox(&mut show, "Tree view").changed() {
                        *tree = show.then(|| (u64::MAX, Err(String::new())));
                    }
                }
                if let Some((revision, doc)) = tree {
                    if *revision != editor.buffer.revision() {
                        *revision = editor.buffer.revision();
                        let text = editor.buffer.rope().to_string();
                        *doc = Doc::parse(&text).map_err(|e| e.to_string());
                    }
                    let mut target = None;
                    eframe::egui::Panel::left("baum")
                        .resizable(true)
                        .default_size(300.0)
                        .show(ui, |ui| {
                            eframe::egui::ScrollArea::both()
                                .auto_shrink([false, false])
                                .show(ui, |ui| match doc {
                                    Ok(doc) => show_doc(ui, "Content", doc, &mut target),
                                    Err(e) => _ = ui.colored_label(BAD, e.as_str()),
                                });
                        });
                    if let Some(line) = target {
                        editor.go_to(line, 0);
                    }
                }
                let response = editor.ui(ui);
                if ui.memory(|m| m.focused().is_none()) {
                    response.request_focus();
                }
            }
        }
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        let read_only = self.read_only.is_some();
        let View::Text { editor, .. } = &mut self.view else {
            return;
        };
        let find = &mut self.find;
        if !find.is_open {
            editor.matches.clear();
            find.searched = None;
            return;
        }
        let (mut next, mut previous, mut one, mut all) = (false, false, false, false);
        ui.horizontal_wrapped(|ui| {
            let edit = TextEdit::singleline(&mut find.query)
                .desired_width(200.0)
                .hint_text("Find");
            let field = ui.add(edit);
            if std::mem::take(&mut find.focus) {
                field.request_focus();
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                next = !ui.input(|i| i.modifiers.shift);
                previous = !next;
                field.request_focus();
            }
            previous |= ui.button("Previous").on_hover_text("Shift+F3").clicked();
            next |= ui.button("Next").on_hover_text("F3").clicked();
            ui.checkbox(&mut find.match_case, "Aa")
                .on_hover_text("Match case");
            ui.label(format!("{} matches", editor.matches.len()));
            if !read_only && !editor.read_only {
                ui.add(
                    TextEdit::singleline(&mut find.replacement)
                        .desired_width(200.0)
                        .hint_text("Replace with"),
                );
                one = ui.button("Replace").clicked();
                all = ui.button("Replace all").clicked();
            }
            if ui.button("Close").clicked() {
                find.is_open = false;
            }
        });
        next |= ui.input_mut(|i| i.consume_key(Default::default(), Key::F3));
        previous |= ui.input_mut(|i| i.consume_key(eframe::egui::Modifiers::SHIFT, Key::F3));
        let state = (
            editor.buffer.revision(),
            find.query.clone(),
            find.match_case,
        );
        if find.searched.as_ref() != Some(&state) {
            editor.matches = editor.buffer.find(&find.query, find.match_case);
            find.searched = Some(state);
        }
        let selected = editor.buffer.selection().range();
        if one && editor.matches.contains(&selected) {
            editor.buffer.replace(selected.clone(), &find.replacement);
            editor.matches = editor.buffer.find(&find.query, find.match_case);
            next = true;
        } else {
            next |= one;
        }
        if all {
            let ranges = editor.matches.clone();
            editor.buffer.replace_ranges(&ranges, &find.replacement);
        }
        let selected = editor.buffer.selection().range();
        let target = if next {
            let after = editor.matches.iter().find(|m| m.start >= selected.end);
            after.or(editor.matches.first())
        } else if previous {
            let before = editor
                .matches
                .iter()
                .rev()
                .find(|m| m.end <= selected.start);
            before.or(editor.matches.last())
        } else {
            None
        };
        if let Some(range) = target.cloned() {
            editor.select(range);
        }
    }
}

fn show_doc(ui: &mut Ui, name: &str, doc: &Doc, target: &mut Option<usize>) {
    use formats::text::Kind;
    let children: Vec<(String, &Doc)> = match &doc.kind {
        Kind::Scalar { text, .. } => {
            let tag = doc
                .tag
                .as_ref()
                .map_or(String::new(), |t| format!(" ({t})"));
            if ui.link(format!("{name}: {text}{tag}")).clicked() {
                *target = Some(doc.line.saturating_sub(1));
            }
            return;
        }
        Kind::Map(items) => items.iter().map(|(k, d)| (k.clone(), d)).collect(),
        Kind::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, d)| (label(i, d), d))
            .collect(),
    };
    let header = eframe::egui::CollapsingHeader::new(format!("{name}  [{}]", children.len()))
        .id_salt((name, doc.line))
        .default_open(name == "Content")
        .show(ui, |ui| {
            // mehr will eh keiner durchklicken, und egui baut sonst jede zeile jedes mal neu
            for (name, child) in children.iter().take(1000) {
                show_doc(ui, name, child, target);
            }
            if children.len() > 1000 {
                ui.weak(format!("… and {} more, see text", children.len() - 1000));
            }
        });
    if header.header_response.double_clicked() {
        *target = Some(doc.line.saturating_sub(1));
    }
}

/// Bei Listen von Objekten hilft ein Name mehr als die Nummer.
fn label(index: usize, doc: &Doc) -> String {
    for key in ["Name", "name", "Gyaml", "__RowId", "Hash"] {
        if let Some(Doc {
            kind: formats::text::Kind::Scalar { text, .. },
            ..
        }) = doc.get(key)
        {
            return format!("{index}: {text}");
        }
    }
    index.to_string()
}
