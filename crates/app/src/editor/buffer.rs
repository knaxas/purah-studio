use std::ops::Range;

use ropey::Rope;
use tree_sitter::{InputEdit, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

struct Change {
    start: usize,
    removed: String,
    inserted: String,
    before: Selection,
    after: Selection,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn classify(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

pub struct Buffer {
    rope: Rope,
    selection: Selection,
    undo: Vec<Change>,
    redo: Vec<Change>,
    merge_next: bool,
    crlf: bool,
    edits: Vec<InputEdit>,
    revision: u64,
    saved_revision: u64,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            selection: Selection::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            merge_next: false,
            crlf: text.contains("\r\n"),
            edits: Vec::new(),
            revision: 0,
            saved_revision: 0,
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn set_selection(&mut self, selection: Selection) {
        let len = self.rope.len_chars();
        self.selection = Selection {
            anchor: selection.anchor.min(len),
            head: selection.head.min(len),
        };
        self.merge_next = false;
    }

    pub fn move_to(&mut self, head: usize, extend: bool) {
        let anchor = if extend { self.selection.anchor } else { head };
        self.set_selection(Selection { anchor, head });
    }

    pub fn selected_text(&self) -> String {
        self.rope.slice(self.selection.range()).to_string()
    }

    pub(super) fn take_edits(&mut self) -> Vec<InputEdit> {
        std::mem::take(&mut self.edits)
    }

    /// Zeilenlänge in Zeichen ohne Zeilenende
    pub fn line_len(&self, line: usize) -> usize {
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
            if len > 0 && slice.char(len - 1) == '\r' {
                len -= 1;
            }
        }
        len
    }

    pub fn line_text(&self, line: usize) -> String {
        self.rope
            .line(line)
            .slice(..self.line_len(line))
            .to_string()
    }

    pub fn position(&self, pos: usize) -> (usize, usize) {
        let line = self.rope.char_to_line(pos);
        (line, pos - self.rope.line_to_char(line))
    }

    pub fn offset(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.rope.len_lines() - 1);
        self.rope.line_to_char(line) + column.min(self.line_len(line))
    }

    pub fn insert(&mut self, text: &str) {
        let mut text = text.replace("\r\n", "\n");
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        self.replace(self.selection.range(), &text);
    }

    pub fn newline(&mut self) {
        let start = self.selection.range().start;
        let (line, column) = self.position(start);
        let indent: String = self
            .rope
            .line(line)
            .chars()
            .take(column)
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        self.insert(&format!("\n{indent}"));
    }

    pub fn backspace(&mut self, word: bool) {
        let mut range = self.selection.range();
        if range.is_empty() {
            range.start = if word {
                self.word_left(range.end)
            } else {
                self.prev(range.end)
            };
        }
        self.replace(range, "");
    }

    pub fn delete(&mut self, word: bool) {
        let mut range = self.selection.range();
        if range.is_empty() {
            range.end = if word {
                self.word_right(range.start)
            } else {
                self.next(range.start)
            };
        }
        self.replace(range, "");
    }

    pub fn prev(&self, pos: usize) -> usize {
        let step = if pos >= 2 && self.rope.char(pos - 1) == '\n' && self.rope.char(pos - 2) == '\r'
        {
            2
        } else {
            1
        };
        pos.saturating_sub(step)
    }

    pub fn next(&self, pos: usize) -> usize {
        let len = self.rope.len_chars();
        let step =
            if pos + 1 < len && self.rope.char(pos) == '\r' && self.rope.char(pos + 1) == '\n' {
                2
            } else {
                1
            };
        (pos + step).min(len)
    }

    pub fn word_left(&self, pos: usize) -> usize {
        let mut pos = pos;
        while pos > 0 && classify(self.rope.char(pos - 1)) == Class::Space {
            pos -= 1;
        }
        if pos > 0 {
            let class = classify(self.rope.char(pos - 1));
            while pos > 0 && classify(self.rope.char(pos - 1)) == class {
                pos -= 1;
            }
        }
        pos
    }

    pub fn word_right(&self, pos: usize) -> usize {
        let len = self.rope.len_chars();
        let mut pos = pos;
        if pos < len {
            let class = classify(self.rope.char(pos));
            while pos < len && classify(self.rope.char(pos)) == class {
                pos += 1;
            }
        }
        while pos < len && classify(self.rope.char(pos)) == Class::Space {
            pos += 1;
        }
        pos
    }

    pub fn word_at(&self, pos: usize) -> Selection {
        let (line, column) = self.position(pos);
        let chars: Vec<char> = self.line_text(line).chars().collect();
        if chars.is_empty() {
            return Selection::caret(pos);
        }
        let column = column.min(chars.len() - 1);
        let class = classify(chars[column]);
        let mut start = column;
        while start > 0 && classify(chars[start - 1]) == class {
            start -= 1;
        }
        let mut end = column;
        while end < chars.len() && classify(chars[end]) == class {
            end += 1;
        }
        let base = self.rope.line_to_char(line);
        Selection {
            anchor: base + start,
            head: base + end,
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(change) = self.undo.pop() else {
            return false;
        };
        let end = change.start + change.inserted.chars().count();
        self.apply(change.start..end, &change.removed);
        self.set_selection(change.before);
        self.redo.push(change);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(change) = self.redo.pop() else {
            return false;
        };
        let end = change.start + change.removed.chars().count();
        self.apply(change.start..end, &change.inserted);
        self.set_selection(change.after);
        self.undo.push(change);
        true
    }

    pub fn is_modified(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Nach dem Speichern im Hintergrund kann schon weitergetippt worden sein.
    pub fn mark_saved(&mut self, revision: u64) {
        self.saved_revision = revision;
    }

    pub fn mark_unsaved(&mut self) {
        self.saved_revision = u64::MAX;
    }

    pub fn find(&self, query: &str, match_case: bool) -> Vec<Range<usize>> {
        let fold = |c: char| {
            if match_case {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        };
        let query: Vec<char> = query.chars().map(fold).collect();
        let Some(first) = query.first() else {
            return Vec::new();
        };
        let text: Vec<char> = self.rope.chars().map(fold).collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i + query.len() <= text.len() {
            if text[i] == *first && text[i..i + query.len()] == query {
                out.push(i..i + query.len());
                i += query.len();
            } else {
                i += 1;
            }
        }
        out
    }

    /// Ersetzt alles auf einmal, einmal Strg+Z und es ist wieder weg.
    pub fn replace_ranges(&mut self, ranges: &[Range<usize>], text: &str) {
        let edits = ranges.iter().map(|r| (r.clone(), text.to_owned()));
        self.apply_edits(edits.collect());
    }

    /// Verschiedene Texte an verschiedenen Stellen, auch das ist nur ein Undo-Schritt.
    pub fn apply_edits(&mut self, mut edits: Vec<(Range<usize>, String)>) {
        edits.sort_by_key(|e| (e.0.start, e.0.end));
        let (Some(first), Some(last)) = (edits.first(), edits.last()) else {
            return;
        };
        let whole = first.0.start..last.0.end;
        let mut out = String::new();
        let mut at = whole.start;
        for (range, text) in &edits {
            if range.start < at {
                // überlappt sich, das kann nur müll sein
                return;
            }
            out.extend(self.rope.slice(at..range.start).chunks());
            out.push_str(text);
            at = range.end;
        }
        self.replace(whole, &out);
    }

    fn selected_lines(&self) -> Range<usize> {
        let range = self.selection.range();
        let (first, _) = self.position(range.start);
        let (mut last, column) = self.position(range.end);
        if column == 0 && last > first {
            last -= 1;
        }
        first..last + 1
    }

    fn edit_lines(&mut self, lines: Range<usize>, change: impl Fn(&str) -> String) {
        let range = self.offset(lines.start, 0)..self.offset(lines.end - 1, usize::MAX);
        let end = if self.crlf { "\r\n" } else { "\n" };
        let text: Vec<String> = lines.clone().map(|l| change(&self.line_text(l))).collect();
        let single_caret = self.selection.is_empty().then(|| {
            let (line, column) = self.position(self.selection.head);
            (line, column, self.line_len(line))
        });
        self.replace(range, &text.join(end));
        self.selection = match single_caret {
            Some((line, column, old)) => {
                let column = (column + self.line_len(line)).saturating_sub(old);
                Selection::caret(self.offset(line, column))
            }
            None => Selection {
                anchor: self.offset(lines.start, 0),
                head: self.offset(lines.end - 1, usize::MAX),
            },
        };
    }

    pub fn indent(&mut self, out: bool) {
        self.edit_lines(self.selected_lines(), |line| {
            if out {
                let spaces = line.chars().take(4).take_while(|c| *c == ' ').count();
                let cut = if line.starts_with('\t') { 1 } else { spaces };
                line[cut..].to_owned()
            } else if line.is_empty() {
                String::new()
            } else {
                format!("    {line}")
            }
        });
    }

    pub fn toggle_comment(&mut self, prefix: &str) {
        let lines = self.selected_lines();
        let filled = |l: &String| !l.trim().is_empty();
        let mut texts = lines.clone().map(|l| self.line_text(l)).filter(filled);
        let remove = texts.all(|l| l.trim_start().starts_with(prefix));
        self.edit_lines(lines, |line| {
            let indent = line.len() - line.trim_start().len();
            let (space, rest) = line.split_at(indent);
            if rest.is_empty() {
                line.to_owned()
            } else if remove {
                let rest = &rest[prefix.len()..];
                format!("{space}{}", rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                format!("{space}{prefix} {rest}")
            }
        });
    }

    pub fn move_lines(&mut self, up: bool) {
        let lines = self.selected_lines();
        let selection = self.selection;
        let (from, to) = if up {
            if lines.start == 0 {
                return;
            }
            (lines.start - 1, lines.end)
        } else {
            if lines.end >= self.rope.len_lines() {
                return;
            }
            (lines.start, lines.end + 1)
        };
        let mut texts: Vec<String> = (from..to).map(|l| self.line_text(l)).collect();
        let distance = if up {
            texts.rotate_left(1);
            texts[texts.len() - 1].chars().count()
        } else {
            texts.rotate_right(1);
            texts[0].chars().count()
        };
        let end = if self.crlf { "\r\n" } else { "\n" };
        let range = self.offset(from, 0)..self.offset(to - 1, usize::MAX);
        self.replace(range, &texts.join(end));
        let distance = distance + end.len();
        let shift = |pos: usize| if up { pos - distance } else { pos + distance };
        self.set_selection(Selection {
            anchor: shift(selection.anchor),
            head: shift(selection.head),
        });
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        let before = self.selection;
        let removed = self.rope.slice(range.clone()).to_string();
        self.apply(range.clone(), text);
        let after = Selection::caret(range.start + text.chars().count());
        self.redo.clear();

        let mut chars = text.chars();
        let single_word_char =
            chars.next().is_some_and(|c| classify(c) == Class::Word) && chars.next().is_none();
        let typing = removed.is_empty() && single_word_char;
        match self.undo.last_mut() {
            Some(last) if typing && self.merge_next && last.after == before => {
                last.inserted.push_str(text);
                last.after = after;
            }
            _ => self.undo.push(Change {
                start: range.start,
                removed,
                inserted: text.to_owned(),
                before,
                after,
            }),
        }
        self.selection = after;
        self.merge_next = typing;
    }

    fn apply(&mut self, range: Range<usize>, text: &str) {
        self.revision += 1;
        let start_byte = self.rope.char_to_byte(range.start);
        let old_end_byte = self.rope.char_to_byte(range.end);
        let start_position = self.point(start_byte);
        let old_end_position = self.point(old_end_byte);
        self.rope.remove(range.clone());
        self.rope.insert(range.start, text);
        let new_end_byte = start_byte + text.len();
        self.edits.push(InputEdit {
            start_byte,
            old_end_byte,
            new_end_byte,
            start_position,
            old_end_position,
            new_end_position: self.point(new_end_byte),
        });
    }

    fn point(&self, byte: usize) -> Point {
        let row = self.rope.byte_to_line(byte);
        Point::new(row, byte - self.rope.line_to_byte(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altgr_characters_and_umlauts() {
        let mut b = Buffer::new("");
        for c in ["{", "[", "]", "}", "\\", "|", "@", "€", "~", "ä", "ß"] {
            b.insert(c);
        }
        assert_eq!(b.rope().to_string(), "{[]}\\|@€~äß");
        b.backspace(false);
        b.backspace(false);
        assert_eq!(b.rope().to_string(), "{[]}\\|@€~");
    }

    #[test]
    fn typing_is_undone_per_word() {
        let mut b = Buffer::new("");
        for c in "ab cd".chars() {
            b.insert(&c.to_string());
        }
        b.undo();
        assert_eq!(b.rope().to_string(), "ab ");
        b.undo();
        b.undo();
        assert_eq!(b.rope().to_string(), "");
        while b.redo() {}
        assert_eq!(b.rope().to_string(), "ab cd");
    }

    #[test]
    fn line_commands_work_with_crlf_and_undo() {
        let original = "a\r\n  b\r\n\r\nc";
        let mut b = Buffer::new(original);
        b.set_selection(Selection { anchor: 0, head: 4 });
        b.toggle_comment("//");
        assert_eq!(b.rope().to_string(), "// a\r\n  // b\r\n\r\nc");
        b.toggle_comment("//");
        assert_eq!(b.rope().to_string(), original);
        b.indent(false);
        assert_eq!(b.rope().to_string(), "    a\r\n      b\r\n\r\nc");
        b.indent(true);
        b.move_to(0, false);
        b.move_lines(false);
        assert_eq!(b.rope().to_string(), "  b\r\na\r\n\r\nc");
        assert_eq!(b.position(b.selection().head), (1, 0));
        b.move_lines(true);
        assert_eq!(b.rope().to_string(), original);
        while b.undo() {}
        assert_eq!(b.rope().to_string(), original);
        let found = b.find("B", false);
        assert_eq!(found.len(), 1);
        assert!(b.find("B", true).is_empty());
        b.replace_ranges(&found, "über");
        assert_eq!(b.rope().to_string(), "a\r\n  über\r\n\r\nc");
    }

    #[test]
    fn crlf_is_kept_and_treated_as_one_step() {
        let mut b = Buffer::new("\ta\r\nb");
        b.move_to(2, false);
        b.newline();
        assert_eq!(b.rope().to_string(), "\ta\r\n\t\r\nb");
        assert_eq!(b.next(5), 7);
        assert_eq!(b.prev(7), 5);
        b.move_to(7, false);
        b.backspace(false);
        assert_eq!(b.rope().to_string(), "\ta\r\n\tb");
    }

    #[test]
    fn undo_restores_everything_after_random_edits() {
        let original = "int main() {\r\n    // Grüße 🎮\r\n}\r\n".repeat(20);
        let mut b = Buffer::new(&original);
        let mut seed = 7u64;
        for _ in 0..2000 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let r = (seed >> 33) as usize;
            let len = b.rope().len_chars();
            b.move_to(r % (len + 1), false);
            b.move_to((r % (len + 1) + r % 5).min(len), true);
            match r % 4 {
                0 => b.insert("ü{\n"),
                1 => b.backspace(r % 8 < 4),
                2 => b.newline(),
                _ => b.delete(false),
            }
        }
        let edited = b.rope().to_string();
        while b.undo() {}
        assert_eq!(b.rope().to_string(), original);
        while b.redo() {}
        assert_eq!(b.rope().to_string(), edited);
    }
}
