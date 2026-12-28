use std::collections::{BTreeSet, HashMap};

use crate::{
    Error, Result,
    bytes::{Reader, Writer},
    effect, invalid,
    text::{Doc, Kind, parse_f32, parse_hex, parse_int, write_f32, write_hex},
    tree::{self, TreeFile},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Null,
    Bool(bool),
    S32(i32),
    U32(u32),
    /// Als Bits, sonst gehen NaN-Werte kaputt
    F32(u32),
    S64(i64),
    U64(u64),
    F64(u64),
    String(String),
    Binary(Vec<u8>),
    AlignedBinary(Vec<u8>, u32),
    Array(Vec<Node>),
    Map(Vec<(String, Node)>),
    Hash32(Vec<(u32, Node)>),
    Hash64(Vec<(u64, Node)>),
}

impl Node {
    pub fn get(&self, name: &str) -> Option<&Node> {
        let Node::Map(items) = self else {
            return None;
        };
        items.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Node> {
        let Node::Map(items) = self else {
            return None;
        };
        items.iter_mut().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Node::String(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Byml {
    pub big: bool,
    pub version: u16,
    pub root: Node,
}

const MAX_DEPTH: usize = 200;

impl Byml {
    pub fn is_byml(data: &[u8]) -> bool {
        data.starts_with(b"YB") || data.starts_with(b"BY")
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        let big = match data.get(..2) {
            Some(b"YB") => false,
            Some(b"BY") => true,
            _ => return Err(Error::WrongMagic("BYML")),
        };
        let r = Reader { data, big };
        let mut parser = Parser {
            r,
            keys: string_table(r, r.offset(4)?)?,
            strings: string_table(r, r.offset(8)?)?,
            budget: data.len().saturating_mul(64).max(1 << 20),
        };
        let root = match r.offset(12)? {
            0 => Node::Null,
            at => parser.container(at, 0)?,
        };
        Ok(Self {
            big,
            version: r.u16(2)?,
            root,
        })
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        Builder::write(self)
    }

    pub fn to_text(&self) -> String {
        let mut doc = to_doc(&self.root);
        open_effects(&self.root, &mut doc);
        doc.to_text()
    }

    /// Endianness und Version nehm ich einfach aus der alten Datei.
    pub fn with_text(&self, text: &str) -> Result<Self> {
        let mut doc = Doc::parse(text)?;
        close_effects(Some(&self.root), &mut doc)?;
        Ok(Self {
            root: from_doc(&doc)?,
            ..*self
        })
    }
}

fn string_table(r: Reader<'_>, at: usize) -> Result<Vec<String>> {
    if at == 0 {
        return Ok(Vec::new());
    }
    if r.u8(at)? != 0xc2 {
        return invalid("The BYML text table is damaged");
    }
    (0..r.u24(at + 1)? as usize)
        .map(|i| Ok(r.c_str(at + r.offset(at + 4 + i * 4)?)?.to_owned()))
        .collect()
}

struct Parser<'a> {
    r: Reader<'a>,
    keys: Vec<String>,
    strings: Vec<String>,
    budget: usize,
}

impl Parser<'_> {
    fn value(&mut self, kind: u8, at: usize, depth: usize) -> Result<Node> {
        let r = self.r;
        let raw = r.u32(at)?;
        let offset = raw as usize;
        Ok(match kind {
            0xa0 => match self.strings.get(offset) {
                Some(s) => Node::String(s.clone()),
                None => return invalid("BYML points to a missing text"),
            },
            0xa1 => Node::Binary(r.slice(offset + 4, r.offset(offset)?)?.to_vec()),
            0xa2 => Node::AlignedBinary(
                r.slice(offset + 8, r.offset(offset)?)?.to_vec(),
                r.u32(offset + 4)?,
            ),
            0xd0 => Node::Bool(raw != 0),
            0xd1 => Node::S32(raw as i32),
            0xd2 => Node::F32(raw),
            0xd3 => Node::U32(raw),
            0xd4 => Node::S64(r.u64(offset)? as i64),
            0xd5 => Node::U64(r.u64(offset)?),
            0xd6 => Node::F64(r.u64(offset)?),
            0xff => Node::Null,
            0x20 | 0x21 | 0xc0 | 0xc1 => self.container(offset, depth + 1)?,
            _ => return invalid(format!("Unknown BYML type {kind:#x}")),
        })
    }

    fn container(&mut self, at: usize, depth: usize) -> Result<Node> {
        let r = self.r;
        let count = r.u24(at + 1)? as usize;
        // kaputte dateien können sich selbst enthalten
        if depth > MAX_DEPTH || self.budget < count {
            return invalid("The BYML file is nested too deeply or damaged");
        }
        self.budget -= count;
        match r.u8(at)? {
            0xc0 => {
                let kinds = r.slice(at + 4, count)?;
                let base = at + 4 + count.next_multiple_of(4);
                let items = kinds
                    .iter()
                    .enumerate()
                    .map(|(i, kind)| self.value(*kind, base + i * 4, depth));
                Ok(Node::Array(items.collect::<Result<_>>()?))
            }
            0xc1 => {
                let mut items = Vec::with_capacity(count.min(4096));
                for i in 0..count {
                    let entry = at + 4 + i * 8;
                    let Some(key) = self.keys.get(r.u24(entry)? as usize).cloned() else {
                        return invalid("BYML points to a missing name");
                    };
                    items.push((key, self.value(r.u8(entry + 3)?, entry + 4, depth)?));
                }
                Ok(Node::Map(items))
            }
            0x20 => {
                let kinds = r.slice(at + 4 + count * 8, count)?;
                let items = kinds.iter().enumerate().map(|(i, kind)| {
                    let entry = at + 4 + i * 8;
                    Ok((r.u32(entry)?, self.value(*kind, entry + 4, depth)?))
                });
                Ok(Node::Hash32(items.collect::<Result<_>>()?))
            }
            0x21 => {
                let kinds = r.slice(at + 4 + count * 12, count)?;
                let items = kinds.iter().enumerate().map(|(i, kind)| {
                    let entry = at + 4 + i * 12;
                    Ok((r.u64(entry)?, self.value(*kind, entry + 8, depth)?))
                });
                Ok(Node::Hash64(items.collect::<Result<_>>()?))
            }
            kind => invalid(format!("Unknown BYML group {kind:#x}")),
        }
    }
}

/// Daran erkenn ich gleiche Teilbäume, die landen dann nur einmal in der Datei
#[derive(Clone, PartialEq, Eq, Hash)]
enum Shape {
    Wide(u8, u64),
    Binary(Vec<u8>, Option<u32>),
    Group(u8, Vec<(u64, u8, u32)>),
}

struct Builder<'a> {
    w: Writer,
    keys: HashMap<&'a str, u32>,
    strings: HashMap<&'a str, u32>,
    shapes: HashMap<Shape, u32>,
    order: Vec<Shape>,
    offsets: Vec<Option<u32>>,
}

impl<'a> Builder<'a> {
    fn write(byml: &'a Byml) -> Result<Vec<u8>> {
        let (mut keys, mut strings) = (BTreeSet::new(), BTreeSet::new());
        collect(&byml.root, &mut keys, &mut strings);
        let index = |set: &BTreeSet<&'a str>| set.iter().copied().zip(0..).collect();
        let mut b = Self {
            w: Writer::new(byml.big),
            keys: index(&keys),
            strings: index(&strings),
            shapes: HashMap::new(),
            order: Vec::new(),
            offsets: Vec::new(),
        };
        let root = match &byml.root {
            Node::Null => None,
            Node::Array(_) | Node::Map(_) | Node::Hash32(_) | Node::Hash64(_) => {
                Some(b.intern(&byml.root)?.1)
            }
            _ => return invalid("The top level must be a list or a group"),
        };
        b.w.bytes(if byml.big { b"BY" } else { b"YB" });
        b.w.u16(byml.version);
        b.w.bytes(&[0; 12]);
        for (slot, set) in [(4, &keys), (8, &strings)] {
            if !set.is_empty() {
                let at = b.w.len() as u32;
                b.w.set_u32(slot, at);
                b.table(set)?;
            }
        }
        if let Some(root) = root {
            b.offsets = vec![None; b.order.len()];
            let at = b.w.len() as u32;
            b.w.set_u32(12, at);
            b.emit(root);
        }
        Ok(b.w.data)
    }

    fn table(&mut self, set: &BTreeSet<&str>) -> Result<()> {
        if set.len() >= 1 << 24 {
            return invalid("Too many different texts for one BYML file");
        }
        self.w.u8(0xc2);
        self.w.u24(set.len() as u32);
        let mut at = 4 + (set.len() as u32 + 1) * 4;
        for s in set {
            self.w.u32(at);
            at += s.len() as u32 + 1;
        }
        self.w.u32(at);
        for s in set {
            self.w.bytes(s.as_bytes());
            self.w.u8(0);
        }
        self.w.align(4);
        Ok(())
    }

    fn intern(&mut self, node: &'a Node) -> Result<(u8, u32)> {
        let shape = match node {
            Node::Null => return Ok((0xff, 0)),
            Node::Bool(v) => return Ok((0xd0, (*v).into())),
            Node::S32(v) => return Ok((0xd1, *v as u32)),
            Node::F32(v) => return Ok((0xd2, *v)),
            Node::U32(v) => return Ok((0xd3, *v)),
            Node::String(s) => return Ok((0xa0, self.strings[s.as_str()])),
            Node::S64(v) => Shape::Wide(0xd4, *v as u64),
            Node::U64(v) => Shape::Wide(0xd5, *v),
            Node::F64(v) => Shape::Wide(0xd6, *v),
            Node::Binary(v) => Shape::Binary(v.clone(), None),
            Node::AlignedBinary(v, align) => Shape::Binary(v.clone(), Some(*align)),
            Node::Array(items) => {
                let items = items.iter().map(|v| {
                    let (kind, value) = self.intern(v)?;
                    Ok((0, kind, value))
                });
                Shape::Group(0xc0, items.collect::<Result<_>>()?)
            }
            Node::Map(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (key, v) in items {
                    let (kind, value) = self.intern(v)?;
                    out.push((self.keys[key.as_str()].into(), kind, value));
                }
                Shape::Group(0xc1, sorted(out)?)
            }
            Node::Hash32(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (key, v) in items {
                    let (kind, value) = self.intern(v)?;
                    out.push(((*key).into(), kind, value));
                }
                Shape::Group(0x20, sorted(out)?)
            }
            Node::Hash64(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (key, v) in items {
                    let (kind, value) = self.intern(v)?;
                    out.push((*key, kind, value));
                }
                Shape::Group(0x21, sorted(out)?)
            }
        };
        let kind = match &shape {
            Shape::Wide(kind, _) | Shape::Group(kind, _) => *kind,
            Shape::Binary(_, None) => 0xa1,
            Shape::Binary(_, Some(_)) => 0xa2,
        };
        if let Shape::Group(_, items) = &shape
            && items.len() >= 1 << 24
        {
            return invalid("A BYML group has too many entries");
        }
        let next = self.order.len() as u32;
        let id = *self.shapes.entry(shape.clone()).or_insert(next);
        if id == next {
            self.order.push(shape);
        }
        Ok((kind, id))
    }

    fn emit(&mut self, id: u32) -> u32 {
        if let Some(at) = self.offsets[id as usize] {
            return at;
        }
        self.w.align(4);
        let shape = self.order[id as usize].clone();
        if let Shape::Binary(_, Some(align)) = &shape
            && align.is_power_of_two()
        {
            // die daten selbst müssen ausgerichtet sein, nicht die 8 bytes davor
            while !(self.w.len() + 8).is_multiple_of(*align as usize) {
                self.w.u8(0);
            }
        }
        let at = self.w.len() as u32;
        self.offsets[id as usize] = Some(at);
        match shape {
            Shape::Wide(_, v) => self.w.u64(v),
            Shape::Binary(data, align) => {
                self.w.u32(data.len() as u32);
                if let Some(align) = align {
                    self.w.u32(align);
                }
                self.w.bytes(&data);
            }
            Shape::Group(kind, items) => {
                self.w.u8(kind);
                self.w.u24(items.len() as u32);
                let mut slots = Vec::new();
                if kind == 0xc0 {
                    for (_, kind, _) in &items {
                        self.w.u8(*kind);
                    }
                    self.w.align(4);
                }
                for (key, item, value) in &items {
                    match kind {
                        0xc1 => {
                            self.w.u24(*key as u32);
                            self.w.u8(*item);
                        }
                        0x20 => self.w.u32(*key as u32),
                        0x21 => self.w.u64(*key),
                        _ => {}
                    }
                    if matches!(item, 0xa1 | 0xa2 | 0xc0 | 0xc1 | 0x20 | 0x21 | 0xd4..=0xd6) {
                        slots.push((self.w.len(), *value));
                    }
                    self.w.u32(*value);
                }
                if matches!(kind, 0x20 | 0x21) {
                    for (_, kind, _) in &items {
                        self.w.u8(*kind);
                    }
                    self.w.align(4);
                }
                for (slot, id) in slots {
                    let at = self.emit(id);
                    self.w.set_u32(slot, at);
                }
            }
        }
        at
    }
}

fn sorted(mut items: Vec<(u64, u8, u32)>) -> Result<Vec<(u64, u8, u32)>> {
    items.sort_unstable();
    if items.windows(2).any(|w| w[0].0 == w[1].0) {
        return invalid("A name appears twice in one BYML group");
    }
    Ok(items)
}

fn collect<'a>(node: &'a Node, keys: &mut BTreeSet<&'a str>, strings: &mut BTreeSet<&'a str>) {
    match node {
        Node::String(s) => _ = strings.insert(s),
        Node::Array(items) => items.iter().for_each(|v| collect(v, keys, strings)),
        Node::Map(items) => {
            for (key, v) in items {
                keys.insert(key);
                collect(v, keys, strings);
            }
        }
        Node::Hash32(items) => items.iter().for_each(|(_, v)| collect(v, keys, strings)),
        Node::Hash64(items) => items.iter().for_each(|(_, v)| collect(v, keys, strings)),
        _ => {}
    }
}

const PARTICLES: &str = "particles";

fn effect(node: &Node) -> Option<TreeFile> {
    let (Node::Binary(data) | Node::AlignedBinary(data, _)) = node else {
        return None;
    };
    effect::is_effect(data).then(|| TreeFile::detect(data))?
}

/// Partikel stecken als Bytes drin, lesen kann man die aber auch.
fn open_effects(node: &Node, doc: &mut Doc) {
    let (Node::Map(items), Kind::Map(docs)) = (node, &mut doc.kind) else {
        return;
    };
    for ((_, node), (_, doc)) in items.iter().zip(docs) {
        if let Some(own) = effect(node).and_then(|f| tree::document(f.kind, f.data()).ok()) {
            *doc = own.tagged(PARTICLES);
        } else {
            open_effects(node, doc);
        }
    }
}

fn close_effects(node: Option<&Node>, doc: &mut Doc) -> Result<()> {
    if doc.tag.as_deref() == Some(PARTICLES) {
        let Some((node, file)) = node.and_then(|n| Some((n, effect(n)?))) else {
            return doc.error("Particles cannot move to another place");
        };
        doc.tag = None;
        let data = file.with(doc, false)?;
        *doc = to_doc(&match node {
            Node::AlignedBinary(_, align) => Node::AlignedBinary(data, *align),
            _ => Node::Binary(data),
        });
        return Ok(());
    }
    if let Kind::Map(docs) = &mut doc.kind {
        for (key, doc) in docs {
            close_effects(node.and_then(|n| n.get(key)), doc)?;
        }
    }
    Ok(())
}

pub fn to_doc(node: &Node) -> Doc {
    match node {
        Node::Null => Doc::plain("null"),
        Node::Bool(v) => Doc::plain(v),
        Node::S32(v) => Doc::plain(v),
        Node::U32(v) => Doc::plain(v).tagged("u32"),
        Node::F32(v) => write_f32(f32::from_bits(*v)),
        Node::S64(v) => Doc::plain(v).tagged("s64"),
        Node::U64(v) => Doc::plain(v).tagged("u64"),
        Node::F64(v) if f64::from_bits(*v).is_nan() => Doc::plain(format!("{v:#x}")).tagged("f64"),
        Node::F64(v) => Doc::plain(format!("{:?}", f64::from_bits(*v))).tagged("f64"),
        Node::String(v) => Doc::string(v),
        Node::Binary(v) => Doc::string(write_hex(v)).tagged("bin"),
        Node::AlignedBinary(v, align) => Doc::string(write_hex(v)).tagged(&format!("bin{align}")),
        Node::Array(items) => Doc::new(Kind::List(items.iter().map(to_doc).collect())),
        Node::Map(items) => Doc::new(Kind::Map(
            items.iter().map(|(k, v)| (k.clone(), to_doc(v))).collect(),
        )),
        Node::Hash32(items) => {
            let items = items.iter().map(|(k, v)| (format!("{k:#010x}"), to_doc(v)));
            Doc::new(Kind::Map(items.collect())).tagged("hash32")
        }
        Node::Hash64(items) => {
            let items = items.iter().map(|(k, v)| (format!("{k:#018x}"), to_doc(v)));
            Doc::new(Kind::Map(items.collect())).tagged("hash64")
        }
    }
}

pub fn from_doc(doc: &Doc) -> Result<Node> {
    let hash = |key: &str| u64::from_str_radix(key.strip_prefix("0x")?, 16).ok();
    match (&doc.kind, doc.tag.as_deref()) {
        (Kind::List(items), None) => Ok(Node::Array(
            items.iter().map(from_doc).collect::<Result<_>>()?,
        )),
        (Kind::Map(items), None) => {
            let items = items.iter().map(|(k, v)| Ok((k.clone(), from_doc(v)?)));
            Ok(Node::Map(items.collect::<Result<_>>()?))
        }
        (Kind::Map(items), Some("hash32")) => {
            let mut out = Vec::new();
            for (key, v) in items {
                match hash(key).and_then(|h| u32::try_from(h).ok()) {
                    Some(h) => out.push((h, from_doc(v)?)),
                    None => return v.error("A hash like 0x1234abcd is expected here"),
                }
            }
            Ok(Node::Hash32(out))
        }
        (Kind::Map(items), Some("hash64")) => {
            let mut out = Vec::new();
            for (key, v) in items {
                match hash(key) {
                    Some(h) => out.push((h, from_doc(v)?)),
                    None => return v.error("A hash like 0x1234abcd is expected here"),
                }
            }
            Ok(Node::Hash64(out))
        }
        (Kind::Scalar { text, quoted }, None) => {
            if *quoted {
                return Ok(Node::String(text.clone()));
            }
            match text.as_str() {
                "null" => return Ok(Node::Null),
                "true" => return Ok(Node::Bool(true)),
                "false" => return Ok(Node::Bool(false)),
                "inf" | "-inf" => return Ok(Node::F32(parse_f32(doc)?.to_bits())),
                _ => {}
            }
            if text.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+') {
                return if !text.starts_with("0x") && text.contains(['.', 'e', 'E']) {
                    Ok(Node::F32(parse_f32(doc)?.to_bits()))
                } else {
                    Ok(Node::S32(parse_int(doc)?))
                };
            }
            Ok(Node::String(text.clone()))
        }
        (Kind::Scalar { text, .. }, Some(tag)) => match tag {
            "u32" => Ok(Node::U32(parse_int(doc)?)),
            "s32" => Ok(Node::S32(parse_int(doc)?)),
            "s64" => Ok(Node::S64(parse_int(doc)?)),
            "u64" => Ok(Node::U64(parse_int(doc)?)),
            "f32" => Ok(Node::F32(parse_f32(doc)?.to_bits())),
            "f64" => {
                if text.starts_with("0x") {
                    return Ok(Node::F64(parse_int(doc)?));
                }
                match text.parse::<f64>() {
                    Ok(v) => Ok(Node::F64(v.to_bits())),
                    Err(_) => doc.error(format!("“{text}” is not a decimal number")),
                }
            }
            "bin" => Ok(Node::Binary(parse_hex(doc)?)),
            _ => match tag.strip_prefix("bin").and_then(|a| a.parse().ok()) {
                Some(align) => Ok(Node::AlignedBinary(parse_hex(doc)?, align)),
                None => doc.error(format!("Unknown type !{tag}")),
            },
        },
        (_, Some(tag)) => doc.error(format!("The type !{tag} does not fit here")),
    }
}
