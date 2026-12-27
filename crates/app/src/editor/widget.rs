use std::ops::Range;

use eframe::egui::{
    self, Align2, Color32, Event, EventFilter, FontId, IMEPurpose, ImeEvent, Key, Modifiers, Rect,
    Sense, Stroke, Ui, Vec2,
    output::IMEOutput,
    pos2,
    text::{CCursor, LayoutJob, TextFormat},
    vec2,
};

use super::{
    buffer::{Buffer, Selection},
    highlight::Highlighter,
};

const FONT: FontId = FontId::monospace(14.0);
const TEXT: Color32 = Color32::from_rgb(0xd4, 0xd4, 0xd4);
const BACKGROUND: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
const SELECTION: Color32 = Color32::from_rgb(0x26, 0x4f, 0x78);
const MATCH: Color32 = Color32::from_rgb(0x61, 0x4a, 0x1c);
const LINE_NUMBER: Color32 = Color32::from_rgb(0x85, 0x85, 0x85);
const PADDING: f32 = 8.0;
const LINK: Color32 = Color32::from_rgb(0x6c, 0xb6, 0xff);

pub struct CodeEditor {
    pub buffer: Buffer,
    highlighter: Option<Highlighter>,
    goal_column: Option<usize>,
    longest_line: usize,
    reveal_cursor: bool,
    rows_per_page: usize,
    language: Language,
    /// Fehler und Warnungen, Bereiche in Zeichen
    pub marks: Vec<Mark>,
    pub matches: Vec<Range<usize>>,
    pub read_only: bool,
    /// Pfade am Zeilenanfang (`pfad:12: text`) lassen sich mit Strg+Klick öffnen
    pub links: bool,
    pub clicked_link: Option<(String, Option<usize>)>,
    /// Zeichen unter der Maus
    pub hovered: Option<usize>,
    pub cursor_rect: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Cpp,
    Yaml,
    Plain,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub range: Range<usize>,
    pub color: Color32,
    pub message: String,
}

impl CodeEditor {
    pub fn new(ctx: &egui::Context, text: &str, language: Language) -> Self {
        Self {
            buffer: Buffer::new(text),
            highlighter: (language == Language::Cpp).then(|| Highlighter::new(ctx.clone())),
            language,
            marks: Vec::new(),
            matches: Vec::new(),
            read_only: false,
            links: false,
            clicked_link: None,
            hovered: None,
            cursor_rect: None,
            goal_column: None,
            longest_line: text.lines().map(|l| l.chars().count()).max().unwrap_or(0),
            reveal_cursor: false,
            rows_per_page: 30,
        }
    }

    pub fn is_highlighted(&self) -> bool {
        self.highlighter
            .as_ref()
            .is_none_or(Highlighter::is_current)
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.buffer.set_selection(Selection {
            anchor: range.start,
            head: range.end,
        });
        self.reveal_cursor = true;
    }

    pub fn go_to(&mut self, line: usize, column: usize) {
        let pos = self.buffer.offset(line, column);
        self.buffer.move_to(pos, false);
        self.reveal_cursor = true;
    }

    pub fn ui(&mut self, ui: &mut Ui) -> egui::Response {
        let id = ui.make_persistent_id("code_editor");
        if ui.memory(|m| m.has_focus(id)) {
            self.handle_input(ui);
        }
        let edits = self.buffer.take_edits();
        if !edits.is_empty() {
            let (line, _) = self.buffer.position(self.buffer.selection().head);
            self.longest_line = self.longest_line.max(self.buffer.line_len(line));
        }
        for edit in &edits {
            self.shift_marks(edit);
        }
        if let Some(highlighter) = &mut self.highlighter {
            highlighter.update(self.buffer.rope(), edits);
        }

        let (row_height, char_width) =
            ui.fonts_mut(|f| (f.row_height(&FONT).ceil(), f.glyph_width(&FONT, '0')));
        let lines = self.buffer.rope().len_lines();
        let gutter = char_width * lines.to_string().len().max(3) as f32 + 3.0 * PADDING;
        // tabs sind breiter als ein zeichen, deswegen etwas luft
        let size = vec2(
            gutter + char_width * (self.longest_line as f32 * 1.2 + 10.0),
            row_height * lines as f32,
        );
        ui.painter()
            .rect_filled(ui.available_rect_before_wrap(), 0.0, BACKGROUND);

        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                self.rows_per_page = (viewport.height() / row_height) as usize;
                let size = size.max(viewport.size());
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let response = ui.interact(rect, id, Sense::click_and_drag());
                self.paint(ui, &response, viewport, row_height, gutter);
                response
            })
            .inner
    }

    fn paint(
        &mut self,
        ui: &mut Ui,
        response: &egui::Response,
        viewport: Rect,
        row_height: f32,
        gutter: f32,
    ) {
        let rect = response.rect;
        let first = (viewport.top() / row_height).floor().max(0.0) as usize;
        let lines = self.buffer.rope().len_lines();
        let first = first.min(lines - 1);
        let last = ((viewport.bottom() / row_height).ceil() as usize).clamp(first + 1, lines);

        let rope = self.buffer.rope();
        let base = rope.line_to_byte(first);
        let end = rope.line_to_byte(last);
        let colors = match (&self.highlighter, self.language) {
            (Some(highlighter), _) => highlighter.colors(rope, base..end, TEXT),
            _ if self.links => link_colors(&rope.byte_slice(base..end).to_string()),
            (None, Language::Yaml) => yaml_colors(&rope.byte_slice(base..end).to_string()),
            _ => Vec::new(),
        };
        let galleys: Vec<_> = (first..last)
            .map(|line| {
                let start = rope.line_to_byte(line) - base;
                let job = layout_job(
                    &self.buffer.line_text(line),
                    colors.get(start..).unwrap_or(&[]),
                );
                ui.fonts_mut(|f| f.layout_job(job))
            })
            .collect();

        let text_x = rect.left() + gutter;
        let locate = |pos: egui::Pos2, buffer: &Buffer| {
            let line = ((pos.y - rect.top()) / row_height).max(0.0) as usize;
            let line = line.min(lines - 1);
            let column = match line.checked_sub(first).and_then(|i| galleys.get(i)) {
                Some(galley) => galley.cursor_from_pos(vec2(pos.x - text_x, 1.0)).index.0,
                None => 0,
            };
            buffer.offset(line, column)
        };
        self.handle_mouse(ui, response, locate);
        self.hovered = response
            .hover_pos()
            .filter(|p| p.x >= text_x)
            .map(|p| locate(p, &self.buffer));

        let selection = self.buffer.selection();
        let selected = selection.range();
        let (cursor_line, cursor_column) = self.buffer.position(selection.head);
        let focused = response.has_focus();
        let painter = ui.painter();
        let mut cursor_rect = None;
        for (line, galley) in (first..).zip(&galleys) {
            let y = rect.top() + line as f32 * row_height;
            let x_of = |column| text_x + galley.pos_from_cursor(CCursor::new(column)).left();
            let start = self.buffer.rope().line_to_char(line);
            let len = self.buffer.line_len(line);
            let area_of = |range: &Range<usize>| {
                (range.start <= start + len && range.end >= start).then(|| {
                    let from = x_of(range.start.saturating_sub(start));
                    let to = x_of((range.end - start).min(len)).max(from + 6.0);
                    Rect::from_min_max(pos2(from, y), pos2(to, y + row_height))
                })
            };
            for area in self.matches.iter().filter_map(area_of) {
                painter.rect_filled(area, 0.0, MATCH);
            }
            if !selected.is_empty() && selected.start <= start + len && selected.end > start {
                let from = x_of(selected.start.saturating_sub(start));
                let mut to = x_of((selected.end - start).min(len));
                if selected.end > start + len {
                    to += 6.0;
                }
                let area = Rect::from_min_max(pos2(from, y), pos2(to, y + row_height));
                painter.rect_filled(area, 0.0, SELECTION);
            }
            painter.galley(pos2(text_x, y), galley.clone(), TEXT);
            if self.links
                && let Some((path, _)) = link(&self.buffer.line_text(line))
            {
                let end = x_of(path.chars().count());
                let stroke = Stroke::new(1.0, LINK);
                painter.hline(text_x..=end, y + row_height - 1.0, stroke);
            }
            for mark in &self.marks {
                if let Some(area) = area_of(&mark.range) {
                    let stroke = Stroke::new(2.0, mark.color);
                    painter.line_segment([area.left_bottom(), area.right_bottom()], stroke);
                }
            }
            if line == cursor_line {
                cursor_rect = Some(Rect::from_min_size(
                    pos2(x_of(cursor_column), y),
                    vec2(2.0, row_height),
                ));
            }
        }

        let clip = ui.clip_rect();
        let gutter_rect =
            Rect::from_min_size(clip.left_top(), vec2(gutter - PADDING, clip.height()));
        painter.rect_filled(gutter_rect, 0.0, BACKGROUND);
        for line in first..last {
            let y = rect.top() + line as f32 * row_height;
            let color = if line == cursor_line {
                TEXT
            } else {
                LINE_NUMBER
            };
            painter.text(
                pos2(gutter_rect.right() - PADDING, y),
                Align2::RIGHT_TOP,
                line + 1,
                FONT,
                color,
            );
        }

        self.cursor_rect = cursor_rect;
        if let Some(cursor) = cursor_rect.filter(|_| focused) {
            if cursor.left() >= gutter_rect.right() {
                painter.line_segment(
                    [cursor.left_top(), cursor.left_bottom()],
                    Stroke::new(1.5, Color32::WHITE),
                );
            }
            ui.output_mut(|o| {
                o.ime = Some(IMEOutput {
                    purpose: IMEPurpose::Normal,
                    rect: clip,
                    cursor_rect: cursor,
                    should_interrupt_composition: false,
                });
            });
        }

        if std::mem::take(&mut self.reveal_cursor) {
            let job = layout_job(&self.buffer.line_text(cursor_line), &[]);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let x = galley.pos_from_cursor(CCursor::new(cursor_column)).left();
            let y = rect.top() + cursor_line as f32 * row_height;
            // links die breite der zeilennummern dazu, sonst liegt der cursor dahinter
            let target = Rect::from_min_max(
                pos2(rect.left() + x, y),
                pos2(text_x + x + 20.0, y + row_height),
            );
            ui.scroll_to_rect_animation(target, None, egui::style::ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
    }

    fn handle_mouse(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        locate: impl Fn(egui::Pos2, &Buffer) -> usize,
    ) {
        if response.hovered() {
            ui.set_cursor_icon(egui::CursorIcon::Text);
        }
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(response.id, FILTER);
            });
        }
        let ctrl = ui.input(|i| i.modifiers.command);
        if self.links
            && ctrl
            && let Some(pos) = response.hover_pos()
        {
            let (line, column) = self.buffer.position(locate(pos, &self.buffer));
            let found = link(&self.buffer.line_text(line)).map(|(p, l)| (p.to_owned(), l));
            if let Some((path, target)) = found.filter(|f| column < f.0.chars().count()) {
                ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    self.clicked_link = Some((path, target));
                }
            }
        }
        let Some(pos) = response.interact_pointer_pos() else {
            return;
        };
        let offset = locate(pos, &self.buffer);
        let shift = ui.input(|i| i.modifiers.shift);
        if response.triple_clicked() {
            let (line, _) = self.buffer.position(offset);
            self.buffer.set_selection(Selection {
                anchor: self.buffer.offset(line, 0),
                head: self.buffer.offset(line, usize::MAX),
            });
        } else if response.double_clicked() {
            self.buffer.set_selection(self.buffer.word_at(offset));
        } else if response.is_pointer_button_down_on() {
            let pressed = ui.input(|i| i.pointer.primary_pressed());
            let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
            if pressed {
                response.request_focus();
                self.buffer.move_to(offset, shift);
                self.goal_column = None;
            } else if moved && response.dragged() {
                self.buffer.move_to(offset, true);
            }
            let clip = ui.clip_rect();
            if response.dragged() && !clip.contains(pos) {
                self.reveal_cursor = true;
            }
        }
    }

    fn handle_input(&mut self, ui: &Ui) {
        for event in ui.input(|i| i.filtered_events(&FILTER)) {
            match event {
                Event::Text(_) | Event::Ime(_) | Event::Paste(_) if self.read_only => {}
                Event::Text(text) | Event::Ime(ImeEvent::Commit(text)) => {
                    if text != "\n" && text != "\r" {
                        self.buffer.insert(&text);
                        self.touched();
                    }
                }
                Event::Paste(text) => {
                    self.buffer.insert(&text);
                    self.touched();
                }
                Event::Copy | Event::Cut => {
                    if !self.buffer.selection().is_empty() {
                        ui.copy_text(self.buffer.selected_text());
                        if matches!(event, Event::Cut) && !self.read_only {
                            self.buffer.delete(false);
                            self.touched();
                        }
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => self.handle_key(key, modifiers),
                _ => {}
            }
        }
    }

    /// Bis neue Fehler von clangd kommen, sollen die alten an ihrer Stelle bleiben.
    fn shift_marks(&mut self, edit: &tree_sitter::InputEdit) {
        let start = self
            .buffer
            .rope()
            .byte_to_char(edit.start_byte.min(self.buffer.rope().len_bytes()));
        let moved = edit.new_end_byte as isize - edit.old_end_byte as isize;
        for mark in &mut self.marks {
            if mark.range.start > start {
                mark.range.start = mark.range.start.saturating_add_signed(moved);
                mark.range.end = mark.range.end.saturating_add_signed(moved);
            }
        }
    }

    pub fn touched(&mut self) {
        self.goal_column = None;
        self.reveal_cursor = true;
    }

    fn handle_key(&mut self, key: Key, modifiers: Modifiers) {
        // altgr kommt unter windows als strg+alt, das darf nie ein kürzel sein
        let ctrl = modifiers.ctrl && !modifiers.alt;
        let shift = modifiers.shift;
        let b = &mut self.buffer;
        let selection = b.selection();
        let head = selection.head;
        let (line, column) = b.position(head);
        let target = match key {
            Key::ArrowLeft if !selection.is_empty() && !shift && !ctrl => selection.range().start,
            Key::ArrowRight if !selection.is_empty() && !shift && !ctrl => selection.range().end,
            Key::ArrowLeft if ctrl => b.word_left(head),
            Key::ArrowRight if ctrl => b.word_right(head),
            Key::ArrowLeft => b.prev(head),
            Key::ArrowRight => b.next(head),
            Key::Home if ctrl => 0,
            Key::End if ctrl => b.rope().len_chars(),
            Key::Home => {
                let text = b.line_text(line);
                let indent = text.chars().take_while(|c| c.is_whitespace()).count();
                b.offset(line, if column == indent { 0 } else { indent })
            }
            Key::End => b.offset(line, usize::MAX),
            Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown => {
                let goal = *self.goal_column.get_or_insert(column);
                let step = match key {
                    Key::PageUp | Key::PageDown => self.rows_per_page.max(1),
                    _ => 1,
                };
                let up = matches!(key, Key::ArrowUp | Key::PageUp);
                let line = if up {
                    line.saturating_sub(step)
                } else {
                    line + step
                };
                let pos = b.offset(line, goal);
                b.move_to(pos, shift);
                self.reveal_cursor = true;
                return;
            }
            _ => {
                if self.read_only && !(ctrl && key == Key::A) {
                    return;
                }
                match key {
                    Key::Enter if !ctrl => b.newline(),
                    Key::Tab if !ctrl => {
                        let (from, to) = (selection.range().start, selection.range().end);
                        if shift || b.position(from).0 != b.position(to).0 {
                            b.indent(shift);
                        } else {
                            b.insert("    ");
                        }
                    }
                    Key::Backspace => b.backspace(ctrl),
                    Key::Delete => b.delete(ctrl),
                    Key::A if ctrl => {
                        b.set_selection(Selection {
                            anchor: 0,
                            head: b.rope().len_chars(),
                        });
                        return;
                    }
                    Key::Z if ctrl && !shift => _ = b.undo(),
                    Key::Y if ctrl => _ = b.redo(),
                    Key::Z if ctrl => _ = b.redo(),
                    _ => return,
                }
                self.touched();
                return;
            }
        };
        b.move_to(target, shift);
        self.touched();
    }
}

const FILTER: EventFilter = EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: false,
};

/// Pfad und Zeile aus `Pack/a.pack.zs//b.bgyml:12: text`, die Zeile darf fehlen
fn link(line: &str) -> Option<(&str, Option<usize>)> {
    let (place, _) = line.split_once(": ")?;
    let numbered = place.rsplit_once(':');
    let numbered = numbered.and_then(|(p, n)| Some((p, Some(n.parse().ok()?))));
    let (path, number) = numbered.unwrap_or((place, None));
    let (_, name) = path.rsplit_once('/')?;
    name.contains('.').then_some((path, number))
}

fn link_colors(text: &str) -> Vec<Color32> {
    let mut out = Vec::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let len = link(line).map_or(0, |l| l.0.len());
        out.extend((0..line.len()).map(|i| if i < len { LINK } else { TEXT }));
    }
    out
}

fn yaml_colors(text: &str) -> Vec<Color32> {
    let mut out = Vec::with_capacity(text.len());
    let (key, string) = (
        Color32::from_rgb(0x9c, 0xdc, 0xfe),
        Color32::from_rgb(0xce, 0x91, 0x78),
    );
    let (number, tag) = (
        Color32::from_rgb(0xb5, 0xce, 0xa8),
        Color32::from_rgb(0x4e, 0xc9, 0xb0),
    );
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let color = match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && !matches!(bytes[i], b'"' | b'\n') {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(bytes.len());
                if bytes.get(i) == Some(&b':') {
                    key
                } else {
                    string
                }
            }
            b' ' | b',' | b'[' | b']' | b'{' | b'}' | b':' | b'\n' | b'\r' => {
                i += 1;
                TEXT
            }
            first => {
                while i < bytes.len() && !b" ,[]{}:\n\r".contains(&bytes[i]) {
                    i += 1;
                }
                match first {
                    _ if bytes.get(i) == Some(&b':') => key,
                    b'!' => tag,
                    b'0'..=b'9' | b'-' => number,
                    _ => string,
                }
            }
        };
        out.resize(i.max(start + 1), color);
    }
    out
}

fn layout_job(text: &str, colors: &[Color32]) -> LayoutJob {
    let mut job = LayoutJob {
        break_on_newline: false,
        ..Default::default()
    };
    job.wrap.max_width = f32::INFINITY;
    let color_at = |i: usize| colors.get(i).copied().unwrap_or(TEXT);
    let mut start = 0;
    for (i, _) in text.char_indices().skip(1) {
        if color_at(i) != color_at(start) {
            job.append(
                &text[start..i],
                0.0,
                TextFormat::simple(FONT, color_at(start)),
            );
            start = i;
        }
    }
    job.append(
        &text[start..],
        0.0,
        TextFormat::simple(FONT, color_at(start)),
    );
    job
}
