use std::fmt::Write;

use crate::{
    Error, Result,
    bytes::{Reader, Writer},
    invalid,
};

struct Section {
    magic: [u8; 4],
    padding: [u8; 8],
    body: Vec<u8>,
}

/// Spieltexte. Solange keine Einträge dazukommen oder verschwinden, bleibt alles außer den
/// Texten selbst Byte für Byte gleich.
pub struct Msbt {
    big: bool,
    header: [u8; 0x20],
    sections: Vec<Section>,
    pub messages: Vec<Message>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub label: String,
    pub text: String,
    /// Eigenschaften, die das Spiel zu diesem Text speichert, zum Beispiel wer spricht
    pub attributes: Vec<u8>,
    pub style: Option<u32>,
}

impl Msbt {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"MsgStdBn") {
            return Err(Error::WrongMagic("MSBT"));
        }
        let mut r = Reader::little(data);
        r.big = r.array::<2>(8)? == [0xfe, 0xff];
        if r.u8(12)? != 1 {
            return invalid("This MSBT file does not use UTF-16 texts");
        }
        let mut sections = Vec::new();
        let mut at = 0x20;
        for _ in 0..r.u16(14)? {
            let len = r.offset(at + 4)?;
            sections.push(Section {
                magic: r.array(at)?,
                padding: r.array(at + 8)?,
                body: r.slice(at + 16, len)?.to_vec(),
            });
            at = (at + 16 + len).next_multiple_of(16);
        }
        let mut msbt = Self {
            big: r.big,
            header: r.array(0)?,
            sections,
            messages: Vec::new(),
        };
        msbt.read_texts()?;
        msbt.read_labels()?;
        msbt.read_extras()?;
        Ok(msbt)
    }

    fn reader(&self, magic: &[u8; 4]) -> Option<Reader<'_>> {
        let data = &self.section(magic)?.body;
        Some(Reader {
            data,
            big: self.big,
        })
    }

    fn read_extras(&mut self) -> Result<()> {
        let count = self.messages.len();
        let mut attributes = vec![Vec::new(); count];
        if let Some(r) = self.reader(b"ATR1") {
            let size = r.offset(4)?;
            for (i, own) in attributes.iter_mut().enumerate().take(r.offset(0)?) {
                *own = r.slice(8 + i * size, size)?.to_vec();
            }
        }
        let mut styles = vec![None; count];
        if let Some(r) = self.reader(b"TSY1") {
            for (i, style) in styles.iter_mut().enumerate() {
                *style = Some(r.u32(i * 4)?);
            }
        }
        for (message, (own, style)) in self
            .messages
            .iter_mut()
            .zip(attributes.into_iter().zip(styles))
        {
            message.attributes = own;
            message.style = style;
        }
        Ok(())
    }

    /// Neuer Eintrag, die Eigenschaften schreib ich von `like` ab.
    pub fn add(&mut self, label: &str, text: &str, like: Option<usize>) -> Result<()> {
        if self.messages.iter().any(|m| m.label == label) {
            return invalid(format!("“{label}” already exists"));
        }
        if label.is_empty() || label.len() > 255 {
            return invalid("The name must have 1 to 255 characters");
        }
        let like = like.unwrap_or(self.messages.len().wrapping_sub(1));
        let mut message = match self.messages.get(like) {
            Some(message) => message.clone(),
            None => {
                let size = match self.reader(b"ATR1") {
                    Some(r) => r.offset(4)?,
                    None => 0,
                };
                Message {
                    label: String::new(),
                    text: String::new(),
                    attributes: vec![0; size],
                    style: self.section(b"TSY1").map(|_| u32::MAX),
                }
            }
        };
        label.clone_into(&mut message.label);
        text.clone_into(&mut message.text);
        self.messages.push(message);
        self.rebuild()
    }

    pub fn remove(&mut self, index: usize) -> Result<()> {
        if index >= self.messages.len() {
            return invalid("This text does not exist");
        }
        self.messages.remove(index);
        self.rebuild()
    }

    pub fn rename(&mut self, index: usize, label: &str) -> Result<()> {
        if self.messages.iter().any(|m| m.label == label) {
            return invalid(format!("“{label}” already exists"));
        }
        if let Some(message) = self.messages.get_mut(index) {
            label.clone_into(&mut message.label);
        }
        self.rebuild()
    }

    /// Schreibt Namen und Eigenschaften neu, damit sie wieder zu den Einträgen passen.
    pub fn rebuild(&mut self) -> Result<()> {
        let groups = match self.reader(b"LBL1") {
            Some(r) => r.offset(0)?.max(1),
            None => 0,
        };
        let mut buckets = vec![Vec::new(); groups];
        for (i, message) in self.messages.iter().enumerate() {
            let hash = message
                .label
                .bytes()
                .fold(0u32, |h, b| h.wrapping_mul(0x492).wrapping_add(b.into()));
            if groups > 0 {
                buckets[hash as usize % groups].push((message.label.clone(), i as u32));
            }
        }
        let count = self.messages.len() as u32;
        for section in &mut self.sections {
            let mut w = Writer::new(self.big);
            match &section.magic {
                b"LBL1" => {
                    w.u32(groups as u32);
                    let mut at = 4 + groups * 8;
                    for bucket in &buckets {
                        w.u32(bucket.len() as u32);
                        w.u32(at as u32);
                        at += bucket.iter().map(|(l, _)| l.len() + 5).sum::<usize>();
                    }
                    for (label, index) in buckets.iter().flatten() {
                        w.u8(label.len() as u8);
                        w.bytes(label.as_bytes());
                        w.u32(*index);
                    }
                }
                b"ATR1" => {
                    let r = Reader {
                        data: &section.body,
                        big: self.big,
                    };
                    let (old, size) = (r.offset(0)?, r.offset(4)?);
                    if section.body.len() > 8 + old * size {
                        return invalid(
                            "The entries of this file have extra texts, so none can be added or removed",
                        );
                    }
                    w.u32(count);
                    w.u32(size as u32);
                    for message in &self.messages {
                        w.bytes(&message.attributes);
                    }
                }
                b"TSY1" => {
                    for message in &self.messages {
                        w.u32(message.style.unwrap_or(u32::MAX));
                    }
                }
                b"TXT2" => continue,
                other => {
                    let name = String::from_utf8_lossy(other).into_owned();
                    return invalid(format!("The section {name} does not allow new entries"));
                }
            }
            section.body = w.data;
        }
        Ok(())
    }

    fn section(&self, magic: &[u8; 4]) -> Option<&Section> {
        self.sections.iter().find(|s| s.magic == *magic)
    }

    fn read_texts(&mut self) -> Result<()> {
        let Some(section) = self.section(b"TXT2") else {
            return Ok(());
        };
        let r = Reader {
            data: &section.body,
            big: self.big,
        };
        let count = r.offset(0)?;
        let mut messages = Vec::new();
        for i in 0..count {
            let start = r.offset(4 + i * 4)?;
            let end = if i + 1 < count {
                r.offset(8 + i * 4)?
            } else {
                section.body.len()
            };
            let Some(raw) = section.body.get(start..end) else {
                return invalid("The text table of the MSBT file is damaged");
            };
            messages.push(Message {
                label: format!("#{i}"),
                text: decode(raw, self.big)?,
                attributes: Vec::new(),
                style: None,
            });
        }
        self.messages = messages;
        Ok(())
    }

    fn read_labels(&mut self) -> Result<()> {
        let Some(section) = self.section(b"LBL1") else {
            return Ok(());
        };
        let r = Reader {
            data: &section.body,
            big: self.big,
        };
        let mut labels = Vec::new();
        for i in 0..r.offset(0)? {
            let mut at = r.offset(8 + i * 8)?;
            for _ in 0..r.u32(4 + i * 8)? {
                let len = r.u8(at)? as usize;
                let name = String::from_utf8_lossy(r.slice(at + 1, len)?).into_owned();
                labels.push((r.offset(at + 1 + len)?, name));
                at += len + 5;
            }
        }
        for (index, name) in labels {
            if let Some(message) = self.messages.get_mut(index) {
                message.label = name;
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new(self.big);
        w.bytes(&self.header);
        for section in &self.sections {
            let texts;
            let body = if section.magic == *b"TXT2" {
                texts = self.write_texts()?;
                &texts
            } else {
                &section.body
            };
            w.bytes(&section.magic);
            w.u32(body.len() as u32);
            w.bytes(&section.padding);
            w.bytes(body);
            let end = w.len().next_multiple_of(16);
            w.data.resize(end, 0xab);
        }
        let len = w.len() as u32;
        w.set_u32(0x12, len);
        Ok(w.data)
    }

    fn write_texts(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new(self.big);
        w.u32(self.messages.len() as u32);
        let mut blob = Vec::new();
        let base = 4 + self.messages.len() * 4;
        for message in &self.messages {
            w.u32((base + blob.len()) as u32);
            let encoded = encode(&message.text, self.big)
                .map_err(|e| Error::Invalid(format!("{}: {e}", message.label)))?;
            blob.extend(encoded);
        }
        w.bytes(&blob);
        Ok(w.data)
    }
}

/// Aus Steuerzeichen wird `{{Gruppe.Typ Parameter}}` und `{{/Gruppe.Typ}}`, dann kann man es lesen.
fn decode(raw: &[u8], big: bool) -> Result<String> {
    let r = Reader { data: raw, big };
    let mut units = Vec::new();
    let mut out = String::new();
    let mut at = 0;
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        for c in char::decode_utf16(units.drain(..)) {
            match c {
                Ok('\\') => out.push_str("\\\\"),
                Ok('{') => out.push_str("\\{"),
                Ok(c) if c.is_control() && c != '\n' => {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                Ok(c) => out.push(c),
                Err(e) => _ = write!(out, "\\u{:04x}", e.unpaired_surrogate()),
            }
        }
    };
    while at + 1 < raw.len() {
        let unit = r.u16(at)?;
        at += 2;
        match unit {
            0x0e => {
                flush(&mut units, &mut out);
                let len = r.u16(at + 4)? as usize;
                let data = r.slice(at + 6, len)?;
                let id = (r.u16(at)?, r.u16(at + 2)?);
                if let Some(readable) = readable_tag(id, data, big) {
                    let _ = write!(out, "{{{{{readable}}}}}");
                    at += 6 + len;
                    continue;
                }
                let _ = write!(out, "{{{{{}.{}", id.0, id.1);
                if !data.is_empty() {
                    let _ = write!(out, " {}", crate::text::write_hex(data));
                }
                out.push_str("}}");
                at += 6 + len;
            }
            0x0f => {
                flush(&mut units, &mut out);
                let _ = write!(out, "{{{{/{}.{}}}}}", r.u16(at)?, r.u16(at + 2)?);
                at += 4;
            }
            0 if at >= raw.len() => {
                flush(&mut units, &mut out);
                return Ok(out);
            }
            unit => units.push(unit),
        }
    }
    flush(&mut units, &mut out);
    // kein nullzeichen am ende, muss beim schreiben so bleiben
    out.push_str("\\0");
    Ok(out)
}

fn encode(text: &str, big: bool) -> Result<Vec<u8>, String> {
    let mut w = Writer::new(big);
    let mut rest = text;
    let mut terminated = true;
    while let Some(c) = rest.chars().next() {
        if let Some(tag) = rest.strip_prefix("{{") {
            let (tag, after) = tag
                .split_once("}}")
                .ok_or("A control tag is missing its “}}”")?;
            write_tag(&mut w, tag).ok_or(format!("Invalid control tag {{{{{tag}}}}}"))?;
            rest = after;
            continue;
        }
        if c == '\\' {
            let after = &rest[1..];
            match after.chars().next() {
                Some(e @ ('\\' | '{')) => {
                    w.u16(e as u16);
                    rest = &after[1..];
                }
                Some('0') if after.len() == 1 => {
                    terminated = false;
                    rest = "";
                }
                Some('u') => {
                    let unit = after
                        .get(1..5)
                        .and_then(|h| u16::from_str_radix(h, 16).ok())
                        .ok_or("Four hex digits are expected after “\\u”")?;
                    w.u16(unit);
                    rest = &after[5..];
                }
                _ => return Err("A single “\\” must be written as “\\\\”".into()),
            }
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            w.u16(*unit);
        }
        rest = &rest[c.len_utf8()..];
    }
    if terminated {
        w.u16(0);
    }
    Ok(w.data)
}

/// `{{color 0}}` statt `{{0.3 0000}}`, aber nur wenn beim Speichern dieselben Bytes rauskommen
fn readable_tag(id: (u16, u16), data: &[u8], big: bool) -> Option<String> {
    let r = Reader { data, big };
    let string = |at: usize| {
        let units = (at / 2..data.len() / 2).map(|i| r.u16(i * 2).ok());
        String::from_utf16(&units.collect::<Option<Vec<_>>>()?).ok()
    };
    let text = match id {
        (0, 0) => format!("ruby {} {}", r.u16(0).ok()?, string(4)?),
        (0, 2) => format!("size {}", r.u16(0).ok()?),
        (0, 3) if data == [0xff, 0xff] => "color end".into(),
        (0, 3) => format!("color {}", r.u16(0).ok()?),
        (0, 4) => "page".into(),
        (4, 0) => format!("anim {}", string(2)?),
        _ => return None,
    };
    let plain = !text.contains(['{', '}', '\\']) && !text.contains(char::is_control);
    (plain && write_readable_tag(big, &text)?.2 == data).then_some(text)
}

fn write_readable_tag(big: bool, tag: &str) -> Option<(u16, u16, Vec<u8>)> {
    let mut own = Writer::new(big);
    let (name, value) = tag.split_once(' ').unwrap_or((tag, ""));
    let string = |own: &mut Writer, text: &str| -> Option<()> {
        own.u16((text.encode_utf16().count() * 2).try_into().ok()?);
        text.encode_utf16().for_each(|unit| own.u16(unit));
        Some(())
    };
    let kind = match name {
        "ruby" => {
            let (count, text) = value.split_once(' ')?;
            own.u16(count.parse().ok()?);
            string(&mut own, text)?;
            (0, 0)
        }
        "size" => {
            own.u16(value.parse().ok()?);
            (0, 2)
        }
        "color" if value == "end" => {
            own.u16(u16::MAX);
            (0, 3)
        }
        "color" => {
            own.u16(value.parse().ok()?);
            (0, 3)
        }
        "page" => (0, 4),
        "anim" => {
            string(&mut own, value)?;
            (4, 0)
        }
        _ => return None,
    };
    Some((kind.0, kind.1, own.data))
}

fn write_tag(w: &mut Writer, tag: &str) -> Option<()> {
    if let Some((group, kind, data)) = write_readable_tag(w.big, tag) {
        w.u16(0x0e);
        w.u16(group);
        w.u16(kind);
        w.u16(data.len().try_into().ok()?);
        w.bytes(&data);
        return Some(());
    }
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(tag) => (true, tag),
        None => (false, tag),
    };
    let (id, data) = tag.split_once(' ').unwrap_or((tag, ""));
    let (group, kind) = id.split_once('.')?;
    w.u16(if closing { 0x0f } else { 0x0e });
    w.u16(group.parse().ok()?);
    w.u16(kind.parse().ok()?);
    if !closing {
        let data = crate::text::parse_hex(&crate::text::Doc::string(data.trim())).ok()?;
        w.u16(data.len().try_into().ok()?);
        w.bytes(&data);
    }
    Some(())
}
