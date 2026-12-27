//! Physik: Hülle „Phive“ mit Havok-Daten drin. Die Datei beschreibt ihre Typen selbst, deshalb
//! reicht ein Leser für Kollision, Navigation, Szenen und Stoff.
use std::collections::{HashMap, HashSet};

use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

pub fn is_phive(data: &[u8]) -> bool {
    data.starts_with(b"Phive\0")
}

#[derive(Clone, Debug, Default)]
struct Field {
    name: String,
    flags: u64,
    offset: usize,
    kind: usize,
}

#[derive(Clone, Debug, Default)]
struct Type {
    name: String,
    parent: usize,
    format: u64,
    sub: usize,
    size: usize,
    fields: Vec<Field>,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    kind: usize,
    offset: usize,
    count: usize,
}

/// Ein Havok-Block
struct Tag<'a> {
    r: Reader<'a>,
    data: usize,
    types: Vec<Type>,
    items: Vec<Item>,
    /// Zeiger stehen als Nummer drin statt als Abstand
    numbered: bool,
}

struct Packed<'a> {
    data: &'a [u8],
    at: usize,
}

impl Packed<'_> {
    fn next(&mut self) -> Result<u64> {
        let get = |i: usize| self.data.get(i).copied().ok_or(Error::Truncated(i));
        let first = get(self.at)?;
        let (more, mask) = match first {
            0..0x80 => (0, 0x7f),
            0x80..0xc0 => (1, 0x3f),
            0xc0..0xe0 => (2, 0x1f),
            0xe0..0xe8 => (3, 7),
            0xe8..0xf0 => (4, 7),
            0xf0..0xf8 => (5, 7),
            _ => return invalid("Unknown number in the type description"),
        };
        let mut value = u64::from(first & mask);
        for i in 0..more {
            value = value << 8 | u64::from(get(self.at + 1 + i)?);
        }
        self.at += 1 + more;
        Ok(value)
    }

    fn index(&mut self) -> Result<usize> {
        Ok(self.next()? as usize)
    }
}

/// Name, Anfang und Ende vom Inhalt
type Part = ([u8; 4], usize, usize);

fn parts(data: &[u8], start: usize, end: usize) -> Result<Vec<Part>> {
    let r = Reader { data, big: true };
    let (mut at, mut out) = (start, Vec::new());
    while at + 8 <= end {
        let size = r.offset(at)? & 0x3fff_ffff;
        if size < 8 || at + size > end {
            return Err(Error::Truncated(at));
        }
        out.push((r.array(at + 4)?, at + 8, at + size));
        at += size;
    }
    Ok(out)
}

fn part(list: &[Part], name: &[u8; 4]) -> Result<(usize, usize)> {
    match list.iter().find(|p| p.0 == *name) {
        Some(p) => Ok((p.1, p.2)),
        None => invalid(format!(
            "Section {} is missing",
            String::from_utf8_lossy(name)
        )),
    }
}

fn types(data: &[u8], list: &[Part]) -> Result<Vec<Type>> {
    let area = |name| part(list, name).map(|(a, b)| &data[a..b]);
    let split = |bytes: &[u8]| -> Vec<String> {
        let parts = bytes.split(|b| *b == 0);
        parts.map(|s| String::from_utf8_lossy(s).into()).collect()
    };
    let (names, fields) = (split(area(b"TST1")?), split(area(b"FST1")?));
    let lookup = |list: &[String], i: usize| list.get(i).cloned().ok_or(Error::Truncated(i));
    let mut p = Packed {
        data: area(b"TNA1")?,
        at: 0,
    };
    let count = p.index()?;
    let mut out = vec![Type::default()];
    for _ in 1..count.min(p.data.len()) {
        let name = lookup(&names, p.index()?)?;
        for _ in 0..p.next()? {
            p.next()?;
            p.next()?;
        }
        out.push(Type {
            name,
            ..Type::default()
        });
    }
    let mut p = Packed {
        data: area(b"TBDY")?,
        at: 0,
    };
    let count = out.len();
    let known = |i: usize| {
        if i < count {
            Ok(i)
        } else {
            Err(Error::Truncated(i))
        }
    };
    while p.at < p.data.len() {
        let index = known(p.index()?)?;
        if index == 0 {
            continue;
        }
        let mut new = Type {
            name: out[index].name.clone(),
            ..Type::default()
        };
        new.parent = known(p.index()?)?;
        let flags = p.next()?;
        if flags & 1 != 0 {
            new.format = p.next()?;
        }
        if flags & 2 != 0 {
            new.sub = known(p.index()?)?;
        }
        if flags & 4 != 0 {
            p.next()?;
        }
        if flags & 8 != 0 {
            new.size = p.index()?;
            p.next()?;
        }
        if flags & 0x10 != 0 {
            p.next()?;
        }
        if flags & 0x20 != 0 {
            for _ in 0..p.next()? & 0xffff {
                let name = lookup(&fields, p.index()?)?;
                let flags = p.next()?;
                if flags & 0x80 != 0 {
                    p.next()?;
                }
                let offset = p.index()?;
                let kind = known(p.index()?)?;
                new.fields.push(Field {
                    name,
                    flags,
                    offset,
                    kind,
                });
            }
        }
        if flags & 0x40 != 0 {
            for _ in 0..p.next()? {
                p.next()?;
                p.next()?;
            }
        }
        if flags & 0x80 != 0 {
            p.next()?;
        }
        out[index] = new;
    }
    Ok(out)
}

impl<'a> Tag<'a> {
    /// Gibt auch das Ende vom Block zurück.
    fn read(data: &'a [u8], at: usize) -> Result<(Self, usize)> {
        let size = Reader { data, big: true }.offset(at)? & 0x3fff_ffff;
        let end = at + size;
        if size < 8 || end > data.len() || data[at + 4..at + 8] != *b"TAG0" {
            return Err(Error::Truncated(at));
        }
        let main = parts(data, at + 8, end)?;
        let (from, to) = part(&main, b"TYPE")?;
        let types = types(data, &parts(data, from, to)?)?;
        let (from, to) = part(&main, b"INDX")?;
        let index = parts(data, from, to)?;
        let (from, to) = part(&index, b"ITEM")?;
        let r = Reader::little(data);
        let mut items = Vec::new();
        for at in (from..to.saturating_sub(11)).step_by(12) {
            let kind = r.offset(at)? & 0xff_ffff;
            if kind >= types.len() {
                return Err(Error::Truncated(at));
            }
            items.push(Item {
                kind,
                offset: r.offset(at + 4)?,
                count: r.offset(at + 8)?,
            });
        }
        let tag = Self {
            r,
            data: part(&main, b"DATA")?.0,
            types,
            items,
            numbered: index.iter().any(|p| p.0 == *b"PTCH"),
        };
        Ok((tag, end))
    }

    /// Viele Typen sind nur andere Namen für einen echten.
    fn real(&self, mut kind: usize) -> &Type {
        for _ in 0..32 {
            let t = &self.types[kind];
            if t.format != 0 || t.parent == 0 {
                break;
            }
            kind = t.parent;
        }
        &self.types[kind]
    }
}

/// So viel passt noch vernünftig in einen Text.
const LIMIT: usize = 150_000;

struct Walk<'a, 'b> {
    tag: &'b Tag<'a>,
    seen: HashSet<usize>,
    left: usize,
    depth: usize,
}

impl Walk<'_, '_> {
    /// Zahlenkolonnen und einfache Strukturen, da steckt kein Zeiger drin
    fn is_plain(&self, kind: usize, depth: usize) -> bool {
        let t = self.tag.real(kind);
        if depth > 20 {
            return false;
        }
        match t.format & 0x1f {
            2 | 4 | 5 => true,
            8 if t.format & 0x20 != 0 => self.is_plain(t.sub, depth + 1),
            7 => {
                (t.parent == 0 || self.is_plain(t.parent, depth + 1))
                    && t.fields.iter().all(|f| self.is_plain(f.kind, depth + 1))
            }
            _ => false,
        }
    }

    fn list(&mut self, kind: usize, at: usize, count: usize) -> Result<Node> {
        let size = self.tag.real(kind).size;
        let len = count.saturating_mul(size);
        if size == 0 {
            return Ok(Node::fixed(format!("({count} entries)")));
        }
        let bytes = self.tag.r.slice(at, len)?;
        let small = self.tag.real(kind).format & 0x1f != 7;
        if self.is_plain(kind, 0) && (count > 256 || small && count > 32) {
            let line = (64 / size).max(1) * size;
            let lines = len.div_ceil(line);
            if lines > self.left {
                return Ok(Node::fixed(format!("({len} bytes)")));
            }
            self.left -= lines;
            let lines = bytes.chunks(line).enumerate();
            return Ok(Node::List(
                lines.map(|(i, b)| Node::hex(at + i * line, b)).collect(),
            ));
        }
        let mut out = Vec::new();
        for i in 0..count {
            if self.left == 0 {
                out.push(Node::fixed(format!("({} more entries)", count - i)));
                break;
            }
            out.push(self.value(kind, at + i * size)?);
        }
        Ok(Node::List(out))
    }

    fn target(&mut self, declared: usize, at: usize, view: bool) -> Result<Node> {
        let r = self.tag.r;
        let (place, count, kind) = if self.tag.numbered {
            let index = r.u64(at)? as usize;
            let Some(item) = self.tag.items.get(index).filter(|_| index != 0) else {
                return Ok(Node::fixed("none"));
            };
            (self.tag.data + item.offset, item.count, item.kind)
        } else {
            let (offset, count) = if view {
                (i64::from(r.u32(at)? as i32), r.offset(at + 4)?)
            } else {
                (r.u64(at)? as i64, 1)
            };
            if offset == 0 {
                return Ok(Node::fixed("none"));
            }
            let place = at.checked_add_signed(offset as isize);
            (place.ok_or(Error::Truncated(at))?, count, declared)
        };
        self.follow(place, count, kind)
    }

    fn follow(&mut self, place: usize, count: usize, kind: usize) -> Result<Node> {
        if count == 0 {
            return Ok(Node::List(Vec::new()));
        }
        if !self.seen.insert(place) {
            return Ok(Node::fixed(format!("(see {place:#x})")));
        }
        self.list(kind, place, count)
    }

    fn value(&mut self, kind: usize, at: usize) -> Result<Node> {
        self.left = self.left.saturating_sub(1);
        if self.depth > 60 {
            return invalid("The physics data refers to itself");
        }
        self.depth += 1;
        let node = self.content(kind, at);
        self.depth -= 1;
        node
    }

    fn content(&mut self, kind: usize, at: usize) -> Result<Node> {
        let r = self.tag.r;
        let t = self.tag.real(kind).clone();
        Ok(match t.format & 0x1f {
            2 => Node::byte_bool(at, r.u8(at)?),
            3 => {
                let index = r.u64(at)? as usize;
                match self.tag.items.get(index).filter(|_| index != 0) {
                    Some(item) => Node::fit(self.tag.data + item.offset, item.count, r)?,
                    None => Node::fixed("none"),
                }
            }
            4 => Node::int(at, t.size, t.format & 0x200 != 0, r)?,
            5 if t.size == 2 => Node::half(at, r.u16(at)?),
            5 => Node::f32(at, r.u32(at)?),
            6 => match self.target(t.sub, at, false)? {
                Node::List(mut one) if one.len() == 1 => one.remove(0),
                other => other,
            },
            7 => {
                let mut out = Fields::default();
                self.fields(&t, at, &mut out)?;
                match out.done() {
                    // leere strukturen kann der text nicht
                    node if node.is_empty() => Node::fixed("none"),
                    node => node,
                }
            }
            8 if t.format & 0x20 != 0 => self.list(t.sub, at, (t.format >> 8) as usize)?,
            8 if self.tag.numbered => self.target(t.sub, at, false)?,
            8 if t.size == 8 => self.target(t.sub, at, true)?,
            8 => {
                let sub = if t.sub == 0 {
                    self.tag.real(t.parent).sub
                } else {
                    t.sub
                };
                let place = at.checked_add_signed(r.u64(at)? as isize);
                let place = place.ok_or(Error::Truncated(at))?;
                self.follow(place, r.offset(at + 8)?, sub)?
            }
            _ => Node::fixed(format!("({})", t.name)),
        })
    }

    fn fields(&mut self, t: &Type, at: usize, out: &mut Fields) -> Result<()> {
        if self.depth > 60 {
            return invalid("The physics data refers to itself");
        }
        if t.parent != 0 {
            let parent = self.tag.real(t.parent).clone();
            self.depth += 1;
            let result = self.fields(&parent, at, out);
            self.depth -= 1;
            result?;
        }
        for field in &t.fields {
            // das wird nur im spiel selbst benutzt
            if field.flags & 1 == 0 {
                out.add(
                    field.name.clone(),
                    self.value(field.kind, at + field.offset)?,
                );
            }
        }
        Ok(())
    }
}

fn blocks(data: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    for at in memchr::memmem::find_iter(data, b"TAG0") {
        let Some(at) = at.checked_sub(4) else {
            continue;
        };
        let size = Reader { data, big: true }.offset(at).unwrap_or(0) & 0x3fff_ffff;
        if size > 24 && data.get(at + 12..at + 16) == Some(b"SDKV") && at + size <= data.len() {
            out.push(at);
        }
    }
    out
}

pub fn read(data: &[u8]) -> Result<Node> {
    let mut out = Vec::new();
    let mut left = LIMIT;
    let blocks = blocks(data);
    for at in &blocks {
        let (tag, _) = Tag::read(data, *at)?;
        let Some(first) = tag.items.get(1).copied() else {
            continue;
        };
        let mut walk = Walk {
            tag: &tag,
            seen: HashSet::new(),
            left,
            depth: 0,
        };
        let node = walk.follow(tag.data + first.offset, first.count, first.kind)?;
        left = walk.left;
        let node = match node {
            Node::List(mut one) if one.len() == 1 => one.remove(0),
            other => other,
        };
        let mut one = Fields::default();
        one.add("Type", Node::name(&tag.types[first.kind].name));
        one.add("Content", node);
        out.push(one.done());
    }
    let mut all = Fields::default();
    if let Ok(outer) = Outer::read(data) {
        let r = Reader::little(data);
        let mut materials = Vec::new();
        for i in 0..outer.materials.len() {
            let (at, mask) = (outer.first + i * 16, outer.second + i * 8);
            let mut one = Fields::default();
            one.add("Material", Node::u32(at, r.u32(at)?));
            one.add("SubMaterial", Node::u32(at + 4, r.u32(at + 4)?));
            one.add("Flags", Node::hex(at + 8, r.slice(at + 8, 8)?));
            one.add("CollidesWith", Node::hex(mask, r.slice(mask, 8)?));
            materials.push(one.done());
        }
        all.add("Materials", Node::List(materials));
    }
    all.add("Blocks", Node::List(out));
    Ok(all.done())
}

/// Material, Untermaterial, Eigenschaften und womit es zusammenstößt
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    pub id: u32,
    pub sub: u32,
    pub flags: u64,
    pub mask: u64,
}

struct Outer {
    first: usize,
    second: usize,
    materials: Vec<Material>,
}

impl Outer {
    /// Nur bei Kollisionsdateien (`.bphsh`)
    fn read(data: &[u8]) -> Result<Self> {
        let r = Reader::little(data);
        if !is_phive(data) || r.u16(6)? != 1 || r.u8(10)? != 0 {
            return invalid("This is not a collision file");
        }
        let (first, second) = (r.offset(0x10)?, r.offset(0x14)?);
        let count = r.offset(0x20)? / 16;
        r.slice(first, count * 16)?;
        r.slice(second, count * 8)?;
        let materials = (0..count).map(|i| {
            Ok(Material {
                id: r.u32(first + i * 16)?,
                sub: r.u32(first + i * 16 + 4)?,
                flags: r.u64(first + i * 16 + 8)?,
                mask: r.u64(second + i * 8)?,
            })
        });
        let materials = materials.collect::<Result<_>>()?;
        Ok(Self {
            first,
            second,
            materials,
        })
    }
}

/// Netz, mit dem Sachen zusammenstoßen
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collision {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Materialnummer pro Dreieck
    pub surface: Vec<u16>,
    pub materials: Vec<Material>,
}

/// So steht das Netz in der Datei.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    head: Vec<u8>,
    tags: Vec<(u32, u32)>,
    nodes: Vec<[u8; 128]>,
    sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    bvh: Vec<[u8; 28]>,
    primitives: Vec<[u8; 4]>,
    vertices: Vec<u8>,
    interior: Vec<u8>,
    offset: [i32; 3],
    scale: [f32; 3],
    shift: [i16; 3],
}

/// Punkte liegen auf einem Raster von 1/512 Metern.
const GRID: f32 = 512.0;
const HEAD: usize = 0xa0;
/// Steht als Versatz da, wenn die Punkte normale Kommazahlen sind.
const FREE: i32 = i32::MAX;

fn view(r: &Reader<'_>, at: usize, size: usize) -> Result<(usize, usize)> {
    let start = at.checked_add_signed(r.u32(at)? as i32 as isize);
    let start = start.ok_or(Error::Truncated(at))?;
    let count = r.offset(at + 4)?;
    r.slice(start, count.saturating_mul(size))?;
    Ok((start, count))
}

impl Shape {
    fn read(tag: &Tag<'_>) -> Result<Self> {
        let r = tag.r;
        let Some(item) = tag.items.get(1) else {
            return invalid("The file is empty");
        };
        if tag.numbered || tag.types[item.kind].name != "hknpMeshShape" {
            return invalid("This physics file contains no simple collision mesh");
        }
        let at = tag.data + item.offset;
        let head = r.slice(at, HEAD)?.to_vec();
        if r.u32(at + 80)? != GRID.to_bits() {
            return invalid("This collision mesh uses an unknown grid");
        }
        let (tags, count) = view(&r, at + 112, 8)?;
        let tags = (0..count).map(|i| Ok((r.u32(tags + i * 8)?, r.u32(tags + i * 8 + 4)?)));
        let first = at + 120;
        let first = first.checked_add_signed(r.u64(first)? as isize);
        let first = first.ok_or(Error::Truncated(at))?;
        let nodes = (0..r.offset(at + 128)?).map(|i| r.array(first.saturating_add(i * 128)));
        let (first, count) = view(&r, at + 144, 64)?;
        let sections = (0..count).map(|i| {
            let at = first + i * 64;
            let (bvh, bvhs) = view(&r, at, 28)?;
            let (primitives, count) = view(&r, at + 8, 4)?;
            let (vertices, len) = view(&r, at + 16, 1)?;
            let (interior, bits) = view(&r, at + 24, 1)?;
            let word = |i: usize| r.u32(at + 32 + i * 4);
            let short = |i: usize| Ok::<_, Error>(r.u16(at + 56 + i * 2)? as i16);
            Ok(Section {
                bvh: (0..bvhs)
                    .map(|i| r.array(bvh + i * 28))
                    .collect::<Result<_>>()?,
                primitives: (0..count)
                    .map(|i| r.array(primitives + i * 4))
                    .collect::<Result<_>>()?,
                vertices: r.slice(vertices, len)?.to_vec(),
                interior: r.slice(interior, bits)?.to_vec(),
                offset: [word(0)? as i32, word(1)? as i32, word(2)? as i32],
                scale: [word(3)?, word(4)?, word(5)?].map(f32::from_bits),
                shift: [short(0)?, short(1)?, short(2)?],
            })
        });
        Ok(Self {
            head,
            tags: tags.collect::<Result<_>>()?,
            nodes: nodes.collect::<Result<_>>()?,
            sections: sections.collect::<Result<_>>()?,
        })
    }

    /// Daten und dazu die Liste (Typname, Anfang, Anzahl)
    fn write(&self) -> (Vec<u8>, Vec<(&'static str, usize, usize)>) {
        fn pad(out: &mut Vec<u8>) {
            out.resize(out.len().next_multiple_of(16), 0);
        }
        fn link(out: &mut [u8], at: usize, to: usize, count: usize) {
            out[at..at + 4].copy_from_slice(&((to - at) as u32).to_le_bytes());
            out[at + 4..at + 8].copy_from_slice(&(count as u32).to_le_bytes());
        }
        let mut out = self.head.clone();
        let mut items = vec![("hknpMeshShape", 0, 1)];
        items.push((
            "hknpMeshShape::ShapeTagTableEntry",
            out.len(),
            self.tags.len(),
        ));
        let to = out.len();
        link(&mut out, 112, to, self.tags.len());
        for (key, tag) in &self.tags {
            out.extend(key.to_le_bytes());
            out.extend(tag.to_le_bytes());
        }
        pad(&mut out);
        items.push(("hkcdSimdTree::Node", out.len(), self.nodes.len()));
        let to = (out.len() - 120) as u64;
        out[120..128].copy_from_slice(&to.to_le_bytes());
        out[128..132].copy_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        self.nodes.iter().for_each(|n| out.extend(n));
        let first = out.len();
        items.push(("hknpMeshShape::GeometrySection", first, self.sections.len()));
        link(&mut out, 144, first, self.sections.len());
        out.resize(first + self.sections.len() * 64, 0);
        const AREAS: [&str; 4] = [
            "hknpAabb8TreeNode",
            "hknpMeshShape::GeometrySection::Primitive",
            "hkUint8",
            "hkUint8",
        ];
        for (k, name) in AREAS.into_iter().enumerate() {
            for (i, section) in self.sections.iter().enumerate() {
                let (count, bytes) = match k {
                    0 => (section.bvh.len(), section.bvh.concat()),
                    1 => (section.primitives.len(), section.primitives.concat()),
                    2 => (section.vertices.len(), section.vertices.clone()),
                    _ => (section.interior.len(), section.interior.clone()),
                };
                pad(&mut out);
                let to = out.len();
                items.push((name, to, count));
                link(&mut out, first + i * 64 + k * 8, to, count);
                out.extend(bytes);
            }
        }
        for (i, section) in self.sections.iter().enumerate() {
            let at = first + i * 64;
            let words = section.offset.iter().map(|v| *v as u32);
            let words = words.chain(section.scale.iter().map(|v| v.to_bits()));
            let words = words.flat_map(u32::to_le_bytes);
            let words = words.chain(section.shift.iter().flat_map(|v| v.to_le_bytes()));
            for (k, byte) in words.enumerate() {
                out[at + 32 + k] = byte;
            }
        }
        pad(&mut out);
        (out, items)
    }

    fn mesh(&self) -> Result<Collision> {
        let mut out = Collision::default();
        for (number, section) in self.sections.iter().enumerate() {
            let first = out.vertices.len() as u32;
            if section.offset[0] == FREE {
                for v in section.vertices.as_chunks::<12>().0 {
                    let (parts, _) = v.as_chunks::<4>();
                    out.vertices
                        .push([0, 1, 2].map(|i| f32::from_le_bytes(parts[i])));
                }
            }
            let packed: &[u8] = match section.offset[0] {
                FREE => &[],
                _ => &section.vertices,
            };
            for v in packed.as_chunks::<6>().0 {
                let part = |i: usize| {
                    let v = i32::from(u16::from_le_bytes([v[i * 2], v[i * 2 + 1]]));
                    v.wrapping_add(section.offset[i]) as f32 / GRID
                };
                out.vertices.push([part(0), part(1), part(2)]);
            }
            for (i, [a, b, c, d]) in section.primitives.iter().enumerate() {
                let key = (number << 9 | i << 1) as u32;
                let tag = self.tags.iter().rev().find(|t| t.0 <= key);
                let tag = tag.map_or(0, |t| t.1 as u16);
                let point = |v: &u8| first + u32::from(*v);
                let mut add = |t: [&u8; 3]| -> Result<()> {
                    let t = t.map(point);
                    if t.iter().any(|v| *v as usize >= out.vertices.len()) {
                        return invalid("The collision mesh is broken");
                    }
                    out.triangles.push(t);
                    out.surface.push(tag);
                    Ok(())
                };
                add([a, b, c])?;
                if c != d {
                    add([a, c, d])?;
                }
            }
        }
        Ok(out)
    }
}

pub fn collision(data: &[u8]) -> Result<Collision> {
    let outer = Outer::read(data)?;
    let mut mesh = Shape::read(&Tag::read(data, 0x30)?.0)?.mesh()?;
    mesh.materials = outer.materials;
    Ok(mesh)
}

/// Alle Netze einer Datei für die Vorschau, auch aus Szenen
pub fn meshes(data: &[u8]) -> Vec<Collision> {
    let tags = blocks(data).into_iter();
    let tags = tags.filter_map(|at| Tag::read(data, at).ok());
    tags.filter_map(|(tag, _)| Shape::read(&tag).ok()?.mesh().ok())
        .collect()
}

/// Verschiebt die Höhe der Punkte, Dreiecke bleiben gleich. `None` heißt, nichts hat sich bewegt.
/// `wanted` sucht aus, um welche Netze es geht.
pub fn bend(
    data: &[u8],
    wanted: impl Fn(&Collision) -> bool,
    height: impl Fn([f32; 3]) -> f32,
) -> Result<Option<Vec<u8>>> {
    let mut out = data.to_vec();
    let mut moved = false;
    for at in blocks(data) {
        let Ok((tag, _)) = Tag::read(data, at) else {
            continue;
        };
        let Ok(mut shape) = Shape::read(&tag) else {
            continue;
        };
        if !shape.mesh().is_ok_and(|mesh| wanted(&mesh)) {
            continue;
        }
        let mut touched = Vec::new();
        for section in &mut shape.sections {
            touched.push(section.bend(&height)?);
        }
        if !touched.contains(&true) {
            continue;
        }
        shape.lift(&touched)?;
        let (content, _) = shape.write();
        let old = Shape::read(&tag)?.write().0;
        let place = tag.data + tag.items[1].offset;
        // gleich viele punkte, also passt alles wieder an die gleiche stelle
        if content.len() != old.len() || data.get(place..place + old.len()) != Some(&old) {
            return invalid("The collision mesh has an unknown layout");
        }
        out[place..place + content.len()].copy_from_slice(&content);
        moved = true;
    }
    Ok(moved.then_some(out))
}

impl Section {
    fn heights(&self) -> Vec<f32> {
        if self.offset[0] == FREE {
            let points = self.vertices.as_chunks::<12>().0.iter();
            return points
                .map(|v| f32::from_le_bytes([v[4], v[5], v[6], v[7]]))
                .collect();
        }
        let points = self.vertices.as_chunks::<6>().0.iter();
        points
            .map(|v| {
                let v = i32::from(u16::from_le_bytes([v[2], v[3]]));
                v.wrapping_add(self.offset[1]) as f32 / GRID
            })
            .collect()
    }

    fn bend(&mut self, height: &impl Fn([f32; 3]) -> f32) -> Result<bool> {
        let old = self.heights();
        let free = self.offset[0] == FREE;
        let mut new = Vec::new();
        for (i, y) in old.iter().enumerate() {
            let place = |axis: usize| {
                if free {
                    let at = i * 12 + axis * 4;
                    let v = &self.vertices[at..at + 4];
                    return f32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                }
                let at = i * 6 + axis * 2;
                let v = u16::from_le_bytes([self.vertices[at], self.vertices[at + 1]]);
                i32::from(v).wrapping_add(self.offset[axis]) as f32 / GRID
            };
            let y = height([place(0), *y, place(2)]);
            new.push(if free { y } else { (y * GRID).round() / GRID });
        }
        if new == old {
            return Ok(false);
        }
        if free {
            for (i, y) in new.iter().enumerate() {
                self.vertices[i * 12 + 4..i * 12 + 8].copy_from_slice(&y.to_le_bytes());
            }
        } else {
            let grid: Vec<i32> = new.iter().map(|y| (y * GRID).round() as i32).collect();
            let low = grid.iter().copied().min().unwrap_or(0);
            self.offset[1] = low;
            for (i, y) in grid.iter().enumerate() {
                let Ok(y) = u16::try_from(y - low) else {
                    return invalid("The ground would get too steep here, at most 128 meters work");
                };
                self.vertices[i * 6 + 2..i * 6 + 4].copy_from_slice(&y.to_le_bytes());
            }
        }
        let low = new.iter().copied().fold(f32::MAX, f32::min);
        let high = new.iter().copied().fold(f32::MIN, f32::max);
        let room = low.abs().max(high.abs()) / 32_000.0;
        self.scale[1] = ((high - low) / 250.0).max(room).max(1.0 / GRID);
        self.shift[1] = ((low / self.scale[1]).floor() - 1.0) as i16;
        if !self.bvh.is_empty() {
            self.lift(0, &new, 0)?;
        }
        Ok(true)
    }

    /// Rechnet die Kästchen neu aus, aber nur nach oben und unten.
    fn lift(&mut self, index: usize, heights: &[f32], depth: usize) -> Result<(f32, f32)> {
        let broken = || Error::Invalid("The collision mesh is broken".into());
        let mut node = *self.bvh.get(index).ok_or_else(broken)?;
        if depth > 64 {
            return Err(broken());
        }
        let leaf = node[26] > node[27];
        let mut all = (f32::MAX, f32::MIN);
        for i in 0..4 {
            // leere plätze haben unten mehr als oben
            if (0..3).any(|axis| node[axis * 8 + i] > node[axis * 8 + 4 + i]) {
                continue;
            }
            let child = usize::from(node[24 + i]);
            let (low, high) = if leaf {
                let face = self.primitives.get(child).ok_or_else(broken)?;
                let mut range = (f32::MAX, f32::MIN);
                for v in face {
                    let y = *heights.get(usize::from(*v)).ok_or_else(broken)?;
                    range = (range.0.min(y), range.1.max(y));
                }
                range
            } else {
                self.lift(child, heights, depth + 1)?
            };
            let place = |v: f32| v / self.scale[1] - f32::from(self.shift[1]);
            node[8 + i] = (place(low) - 0.01).floor() as u8;
            node[12 + i] = (place(high) + 0.01).ceil() as u8;
            all = (all.0.min(low), all.1.max(high));
        }
        self.bvh[index] = node;
        Ok(all)
    }
}

impl Shape {
    /// Das Gleiche für den oberen Baum
    fn lift(&mut self, touched: &[bool]) -> Result<()> {
        let ranges: Vec<(f32, f32)> = self
            .sections
            .iter()
            .map(|s| {
                let heights = s.heights();
                let low = heights.iter().copied().fold(f32::MAX, f32::min);
                (low, heights.iter().copied().fold(f32::MIN, f32::max))
            })
            .collect();
        // kinder stehen immer hinter ihren eltern, also von hinten
        for index in (0..self.nodes.len()).rev() {
            let mut node = self.nodes[index];
            let word = |node: &[u8; 128], at: usize| {
                u32::from_le_bytes([node[at], node[at + 1], node[at + 2], node[at + 3]])
            };
            for i in 0..4 {
                let real = |at: usize| f32::from_bits(word(&node, at));
                if real(i * 4) > real(16 + i * 4) {
                    continue;
                }
                let child = word(&node, 96 + i * 4) as usize;
                let range = if node[112] != 0 {
                    match (touched.get(child), ranges.get(child)) {
                        (Some(true), Some(range)) => *range,
                        (Some(false), _) => continue,
                        _ => return invalid("The collision mesh is broken"),
                    }
                } else {
                    if child <= index || child >= self.nodes.len() {
                        return invalid("The collision mesh has an unknown layout");
                    }
                    let inner = &self.nodes[child];
                    let mut all = (f32::MAX, f32::MIN);
                    for k in 0..4 {
                        let real = |at: usize| f32::from_bits(word(inner, at));
                        if real(k * 4) <= real(16 + k * 4) {
                            all.0 = all.0.min(real(32 + k * 4));
                            all.1 = all.1.max(real(48 + k * 4));
                        }
                    }
                    all
                };
                node[32 + i * 4..36 + i * 4].copy_from_slice(&range.0.to_le_bytes());
                node[48 + i * 4..52 + i * 4].copy_from_slice(&range.1.to_le_bytes());
            }
            self.nodes[index] = node;
        }
        Ok(())
    }
}

struct Face {
    /// Rasterpunkte
    points: [[i32; 3]; 3],
    tag: u16,
}

impl Face {
    fn low(&self, axis: usize) -> i32 {
        self.points.iter().map(|p| p[axis]).min().unwrap_or(0)
    }

    fn high(&self, axis: usize) -> i32 {
        self.points.iter().map(|p| p[axis]).max().unwrap_or(0)
    }

    fn middle(&self, axis: usize) -> i64 {
        i64::from(self.low(axis)) + i64::from(self.high(axis))
    }
}

type Range = ([i32; 3], [i32; 3]);

fn bounds(faces: &[Face]) -> Range {
    let low = [0, 1, 2].map(|a| faces.iter().map(|f| f.low(a)).min().unwrap_or(0));
    let high = [0, 1, 2].map(|a| faces.iter().map(|f| f.high(a)).max().unwrap_or(0));
    (low, high)
}

/// In der Mitte der längsten Achse teilen
fn halve(faces: &mut [Face]) -> (&mut [Face], &mut [Face]) {
    let (low, high) = bounds(faces);
    let axis = (0..3).max_by_key(|a| i64::from(high[*a]) - i64::from(low[*a]));
    let axis = axis.unwrap_or(0);
    let middle = faces.len() / 2;
    faces.select_nth_unstable_by_key(middle, |f| f.middle(axis));
    faces.split_at_mut(middle)
}

fn split(
    faces: &mut [Face],
    out: &mut Vec<Section>,
    tags: &mut Vec<u16>,
    boxes: &mut Vec<Range>,
) -> Result<()> {
    let (low, high) = bounds(faces);
    let wide = (0..3).any(|a| i64::from(high[a]) - i64::from(low[a]) > 65_000);
    let points: HashSet<[i32; 3]> = faces.iter().flat_map(|f| f.points).collect();
    if faces.len() > 200 || points.len() > 255 || wide && faces.len() > 4 {
        let (a, b) = halve(faces);
        split(a, out, tags, boxes)?;
        return split(b, out, tags, boxes);
    }
    // das kästchenraster braucht rundherum etwas luft
    let mut scale = [0.0; 3];
    let mut shift = [0; 3];
    for axis in 0..3 {
        let (a, b) = (low[axis] as f32 / GRID, high[axis] as f32 / GRID);
        let room = a.abs().max(b.abs()) / 32_000.0;
        scale[axis] = ((b - a) / 250.0).max(room).max(1.0 / GRID);
        shift[axis] = ((a / scale[axis]).floor() - 1.0) as i16;
    }
    let mut section = Section {
        bvh: Vec::new(),
        primitives: Vec::new(),
        vertices: Vec::new(),
        interior: vec![0; (faces.len() * 2).div_ceil(8)],
        offset: if wide { [FREE; 3] } else { low },
        scale,
        shift,
    };
    tree(faces, 0, &mut section);
    let mut known: HashMap<[i32; 3], u8> = HashMap::new();
    for face in &*faces {
        let [a, b, c] = face.points.map(|p| {
            *known.entry(p).or_insert_with(|| {
                let number = section.vertices.len() / if wide { 12 } else { 6 };
                for axis in 0..3 {
                    if wide {
                        let v = p[axis] as f32 / GRID;
                        section.vertices.extend(v.to_le_bytes());
                    } else {
                        let v = (p[axis] - low[axis]) as u16;
                        section.vertices.extend(v.to_le_bytes());
                    }
                }
                number as u8
            })
        });
        section.primitives.push([a, b, c, c]);
        tags.push(face.tag);
    }
    if !wide {
        section.vertices.extend([0, 0]);
    }
    out.push(section);
    boxes.push((low, high));
    Ok(())
}

/// Baum aus Viererkästchen. In Blättern ist die dritte Nummer größer als die vierte.
fn tree(faces: &mut [Face], first: usize, section: &mut Section) -> usize {
    let index = section.bvh.len();
    section.bvh.push([0; 28]);
    let mut children: [Option<(Range, u8)>; 4] = [None; 4];
    if faces.len() <= 4 {
        for (i, face) in faces.iter().enumerate() {
            let range = bounds(std::slice::from_ref(face));
            children[i] = Some((range, (first + i) as u8));
        }
    } else {
        let mut at = first;
        let (a, b) = halve(faces);
        let ((a, b), (c, d)) = (halve(a), halve(b));
        for (i, group) in [a, b, c, d].into_iter().enumerate() {
            let len = group.len();
            if len > 0 {
                let range = bounds(group);
                children[i] = Some((range, tree(group, at, section) as u8));
            }
            at += len;
        }
    }
    let leaf = faces.len() <= 4;
    let mut node = [0; 28];
    for (i, child) in children.iter().enumerate() {
        for axis in 0..3 {
            let (low, high) = match child {
                Some((range, _)) => {
                    let place = |v: i32| {
                        let v = v as f32 / GRID / section.scale[axis];
                        v - f32::from(section.shift[axis])
                    };
                    let low = (place(range.0[axis]) - 0.01).floor();
                    (low as u8, (place(range.1[axis]) + 0.01).ceil() as u8)
                }
                None => (255, 0),
            };
            node[axis * 8 + i] = low;
            node[axis * 8 + 4 + i] = high;
        }
        node[24 + i] = child.map_or(0, |c| c.1);
    }
    if leaf && node[26] <= node[27] {
        if children[3].is_some() {
            // drei und vier tauschen, dann stimmt die reihenfolge
            for k in 0..7 {
                node.swap(k * 4 + 2, k * 4 + 3);
            }
        } else {
            node[26] = node[26].max(1);
        }
    }
    section.bvh[index] = node;
    index
}

/// Oberer Baum über alle Abschnitte, mit normalen Zahlen
fn top(ranges: &[Range]) -> Vec<[u8; 128]> {
    const FAR: f32 = f32::from_bits(0x7f7f_ffee);
    fn node(children: &[(Range, u32)], leaf: bool) -> [u8; 128] {
        let mut out = [0; 128];
        for i in 0..4 {
            for axis in 0..3 {
                let (low, high) = match children.get(i) {
                    Some(((a, b), _)) => (a[axis] as f32 / GRID, b[axis] as f32 / GRID),
                    None => (FAR, -FAR),
                };
                let at = axis * 32 + i * 4;
                out[at..at + 4].copy_from_slice(&low.to_le_bytes());
                out[at + 16..at + 20].copy_from_slice(&high.to_le_bytes());
            }
            let empty = if leaf { u32::MAX } else { 0 };
            let to = children.get(i).map_or(empty, |c| c.1);
            out[96 + i * 4..100 + i * 4].copy_from_slice(&to.to_le_bytes());
        }
        out[112] = leaf.into();
        out
    }
    fn join(ranges: &[Range]) -> Range {
        let mut all = ranges[0];
        for (low, high) in ranges {
            for axis in 0..3 {
                all.0[axis] = all.0[axis].min(low[axis]);
                all.1[axis] = all.1[axis].max(high[axis]);
            }
        }
        all
    }
    fn build(ranges: &[Range], first: usize, out: &mut Vec<[u8; 128]>) -> u32 {
        let index = out.len();
        out.push([0; 128]);
        let leaf = ranges.len() <= 4;
        let mut children = Vec::new();
        for (i, part) in ranges
            .chunks(if leaf { 1 } else { ranges.len().div_ceil(4) })
            .enumerate()
        {
            let at = first + i * if leaf { 1 } else { ranges.len().div_ceil(4) };
            let to = if leaf {
                at as u32
            } else {
                build(part, at, out)
            };
            children.push((join(part), to));
        }
        out[index] = node(&children, leaf);
        index as u32
    }
    let mut out = vec![node(&[], false)];
    build(ranges, 0, &mut out);
    out
}

/// Tauscht das Netz in einer Kollisionsdatei aus. Alles andere kommt aus der alten Datei.
pub fn with_collision(data: &[u8], mesh: &Collision) -> Result<Vec<u8>> {
    let (tag, end) = Tag::read(data, 0x30)?;
    let old = Shape::read(&tag)?;
    let mut faces = Vec::new();
    for (i, triangle) in mesh.triangles.iter().enumerate() {
        let mut points = [[0; 3]; 3];
        for (to, v) in points.iter_mut().zip(triangle) {
            let Some(v) = mesh.vertices.get(*v as usize) else {
                return invalid("The mesh is broken");
            };
            if v.iter().any(|x| !x.is_finite() || x.abs() > 100_000.0) {
                return invalid("The mesh is too far away from the origin");
            }
            *to = v.map(|x| (x * GRID).round() as i32);
        }
        // zu nichts zusammengefallene dreiecke bringen nix
        if points[0] != points[1] && points[1] != points[2] && points[0] != points[2] {
            let tag = mesh.surface.get(i).copied().unwrap_or(0);
            faces.push(Face { points, tag });
        }
    }
    if faces.is_empty() {
        return invalid("The mesh contains no triangles");
    }
    if mesh.materials.is_empty() {
        return invalid("The collision needs at least one material");
    }
    if let Some(face) = faces
        .iter()
        .find(|f| usize::from(f.tag) >= mesh.materials.len())
    {
        return invalid(format!("Material {} does not exist", face.tag));
    }
    let (mut sections, mut surface, mut ranges) = (Vec::new(), Vec::new(), Vec::new());
    split(&mut faces, &mut sections, &mut surface, &mut ranges)?;
    let count = sections.len();
    let bits = count.next_power_of_two().trailing_zeros();
    if bits > 14 {
        return invalid("The mesh has too many triangles");
    }
    let mut tags: Vec<(u32, u32)> = Vec::new();
    let mut surface = surface.iter();
    for (number, section) in sections.iter().enumerate() {
        for (i, tag) in surface.by_ref().take(section.primitives.len()).enumerate() {
            if tags.last().is_none_or(|t| t.1 != u32::from(*tag)) {
                tags.push(((number << 9 | i << 1) as u32, u32::from(*tag)));
            }
        }
    }
    tags.push(((count << 9 | 0x1fe) as u32, 0xffff));
    let mut head = old.head;
    head[28] = 9 + bits as u8;
    let shape = Shape {
        head,
        tags,
        nodes: top(&ranges),
        sections,
    };
    rebuild(data, &tag, end, &shape, &mesh.materials)
}

fn rebuild(
    data: &[u8],
    tag: &Tag<'_>,
    end: usize,
    shape: &Shape,
    materials: &[Material],
) -> Result<Vec<u8>> {
    let find = |name: &str| match tag.types.iter().position(|t| t.name == name) {
        Some(i) => Ok(i as u32),
        None => invalid(format!("The file does not know the type {name}")),
    };
    let (content, items) = shape.write();
    let mut table = vec![0; 12];
    for (i, (name, at, count)) in items.into_iter().enumerate() {
        let flag = if i == 0 { 0x1000_0000 } else { 0x2000_0000 };
        table.extend((find(name)? | flag).to_le_bytes());
        table.extend((at as u32).to_le_bytes());
        table.extend((count as u32).to_le_bytes());
    }
    fn section(name: &[u8], content: &[u8], leaf: bool) -> Vec<u8> {
        let size = (content.len() + 8) as u32 | if leaf { 0x4000_0000 } else { 0 };
        [&size.to_be_bytes(), name, content].concat()
    }
    let mut inner = Vec::new();
    for (name, from, to) in parts(data, 0x38, end)? {
        match &name {
            b"DATA" => inner.extend(section(&name, &content, true)),
            b"INDX" => inner.extend(section(&name, &section(b"ITEM", &table, true), false)),
            _ => inner.extend(&data[from - 8..to]),
        }
    }
    let mut out = data[..0x30].to_vec();
    out.extend(section(b"TAG0", &inner, false));
    out.resize(out.len().next_multiple_of(16), 0);
    let first = out.len();
    for m in materials {
        out.extend(m.id.to_le_bytes());
        out.extend(m.sub.to_le_bytes());
        out.extend(m.flags.to_le_bytes());
    }
    let second = out.len();
    materials
        .iter()
        .for_each(|m| out.extend(m.mask.to_le_bytes()));
    out.resize(out.len().next_multiple_of(16), 0);
    let sizes = [
        first,
        second,
        out.len(),
        first - 0x30,
        second - first,
        out.len() - second,
    ];
    for (i, size) in sizes.into_iter().enumerate() {
        out[0x10 + i * 4..0x14 + i * 4].copy_from_slice(&(size as u32).to_le_bytes());
    }
    Ok(out)
}

/// Prüft, ob jedes Dreieck in allen Kästchen darüber steckt. Zahl der Dreiecke und der Fehler.
#[doc(hidden)]
pub fn boxes_ok(data: &[u8]) -> (usize, usize) {
    fn walk(s: &Section, index: usize, heights: &[f32], bad: &mut usize) -> Vec<f32> {
        let node = s.bvh[index];
        let mut all = Vec::new();
        for i in 0..4 {
            if (0..3).any(|a| node[a * 8 + i] > node[a * 8 + 4 + i]) {
                continue;
            }
            let child = usize::from(node[24 + i]);
            let inside: Vec<f32> = if node[26] > node[27] {
                let face = s.primitives[child];
                face.iter().map(|v| heights[usize::from(*v)]).collect()
            } else {
                walk(s, child, heights, bad)
            };
            let real = |v: u8| (f32::from(v) + f32::from(s.shift[1])) * s.scale[1];
            let (low, high) = (real(node[8 + i]) - 0.003, real(node[12 + i]) + 0.003);
            *bad += inside.iter().filter(|y| **y < low || **y > high).count();
            all.extend(inside);
        }
        all
    }
    let (mut count, mut bad) = (0, 0);
    for at in blocks(data) {
        let Ok((tag, _)) = Tag::read(data, at) else {
            continue;
        };
        let Ok(shape) = Shape::read(&tag) else {
            continue;
        };
        for section in &shape.sections {
            count += section.primitives.len();
            walk(section, 0, &section.heights(), &mut bad);
        }
    }
    (count, bad)
}

/// Unverändert neu schreiben, muss wieder genau die gleiche Datei ergeben.
#[doc(hidden)]
pub fn same_again(data: &[u8]) -> Result<Vec<u8>> {
    let (tag, end) = Tag::read(data, 0x30)?;
    rebuild(
        data,
        &tag,
        end,
        &Shape::read(&tag)?,
        &Outer::read(data)?.materials,
    )
}
