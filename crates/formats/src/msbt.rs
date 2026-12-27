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

/// Spieltexte. Alles außer den Texten selbst bleibt Byte für Byte erhalten.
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
        Ok(msbt)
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

/// Steuerzeichen werden zu `{{Gruppe.Typ Parameter}}` und `{{/Gruppe.Typ}}`.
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
                let _ = write!(out, "{{{{{}.{}", r.u16(at)?, r.u16(at + 2)?);
                let data = r.slice(at + 6, len)?;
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

fn write_tag(w: &mut Writer, tag: &str) -> Option<()> {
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
