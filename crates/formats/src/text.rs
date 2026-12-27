//! Kleine YAML-Teilmenge als Textform für alle Parameterformate. Typen stehen als Tag davor (`!u32 5`).
use std::fmt::Write;

use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub tag: Option<String>,
    pub kind: Kind,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Scalar { text: String, quoted: bool },
    List(Vec<Doc>),
    Map(Vec<(String, Doc)>),
}

impl Doc {
    pub fn new(kind: Kind) -> Self {
        Self {
            tag: None,
            kind,
            line: 0,
        }
    }

    pub fn plain(text: impl ToString) -> Self {
        Self::new(Kind::Scalar {
            text: text.to_string(),
            quoted: false,
        })
    }

    pub fn string(text: impl Into<String>) -> Self {
        Self::new(Kind::Scalar {
            text: text.into(),
            quoted: true,
        })
    }

    pub fn tagged(mut self, tag: &str) -> Self {
        self.tag = Some(tag.to_owned());
        self
    }

    pub fn error<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(Error::Text {
            line: self.line,
            message: message.into(),
        })
    }

    pub fn get(&self, key: &str) -> Option<&Doc> {
        match &self.kind {
            Kind::Map(items) => items.iter().find(|(k, _)| k == key).map(|(_, d)| d),
            _ => None,
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        match &self.kind {
            Kind::Scalar { .. } => self.write_flow(&mut out),
            _ if self.is_empty() => self.write_flow(&mut out),
            _ => {
                if let Some(tag) = &self.tag {
                    let _ = writeln!(out, "!{tag}");
                }
                self.write_block(&mut out, 0);
                return out;
            }
        }
        out.push('\n');
        out
    }

    pub(crate) fn is_empty(&self) -> bool {
        match &self.kind {
            Kind::Scalar { .. } => false,
            Kind::List(v) => v.is_empty(),
            Kind::Map(v) => v.is_empty(),
        }
    }

    /// Kurze Gruppen wie `{X: 1.0, Y: 2.0}` bleiben in einer Zeile.
    fn is_flow(&self) -> bool {
        let short = |d: &Doc| match &d.kind {
            Kind::Scalar { text, .. } => {
                Some(text.len() + d.tag.as_ref().map_or(0, |t| t.len() + 2) + 2)
            }
            _ => None,
        };
        let len = match &self.kind {
            Kind::Scalar { .. } => return true,
            Kind::List(v) if v.len() <= 8 => v.iter().map(short).sum::<Option<usize>>(),
            Kind::Map(v) if v.len() <= 4 => v
                .iter()
                .map(|(k, d)| Some(k.len() + 2 + short(d)?))
                .sum::<Option<usize>>(),
            _ => None,
        };
        len.is_some_and(|l| l < 72)
    }

    fn write_flow(&self, out: &mut String) {
        if let Some(tag) = &self.tag {
            let _ = write!(out, "!{tag} ");
        }
        match &self.kind {
            Kind::Scalar { text, quoted } => {
                if *quoted {
                    write_string(out, text);
                } else {
                    out.push_str(text);
                }
            }
            Kind::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_flow(out);
                }
                out.push(']');
            }
            Kind::Map(items) => {
                out.push('{');
                for (i, (key, item)) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_string(out, key);
                    out.push_str(": ");
                    item.write_flow(out);
                }
                out.push('}');
            }
        }
    }

    fn write_block(&self, out: &mut String, indent: usize) {
        let pad = |out: &mut String, n: usize| out.extend(std::iter::repeat_n(' ', n));
        match &self.kind {
            Kind::Scalar { .. } => self.write_flow(out),
            Kind::List(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        pad(out, indent);
                    }
                    out.push_str("- ");
                    if item.is_flow() || item.is_empty() {
                        item.write_flow(out);
                        out.push('\n');
                    } else if let Some(tag) = &item.tag {
                        let _ = writeln!(out, "!{tag}");
                        pad(out, indent + 2);
                        item.write_block(out, indent + 2);
                    } else {
                        item.write_block(out, indent + 2);
                    }
                }
            }
            Kind::Map(items) => {
                for (i, (key, item)) in items.iter().enumerate() {
                    if i > 0 {
                        pad(out, indent);
                    }
                    write_string(out, key);
                    out.push(':');
                    if item.is_flow() || item.is_empty() {
                        out.push(' ');
                        item.write_flow(out);
                        out.push('\n');
                    } else {
                        if let Some(tag) = &item.tag {
                            let _ = write!(out, " !{tag}");
                        }
                        out.push('\n');
                        pad(out, indent + 2);
                        item.write_block(out, indent + 2);
                    }
                }
            }
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut lines = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let trimmed = raw.trim_start_matches(' ');
            if trimmed.trim().is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.starts_with('\t') {
                return Err(Error::Text {
                    line: i + 1,
                    message: "Please indent with spaces, not tabs".into(),
                });
            }
            lines.push(Line {
                number: i + 1,
                indent: raw.len() - trimmed.len(),
                text: trimmed.trim_end(),
            });
        }
        let Some(first) = lines.first().copied() else {
            return Err(Error::Text {
                line: 1,
                message: "The file is empty".into(),
            });
        };
        let mut parser = Parser { lines, at: 0 };
        let doc = if first.text.starts_with('!') && !first.text.contains(' ') {
            parser.at = 1;
            let mut doc = parser.block(0, first.number)?;
            doc.tag = Some(first.text[1..].to_owned());
            doc
        } else {
            parser.block(0, first.number)?
        };
        if let Some(line) = parser.lines.get(parser.at) {
            return line.error("The indentation does not match");
        }
        Ok(doc)
    }
}

fn is_plain(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '/')
        && chars.all(|c| c.is_alphanumeric() || "_./-+()".contains(c))
        && !matches!(text, "true" | "false" | "null" | "nan" | "inf")
}

fn write_string(out: &mut String, text: &str) {
    if is_plain(text) {
        out.push_str(text);
        return;
    }
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Clone, Copy)]
struct Line<'a> {
    number: usize,
    indent: usize,
    text: &'a str,
}

impl Line<'_> {
    fn error<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(Error::Text {
            line: self.number,
            message: message.into(),
        })
    }
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    at: usize,
}

impl<'a> Parser<'a> {
    fn block(&mut self, minimum: usize, line: usize) -> Result<Doc> {
        let Some(first) = self
            .lines
            .get(self.at)
            .copied()
            .filter(|l| l.indent >= minimum)
        else {
            return Err(Error::Text {
                line,
                message: "A value is missing here".into(),
            });
        };
        let mut doc = if first.text == "-" || first.text.starts_with("- ") {
            self.list(first.indent)?
        } else if split_key(first)?.is_some() {
            self.map(first.indent)?
        } else {
            self.at += 1;
            flow(first, first.text)?
        };
        doc.line = first.number;
        Ok(doc)
    }

    fn list(&mut self, indent: usize) -> Result<Doc> {
        let mut items = Vec::new();
        while let Some(line) = self.lines.get(self.at).copied() {
            if line.indent != indent || !(line.text == "-" || line.text.starts_with("- ")) {
                break;
            }
            let rest = line.text[1..].trim_start_matches(' ');
            if rest.is_empty() {
                self.at += 1;
                items.push(self.block(indent + 1, line.number)?);
            } else if rest.starts_with('!') && !rest.contains(' ') {
                self.at += 1;
                let mut doc = self.block(indent + 1, line.number)?;
                doc.tag = Some(rest[1..].to_owned());
                items.push(doc);
            } else {
                // „- key: wert“: rest der zeile zählt als eigene, tiefer eingerückte zeile
                let inner = indent + line.text.len() - rest.len();
                self.lines[self.at] = Line {
                    number: line.number,
                    indent: inner,
                    text: rest,
                };
                items.push(self.block(inner, line.number)?);
            }
        }
        Ok(Doc::new(Kind::List(items)))
    }

    fn map(&mut self, indent: usize) -> Result<Doc> {
        let mut items: Vec<(String, Doc)> = Vec::new();
        while let Some(line) = self.lines.get(self.at).copied() {
            if line.indent != indent {
                break;
            }
            let Some((key, rest)) = split_key(line)? else {
                return line.error("“Name: value” is expected here");
            };
            self.at += 1;
            let mut doc = if rest.is_empty() {
                self.block(indent + 1, line.number)?
            } else if rest.starts_with('!') && !rest.contains(' ') {
                let mut doc = self.block(indent + 1, line.number)?;
                doc.tag = Some(rest[1..].to_owned());
                doc
            } else {
                flow(line, rest)?
            };
            doc.line = line.number;
            items.push((key, doc));
        }
        let mut names: Vec<&str> = items.iter().map(|(k, _)| k.as_str()).collect();
        names.sort_unstable();
        if let Some(pair) = names.windows(2).find(|w| w[0] == w[1]) {
            let double = pair[0].to_owned();
            let line = items.iter().rev().find(|(k, _)| *k == double);
            return Err(Error::Text {
                line: line.map_or(0, |(_, d)| d.line),
                message: format!("“{double}” appears twice"),
            });
        }
        Ok(Doc::new(Kind::Map(items)))
    }
}

fn split_key<'a>(line: Line<'a>) -> Result<Option<(String, &'a str)>> {
    let text = line.text;
    if text.starts_with(['{', '[', '!']) {
        return Ok(None);
    }
    let mut cursor = Cursor { line, rest: text };
    let key = if text.starts_with('"') {
        cursor.quoted()?
    } else {
        let end = text.find(':').unwrap_or(text.len());
        cursor.rest = &text[end..];
        text[..end].to_owned()
    };
    let Some(rest) = cursor.rest.strip_prefix(':') else {
        return Ok(None);
    };
    if !rest.is_empty() && !rest.starts_with(' ') {
        return Ok(None);
    }
    Ok(Some((key, strip_comment(rest.trim_start()))))
}

fn strip_comment(text: &str) -> &str {
    if text.starts_with('#') { "" } else { text }
}

fn flow(line: Line<'_>, text: &str) -> Result<Doc> {
    let mut cursor = Cursor { line, rest: text };
    let doc = cursor.value(false)?;
    let rest = cursor.rest.trim_start();
    if !rest.is_empty() && !rest.starts_with('#') {
        return line.error(format!("Unexpected text “{rest}”"));
    }
    Ok(doc)
}

struct Cursor<'a, 'l> {
    line: Line<'l>,
    rest: &'a str,
}

impl Cursor<'_, '_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn quoted(&mut self) -> Result<String> {
        let mut out = String::new();
        let mut chars = self.rest.char_indices().skip(1);
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &self.rest[i + 1..];
                    return Ok(out);
                }
                '\\' => match chars.next().map(|(_, c)| c) {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(c @ ('"' | '\\')) => out.push(c),
                    Some('u') => {
                        let hex: String = chars
                            .by_ref()
                            .map(|(_, c)| c)
                            .skip_while(|c| *c == '{')
                            .take_while(|c| *c != '}')
                            .collect();
                        match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            Some(c) => out.push(c),
                            None => return self.line.error("Invalid character after \\u"),
                        }
                    }
                    _ => return self.line.error("Unknown sequence after “\\”"),
                },
                c => out.push(c),
            }
        }
        self.line.error("The closing quotation mark is missing")
    }

    fn value(&mut self, nested: bool) -> Result<Doc> {
        self.rest = self.rest.trim_start();
        let tag = match self.rest.strip_prefix('!') {
            Some(rest) => {
                let end = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                self.rest = rest[end..].trim_start();
                Some(rest[..end].to_owned())
            }
            None => None,
        };
        let kind = if self.rest.starts_with('"') {
            Kind::Scalar {
                text: self.quoted()?,
                quoted: true,
            }
        } else if self.eat('[') {
            let mut items = Vec::new();
            while !self.eat(']') {
                if !items.is_empty() && !self.eat(',') {
                    return self.line.error("The list is missing a “,” or “]”");
                }
                items.push(self.value(true)?);
            }
            Kind::List(items)
        } else if self.eat('{') {
            let mut items: Vec<(String, Doc)> = Vec::new();
            while !self.eat('}') {
                if !items.is_empty() && !self.eat(',') {
                    return self.line.error("The group is missing a “,” or “}”");
                }
                self.rest = self.rest.trim_start();
                let key = if self.rest.starts_with('"') {
                    self.quoted()?
                } else {
                    let end = self.rest.find([':', ',', '}']).unwrap_or(self.rest.len());
                    let key = self.rest[..end].trim().to_owned();
                    self.rest = &self.rest[end..];
                    key
                };
                if key.is_empty() || !self.eat(':') {
                    return self.line.error("“Name: value” is expected in the group");
                }
                if items.iter().any(|(k, _)| *k == key) {
                    return self.line.error(format!("“{key}” appears twice"));
                }
                items.push((key, self.value(true)?));
            }
            Kind::Map(items)
        } else {
            let end = if nested {
                self.rest.find([',', ']', '}'])
            } else {
                self.rest.find(" #")
            };
            let end = end.unwrap_or(self.rest.len());
            let text = self.rest[..end].trim().to_owned();
            self.rest = &self.rest[end..];
            if text.is_empty() && tag.is_none() {
                return self.line.error("A value is missing here");
            }
            Kind::Scalar {
                text,
                quoted: false,
            }
        };
        Ok(Doc {
            tag,
            kind,
            line: self.line.number,
        })
    }
}

pub fn write_f32(v: f32) -> Doc {
    if v.is_nan() {
        return Doc::plain(format!("{:#x}", v.to_bits())).tagged("f32");
    }
    Doc::plain(format!("{v:?}"))
}

pub fn parse_f32(doc: &Doc) -> Result<f32> {
    let Kind::Scalar {
        text,
        quoted: false,
    } = &doc.kind
    else {
        return doc.error("A decimal number is expected here");
    };
    if let Some(hex) = text.strip_prefix("0x")
        && let Ok(bits) = u32::from_str_radix(hex, 16)
    {
        return Ok(f32::from_bits(bits));
    }
    match text.parse() {
        Ok(v) => Ok(v),
        Err(_) => doc.error(format!("“{text}” is not a decimal number")),
    }
}

pub fn parse_int<T: TryFrom<i128>>(doc: &Doc) -> Result<T> {
    let Kind::Scalar {
        text,
        quoted: false,
    } = &doc.kind
    else {
        return doc.error("A whole number is expected here");
    };
    let value = match text.strip_prefix("0x") {
        Some(hex) => i128::from_str_radix(hex, 16),
        None => text.parse(),
    };
    match value.map(T::try_from) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => doc.error(format!(
            "{text} is too big or too small for this number type"
        )),
        Err(_) => doc.error(format!("“{text}” is not a whole number")),
    }
}

pub fn write_hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_hex(doc: &Doc) -> Result<Vec<u8>> {
    let Kind::Scalar { text, .. } = &doc.kind else {
        return doc.error("Hex data is expected here");
    };
    let bytes: Option<Vec<u8>> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect();
    match bytes {
        Some(bytes) => Ok(bytes),
        None => doc.error("Invalid hex data"),
    }
}
