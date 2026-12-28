//! Formate, wo ich nur einzelne Werte austausche. Der Rest der Datei bleibt Byte für Byte
//! wie im Original, auch das Zeug, von dem keiner weiß, was es macht.
use std::{collections::BTreeSet, rc::Rc};

use crate::{
    Error, Result, ainb, asb, baev, bfres,
    bytes::Reader,
    cai, effect, evfl,
    extra::{self, Extra},
    fcpx, flyt, havok, havok_edit, invalid, links, save,
    text::{Doc, Kind, parse_f32, parse_hex, parse_int, write_f32, write_hex},
    world::{self, World},
};

#[derive(Clone, Debug)]
pub enum Slot {
    U32,
    S32,
    F32,
    /// Was als „wahr“ zählt, das ist je nach Format anders
    Bool(u32),
    Text,
    /// Ganze Zahl mit so vielen Bytes und ob sie negativ sein kann
    Int(usize, bool),
    /// Ja/Nein in einem Byte
    Flag,
    Half,
    Hex(usize),
    /// Text an Ort und Stelle, länger als das geht nicht
    Fit(usize),
    /// Text mit zwei Bytes pro Zeichen
    Wide,
    /// Das Gleiche mit zwei Bytes pro Zeichen, zählt Zeichen
    FitWide(usize),
    /// Einzelnes Bit
    Bit(usize),
    /// Prüfsumme von einem Namen
    Hash,
    /// u16-Verweis auf einen Namen, `-` heißt keiner
    Link(Rc<Vec<String>>),
}

#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Doc, Option<(usize, Slot)>),
    Map(Vec<(String, Node)>),
    List(Vec<Node>),
}

impl Node {
    pub fn fixed(value: impl ToString) -> Self {
        Self::Leaf(Doc::plain(value), None)
    }

    pub fn name(text: impl Into<String>) -> Self {
        Self::Leaf(Doc::string(text), None)
    }

    pub fn text(at: usize, text: impl Into<String>) -> Self {
        Self::Leaf(Doc::string(text), Some((at, Slot::Text)))
    }

    pub fn wide(at: usize, text: impl Into<String>) -> Self {
        Self::Leaf(Doc::string(text), Some((at, Slot::Wide)))
    }

    pub fn u32(at: usize, v: u32) -> Self {
        Self::Leaf(Doc::plain(v), Some((at, Slot::U32)))
    }

    pub fn s32(at: usize, v: u32) -> Self {
        Self::Leaf(Doc::plain(v as i32), Some((at, Slot::S32)))
    }

    pub fn f32(at: usize, v: u32) -> Self {
        Self::Leaf(write_f32(f32::from_bits(v)), Some((at, Slot::F32)))
    }

    pub fn int(at: usize, size: usize, signed: bool, r: Reader<'_>) -> Result<Self> {
        let text = match (size, signed) {
            (1, false) => r.u8(at)?.to_string(),
            (1, true) => (r.u8(at)? as i8).to_string(),
            (2, false) => r.u16(at)?.to_string(),
            (2, true) => (r.u16(at)? as i16).to_string(),
            (4, false) => r.u32(at)?.to_string(),
            (4, true) => (r.u32(at)? as i32).to_string(),
            (8, false) => r.u64(at)?.to_string(),
            (8, true) => (r.u64(at)? as i64).to_string(),
            _ => return invalid(format!("Unknown number size at byte {at:#x}")),
        };
        Ok(Self::Leaf(
            Doc::plain(text),
            Some((at, Slot::Int(size, signed))),
        ))
    }

    pub fn half(at: usize, v: u16) -> Self {
        Self::Leaf(
            write_f32(half::f16::from_bits(v).to_f32()),
            Some((at, Slot::Half)),
        )
    }

    pub fn hex(at: usize, bytes: &[u8]) -> Self {
        Self::Leaf(
            Doc::string(write_hex(bytes)),
            Some((at, Slot::Hex(bytes.len()))),
        )
    }

    pub fn byte_bool(at: usize, v: u8) -> Self {
        match v {
            0 | 1 => Self::Leaf(Doc::plain(v == 1), Some((at, Slot::Flag))),
            _ => Self::fixed(v),
        }
    }

    /// Text mit fester Länge, `size` zählt die Null am Ende mit
    pub fn fit(at: usize, size: usize, r: Reader<'_>) -> Result<Self> {
        let bytes = r.slice(at, size)?;
        let len = bytes.iter().position(|b| *b == 0).unwrap_or(size);
        Ok(match std::str::from_utf8(&bytes[..len]) {
            Ok(text) => Self::Leaf(Doc::string(text), Some((at, Slot::Fit(size)))),
            Err(_) => Self::fixed("(unreadable)"),
        })
    }

    pub fn fit_wide(at: usize, size: usize, r: Reader<'_>) -> Result<Self> {
        let units = r.slice(at, size * 2)?.as_chunks::<2>().0.iter();
        let units = units.map(|b| u16::from_le_bytes(*b));
        let units: Vec<u16> = units.take_while(|u| *u != 0).collect();
        Ok(match String::from_utf16(&units) {
            Ok(text) => Self::Leaf(Doc::string(text), Some((at, Slot::FitWide(size)))),
            Err(_) => Self::fixed("(unreadable)"),
        })
    }

    pub fn bit(at: usize, bit: usize, r: Reader<'_>) -> Result<Self> {
        let on = r.u8(at)? >> bit & 1 == 1;
        Ok(Self::Leaf(Doc::plain(on), Some((at, Slot::Bit(bit)))))
    }

    pub fn bool(at: usize, v: u32, on: u32) -> Self {
        if v == 0 || v == on {
            Self::Leaf(Doc::plain(v != 0), Some((at, Slot::Bool(on))))
        } else {
            Self::fixed(format!("{v:#x}"))
        }
    }

    pub fn link(at: usize, v: u16, names: &Rc<Vec<String>>) -> Self {
        match names.get(usize::from(v)) {
            Some(name) => Self::Leaf(Doc::string(name), Some((at, Slot::Link(names.clone())))),
            None if v == u16::MAX => {
                Self::Leaf(Doc::string("-"), Some((at, Slot::Link(names.clone()))))
            }
            None => Self::fixed(v),
        }
    }

    pub fn locked(self) -> Self {
        match self {
            Self::Leaf(doc, _) => Self::Leaf(doc, None),
            Self::Map(items) => {
                Self::Map(items.into_iter().map(|(k, n)| (k, n.locked())).collect())
            }
            Self::List(items) => Self::List(items.into_iter().map(Self::locked).collect()),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Leaf(..) => false,
            Self::Map(items) => items.is_empty(),
            Self::List(items) => items.is_empty(),
        }
    }

    /// Fehler, wenn in `doc` irgendwas anders ist
    pub(crate) fn same(&self, doc: &Doc) -> Result<()> {
        self.changes(doc, &mut Vec::new())
    }

    pub(crate) fn doc(&self) -> Doc {
        match self {
            Self::Leaf(doc, _) => doc.clone(),
            Self::Map(items) => Doc::new(Kind::Map(
                items.iter().map(|(k, n)| (k.clone(), n.doc())).collect(),
            )),
            Self::List(items) => Doc::new(Kind::List(items.iter().map(Self::doc).collect())),
        }
    }

    fn changes<'a>(
        &'a self,
        doc: &'a Doc,
        out: &mut Vec<(usize, &'a Slot, &'a Doc)>,
    ) -> Result<()> {
        const FIXED: &str = "You can only change values here, not add, rename or remove entries";
        match (self, &doc.kind) {
            (Self::Leaf(old, slot), Kind::Scalar { text: new, .. }) => {
                // ob was in anführungszeichen steht, ist egal, der typ liegt eh fest
                let same = matches!(&old.kind, Kind::Scalar { text, .. } if text == new);
                if same && old.tag == doc.tag {
                    return Ok(());
                }
                match slot {
                    Some((at, slot)) => out.push((*at, slot, doc)),
                    None => return doc.error("This value is only for viewing"),
                }
            }
            (Self::Map(old), Kind::Map(new)) => {
                if let Some(((_, _), (_, d))) = old.iter().zip(new).find(|(a, b)| a.0 != b.0) {
                    return d.error(FIXED);
                }
                if old.len() != new.len() {
                    return doc.error(FIXED);
                }
                for ((_, node), (_, doc)) in old.iter().zip(new) {
                    node.changes(doc, out)?;
                }
            }
            (Self::List(old), Kind::List(new)) => {
                if old.len() != new.len() {
                    return doc.error(FIXED);
                }
                for (node, doc) in old.iter().zip(new) {
                    node.changes(doc, out)?;
                }
            }
            // leere listen und maps sehen im text gleich aus
            (node, Kind::List(new)) if node.is_empty() && new.is_empty() => {}
            _ => return doc.error(FIXED),
        }
        Ok(())
    }
}

/// Map mit eindeutigen Namen und ohne leere Gruppen
#[derive(Default)]
pub struct Fields {
    items: Vec<(String, Node)>,
    used: BTreeSet<String>,
}

impl Fields {
    pub fn add(&mut self, name: impl Into<String>, node: Node) {
        if node.is_empty() {
            return;
        }
        let mut base = name.into();
        if base.is_empty() {
            base = "(no name)".into();
        }
        let mut name = base.clone();
        let mut i = 2;
        while !self.used.insert(name.clone()) {
            name = format!("{base} ({i})");
            i += 1;
        }
        self.items.push((name, node));
    }

    pub fn done(self) -> Node {
        Node::Map(self.items)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKind {
    Ainb,
    Evfl,
    Asb,
    Baev,
    Bfres,
    Phive,
    Flyt,
    Flan,
    Fcpx,
    Cai,
    Star,
    Save,
    World(World),
    Extra(Extra),
    Effect,
}

pub struct TreeFile {
    pub kind: TreeKind,
    data: Vec<u8>,
}

impl TreeFile {
    pub fn detect(data: &[u8]) -> Option<Self> {
        let kind = match data.get(..8)? {
            [b'A', b'I', b'B', b' ', ..] => TreeKind::Ainb,
            b"BFEVFL\0\0" => TreeKind::Evfl,
            [b'A', b'S', b'B', b' ', ..] => TreeKind::Asb,
            [b'B', b'F', b'F', b'H', ..] => TreeKind::Baev,
            [b'F', b'L', b'Y', b'T', ..] => TreeKind::Flyt,
            [b'F', b'L', b'A', b'N', ..] => TreeKind::Flan,
            [b'F', b'C', b'P', b'X', ..] => TreeKind::Fcpx,
            b"CmbAct\0\0" => TreeKind::Cai,
            [b'S', b'T', b'A', b'R', 1, 0, 0, 0] => TreeKind::Star,
            [4, 3, 2, 1, ..] if save::is_save(data) => TreeKind::Save,
            b"FRES    " => TreeKind::Bfres,
            b"Phive\0\x01\0" | b"Phive\0\x02\0" => TreeKind::Phive,
            b"VFXB    " => TreeKind::Effect,
            _ => match Extra::detect(data) {
                Some(kind) => TreeKind::Extra(kind),
                None => TreeKind::World(World::detect(data)?),
            },
        };
        // BFFH ist nur eine hülle, drin kann auch physikzeug stecken
        if kind == TreeKind::Baev && !baev::is_baev(data) {
            return None;
        }
        Some(Self {
            kind,
            data: data.to_vec(),
        })
    }

    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn has_mesh(&self) -> bool {
        memchr::memmem::find(&self.data, b"hknpMeshShape\0").is_some()
    }

    pub fn is_editable(&self) -> bool {
        match self.kind {
            TreeKind::Bfres => false,
            TreeKind::Extra(kind) => kind.is_editable(),
            _ => true,
        }
    }

    fn read(&self) -> Result<Node> {
        read(self.kind, &self.data)
    }

    pub fn to_text(&self) -> Result<String> {
        Ok(self.read()?.doc().to_text())
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u8>> {
        self.with(&mut Doc::parse(text)?, true)
    }

    pub(crate) fn with(&self, doc: &mut Doc, may_reshape: bool) -> Result<Vec<u8>> {
        // die sind so klein, da wird einfach alles neu geschrieben
        match self.kind {
            TreeKind::Fcpx => return fcpx::build(&self.data, doc),
            TreeKind::Cai => return cai::build(&self.data, doc),
            TreeKind::Star => return cai::build_names(&self.data, doc),
            TreeKind::World(kind) => {
                if let Some(new) = world::build(kind, &self.data, doc) {
                    return new;
                }
            }
            TreeKind::Extra(kind) => {
                if let Some(new) = extra::build(kind, &self.data, doc) {
                    return new;
                }
            }
            _ => {}
        }
        if self.kind == TreeKind::Phive && may_reshape && havok_edit::can_grow(&self.data) {
            let data = havok_edit::reshape(&self.data, doc)?;
            let kind = self.kind;
            return Self { kind, data }.with(doc, false);
        }
        if self.kind == TreeKind::Phive && may_reshape && links::is_scene(&self.data) {
            let data = links::with_objects(&self.data, doc.get("Objects"))?;
            let new = Self {
                kind: self.kind,
                data,
            };
            if new.data != self.data {
                let node = new.read()?;
                havok::move_places(&node, doc);
                if let (Node::Map(items), Kind::Map(all)) = (&node, &mut doc.kind)
                    && let Some((_, list)) = items.iter().find(|i| i.0 == "Objects")
                    && let Some((_, doc)) = all.iter_mut().find(|i| i.0 == "Objects")
                {
                    *doc = list.doc();
                }
            }
            return new.with(doc, false);
        }
        let node = self.read()?;
        let mut changes = Vec::new();
        if let Err(e) = node.changes(doc, &mut changes) {
            let kind = self.kind;
            let reshape = match kind {
                TreeKind::Flyt => flyt::reshape,
                TreeKind::Flan => flyt::reshape_animation,
                TreeKind::Save => save::reshape,
                _ => {
                    return match kind {
                        TreeKind::Baev => baev::build(&self.data, doc),
                        _ => Err(e),
                    };
                }
            };
            if !may_reshape {
                return Err(e);
            }
            let data = reshape(&self.data, doc)?;
            return Self { kind, data }.with(doc, false);
        }
        if matches!(self.kind, TreeKind::Flyt | TreeKind::Flan) {
            // neue texte verschieben alles dahinter
            changes.sort_by_key(|c| std::cmp::Reverse(c.0));
        }
        let mut data = self.data.clone();
        for (at, slot, doc) in changes {
            let word = match slot {
                Slot::U32 => parse_int::<u32>(doc)?,
                Slot::S32 => parse_int::<i32>(doc)? as u32,
                Slot::F32 => parse_f32(doc)?.to_bits(),
                Slot::Bool(on) => match &doc.kind {
                    Kind::Scalar { text, .. } if text == "true" => *on,
                    Kind::Scalar { text, .. } if text == "false" => 0,
                    _ => return doc.error("true or false is expected here"),
                },
                Slot::Int(size, signed) => {
                    let value: i128 = parse_int(doc)?;
                    let bits = *size as u32 * 8;
                    let (low, high) = match signed {
                        true => (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1),
                        false => (0, (1i128 << bits) - 1),
                    };
                    if !(low..=high).contains(&value) {
                        return doc.error(format!("Only {low} to {high} fits here"));
                    }
                    data[at..at + size].copy_from_slice(&value.to_le_bytes()[..*size]);
                    continue;
                }
                Slot::Flag => {
                    data[at] = match &doc.kind {
                        Kind::Scalar { text, .. } if text == "true" => 1,
                        Kind::Scalar { text, .. } if text == "false" => 0,
                        _ => return doc.error("true or false is expected here"),
                    };
                    continue;
                }
                Slot::Half => {
                    let value = half::f16::from_f32(parse_f32(doc)?);
                    data[at..at + 2].copy_from_slice(&value.to_le_bytes());
                    continue;
                }
                Slot::Hex(size) => {
                    let bytes = parse_hex(doc)?;
                    if bytes.len() != *size {
                        return doc.error(format!("Exactly {} characters go here", size * 2));
                    }
                    data[at..at + size].copy_from_slice(&bytes);
                    continue;
                }
                Slot::Fit(size) => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("A text is expected here");
                    };
                    if text.len() >= *size || text.contains('\0') {
                        return doc.error(format!("Only {} characters fit here", size - 1));
                    }
                    data[at..at + size].fill(0);
                    data[at..at + text.len()].copy_from_slice(text.as_bytes());
                    continue;
                }
                Slot::FitWide(size) => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("A text is expected here");
                    };
                    if text.encode_utf16().count() >= *size || text.contains('\0') {
                        return doc.error(format!("Only {} characters fit here", size - 1));
                    }
                    data[at..at + size * 2].fill(0);
                    let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
                    for (to, byte) in data[at..].iter_mut().zip(bytes) {
                        *to = byte;
                    }
                    continue;
                }
                Slot::Bit(bit) => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("true or false is expected here");
                    };
                    match text.as_str() {
                        "true" => data[at] |= 1 << bit,
                        "false" => data[at] &= !(1 << bit),
                        _ => return doc.error("true or false is expected here"),
                    }
                    continue;
                }
                Slot::Hash => save::number(doc)?,
                Slot::Link(names) => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("A name is expected here");
                    };
                    let index = match names.iter().position(|n| n == text) {
                        Some(i) => i as u16,
                        None if text == "-" => u16::MAX,
                        None => {
                            return doc.error(format!("“{text}” does not exist in this file"));
                        }
                    };
                    data[at..at + 2].copy_from_slice(&index.to_le_bytes());
                    continue;
                }
                Slot::Text | Slot::Wide => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("A text is expected here");
                    };
                    if text.contains('\0') && !matches!(slot, Slot::Wide) {
                        return doc.error("Null characters do not work here");
                    }
                    match self.kind {
                        TreeKind::Flyt => {
                            flyt::add_text(&mut data, at, text, matches!(slot, Slot::Wide))?;
                        }
                        TreeKind::Phive
                        | TreeKind::Flan
                        | TreeKind::Fcpx
                        | TreeKind::Cai
                        | TreeKind::Star
                        | TreeKind::Save
                        | TreeKind::World(_)
                        | TreeKind::Extra(_)
                        | TreeKind::Effect => {
                            return doc.error("This text cannot change here");
                        }
                        TreeKind::Ainb | TreeKind::Asb => add_pool_text(&mut data, at, text)?,
                        TreeKind::Evfl => evfl::add_text(&mut data, at, text)?,
                        TreeKind::Baev => baev::add_text(&mut data, at, text)?,
                        TreeKind::Bfres => return doc.error("This format is read only"),
                    }
                    continue;
                }
            };
            data[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        Ok(data)
    }
}

fn read(kind: TreeKind, data: &[u8]) -> Result<Node> {
    match kind {
        TreeKind::Ainb => ainb::read(data),
        TreeKind::Evfl => evfl::read(data),
        TreeKind::Asb => asb::read(data),
        TreeKind::Baev => baev::read(data),
        TreeKind::Bfres => bfres::read(data),
        TreeKind::Phive => havok::read(data),
        TreeKind::Flyt => flyt::read(data),
        TreeKind::Flan => flyt::read_animation(data),
        TreeKind::Fcpx => fcpx::read(data),
        TreeKind::Cai => cai::read(data),
        TreeKind::Star => cai::read_names(data),
        TreeKind::Save => save::read(data),
        TreeKind::World(kind) => world::read(kind, data),
        TreeKind::Extra(kind) => extra::read(kind, data),
        TreeKind::Effect => effect::read(data),
    }
}

pub fn document(kind: TreeKind, data: &[u8]) -> Result<Doc> {
    Ok(read(kind, data)?.doc())
}

/// AINB und ASB: Der Textbereich ist immer der letzte, neue Texte kommen einfach hinten dran.
fn add_pool_text(data: &mut Vec<u8>, at: usize, text: &str) -> Result<()> {
    let pool = u32::from_le_bytes(data[0x24..0x28].try_into().expect("4 Bytes")) as usize;
    let mut wanted = text.as_bytes().to_vec();
    wanted.push(0);
    let area = data.get(pool..).ok_or(Error::Truncated(pool))?;
    let known = area
        .windows(wanted.len())
        .enumerate()
        .find(|(i, w)| *w == wanted && (*i == 0 || area[i - 1] == 0))
        .map(|(i, _)| i);
    let offset = known.unwrap_or_else(|| {
        data.extend(&wanted);
        data.len() - wanted.len() - pool
    });
    data[at..at + 4].copy_from_slice(&(offset as u32).to_le_bytes());
    Ok(())
}
