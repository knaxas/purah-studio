//! Formate, bei denen nur einzelne Werte ersetzt werden. Der Rest der Datei bleibt Byte für Byte
//! wie im Original, auch Teile, deren Bedeutung keiner kennt.
use std::{collections::BTreeSet, rc::Rc};

use crate::{
    Error, Result, ainb, asb, baev, bfres, evfl,
    text::{Doc, Kind, parse_f32, parse_int, write_f32},
};

#[derive(Clone, Debug)]
pub enum Slot {
    U32,
    S32,
    F32,
    /// Wert für „wahr“, der ist je nach Format anders
    Bool(u32),
    Text,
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

    pub fn u32(at: usize, v: u32) -> Self {
        Self::Leaf(Doc::plain(v), Some((at, Slot::U32)))
    }

    pub fn s32(at: usize, v: u32) -> Self {
        Self::Leaf(Doc::plain(v as i32), Some((at, Slot::S32)))
    }

    pub fn f32(at: usize, v: u32) -> Self {
        Self::Leaf(write_f32(f32::from_bits(v)), Some((at, Slot::F32)))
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

    fn doc(&self) -> Doc {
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
            b"FRES    " => TreeKind::Bfres,
            _ => return None,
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

    pub fn is_editable(&self) -> bool {
        self.kind != TreeKind::Bfres
    }

    fn read(&self) -> Result<Node> {
        match self.kind {
            TreeKind::Ainb => ainb::read(&self.data),
            TreeKind::Evfl => evfl::read(&self.data),
            TreeKind::Asb => asb::read(&self.data),
            TreeKind::Baev => baev::read(&self.data),
            TreeKind::Bfres => bfres::read(&self.data),
        }
    }

    pub fn to_text(&self) -> Result<String> {
        Ok(self.read()?.doc().to_text())
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u8>> {
        let doc = Doc::parse(text)?;
        let node = self.read()?;
        let mut changes = Vec::new();
        node.changes(&doc, &mut changes)?;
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
                Slot::Text => {
                    let Kind::Scalar { text, .. } = &doc.kind else {
                        return doc.error("A text is expected here");
                    };
                    if text.contains('\0') {
                        return doc.error("Null characters do not work here");
                    }
                    match self.kind {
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
