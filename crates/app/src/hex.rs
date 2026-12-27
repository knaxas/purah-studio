use std::ops::Range;

use eframe::egui::{
    self, Align2, Color32, ComboBox, Event, EventFilter, FontId, Key, Rect, Sense, TextEdit, Ui,
    pos2, vec2,
};

use crate::shared::BAD;

const FONT: FontId = FontId::monospace(14.0);
const WIDTH: usize = 16;

pub struct HexView {
    pub data: Vec<u8>,
    cursor: usize,
    low_nibble: bool,
    /// Anderes Ende der Auswahl
    anchor: usize,
    insert: bool,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    query: String,
    kind: Search,
    message: String,
    changes: u64,
    saved: u64,
    pub read_only: bool,
    reveal: bool,
}

/// An dieser Stelle standen vorher `old` und danach `new`.
struct Edit {
    at: usize,
    old: Vec<u8>,
    new: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum Search {
    Hex,
    Text,
    Wide,
    Int,
    Float,
    Offset,
}

const KINDS: [(Search, &str); 6] = [
    (Search::Hex, "Hex bytes"),
    (Search::Text, "Text"),
    (Search::Wide, "Text, 2 bytes"),
    (Search::Int, "Number, 4 bytes"),
    (Search::Float, "Decimal number"),
    (Search::Offset, "Offset"),
];

fn hex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect();
    let digits = digits.filter(|d| d.len() % 2 == 0 && !d.is_empty())?;
    Some(digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}

impl Search {
    fn bytes(self, text: &str) -> Option<Vec<u8>> {
        let bytes = match self {
            Self::Hex => hex(text)?,
            Self::Text => text.as_bytes().to_vec(),
            Self::Wide => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Float => text.trim().parse::<f32>().ok()?.to_le_bytes().to_vec(),
            Self::Int => {
                let value = number(text)?;
                let value = u32::try_from(value).or(i32::try_from(value).map(|v| v as u32));
                value.ok()?.to_le_bytes().to_vec()
            }
            Self::Offset => return None,
        };
        (!bytes.is_empty()).then_some(bytes)
    }
}

fn number(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

impl HexView {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            cursor: 0,
            low_nibble: false,
            anchor: 0,
            insert: false,
            undo: Vec::new(),
            redo: Vec::new(),
            query: String::new(),
            kind: Search::Hex,
            message: String::new(),
            changes: 0,
            saved: 0,
            read_only: false,
            reveal: false,
        }
    }

    pub fn is_modified(&self) -> bool {
        self.changes != self.saved
    }

    pub fn revision(&self) -> u64 {
        self.changes
    }

    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }

    pub fn mark_unsaved(&mut self) {
        self.changes += 1;
    }

    pub fn go_to(&mut self, offset: usize) {
        // beim einfügen darf man auch ganz ans ende
        let last = self.data.len().saturating_sub(usize::from(!self.insert));
        self.cursor = offset.min(last);
        self.anchor = self.cursor;
        self.low_nibble = false;
        self.reveal = true;
    }

    /// Cursor bewegen, mit Umschalt bleibt das andere Ende stehen
    fn walk(&mut self, offset: usize, select: bool) {
        let anchor = self.anchor;
        self.go_to(offset);
        if select {
            self.anchor = anchor.min(self.data.len().saturating_sub(1));
        }
    }

    fn selection(&self) -> Range<usize> {
        let (a, b) = (self.cursor.min(self.anchor), self.cursor.max(self.anchor));
        a..(b + 1).min(self.data.len())
    }

    fn replace(&mut self, range: Range<usize>, new: Vec<u8>) {
        if self.read_only {
            return;
        }
        let at = range.start;
        let old = self.data.splice(range, new.iter().copied()).collect();
        self.undo.push(Edit { at, old, new });
        self.redo.clear();
        self.changes += 1;
    }

    fn turn_back(&mut self, forward: bool) {
        let list = if forward {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some(Edit { at, old, new }) = list.pop() else {
            return;
        };
        let (gone, back) = if forward { (&old, &new) } else { (&new, &old) };
        self.data.splice(at..at + gone.len(), back.iter().copied());
        self.changes += 1;
        self.go_to(at);
        let edit = Edit { at, old, new };
        if forward {
            self.undo.push(edit);
        } else {
            self.redo.push(edit);
        }
    }

    fn find(&mut self, back: bool) {
        self.message.clear();
        if self.kind == Search::Offset {
            match number(&self.query).and_then(|n| usize::try_from(n).ok()) {
                Some(at) if at < self.data.len() => self.go_to(at),
                _ => self.message = "This offset does not exist".into(),
            }
            return;
        }
        let Some(wanted) = self.kind.bytes(&self.query) else {
            self.message = "This cannot be searched".into();
            return;
        };
        let start = self.selection().start;
        let found = if back {
            let part = &self.data[..(start + wanted.len() - 1).min(self.data.len())];
            let near = memchr::memmem::rfind(part, &wanted);
            near.or_else(|| memchr::memmem::rfind(&self.data, &wanted))
        } else {
            let from = (start + 1).min(self.data.len());
            let near = memchr::memmem::find(&self.data[from..], &wanted);
            near.map(|i| i + from)
                .or_else(|| memchr::memmem::find(&self.data, &wanted))
        };
        match found {
            Some(at) => {
                self.go_to(at + wanted.len() - 1);
                self.anchor = at;
            }
            None => self.message = "Not found".into(),
        }
    }

    fn paste(&mut self, text: &str) {
        let Some(bytes) = hex(text) else {
            self.message = "Only hex bytes can be pasted here".into();
            return;
        };
        let at = self.selection().start;
        let end = if self.insert {
            at
        } else {
            (at + bytes.len()).min(self.data.len())
        };
        let len = bytes.len();
        self.replace(at..end, bytes);
        self.go_to(at + len);
    }

    fn delete(&mut self) {
        let range = self.selection();
        if range.is_empty() || self.read_only {
            return;
        }
        if self.insert {
            let at = range.start;
            self.replace(range, Vec::new());
            self.go_to(at);
        } else {
            // ohne einfügemodus darf sich nichts verschieben
            let zeros = vec![0; range.len()];
            self.replace(range, zeros);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let name = KINDS.iter().find(|k| k.0 == self.kind).map_or("", |k| k.1);
            ComboBox::from_id_salt("hexsuche")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (kind, name) in KINDS {
                        ui.selectable_value(&mut self.kind, kind, name);
                    }
                });
            let label = ui.label("Find");
            let field = ui
                .add(TextEdit::singleline(&mut self.query).desired_width(200.0))
                .labelled_by(label.id);
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.find(ui.input(|i| i.modifiers.shift));
                field.request_focus();
            }
            if ui.button("Previous").clicked() {
                self.find(true);
            }
            if ui.button("Next").clicked() {
                self.find(false);
            }
            ui.add_enabled_ui(!self.read_only, |ui| {
                ui.checkbox(&mut self.insert, "Insert").on_hover_text(
                    "Typing, pasting and deleting move everything behind it. Most game files break when sizes change.",
                );
            });
            if !self.message.is_empty() {
                ui.colored_label(BAD, &self.message);
            }
        });
    }

    pub fn status(&self) -> String {
        let at = |n: usize| self.data.get(self.cursor..self.cursor + n);
        let mut text = format!("Offset {:#x} of {:#x}", self.cursor, self.data.len());
        let selected = self.selection().len();
        if selected > 1 {
            text += &format!(", {selected} bytes selected");
        }
        if let Some(b) = at(4) {
            let b: [u8; 4] = b.try_into().expect("4 Bytes");
            let (int, float) = (u32::from_le_bytes(b), f32::from_le_bytes(b));
            text += &format!("   u32 {int}   s32 {}   f32 {float}", int as i32);
        }
        text
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.toolbar(ui);
        let id = ui.make_persistent_id("hex");
        if ui.memory(|m| m.has_focus(id)) {
            self.input(ui);
        }
        let (row_height, char_width) =
            ui.fonts_mut(|f| (f.row_height(&FONT).ceil(), f.glyph_width(&FONT, '0')));
        let rows = self.data.len().div_ceil(WIDTH).max(1);
        let hex_x = |i: usize| (10 + i * 3 + i / 8) as f32 * char_width;
        let text_x = |i: usize| (61 + i) as f32 * char_width;
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let size = vec2(text_x(WIDTH + 2), rows as f32 * row_height);
                let (rect, _) = ui.allocate_exact_size(size.max(viewport.size()), Sense::hover());
                let response = ui.interact(rect, id, Sense::click_and_drag());
                if response.has_focus() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(id, FILTER));
                }
                if let Some(pos) = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked() || response.dragged())
                {
                    let select = response.dragged() && !response.drag_started()
                        || ui.input(|i| i.modifiers.shift);
                    response.request_focus();
                    let row = ((pos.y - rect.top()) / row_height).max(0.0) as usize;
                    let x = pos.x - rect.left();
                    let column = if x >= text_x(0) {
                        ((x - text_x(0)) / char_width) as usize
                    } else {
                        (0..WIDTH).rev().find(|i| x >= hex_x(*i)).unwrap_or(0)
                    };
                    self.walk(row * WIDTH + column.min(WIDTH - 1), select);
                    self.reveal = false;
                }
                let first = (viewport.top() / row_height).max(0.0) as usize;
                let last = ((viewport.bottom() / row_height).ceil() as usize).min(rows);
                let painter = ui.painter();
                let selection = self.selection();
                for row in first..last {
                    let y = rect.top() + row as f32 * row_height;
                    let write = |x: f32, text: String, color: Color32| {
                        painter.text(
                            pos2(rect.left() + x, y),
                            Align2::LEFT_TOP,
                            text,
                            FONT,
                            color,
                        );
                    };
                    let start = row * WIDTH;
                    write(0.0, format!("{start:08x}"), Color32::from_gray(130));
                    let end = (start + WIDTH).min(self.data.len());
                    for (i, byte) in self.data[start.min(end)..end].iter().enumerate() {
                        if selection.contains(&(start + i)) {
                            for (x, chars) in [(hex_x(i), 2.0), (text_x(i), 1.0)] {
                                let area = Rect::from_min_size(
                                    pos2(rect.left() + x, y),
                                    vec2(chars * char_width, row_height),
                                );
                                painter.rect_filled(area, 0.0, Color32::from_rgb(0x26, 0x4f, 0x78));
                            }
                        }
                        let gray = if *byte == 0 { 110 } else { 215 };
                        write(hex_x(i), format!("{byte:02x}"), Color32::from_gray(gray));
                        let c = if (32..127).contains(byte) {
                            *byte as char
                        } else {
                            '.'
                        };
                        write(text_x(i), c.to_string(), Color32::from_gray(gray));
                    }
                }
                if std::mem::take(&mut self.reveal) {
                    let y = rect.top() + (self.cursor / WIDTH) as f32 * row_height;
                    let row = Rect::from_min_size(pos2(rect.left(), y), vec2(1.0, row_height));
                    ui.scroll_to_rect(row, None);
                }
            });
    }

    fn input(&mut self, ui: &Ui) {
        for event in ui.input(|i| i.filtered_events(&FILTER)) {
            match event.clone() {
                Event::Text(text) if !self.read_only => {
                    for digit in text.chars().filter_map(|c| c.to_digit(16)) {
                        self.type_digit(digit as u8);
                    }
                }
                Event::Copy | Event::Cut => {
                    let bytes = self.data[self.selection()].iter();
                    let text: Vec<String> = bytes.map(|b| format!("{b:02x}")).collect();
                    ui.ctx().copy_text(text.join(" "));
                    if event == Event::Cut {
                        self.delete();
                    }
                }
                Event::Paste(text) if !self.read_only => self.paste(&text),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let c = self.cursor;
                    let s = modifiers.shift;
                    match key {
                        Key::ArrowLeft => self.walk(c.saturating_sub(1), s),
                        Key::ArrowRight => self.walk(c + 1, s),
                        Key::ArrowUp if c >= WIDTH => self.walk(c - WIDTH, s),
                        Key::ArrowDown if c + WIDTH < self.data.len() => self.walk(c + WIDTH, s),
                        Key::PageUp => self.walk(c.saturating_sub(WIDTH * 24), s),
                        Key::PageDown => self.walk(c + WIDTH * 24, s),
                        Key::Home if modifiers.ctrl => self.walk(0, s),
                        Key::End if modifiers.ctrl => self.walk(self.data.len(), s),
                        Key::A if modifiers.ctrl => {
                            self.go_to(self.data.len());
                            self.anchor = 0;
                        }
                        Key::Z if modifiers.ctrl => self.turn_back(s),
                        Key::Y if modifiers.ctrl => self.turn_back(true),
                        Key::Delete => self.delete(),
                        Key::Backspace if self.insert && c > 0 && !self.read_only => {
                            self.replace(c - 1..c, Vec::new());
                            self.go_to(c - 1);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn type_digit(&mut self, digit: u8) {
        if self.read_only {
            return;
        }
        if self.insert && !self.low_nibble {
            let at = self.cursor.min(self.data.len());
            self.replace(at..at, vec![digit << 4]);
        } else {
            let Some(byte) = self.data.get(self.cursor) else {
                return;
            };
            let new = if self.low_nibble {
                *byte & 0xf0 | digit
            } else {
                *byte & 0x0f | digit << 4
            };
            self.replace(self.cursor..self.cursor + 1, vec![new]);
        }
        let second = self.low_nibble;
        self.walk(self.cursor + usize::from(second), false);
        self.low_nibble = !second;
    }
}

const FILTER: EventFilter = EventFilter {
    tab: false,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: false,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_overwrites_and_never_grows() {
        let mut h = HexView::new(vec![0, 0]);
        for d in [0xa, 0xb, 0xc, 0xd, 1, 2] {
            h.type_digit(d);
        }
        assert_eq!(h.data, [0xab, 0x12]);
        HexView::new(Vec::new()).type_digit(1);
    }

    #[test]
    fn searching_inserting_and_undoing_fit_together() {
        let start = b"abc\x01\x00\x80\x3fabc".to_vec();
        let mut h = HexView::new(start.clone());
        let find = |h: &mut HexView, kind, query: &str, back| {
            (h.kind, h.query) = (kind, query.into());
            h.find(back);
            h.selection()
        };
        assert_eq!(find(&mut h, Search::Text, "abc", false), 7..10);
        assert_eq!(find(&mut h, Search::Text, "abc", false), 0..3);
        assert_eq!(find(&mut h, Search::Text, "abc", true), 7..10);
        assert_eq!(find(&mut h, Search::Hex, "00 80 3f", false), 4..7);
        assert_eq!(find(&mut h, Search::Offset, "0x5", false), 5..6);
        find(&mut h, Search::Text, "nix", false);
        assert_eq!(h.message, "Not found");

        h.go_to(3);
        h.paste("ff ee");
        assert_eq!(h.data[2..6], [b'c', 0xff, 0xee, 0x80]);
        h.insert = true;
        h.go_to(0);
        h.paste("0102");
        h.type_digit(0xa);
        h.type_digit(0xb);
        assert_eq!(h.data[..4], [1, 2, 0xab, b'a']);
        h.walk(0, false);
        h.walk(2, true);
        h.delete();
        assert_eq!(h.data[..2], *b"ab");
        let end = h.data.clone();
        while !h.undo.is_empty() {
            h.turn_back(false);
        }
        assert_eq!(h.data, start);
        while !h.redo.is_empty() {
            h.turn_back(true);
        }
        assert_eq!(h.data, end);
        for text in ["xx", "1", ""] {
            h.paste(text);
            assert_eq!(h.data, end);
        }
    }
}
