//! Eingebaute Doku. Die Texte liegen als kleines Markdown in docs/, hier werden sie gezeichnet.
use std::{collections::HashMap, sync::Arc};

use eframe::egui::{
    Align, Button, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Grid, Key, Label,
    Margin, Panel, RichText, ScrollArea, Sense, Stroke, TextEdit, TextFormat, Ui, text::LayoutJob,
};
use project::{Workspace, easy::Place};

use crate::{
    demos::Demos,
    editor::colorize,
    reference::{Reference, table_text},
};

const TEXT: Color32 = Color32::from_gray(205);
pub const ACCENT: Color32 = Color32::from_rgb(0x6f, 0xc3, 0xdf);
/// Blau ist die Sprache, grün ist das Spiel, überall in der Doku
pub const CPP: Color32 = Color32::from_rgb(0x6a, 0xa9, 0xf5);
pub const TOTK: Color32 = Color32::from_rgb(0x5f, 0xd0, 0xa0);
const CARD: Color32 = Color32::from_rgb(0x26, 0x2b, 0x30);
const CODE: Color32 = Color32::from_rgb(0x16, 0x18, 0x1b);
const SIZE: f32 = 15.0;

/// Kurzname, Reiter, Gruppe in der Seitenleiste und Text
type File = (&'static str, Track, &'static str, &'static str);

const FILES: &[File] = &[
    (
        "welcome",
        Track::Start,
        "First steps",
        include_str!("../docs/welcome.md"),
    ),
    (
        "setup",
        Track::Start,
        "First steps",
        include_str!("../docs/setup.md"),
    ),
    (
        "first",
        Track::Start,
        "First steps",
        include_str!("../docs/first.md"),
    ),
    (
        "trouble",
        Track::Start,
        "Help",
        include_str!("../docs/trouble.md"),
    ),
    (
        "share",
        Track::Start,
        "Help",
        include_str!("../docs/share.md"),
    ),
    (
        "keys",
        Track::Start,
        "Help",
        include_str!("../docs/keys.md"),
    ),
    (
        "basics",
        Track::Cpp,
        "Learn C++",
        include_str!("../docs/basics.md"),
    ),
    (
        "more",
        Track::Cpp,
        "Learn C++",
        include_str!("../docs/more.md"),
    ),
    (
        "game",
        Track::Totk,
        "How the game works",
        include_str!("../docs/game.md"),
    ),
    (
        "how",
        Track::Totk,
        "How the game works",
        include_str!("../docs/how.md"),
    ),
    (
        "actors",
        Track::Totk,
        "How the game works",
        include_str!("../docs/actors.md"),
    ),
    (
        "link",
        Track::Totk,
        "How the game works",
        include_str!("../docs/link.md"),
    ),
    (
        "offsets",
        Track::Totk,
        "How the game works",
        include_str!("../docs/offsets.md"),
    ),
    (
        "own",
        Track::Totk,
        "Write TotK code",
        include_str!("../docs/own.md"),
    ),
    (
        "world",
        Track::Totk,
        "Write TotK code",
        include_str!("../docs/world.md"),
    ),
    (
        "find",
        Track::Totk,
        "Write TotK code",
        include_str!("../docs/find.md"),
    ),
    (
        "advanced",
        Track::Totk,
        "Write TotK code",
        include_str!("../docs/advanced.md"),
    ),
    (
        "patches",
        Track::Totk,
        "Write TotK code",
        include_str!("../docs/patches.md"),
    ),
    (
        "files",
        Track::Totk,
        "Without code",
        include_str!("../docs/files.md"),
    ),
    (
        "media",
        Track::Totk,
        "Without code",
        include_str!("../docs/media.md"),
    ),
    (
        "worldmap",
        Track::Totk,
        "Without code",
        include_str!("../docs/worldmap.md"),
    ),
    (
        "formats",
        Track::Totk,
        "Without code",
        include_str!("../docs/formats.md"),
    ),
    (
        "actorlist",
        Track::Totk,
        "Look up",
        include_str!("../docs/actorlist.md"),
    ),
    (
        "offsetlist",
        Track::Totk,
        "Look up",
        include_str!("../docs/offsetlist.md"),
    ),
    (
        "fieldlist",
        Track::Totk,
        "Look up",
        include_str!("../docs/fieldlist.md"),
    ),
    (
        "words",
        Track::Totk,
        "Look up",
        include_str!("../docs/words.md"),
    ),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Track {
    #[default]
    Start,
    Cpp,
    Totk,
}

impl Track {
    const ALL: [Self; 3] = [Self::Start, Self::Cpp, Self::Totk];

    fn name(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Cpp => "Learn C++",
            Self::Totk => "TotK",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Start => "For everyone",
            Self::Cpp => "The language. Works in every C++ program.",
            Self::Totk => "The game. Only works in Tears of the Kingdom.",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Start => Color32::from_gray(190),
            Self::Cpp => CPP,
            Self::Totk => TOTK,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Easy,
    Main,
    Tools,
    Settings,
    Testing,
    Symbols,
    /// Spieldateien mit dieser Suche
    Files(String),
    Insert(Place, String),
    /// Spielcode an diesem Offset, erst die Version
    Code(String, u32),
    Hook(String, u32),
}

fn action(name: &str) -> Option<Action> {
    Some(match name {
        "easy" => Action::Easy,
        "main" => Action::Main,
        "tools" => Action::Tools,
        "settings" => Action::Settings,
        "testing" => Action::Testing,
        "symbols" => Action::Symbols,
        _ => {
            let (kind, rest) = name.split_once(':')?;
            let offset = || u32::from_str_radix(rest.trim_start_matches("0x"), 16).ok();
            match kind {
                "files" => Action::Files(rest.into()),
                "code" => Action::Code("1.0.0".into(), offset()?),
                "hook" => Action::Hook("1.0.0".into(), offset()?),
                _ => return None,
            }
        }
    })
}

#[derive(Debug)]
enum Block {
    Heading(String),
    Text(String),
    Bullets(Vec<String>),
    Steps(Vec<String>),
    Table(Vec<Vec<String>>),
    Code(String, bool, Option<Place>),
    /// Überschrift, Farbe und Text
    Note(&'static str, Color32, String),
    Do(Action, String),
    Card(usize, String, String),
    Demo(String),
    /// Tabelle aus reference.rs
    Live(String),
}

struct Chapter {
    id: &'static str,
    track: Track,
    group: &'static str,
    title: String,
    blocks: Vec<Block>,
}

fn chapter_index(id: &str) -> Option<usize> {
    FILES.iter().position(|f| f.0 == id)
}

fn chapter_title(index: usize) -> &'static str {
    let first = FILES[index].3.lines().next().unwrap_or_default();
    first.trim_start_matches("# ")
}

fn parse(text: &str) -> Result<Vec<Block>, String> {
    let mut blocks = Vec::new();
    let mut lines = text.lines().skip(1).peekable();
    while let Some(line) = lines.next() {
        let line = line.trim_end();
        // alle folgenden zeilen, die zum selben block gehören
        let mut more = |first: &str, start: &dyn Fn(&str) -> Option<String>| {
            let mut all = vec![start(first).unwrap_or_default()];
            while let Some(next) = lines.peek().and_then(|l| start(l)) {
                all.push(next);
                lines.next();
            }
            all
        };
        if line.is_empty() {
            continue;
        } else if let Some(heading) = line.strip_prefix("## ") {
            blocks.push(Block::Heading(heading.into()));
        } else if line.starts_with("- ") {
            let item = |l: &str| l.strip_prefix("- ").map(str::to_owned);
            blocks.push(Block::Bullets(more(line, &item)));
        } else if line.starts_with("1. ") {
            let item = |l: &str| {
                let (number, rest) = l.split_once(". ")?;
                number.parse::<u32>().ok().map(|_| rest.to_owned())
            };
            blocks.push(Block::Steps(more(line, &item)));
        } else if line.starts_with('|') {
            let row = |l: &str| l.strip_prefix('|').map(str::to_owned);
            let rows = more(line, &row);
            let cells = |r: &String| {
                let r = r.trim().trim_end_matches('|');
                r.split(" | ").map(|c| c.trim().to_owned()).collect()
            };
            blocks.push(Block::Table(rows.iter().map(cells).collect()));
        } else if let Some(kind) = line.strip_prefix("```") {
            let (language, place) = kind.split_once(' ').unwrap_or((kind, ""));
            let place = match place {
                "" => None,
                "top" => Some(Place::Top),
                "calc" => Some(Place::Calc),
                "input" => Some(Place::Input),
                "draw" => Some(Place::Draw),
                other => return Err(format!("Platz {other}")),
            };
            let code: Vec<&str> = lines.by_ref().take_while(|l| *l != "```").collect();
            blocks.push(Block::Code(code.join("\n"), language == "cpp", place));
        } else if let Some(note) = line.strip_prefix("> ") {
            let (kind, text) = note.split_once(": ").ok_or(note)?;
            let (head, color) = match kind {
                "tip" => ("Tip", Color32::from_rgb(0x6c, 0xc6, 0x8a)),
                "warn" => ("Careful", Color32::from_rgb(0xe5, 0xc0, 0x4b)),
                "game" => ("Good to know", ACCENT),
                other => return Err(format!("Hinweis {other}")),
            };
            blocks.push(Block::Note(head, color, text.into()));
        } else if let Some(inner) = line.strip_prefix("{{").and_then(|l| l.strip_suffix("}}"))
            && !inner.starts_with("link ")
        {
            let (kind, rest) = inner.split_once(' ').ok_or(inner)?;
            let parts: Vec<&str> = rest.split(" | ").collect();
            blocks.push(match (kind, parts.as_slice()) {
                ("demo", [name]) if Demos::NAMES.contains(name) => Block::Demo((*name).into()),
                ("live", [name]) if Reference::NAMES.contains(name) => Block::Live((*name).into()),
                ("do", [name, label]) => Block::Do(action(name).ok_or(*name)?, (*label).into()),
                ("card", [id, title, text]) => Block::Card(
                    chapter_index(id).ok_or(*id)?,
                    (*title).into(),
                    (*text).into(),
                ),
                _ => return Err(inner.into()),
            });
        } else {
            blocks.push(Block::Text(line.into()));
        }
    }
    Ok(blocks)
}

/// Text mit **fett**, `Code` und Verweisen auf andere Kapitel, dazu die Zeichenbereiche der Verweise
fn inline(text: &str, size: f32, color: Color32) -> (LayoutJob, Vec<(usize, usize, usize)>) {
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let normal = TextFormat {
        line_height: Some(size * 1.5),
        ..TextFormat::simple(FontId::proportional(size), color)
    };
    let mut rest = text;
    while !rest.is_empty() {
        let marks = ["**", "`", "{{link "];
        let next = marks.iter().filter_map(|m| Some((rest.find(m)?, *m))).min();
        let Some((at, mark)) = next else {
            job.append(rest, 0.0, normal);
            break;
        };
        job.append(&rest[..at], 0.0, normal.clone());
        rest = &rest[at + mark.len()..];
        let end = if mark == "{{link " { "}}" } else { mark };
        let (inside, after) = rest.split_once(end).unwrap_or((rest, ""));
        let mut format = normal.clone();
        match mark {
            "**" => format.color = Color32::WHITE,
            "`" => {
                format.font_id = FontId::monospace(size - 1.0);
                format.background = Color32::from_gray(48);
                format.color = Color32::from_rgb(0xe6, 0xc0, 0x9a);
            }
            _ => {
                let index = chapter_index(inside).unwrap_or(0);
                let start = job.text.chars().count();
                let title = chapter_title(index);
                links.push((start, start + title.chars().count(), index));
                format.color = ACCENT;
                format.underline = Stroke::new(1.0, ACCENT);
                job.append(title, 0.0, format);
                rest = after;
                continue;
            }
        }
        job.append(inside, 0.0, format);
        rest = after;
    }
    (job, links)
}

#[derive(Default)]
pub struct Docs {
    chapters: Vec<Chapter>,
    current: usize,
    /// Überschrift, zu der gescrollt werden soll
    target: Option<String>,
    to_top: bool,
    query: String,
    code: HashMap<String, LayoutJob>,
    demos: Demos,
    reference: Reference,
    track: Track,
}

impl Docs {
    fn load(&mut self) {
        if self.chapters.is_empty() {
            let chapters = FILES.iter().map(|(id, track, group, text)| Chapter {
                id,
                track: *track,
                group,
                title: text.lines().next().unwrap_or_default()[2..].to_owned(),
                blocks: parse(text).unwrap_or_default(),
            });
            self.chapters = chapters.collect();
        }
    }

    pub fn go(&mut self, index: usize) {
        self.current = index;
        self.track = FILES[index].1;
        self.target = None;
        self.to_top = true;
    }

    pub fn ui(&mut self, ui: &mut Ui, workspace: Option<&Arc<Workspace>>) -> Option<Action> {
        self.load();
        Panel::left("doc_chapters")
            .resizable(false)
            .exact_size(240.0)
            .show(ui, |ui| self.sidebar(ui));
        self.chapter(ui, workspace)
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.add(
            TextEdit::singleline(&mut self.query)
                .desired_width(f32::INFINITY)
                .hint_text("Search the documentation"),
        );
        ui.add_space(4.0);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.query.trim().is_empty() {
                    self.contents(ui);
                } else {
                    self.results(ui);
                }
            });
    }

    fn contents(&mut self, ui: &mut Ui) {
        let mut chosen = None;
        let mut group = "";
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for track in Track::ALL {
                let on = track == self.track;
                let text = RichText::new(track.name()).size(13.5).color(if on {
                    Color32::BLACK
                } else {
                    track.color()
                });
                let fill = if on {
                    track.color()
                } else {
                    Color32::from_gray(45)
                };
                let width = [58.0, 82.0, 58.0][track as usize];
                let button = Button::new(text).fill(fill).min_size([width, 28.0].into());
                if ui.add(button).clicked() && !on {
                    let first = self.chapters.iter().position(|c| c.track == track);
                    chosen = first;
                }
            }
        });
        ui.add_space(2.0);
        ui.weak(self.track.about());
        let color = self.track.color();
        for (i, chapter) in self.chapters.iter().enumerate() {
            if chapter.track != self.track {
                continue;
            }
            if chapter.group != group {
                group = chapter.group;
                ui.add_space(10.0);
                ui.label(RichText::new(group).size(12.5).color(color));
            }
            let text = RichText::new(&chapter.title).size(14.0);
            let row = Button::selectable(i == self.current, text).wrap();
            if ui.add(row).clicked() {
                chosen = Some(i);
            }
        }
        if let Some(i) = chosen {
            self.go(i);
        }
    }

    fn results(&mut self, ui: &mut Ui) {
        let query = self.query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut chosen = None;
        let mut any = false;
        for (i, (_, track, _, text)) in FILES.iter().enumerate() {
            let sections = text.split("\n## ").enumerate();
            let hits: Vec<&str> = sections
                .filter(|(_, s)| {
                    let s = s.to_lowercase();
                    words.iter().all(|w| s.contains(w))
                })
                .map(|(n, s)| {
                    let head = s.lines().next().unwrap_or_default();
                    if n == 0 { "" } else { head }
                })
                .collect();
            // die großen tabellen stehen nicht im kapiteltext
            let live = text
                .split("{{live ")
                .nth(1)
                .and_then(|t| t.split('}').next());
            let in_table = |line: &str| {
                let line = line.to_lowercase();
                words.iter().all(|w| line.contains(w))
            };
            let in_table = live.is_some_and(|t| table_text(t).lines().any(in_table));
            if hits.is_empty() && !in_table {
                continue;
            }
            any = true;
            ui.add_space(8.0);
            let title = RichText::new(chapter_title(i))
                .size(14.0)
                .color(track.color());
            if ui.add(Button::selectable(false, title).wrap()).clicked() {
                chosen = Some((i, None));
            }
            for head in hits.into_iter().filter(|h| !h.is_empty()) {
                ui.indent((i, head), |ui| {
                    if ui.add(Button::selectable(false, head).wrap()).clicked() {
                        chosen = Some((i, Some(head.to_owned())));
                    }
                });
            }
        }
        if !any {
            ui.weak("Nothing found. Try a simpler word.");
        }
        if let Some((i, head)) = chosen {
            self.go(i);
            self.target = head;
        }
    }

    fn chapter(&mut self, ui: &mut Ui, workspace: Option<&Arc<Workspace>>) -> Option<Action> {
        let mut action = None;
        let mut go = None;
        let index = self.current;
        let mut area = ScrollArea::vertical()
            .id_salt(self.chapters[index].id)
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.to_top) {
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(28, 18))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(760.0));
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let chapter = &self.chapters[index];
                    let track = chapter.track;
                    ui.horizontal(|ui| {
                        let name = RichText::new(track.name()).size(12.5).color(Color32::BLACK);
                        Frame::new()
                            .fill(track.color())
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(7, 2))
                            .show(ui, |ui| ui.label(name));
                        ui.weak(track.about());
                    });
                    ui.label(
                        RichText::new(&chapter.title)
                            .size(30.0)
                            .color(Color32::WHITE),
                    );
                    for (i, block) in chapter.blocks.iter().enumerate() {
                        ui.push_id((index, i), |ui| match block {
                            Block::Demo(name) => {
                                if let Some(a) = self.demos.ui(ui, name) {
                                    action = Some(a);
                                }
                            }
                            Block::Live(name) => {
                                if let Some(a) = self.reference.ui(ui, name, workspace) {
                                    action = Some(a);
                                }
                            }
                            Block::Heading(text) => {
                                ui.add_space(14.0);
                                let head = RichText::new(text).size(21.0).color(Color32::WHITE);
                                let response = ui.label(head);
                                if self.target.as_ref() == Some(text) {
                                    response.scroll_to_me(Some(Align::TOP));
                                    self.target = None;
                                }
                            }
                            _ => draw(ui, block, &mut self.code, &mut action, &mut go),
                        });
                    }
                    ui.add_space(20.0);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if index > 0 && ui.button("Previous chapter").clicked() {
                            go = Some(index - 1);
                        }
                        if index + 1 < FILES.len() {
                            let text = format!("Next: {}", chapter_title(index + 1));
                            if ui.button(RichText::new(text).size(SIZE)).clicked() {
                                go = Some(index + 1);
                            }
                        }
                    });
                    ui.add_space(30.0);
                });
        });
        if let Some(index) = go {
            self.go(index);
        }
        action
    }
}

fn paragraph(ui: &mut Ui, text: &str, color: Color32, go: &mut Option<usize>) {
    let (job, links) = inline(text, SIZE, color);
    if links.is_empty() {
        ui.add(Label::new(job).wrap());
        return;
    }
    let label = Label::new(job).wrap().sense(Sense::click());
    let (pos, galley, response) = label.layout_in_ui(ui);
    ui.painter().galley(pos, galley.clone(), color);
    if let Some(pointer) = response.hover_pos() {
        let at: usize = galley.cursor_from_pos(pointer - pos).index.into();
        if let Some((.., chapter)) = links.iter().find(|(a, b, _)| (*a..=*b).contains(&at)) {
            ui.set_cursor_icon(CursorIcon::PointingHand);
            if response.clicked() {
                *go = Some(*chapter);
            }
        }
    }
}

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
}

pub fn code_frame() -> Frame {
    Frame::new()
        .fill(CODE)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(14, 10))
}

fn draw(
    ui: &mut Ui,
    block: &Block,
    jobs: &mut HashMap<String, LayoutJob>,
    action: &mut Option<Action>,
    go: &mut Option<usize>,
) {
    match block {
        Block::Text(text) => paragraph(ui, text, TEXT, go),
        Block::Bullets(items) => {
            for item in items {
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size([18.0, 22.0].into(), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 2.5, ACCENT);
                    ui.vertical(|ui| paragraph(ui, item, TEXT, go));
                });
            }
        }
        Block::Steps(items) => {
            for (i, item) in items.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size([26.0, 24.0].into(), Sense::hover());
                    let painter = ui.painter();
                    painter.circle_filled(rect.center(), 11.0, Color32::from_rgb(0x2c, 0x55, 0x66));
                    painter.text(
                        rect.center(),
                        eframe::egui::Align2::CENTER_CENTER,
                        i + 1,
                        FontId::proportional(13.0),
                        Color32::WHITE,
                    );
                    ui.vertical(|ui| paragraph(ui, item, TEXT, go));
                });
            }
        }
        Block::Note(head, color, text) => {
            let shown = Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin {
                    left: 18,
                    right: 14,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(*head).color(*color));
                    paragraph(ui, text, TEXT, go);
                });
            let mut bar = shown.response.rect;
            bar.set_width(4.0);
            ui.painter().rect_filled(bar, 2.0, *color);
        }
        Block::Table(rows) => table(ui, rows),
        Block::Code(code, cpp, place) => {
            code_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(place) = place {
                    ui.label(RichText::new(place_name(*place)).size(12.5).color(ACCENT));
                }
                let job = jobs.entry(code.clone()).or_insert_with(|| {
                    let font = FontId::new(14.0, FontFamily::Monospace);
                    if *cpp {
                        colorize(code, font)
                    } else {
                        let color = Color32::from_gray(212);
                        LayoutJob::simple(code.clone(), font, color, f32::INFINITY)
                    }
                });
                ScrollArea::horizontal().show(ui, |ui| {
                    ui.add(Label::new(job.clone()).extend().selectable(true));
                });
                ui.horizontal(|ui| {
                    if ui.small_button("Copy").clicked() {
                        ui.copy_text(code.clone());
                    }
                    if let Some(place) = place
                        && ui.small_button("Put into my main.cpp").clicked()
                    {
                        *action = Some(Action::Insert(*place, code.clone()));
                    }
                });
            });
        }
        Block::Do(what, label) => {
            let text = RichText::new(label).size(SIZE).color(Color32::WHITE);
            let button = Button::new(text)
                .fill(Color32::from_rgb(0x1f, 0x5f, 0x78))
                .min_size([0.0, 32.0].into());
            if ui.add(button).clicked() {
                *action = Some(what.clone());
            }
        }
        Block::Card(chapter, title, text) => {
            let shown = Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let plain = |text| Label::new(text).selectable(false).wrap();
                    ui.add(plain(RichText::new(title).size(17.0).color(ACCENT)));
                    ui.add(plain(RichText::new(text).size(SIZE).color(TEXT)));
                });
            let response = ui.interact(
                shown.response.rect,
                ui.scope_id().with("card"),
                Sense::click(),
            );
            let name = title.clone();
            response.widget_info(|| {
                let kind = eframe::egui::Role::Button;
                eframe::egui::WidgetInfo::labeled(kind, true, name.clone())
            });
            if response.hovered() || response.has_focus() {
                ui.set_cursor_icon(CursorIcon::PointingHand);
                let line = Stroke::new(1.5, ACCENT);
                let inside = eframe::egui::StrokeKind::Inside;
                ui.painter().rect_stroke(response.rect, 8.0, line, inside);
            }
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if response.clicked() || enter {
                *go = Some(*chapter);
            }
        }
        Block::Heading(_) | Block::Demo(_) | Block::Live(_) => {}
    }
}

fn place_name(place: Place) -> &'static str {
    match place {
        Place::Top => "above OnCalc",
        Place::Calc => "in OnCalc, at the end",
        Place::Input => "in OnInput, at the start",
        Place::Draw => "in OnDraw, at the start",
    }
}

fn table(ui: &mut Ui, rows: &[Vec<String>]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let longest = |c: usize| {
        let cells = rows.iter().filter_map(|r| r.get(c));
        cells.map(|t| t.chars().count()).max().unwrap_or(1) as f32
    };
    // kurze spalten so breit wie nötig, die letzte kriegt den rest
    let room = ui.available_width() - 14.0 * (columns - 1) as f32 - 24.0;
    let mut widths: Vec<f32> = (0..columns).map(|c| longest(c) * 8.0 + 8.0).collect();
    let first: f32 = widths[..columns - 1].iter().sum();
    let most = room * 0.66;
    if first > most {
        for w in &mut widths[..columns - 1] {
            *w *= most / first;
        }
    }
    let used: f32 = widths[..columns - 1].iter().sum();
    widths[columns - 1] = room - used;
    Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            Grid::new("table")
                .num_columns(columns)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    for (r, row) in rows.iter().enumerate() {
                        for (cell, width) in row.iter().zip(&widths) {
                            let color = if r == 0 { ACCENT } else { TEXT };
                            let (job, _) = inline(cell, SIZE - 1.0, color);
                            ui.vertical(|ui| {
                                ui.set_width(*width);
                                ui.add(Label::new(job).wrap());
                            });
                        }
                        ui.end_row();
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chapter_is_readable() {
        for (id, _, _, text) in FILES {
            assert!(text.starts_with("# "), "{id}");
            let blocks = parse(text).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(!blocks.is_empty(), "{id}");
            for link in text.split("{{link ").skip(1) {
                let link = link.split("}}").next().unwrap();
                assert!(chapter_index(link).is_some(), "{id}: {link}");
            }
        }
        for name in Demos::NAMES {
            let used = |f: &&File| f.3.contains(&format!("{{{{demo {name}}}}}"));
            assert!(FILES.iter().any(|f| used(&f)), "{name}");
        }
    }

    /// Alles, was man per Knopf in seine main.cpp setzen kann, muss zusammen bauen.
    #[test]
    fn examples_compile() {
        if !std::path::Path::new("C:/devkitPro/msys2").is_dir() {
            eprintln!("übersprungen: devkitPro fehlt");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let template = dir.path().join("Vorlage");
        project::unpack_template(&template).unwrap();
        let kind = project::ModKind::Exefs;
        let project = project::create_mod(dir.path(), "Docs", kind, Some(&template)).unwrap();
        let main = project.root.join(project::easy::MAIN);
        let mut text = std::fs::read_to_string(&main).unwrap();
        let mut count = 0;
        for (id, _, _, chapter) in FILES {
            for block in parse(chapter).unwrap() {
                if let Block::Code(code, _, Some(place)) = block {
                    match project::easy::insert_code(&text, place, &code) {
                        Ok(new) => text = new.0,
                        // Follow steht absichtlich in zwei kapiteln
                        Err(e) => assert!(e.contains("already"), "{id}: {e}"),
                    }
                    count += 1;
                }
            }
        }
        assert!(count > 8);
        std::fs::write(&main, text).unwrap();
        let mut found = Vec::new();
        let control = toolchain::Control::default();
        let options = build::Options::default();
        let result = build::build(&project, None, &options, &control, |l| {
            found.extend(l.diagnostic.filter(|d| d.file.ends_with("main.cpp")));
        });
        assert!(result.is_ok() && found.is_empty(), "{result:?} {found:?}");
    }
}
