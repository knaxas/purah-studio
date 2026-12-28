//! Stoff und Laufwege richtig umbauen: Einträge dazu, Einträge weg, längere Texte. Neues kommt
//! immer hinten an die Daten, alles andere bleibt liegen.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{
    Result,
    bytes::Reader,
    havok::{self, Item, LIMIT, Marker, Tag, Type},
    invalid,
    text::{Doc, Kind, parse_hex},
    tree::Node,
};

const START: usize = 0x30;
/// Hier fängt der Inhalt von DATA an.
const DATA: usize = 0x50;
const ARRAY: u32 = 0x2000_0000;

struct Edit {
    /// Dateianfang und DATA, damit die Stellen wie im Text sind
    buffer: Vec<u8>,
    types: Vec<Type>,
    items: Vec<Item>,
    flags: Vec<u32>,
    /// Typ vom Zeiger und wo er überall steht. Leere stehen nicht drin.
    patches: BTreeMap<u32, BTreeSet<usize>>,
    /// Wo die Sachen vor dem Umbauen lagen, so heißen sie im Text
    before: HashMap<usize, usize>,
    /// Da steht schon alles richtig drin
    done: BTreeSet<usize>,
}

enum Change {
    /// Für jeden neuen Eintrag, von welchem alten er abgeschrieben wird
    Entries(usize, Vec<usize>),
    Raw(usize, Vec<u8>),
    /// Zwei zeigen auf das Gleiche, sollen aber verschieden sein.
    Own(usize),
    Text(usize, usize, String),
    Null(usize),
    Point(usize, usize, usize),
    New(usize, usize, usize, usize),
}

pub(crate) fn can_grow(data: &[u8]) -> bool {
    data.len() > DATA
        && havok::blocks(data) == [START]
        && Tag::read(data, START).is_ok_and(|(tag, _)| tag.numbered && tag.data == DATA)
}

pub(crate) fn reshape(data: &[u8], doc: &mut Doc) -> Result<Vec<u8>> {
    let mut edit = Edit::read(data)?;
    let Some(content) = content(doc) else {
        return Ok(data.to_vec());
    };
    let mut changed = false;
    for _ in 0..20_000 {
        let Some(change) = edit.find(content)? else {
            return if changed {
                edit.write(data)
            } else {
                Ok(data.to_vec())
            };
        };
        changed = true;
        edit.apply(change)?;
    }
    invalid("These are too many changes at once")
}

fn content(doc: &mut Doc) -> Option<&mut Doc> {
    let blocks = &mut entry(doc, "Blocks")?.kind;
    let Kind::List(blocks) = blocks else {
        return None;
    };
    let [block] = blocks.as_mut_slice() else {
        return None;
    };
    entry(block, "Content")
}

fn entry<'a>(doc: &'a mut Doc, key: &str) -> Option<&'a mut Doc> {
    let Kind::Map(items) = &mut doc.kind else {
        return None;
    };
    items.iter_mut().find(|i| i.0 == key).map(|i| &mut i.1)
}

fn scalar(doc: &Doc) -> Option<&str> {
    match &doc.kind {
        Kind::Scalar { text, .. } => Some(text),
        _ => None,
    }
}

/// Zeilennummern und Anführungszeichen sind egal
fn equal(a: &Doc, b: &Doc) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Scalar { text: a, .. }, Kind::Scalar { text: b, .. }) => a == b,
        (Kind::List(a), Kind::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b))
        }
        (Kind::Map(a), Kind::Map(b)) => {
            let same = |(a, b): (&(String, Doc), &(String, Doc))| a.0 == b.0 && equal(&a.1, &b.1);
            a.len() == b.len() && a.iter().zip(b).all(same)
        }
        _ => false,
    }
}

/// Ohne die Zeigerstellen, also genau das, was im Text steht
fn plain(node: &Node) -> Node {
    if let Some((_, inner)) = havok::marker(node) {
        return plain(inner);
    }
    match node {
        Node::Leaf(..) => node.clone(),
        Node::List(items) => Node::List(items.iter().map(plain).collect()),
        Node::Map(items) => {
            let items = items.iter().map(|(k, n)| (k.clone(), plain(n)));
            Node::Map(items.filter(|(_, n)| !n.is_empty()).collect())
        }
    }
}

fn address(doc: &Doc) -> Option<usize> {
    let text = scalar(doc)?.strip_prefix("(see 0x")?;
    usize::from_str_radix(text.strip_suffix(')')?, 16).ok()
}

/// Lange Zahlenkolonnen stehen als Hex-Zeilen da.
fn is_raw(node: &Node) -> bool {
    let raw = |n: &Node| matches!(n, Node::Leaf(_, Some((_, crate::tree::Slot::Hex(_)))));
    matches!(node, Node::List(items) if !items.is_empty() && items.iter().all(raw))
}

/// Was vorne und hinten gleich blieb, behält seinen Eintrag. Der Rest wird vom Nachbarn kopiert.
fn sources(old: &[Doc], new: &[Doc]) -> Vec<usize> {
    let most = old.len().min(new.len());
    let first = (0..most).take_while(|&i| equal(&old[i], &new[i])).count();
    let last = (0..most - first)
        .take_while(|&i| equal(&old[old.len() - 1 - i], &new[new.len() - 1 - i]))
        .count();
    let middle = old.len() - first - last;
    (0..new.len())
        .map(|i| {
            if i < first {
                i
            } else if i >= new.len() - last {
                old.len() - (new.len() - i)
            } else {
                match middle {
                    0 => first.checked_sub(1).unwrap_or(first),
                    _ => first + (i - first).min(middle - 1),
                }
            }
        })
        .collect()
}

const LENGTH: &str = "This list is too long to edit it entry by entry";

impl Edit {
    fn read(data: &[u8]) -> Result<Self> {
        let (tag, end) = Tag::read(data, START)?;
        let main = havok::parts(data, START + 8, end)?;
        let (from, to) = havok::part(&main, b"DATA")?;
        let mut buffer = data[..from].to_vec();
        buffer.extend(&data[from..to]);
        let (from, to) = havok::part(&main, b"INDX")?;
        let index = havok::parts(data, from, to)?;
        let r = Reader::little(data);
        let (from, _) = havok::part(&index, b"ITEM")?;
        let flags = (0..tag.items.len()).map(|i| Ok(r.u32(from + i * 12)? & 0xff00_0000));
        let flags = flags.collect::<Result<_>>()?;
        let mut patches: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let (mut at, to) = havok::part(&index, b"PTCH")?;
        while at + 8 <= to {
            let (kind, count) = (r.u32(at)?, r.offset(at + 4)?);
            let list = patches.entry(kind).or_default();
            for i in 0..count {
                list.insert(r.offset(at + 8 + i * 4)?);
            }
            at += 8 + count * 4;
        }
        let places = tag.items.iter().enumerate().skip(1);
        let before = places.map(|(i, item)| (DATA + item.offset, i)).collect();
        Ok(Self {
            buffer,
            types: tag.types,
            items: tag.items,
            flags,
            patches,
            before,
            done: BTreeSet::new(),
        })
    }

    /// Sucht die erste Stelle, an der der Text nicht zu den Daten passt.
    fn find(&mut self, doc: &mut Doc) -> Result<Option<Change>> {
        let tag = Tag {
            r: Reader::little(&self.buffer),
            data: DATA,
            types: std::mem::take(&mut self.types),
            items: std::mem::take(&mut self.items),
            numbered: true,
        };
        let node = havok::walk(&tag, LIMIT);
        let sizes: Vec<usize> = (0..tag.types.len()).map(|i| tag.real(i).size).collect();
        (self.types, self.items) = (tag.types, tag.items);
        self.compare(&node?.1, doc, &sizes, &mut HashMap::new())
    }

    fn compare(
        &self,
        node: &Node,
        doc: &mut Doc,
        sizes: &[usize],
        texts: &mut HashMap<usize, String>,
    ) -> Result<Option<Change>> {
        if let Some((marker, inner)) = havok::marker(node) {
            return self.pointer(marker, inner, doc, sizes, texts);
        }
        match (node, &mut doc.kind) {
            (Node::Map(old), Kind::Map(new)) => {
                let mut new = new.iter_mut().peekable();
                for (key, node) in old {
                    let Some((_, doc)) = new.next_if(|n| n.0 == *key) else {
                        // leere listen stehen gar nicht im text
                        if plain(node).is_empty() {
                            continue;
                        }
                        break;
                    };
                    if let Some(change) = self.compare(node, doc, sizes, texts)? {
                        return Ok(Some(change));
                    }
                }
            }
            (Node::List(old), Kind::List(new)) if old.len() == new.len() => {
                for (node, doc) in old.iter().zip(new) {
                    if let Some(change) = self.compare(node, doc, sizes, texts)? {
                        return Ok(Some(change));
                    }
                }
            }
            // was hier noch falsch ist, meldet danach der normale vergleich
            _ => {}
        }
        Ok(None)
    }

    fn pointer(
        &self,
        marker: Marker,
        inner: &Node,
        doc: &mut Doc,
        sizes: &[usize],
        texts: &mut HashMap<usize, String>,
    ) -> Result<Option<Change>> {
        let Marker { at, kind, what } = marker;
        let index = Reader::little(&self.buffer).u64(at)? as usize;
        // manche zeigen ins leere, das ist im original auch so
        let index = if index < self.items.len() { index } else { 0 };
        if scalar(doc) == Some("none") {
            let unreadable = matches!(inner, Node::Leaf(d, _) if scalar(d) == Some("none"));
            return Ok((index != 0 && !unreadable).then_some(Change::Null(at)));
        }
        if what == havok::TEXT {
            let Some(text) = scalar(doc) else {
                return doc.error("A text is expected here");
            };
            let other = texts.get(&index).is_some_and(|old| old != text);
            let long = index == 0 || self.items[index].count <= text.len();
            if other || long {
                if text.contains('\0') {
                    return doc.error("Null characters do not work here");
                }
                return Ok(Some(Change::Text(at, kind, text.to_owned())));
            }
            texts.insert(index, text.to_owned());
            return Ok(None);
        }
        if let Some(place) = address(doc) {
            let Some(&target) = self.before.get(&place) else {
                return doc.error("There is nothing at this place");
            };
            if target != index {
                if index != 0 && self.items[index].kind != self.items[target].kind {
                    return doc.error("Something of another kind belongs here");
                }
                return Ok(Some(Change::Point(at, kind, target)));
            }
            *doc = plain(inner).doc();
            return Ok(None);
        }
        let entries = match &doc.kind {
            Kind::List(new) => Some(new.len()),
            _ => None,
        };
        if index == 0 {
            return match entries {
                Some(0) => {
                    *doc = plain(inner).doc();
                    Ok(None)
                }
                Some(count) if what == havok::LIST => {
                    let sub = havok::element(&self.types, kind);
                    if sizes[sub] == 0 {
                        return doc.error("Nothing can be added here");
                    }
                    Ok(Some(Change::New(at, kind, sub, count)))
                }
                _ => doc.error("Nothing can be added here, copy a whole entry instead"),
            };
        }
        if matches!(inner, Node::Leaf(d, _) if address(d).is_some()) {
            return Ok(Some(Change::Own(at)));
        }
        let item = self.items[index];
        if let (Node::List(old), Kind::List(new)) = (inner, &doc.kind) {
            if new.is_empty() && !old.is_empty() {
                return Ok(Some(Change::Null(at)));
            }
            if self.done.contains(&index) {
                *doc = plain(inner).doc();
                return Ok(None);
            }
            if is_raw(inner) {
                let bytes: Result<Vec<Vec<u8>>> = new.iter().map(parse_hex).collect();
                let bytes = bytes?.concat();
                let size = sizes[item.kind];
                if bytes.len() == item.count * size {
                    return Ok(None);
                }
                if !bytes.len().is_multiple_of(size) {
                    return doc.error(format!("One entry has {} characters", size * 2));
                }
                return Ok(Some(Change::Raw(index, bytes)));
            }
            if old.len() != new.len() {
                if old.len() != item.count {
                    return doc.error(LENGTH);
                }
                let old: Vec<Doc> = old.iter().map(|n| plain(n).doc()).collect();
                return Ok(Some(Change::Entries(index, sources(&old, new))));
            }
            if new.iter().all(|n| scalar(n).is_none())
                && old.iter().all(|n| matches!(n, Node::Leaf(_, Some(_))))
            {
                return doc.error(LENGTH);
            }
        }
        self.compare(inner, doc, sizes, texts)
    }

    fn apply(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Entries(index, from) => {
                let old = self.items[index];
                let size = self.size(old.kind);
                self.items[index].offset = self.copy(old.offset, size, &from)?;
                self.items[index].count = from.len();
                let gone = old.offset..old.offset + old.count * size;
                for list in self.patches.values_mut() {
                    list.retain(|at| !gone.contains(at));
                }
            }
            Change::Raw(index, bytes) => {
                self.items[index].count = bytes.len() / self.size(self.items[index].kind);
                self.items[index].offset = self.append(&bytes);
                self.done.insert(index);
            }
            Change::Own(at) => {
                let old = Reader::little(&self.buffer).u64(at)? as usize;
                let item = self.items[old];
                let all: Vec<usize> = (0..item.count).collect();
                let offset = self.copy(item.offset, self.size(item.kind), &all)?;
                let new = self.add(Item { offset, ..item }, self.flags[old]);
                self.set(at, new);
            }
            Change::Text(at, kind, text) => {
                let mut bytes = text.into_bytes();
                bytes.push(0);
                let count = bytes.len();
                let char = self.types.iter().position(|t| t.name == "char");
                let Some(char) = char else {
                    return invalid("This file has no texts, so none can be added");
                };
                let offset = self.append(&bytes);
                let item = Item {
                    kind: char,
                    offset,
                    count,
                };
                let new = self.add(item, ARRAY);
                self.link(at, kind, new);
            }
            Change::Null(at) => {
                self.set(at, 0);
                for list in self.patches.values_mut() {
                    list.remove(&(at - DATA));
                }
            }
            Change::Point(at, kind, target) => self.link(at, kind, target),
            Change::New(at, kind, sub, count) => {
                let offset = self.append(&vec![0; count * self.size(sub)]);
                let item = Item {
                    kind: sub,
                    offset,
                    count,
                };
                let new = self.add(item, ARRAY);
                self.link(at, kind, new);
            }
        }
        Ok(())
    }

    fn size(&self, kind: usize) -> usize {
        havok::real(&self.types, kind).size
    }

    fn append(&mut self, bytes: &[u8]) -> usize {
        self.buffer
            .resize(self.buffer.len().next_multiple_of(16), 0);
        let offset = self.buffer.len() - DATA;
        self.buffer.extend(bytes);
        offset
    }

    /// Kopierte Zeiger zeigen erst mal auf das Gleiche.
    fn copy(&mut self, first: usize, size: usize, from: &[usize]) -> Result<usize> {
        let r = Reader::little(&self.buffer);
        let mut bytes = Vec::with_capacity(from.len() * size);
        for i in from {
            bytes.extend(r.slice(DATA + first + i * size, size)?);
        }
        let offset = self.append(&bytes);
        for list in self.patches.values_mut() {
            let mut new = Vec::new();
            for (to, i) in from.iter().enumerate() {
                let start = first + i * size;
                let own = list.range(start..start + size);
                new.extend(own.map(|at| at - start + offset + to * size));
            }
            list.extend(new);
        }
        Ok(offset)
    }

    fn add(&mut self, item: Item, flags: u32) -> usize {
        self.items.push(item);
        self.flags.push(flags);
        self.items.len() - 1
    }

    fn set(&mut self, at: usize, index: usize) {
        self.buffer[at..at + 8].copy_from_slice(&(index as u64).to_le_bytes());
    }

    fn link(&mut self, at: usize, kind: usize, index: usize) {
        self.set(at, index);
        let known = self
            .patches
            .values()
            .any(|list| list.contains(&(at - DATA)));
        if !known {
            let list = self.patches.entry(kind as u32).or_default();
            list.insert(at - DATA);
        }
    }

    fn write(&self, data: &[u8]) -> Result<Vec<u8>> {
        let mut table = Vec::new();
        for (item, flags) in self.items.iter().zip(&self.flags) {
            for word in [
                item.kind as u32 | flags,
                item.offset as u32,
                item.count as u32,
            ] {
                table.extend(word.to_le_bytes());
            }
        }
        let mut patches = Vec::new();
        for (kind, list) in self.patches.iter().filter(|p| !p.1.is_empty()) {
            patches.extend(kind.to_le_bytes());
            for word in std::iter::once(list.len()).chain(list.iter().copied()) {
                patches.extend((word as u32).to_le_bytes());
            }
        }
        let (_, end) = Tag::read(data, START)?;
        let main = havok::parts(data, START + 8, end)?;
        let r = Reader::little(data);
        let head = |from: usize| data[from - 8..from].to_vec();
        let mut index = Vec::new();
        let (from, to) = havok::part(&main, b"INDX")?;
        for (name, from, to) in havok::parts(data, from, to)? {
            let content = match &name {
                b"ITEM" => &table,
                b"PTCH" => &patches,
                _ => &data[from..to].to_vec(),
            };
            index.extend(havok::section(head(from), content));
        }
        // alles dahinter soll weiter auf 16 bytes genau liegen
        let mut content = self.buffer[DATA..].to_vec();
        let (first, last) = havok::part(&main, b"DATA")?;
        let more = (content.len() + index.len()) as i64 - (last - first + to - from) as i64;
        content.resize(content.len() + (-more).rem_euclid(16) as usize, 0);
        let mut inner = Vec::new();
        for (name, from, to) in main {
            let content = match &name {
                b"DATA" => &content,
                b"INDX" => &index,
                _ => &data[from..to].to_vec(),
            };
            inner.extend(havok::section(head(from), content));
        }
        let mut out = data[..START].to_vec();
        out.extend(havok::section(head(START + 8), &inner));
        let more = out.len() - end;
        out.extend(&data[end..]);
        for at in [0x10, 0x14, 0x18] {
            let new = r.offset(at)? + more;
            out[at..at + 4].copy_from_slice(&(new as u32).to_le_bytes());
        }
        Ok(out)
    }
}

/// Einfach nochmal schreiben, ohne was zu ändern. Da muss genau die gleiche Datei rauskommen.
#[doc(hidden)]
pub fn same_again(data: &[u8]) -> Result<Option<Vec<u8>>> {
    if !can_grow(data) {
        return Ok(None);
    }
    let edit = Edit::read(data)?;
    let tag = Tag::read(data, START)?.0;
    // stehen die zeiger wirklich da, wo ich sie erwarte?
    let mut found: BTreeSet<(u32, usize)> = BTreeSet::new();
    havok::markers(&havok::walk(&tag, usize::MAX)?.1, &mut |m| {
        let index = Reader::little(data).u64(m.at).unwrap_or(0);
        if index != 0 && index < tag.items.len() as u64 {
            found.insert((m.kind as u32, m.at - DATA));
            let kind = tag.items[index as usize].kind;
            if m.what == havok::LIST && kind != havok::element(&tag.types, m.kind) {
                found.insert((u32::MAX, m.at));
            }
        }
    });
    for (kind, at) in found {
        if !edit.patches.get(&kind).is_some_and(|l| l.contains(&at)) {
            return invalid(format!("Pointer {at:#x} of type {kind} is unknown"));
        }
    }
    edit.write(data).map(Some)
}
