use eframe::egui::{
    self, Align2, Color32, Event, EventFilter, FontId, Key, Rect, Sense, Ui, pos2, vec2,
};

const FONT: FontId = FontId::monospace(14.0);
const WIDTH: usize = 16;

pub struct HexView {
    pub data: Vec<u8>,
    cursor: usize,
    low_nibble: bool,
    undo: Vec<(usize, u8)>,
    changes: u64,
    saved: u64,
    pub read_only: bool,
    reveal: bool,
}

impl HexView {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            cursor: 0,
            low_nibble: false,
            undo: Vec::new(),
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
        self.cursor = offset.min(self.data.len().saturating_sub(1));
        self.low_nibble = false;
        self.reveal = true;
    }

    pub fn status(&self) -> String {
        let at = |n: usize| self.data.get(self.cursor..self.cursor + n);
        let mut text = format!("Offset {:#x} of {:#x}", self.cursor, self.data.len());
        if let Some(b) = at(4) {
            let b: [u8; 4] = b.try_into().expect("4 Bytes");
            let (int, float) = (u32::from_le_bytes(b), f32::from_le_bytes(b));
            text += &format!("   u32 {int}   s32 {}   f32 {float}", int as i32);
        }
        text
    }

    pub fn ui(&mut self, ui: &mut Ui) {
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
                let response = ui.interact(rect, id, Sense::click());
                if response.has_focus() {
                    ui.memory_mut(|m| m.set_focus_lock_filter(id, FILTER));
                }
                if let Some(pos) = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked())
                {
                    response.request_focus();
                    let row = ((pos.y - rect.top()) / row_height).max(0.0) as usize;
                    let x = pos.x - rect.left();
                    let column = if x >= text_x(0) {
                        ((x - text_x(0)) / char_width) as usize
                    } else {
                        (0..WIDTH).rev().find(|i| x >= hex_x(*i)).unwrap_or(0)
                    };
                    self.go_to(row * WIDTH + column.min(WIDTH - 1));
                    self.reveal = false;
                }
                let first = (viewport.top() / row_height).max(0.0) as usize;
                let last = ((viewport.bottom() / row_height).ceil() as usize).min(rows);
                let painter = ui.painter();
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
                        if start + i == self.cursor {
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
            match event {
                Event::Text(text) if !self.read_only => {
                    for digit in text.chars().filter_map(|c| c.to_digit(16)) {
                        self.type_digit(digit as u8);
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let c = self.cursor;
                    match key {
                        Key::ArrowLeft => self.go_to(c.saturating_sub(1)),
                        Key::ArrowRight => self.go_to(c + 1),
                        Key::ArrowUp if c >= WIDTH => self.go_to(c - WIDTH),
                        Key::ArrowDown if c + WIDTH < self.data.len() => self.go_to(c + WIDTH),
                        Key::PageUp => self.go_to(c.saturating_sub(WIDTH * 24)),
                        Key::PageDown => self.go_to(c + WIDTH * 24),
                        Key::Home if modifiers.ctrl => self.go_to(0),
                        Key::End if modifiers.ctrl => self.go_to(self.data.len()),
                        Key::Z if modifiers.ctrl => {
                            if let Some((at, old)) = self.undo.pop() {
                                self.data[at] = old;
                                self.changes += 1;
                                self.go_to(at);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn type_digit(&mut self, digit: u8) {
        let Some(byte) = self.data.get_mut(self.cursor) else {
            return;
        };
        self.undo.push((self.cursor, *byte));
        *byte = if self.low_nibble {
            *byte & 0xf0 | digit
        } else {
            *byte & 0x0f | digit << 4
        };
        self.changes += 1;
        self.reveal = true;
        if self.low_nibble {
            self.cursor = (self.cursor + 1).min(self.data.len() - 1);
        }
        self.low_nibble = !self.low_nibble;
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
}
