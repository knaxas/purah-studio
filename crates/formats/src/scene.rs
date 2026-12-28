//! Feste Kollision einer Kachel, ganz auseinandergenommen: zu jedem Objekt der Karte seine Formen.
//! Häuser, Felsen und Bäume haben ihre Kollision nur hier. Steht eins nicht drin, läuft Link durch.
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use crate::{
    Error, Result,
    bytes::Reader,
    havok::{self, Tag},
    invalid, links,
};

type Vec3 = [f32; 3];

const PLACES: usize = 0x10;
const SIZES: usize = 0x190;
const SECTIONS: usize = 95;
/// Schicht von jedem Körper, erst die festen, dann die Sensoren
const LAYERS: [usize; 2] = [0x310, 0x2310];
const COUNTS: usize = 0x4310;
const ENTRY: usize = 20;
/// Ab hier kommt für jeden Körper ein Abschnitt.
const FIRST: usize = 10;
const INSTANCE: usize = 64;
const NODE: usize = 128;
const FAR: f32 = f32::from_bits(0x7f7f_ffee);

const HAS_PLACE: u8 = 2;
const HAS_TURN: u8 = 4;
const HAS_SIZE: u8 = 8;
const FLIPPED: u8 = 16;

/// Ein Stück Havok-Daten und worauf es zeigt
#[derive(Debug, PartialEq)]
struct Item {
    kind: String,
    size: usize,
    flags: u32,
    count: usize,
    bytes: Vec<u8>,
    /// Stelle, ob der Abstand nur vier Bytes hat, und welches Stück
    links: Vec<(usize, bool, usize)>,
}

/// Form samt allem, was dazugehört. Das erste Stück ist die Form selbst.
#[derive(Debug, PartialEq)]
pub struct Shape {
    items: Vec<Item>,
    /// Kasten drumherum, noch ohne Lage
    low: Vec3,
    high: Vec3,
    /// Ganzer Block, aus dem sie kommt, der kennt die nötigen Typen.
    origin: Arc<Vec<u8>>,
}

/// Material und seine Schalter
type Row = ([u8; 16], [u8; 8]);

/// Eine Form an einer bestimmten Stelle
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub shape: Arc<Shape>,
    pub rotation: [f32; 4],
    pub position: Vec3,
    pub scale: Vec3,
    low: Vec3,
    high: Vec3,
    flags: [u8; 4],
    rest: [u8; 10],
    /// Schicht und Eigenschaften
    kind: [u8; 4],
    layer: u32,
    materials: Vec<Row>,
}

struct Object {
    raw: [u8; 32],
    parts: Vec<Part>,
}

struct Body {
    is_sensor: bool,
    layer: u32,
    root: Vec<u8>,
    origin: Arc<Vec<u8>>,
}

pub struct Scene {
    head: Vec<u8>,
    places: Vec<usize>,
    /// Wie viele Körper es beim Lesen waren
    count: usize,
    /// Alles, was hier keiner anfasst
    sections: Vec<Vec<u8>>,
    objects: Vec<Object>,
    bodies: Vec<Body>,
}

fn turn(q: [f32; 4], v: Vec3) -> Vec3 {
    let cross = |a: Vec3, b: Vec3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let axis = [q[0], q[1], q[2]];
    let once = cross(axis, v).map(|x| x * 2.0);
    let twice = cross(axis, once);
    std::array::from_fn(|k| v[k] + q[3] * once[k] + twice[k])
}

fn around(points: impl Iterator<Item = Vec3>) -> (Vec3, Vec3) {
    points.fold(([f32::MAX; 3], [f32::MIN; 3]), |(low, high), p| {
        (
            std::array::from_fn(|k| low[k].min(p[k])),
            std::array::from_fn(|k| high[k].max(p[k])),
        )
    })
}

fn corners(low: Vec3, high: Vec3) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |i| std::array::from_fn(|k| if i >> k & 1 == 0 { low[k] } else { high[k] }))
}

impl Part {
    /// Die gleiche Form woanders
    pub fn at(&self, rotation: [f32; 4], position: Vec3, scale: Vec3) -> Self {
        let place = |p: Vec3| {
            let turned = turn(rotation, std::array::from_fn(|k| p[k] * scale[k]));
            std::array::from_fn(|k| turned[k] + position[k])
        };
        let (low, high) = around(corners(self.shape.low, self.shape.high).map(place));
        let mirrored = |s: Vec3| s.iter().product::<f32>() < 0.0;
        let mut flags = self.flags[0] & !(HAS_PLACE | HAS_TURN | HAS_SIZE);
        if mirrored(scale) != mirrored(self.scale) {
            flags ^= FLIPPED;
        }
        let checks = [
            (HAS_PLACE, position != [0.0; 3]),
            (HAS_TURN, rotation[3].abs() < 0.999_999_9),
            (HAS_SIZE, scale != [1.0; 3]),
        ];
        checks
            .iter()
            .filter(|c| c.1)
            .for_each(|(bit, _)| flags |= bit);
        Self {
            rotation,
            position,
            scale,
            low,
            high,
            flags: [flags, self.flags[1], self.flags[2], self.flags[3]],
            ..self.clone()
        }
    }

    /// Raus aus der Gruppe, mit der sie sich vorher zusammen bewegt hat
    pub fn alone(mut self) -> Self {
        self.layer &= 0xff00_0000;
        self
    }

    pub fn is_near(&self, other: &Self) -> bool {
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        near(&self.position, &other.position)
            && near(&self.scale, &other.scale)
            && near(&self.rotation, &other.rotation)
    }
}

/// Sammelt ein Stück und alles dahinter ein.
struct Collect<'a> {
    tag: &'a Tag<'a>,
    places: HashMap<usize, usize>,
    flags: &'a [u32],
}

impl Collect<'_> {
    fn item(&self, index: usize) -> Result<(Item, Vec<usize>)> {
        let item = self.tag.items[index];
        let kind = &self.tag.types[item.kind];
        let size = self.tag.real(item.kind).size;
        let start = self.tag.data + item.offset;
        let mut bytes = self.tag.r.slice(start, size * item.count)?.to_vec();
        let (mut links, mut targets) = (Vec::new(), Vec::new());
        for i in 0..item.count {
            for (at, short) in havok::pointers(self.tag, item.kind, start + i * size)? {
                let way = match short {
                    true => i64::from(self.tag.r.u32(at)? as i32),
                    false => self.tag.r.u64(at)? as i64,
                };
                let to = at.checked_add_signed(way as isize);
                let to = to.and_then(|to| to.checked_sub(self.tag.data));
                let to = to.and_then(|to| self.places.get(&to));
                let Some(&to) = to else {
                    return invalid("A pointer in this collision leads nowhere");
                };
                // abstände sind überall anders, so lassen sich formen vergleichen
                bytes[at - start..][..if short { 4 } else { 8 }].fill(0);
                links.push((at - start, short, targets.len()));
                targets.push(to);
            }
        }
        let item = Item {
            kind: kind.name.clone(),
            size,
            flags: self.flags[index],
            count: item.count,
            bytes,
            links,
        };
        Ok((item, targets))
    }

    fn all(&self, first: usize) -> Result<Vec<Item>> {
        let mut known = HashMap::from([(first, 0)]);
        let mut order = vec![first];
        let mut out = Vec::new();
        while let Some(&index) = order.get(out.len()) {
            let (mut item, targets) = self.item(index)?;
            for link in &mut item.links {
                let target = targets[link.2];
                link.2 = *known.entry(target).or_insert_with(|| {
                    order.push(target);
                    order.len() - 1
                });
            }
            out.push(item);
        }
        // so wie sie in der datei liegen, dann bleibt beim schreiben alles wie es war
        let mut sorted: Vec<usize> = (1..order.len()).collect();
        sorted.sort_by_key(|i| self.tag.items[order[*i]].offset);
        sorted.insert(0, 0);
        let mut place = vec![0; order.len()];
        sorted.iter().enumerate().for_each(|(to, i)| place[*i] = to);
        for link in out.iter_mut().flat_map(|i| &mut i.links) {
            link.2 = place[link.2];
        }
        let mut out: Vec<Option<Item>> = out.into_iter().map(Some).collect();
        Ok(sorted.iter().filter_map(|i| out[*i].take()).collect())
    }
}

/// Kasten um alles, was in einem Knoten vom Baum steckt
fn node_box(node: &[u8]) -> Result<(Vec3, Vec3)> {
    let r = Reader::little(node);
    let mut out = ([f32::MAX; 3], [f32::MIN; 3]);
    for i in 0..4 {
        for k in 0..3 {
            let (low, high) = (r.f32(k * 32 + i * 4)?, r.f32(k * 32 + 16 + i * 4)?);
            if low <= high {
                out.0[k] = out.0[k].min(low);
                out.1[k] = out.1[k].max(high);
            }
        }
    }
    Ok(out)
}

/// Wo im Baum steht, welcher Kasten zu welcher Form gehört
fn leaves(nodes: &[u8]) -> Result<HashMap<u32, (Vec3, Vec3)>> {
    let r = Reader::little(nodes);
    let mut out = HashMap::new();
    for node in (0..nodes.len()).step_by(NODE) {
        if r.u8(node + 112)? == 0 {
            continue;
        }
        for i in 0..4 {
            let index = r.u32(node + 96 + i * 4)?;
            if index == u32::MAX {
                continue;
            }
            let side = |k: usize, by: usize| r.f32(node + k * 32 + by + i * 4);
            let low = [side(0, 0)?, side(1, 0)?, side(2, 0)?];
            let high = [side(0, 16)?, side(1, 16)?, side(2, 16)?];
            out.insert(index, (low, high));
        }
    }
    Ok(out)
}

fn floats<const N: usize>(r: &Reader<'_>, at: usize) -> Result<[f32; N]> {
    let mut out = [0.0; N];
    for (i, v) in out.iter_mut().enumerate() {
        *v = r.f32(at + i * 4)?;
    }
    Ok(out)
}

/// Vierer-Baum über lauter Kästen, der erste Knoten bleibt leer
fn tree(boxes: &[(Vec3, Vec3)]) -> Vec<u8> {
    fn node(children: &[(Vec3, Vec3, u32)], is_leaf: bool) -> [u8; NODE] {
        let mut out = [0; NODE];
        for i in 0..4 {
            let child = children.get(i);
            for k in 0..3 {
                let (low, high) = child.map_or((FAR, -FAR), |c| (c.0[k], c.1[k]));
                let at = k * 32 + i * 4;
                out[at..at + 4].copy_from_slice(&low.to_le_bytes());
                out[at + 16..at + 20].copy_from_slice(&high.to_le_bytes());
            }
            let empty = if is_leaf { u32::MAX } else { 0 };
            let to = child.map_or(empty, |c| c.2);
            out[96 + i * 4..100 + i * 4].copy_from_slice(&to.to_le_bytes());
        }
        out[112] = is_leaf.into();
        out
    }
    /// Teilt an der längsten Seite in zwei Hälften.
    fn halve<'a>(boxes: &[(Vec3, Vec3)], list: &'a mut [u32]) -> (&'a mut [u32], &'a mut [u32]) {
        let middle = |i: &u32, k: usize| boxes[*i as usize].0[k] + boxes[*i as usize].1[k];
        let points = list.iter().map(|i| [0, 1, 2].map(|k| middle(i, k)));
        let (low, high) = around(points);
        let axis = (0..3).max_by(|a, b| (high[*a] - low[*a]).total_cmp(&(high[*b] - low[*b])));
        let axis = axis.unwrap_or(0);
        list.sort_by(|a, b| middle(a, axis).total_cmp(&middle(b, axis)));
        // ganze viererpäckchen, sonst wird der baum unnötig groß
        let half = (list.len() / 2).next_multiple_of(4).min(list.len() - 1);
        list.split_at_mut(half)
    }
    fn build(boxes: &[(Vec3, Vec3)], list: &mut [u32], out: &mut Vec<[u8; NODE]>) -> u32 {
        let index = out.len();
        out.push([0; NODE]);
        let join = |list: &[u32]| {
            let all = list.iter().map(|i| boxes[*i as usize]);
            around(all.flat_map(|(low, high)| [low, high]))
        };
        let mut children = Vec::new();
        let is_leaf = list.len() <= 4;
        if is_leaf {
            children.extend(list.iter().map(|i| {
                let (low, high) = boxes[*i as usize];
                (low, high, *i)
            }));
        } else {
            let (a, b) = halve(boxes, list);
            for half in [a, b] {
                let quarters = if half.len() > 4 {
                    let (a, b) = halve(boxes, half);
                    vec![a, b]
                } else {
                    vec![half]
                };
                for part in quarters {
                    let (low, high) = join(part);
                    children.push((low, high, build(boxes, part, out)));
                }
            }
        }
        out[index] = node(&children, is_leaf);
        index as u32
    }
    let mut out = vec![node(&[], false)];
    let mut list: Vec<u32> = (0..boxes.len() as u32).collect();
    build(boxes, &mut list, &mut out);
    out.concat()
}

fn read_body(data: &[u8], at: usize, layer: u32) -> Result<(Body, Vec<(u16, Part)>)> {
    let (tag, end) = Tag::read(data, at)?;
    let origin = Arc::new(data[at..end].to_vec());
    let root = tag.items.get(1).copied();
    let root = root.filter(|i| tag.types[i.kind].name == "hknpCompoundShape");
    let Some(root) = root.filter(|_| !tag.numbered) else {
        return invalid("This static collision looks different than expected");
    };
    let flags = havok::flags(data, at)?;
    let collect = Collect {
        tag: &tag,
        places: tag
            .items
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, item)| (item.offset, i))
            .collect(),
        flags: &flags,
    };
    let r = tag.r;
    let start = tag.data + root.offset;
    let size = tag.real(root.kind).size;
    let list = |field: usize| -> Result<(usize, usize)> {
        let at = start + field;
        let first = at.checked_add_signed(r.u64(at)? as isize);
        Ok((first.ok_or(Error::Truncated(at))?, r.offset(at + 8)?))
    };
    let (first, count) = list(TREE)?;
    let boxes = leaves(r.slice(first, count * NODE)?)?;
    let (first, count) = list(INSTANCES)?;
    let mut shapes: HashMap<usize, Arc<Shape>> = HashMap::new();
    let mut parts = Vec::new();
    for i in 0..count {
        let at = first + i * INSTANCE;
        let rotation: [f32; 4] = floats(&r, at)?;
        let position: Vec3 = floats(&r, at + 16)?;
        let scale: Vec3 = floats(&r, at + 32)?;
        let place = (at + 48).checked_add_signed(r.u64(at + 48)? as isize);
        let index = place
            .and_then(|p| p.checked_sub(tag.data))
            .and_then(|p| collect.places.get(&p));
        let Some(&index) = index else {
            return invalid("A shape of this collision is missing");
        };
        let (low, high) = boxes.get(&(i as u32)).copied().unwrap_or_default();
        let shape = match shapes.get(&index) {
            Some(shape) => shape.clone(),
            None => {
                let items = collect.all(index)?;
                let nodes = items[0]
                    .links
                    .iter()
                    .map(|l| &items[l.2])
                    .find(|i| i.kind == "hkcdSimdTree::Node" && i.count > 1);
                let (low, high) = match nodes {
                    Some(nodes) if items[0].kind == "hknpMeshShape" => {
                        node_box(&nodes.bytes[NODE..NODE * 2])?
                    }
                    _ => {
                        let back = [-rotation[0], -rotation[1], -rotation[2], rotation[3]];
                        around(corners(low, high).map(|p| {
                            let p = turn(back, std::array::from_fn(|k| p[k] - position[k]));
                            std::array::from_fn(|k| p[k] / scale[k])
                        }))
                    }
                };
                let shape = Arc::new(Shape {
                    items,
                    low,
                    high,
                    origin: origin.clone(),
                });
                shapes.insert(index, shape.clone());
                shape
            }
        };
        let mut rest = [0; 10];
        rest[..2].copy_from_slice(r.slice(at + 46, 2)?);
        rest[2..].copy_from_slice(r.slice(at + 56, 8)?);
        let part = Part {
            shape,
            rotation,
            position,
            scale,
            low,
            high,
            flags: r.array(at + 28)?,
            rest,
            kind: [0; 4],
            layer,
            materials: Vec::new(),
        };
        parts.push((r.u16(at + 44)?, part));
    }
    let body = Body {
        is_sensor: false,
        layer,
        root: r.slice(start, size)?.to_vec(),
        origin,
    };
    Ok((body, parts))
}

const KEY_BITS: usize = 0x1c;
const INSTANCES: usize = 0x48;
const BOX: usize = 0x70;
const RADIUS: usize = 0x90;
const KEYS: usize = 0x98;
const TREE: usize = 0xe8;

impl Scene {
    pub fn read(data: &[u8]) -> Result<Self> {
        let r = Reader::little(data);
        if !links::is_scene(data) {
            return invalid("This is not a static collision file");
        }
        let word = |at: usize, i: usize| r.offset(at + i * 4);
        let places: Vec<usize> = (0..SECTIONS)
            .map(|i| word(PLACES, i))
            .collect::<Result<_>>()?;
        let mut sections: Vec<Vec<u8>> = (0..SECTIONS)
            .map(|i| Ok(r.slice(places[i], word(SIZES, i)?)?.to_vec()))
            .collect::<Result<_>>()?;
        let counts: Vec<usize> = (0..8).map(|i| word(COUNTS, i)).collect::<Result<_>>()?;
        let total = counts[2] + counts[3];
        if FIRST + total > SECTIONS {
            return invalid("This collision has too many layers");
        }
        let mut objects: Vec<Object> = sections[0]
            .as_chunks::<32>()
            .0
            .iter()
            .map(|raw| Object {
                raw: *raw,
                parts: Vec::new(),
            })
            .collect();
        let mut bodies = Vec::new();
        let mut all: Vec<Option<Part>> = vec![None; counts[5]];
        for i in 0..total {
            let is_sensor = i >= counts[2];
            let own = if is_sensor { i - counts[2] } else { i };
            let layer = r.u32(LAYERS[usize::from(is_sensor)] + own * 4)?;
            let (mut body, parts) = read_body(data, places[FIRST + i], layer)?;
            body.is_sensor = is_sensor;
            bodies.push(body);
            for (tag, part) in parts {
                match all.get_mut(usize::from(tag)) {
                    Some(slot) if slot.is_none() => *slot = Some(part),
                    _ => return invalid("Two shapes of this collision have the same number"),
                }
            }
        }
        let entries = Reader::little(&sections[3]);
        let (rows, masks) = (Reader::little(&sections[4]), Reader::little(&sections[5]));
        for (i, slot) in all.into_iter().enumerate() {
            let Some(mut part) = slot else {
                return invalid("A shape of this collision is missing");
            };
            let at = i * ENTRY;
            part.kind = entries.array(at + 4)?;
            let (first, count) = (entries.offset(at + 12)?, entries.offset(at + 16)?);
            for m in first..first + count {
                part.materials
                    .push((rows.array(m * 16)?, masks.array(m * 8)?));
            }
            let object = objects.get_mut(usize::from(entries.u16(at + 8)?));
            let Some(object) = object else {
                return invalid("A shape of this collision belongs to nothing");
            };
            object.parts.push(part);
        }
        // die werden beim schreiben alle neu gemacht
        for section in sections.iter_mut().take(6) {
            section.clear();
        }
        sections.drain(FIRST..FIRST + total);
        let first = places[0];
        Ok(Self {
            head: r.slice(0, first)?.to_vec(),
            places,
            count: total,
            sections,
            objects,
            bodies,
        })
    }

    fn find(&self, hash: u64) -> Option<usize> {
        let hash = hash.to_le_bytes();
        self.objects.iter().position(|o| o.raw[8..16] == hash)
    }

    pub fn has(&self, hash: u64) -> bool {
        self.find(hash).is_some()
    }

    /// Alle Formen von einem Objekt
    pub fn parts(&self, hash: u64) -> &[Part] {
        self.find(hash).map_or(&[], |i| &self.objects[i].parts)
    }

    /// Gibt einem Objekt genau diese Formen. Kennt die Kachel es noch nicht, kommt es dazu.
    pub fn set(&mut self, hash: u64, srt: Option<u32>, parts: Vec<Part>) {
        for part in &parts {
            let same = |b: &Body| b.is_sensor == (part.kind[0] != 0) && b.layer == part.layer;
            if self.bodies.iter().any(same) {
                continue;
            }
            let Some(root) = havok::root(&part.shape.origin) else {
                continue;
            };
            let is_sensor = part.kind[0] != 0;
            let rank = |sensor: bool, layer: u32| (sensor, layer & 0xff_ffff, layer >> 24);
            let own = rank(is_sensor, part.layer);
            let mut others = self.bodies.iter();
            let at = others.position(|b| rank(b.is_sensor, b.layer) > own);
            let body = Body {
                is_sensor,
                layer: part.layer,
                root,
                origin: part.shape.origin.clone(),
            };
            self.bodies.insert(at.unwrap_or(self.bodies.len()), body);
        }
        let index = self.find(hash).unwrap_or_else(|| {
            let mut raw = [0; 32];
            raw[..8].fill(0xff);
            raw[8..16].copy_from_slice(&hash.to_le_bytes());
            self.objects.push(Object {
                raw,
                parts: Vec::new(),
            });
            self.objects.len() - 1
        });
        let object = &mut self.objects[index];
        if let Some(srt) = srt {
            object.raw[16..20].copy_from_slice(&srt.to_le_bytes());
        }
        object.parts = parts;
    }

    pub fn remove(&mut self, hash: u64) {
        if let Some(index) = self.find(hash) {
            self.objects.remove(index);
        }
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let parts = || self.objects.iter().flat_map(|o| &o.parts);
        let total = parts().count();
        if total > usize::from(u16::MAX) || self.objects.len() > usize::from(u16::MAX) {
            return invalid("There are too many objects in this part of the map");
        }
        let mut lists: Vec<Vec<(u16, &Part)>> = vec![Vec::new(); self.bodies.len()];
        let mut rows: Vec<Row> = Vec::new();
        let mut known: HashMap<&[Row], usize> = HashMap::new();
        let (mut entries, mut raws) = (Vec::new(), Vec::new());
        let mut number = 0u32;
        for (index, object) in self.objects.iter().enumerate() {
            let mut raw = object.raw;
            raw[..8].fill(0xff);
            if !object.parts.is_empty() {
                let last = number + object.parts.len() as u32 - 1;
                raw[..4].copy_from_slice(&number.to_le_bytes());
                raw[4..8].copy_from_slice(&last.to_le_bytes());
            }
            raws.extend(raw);
            for part in &object.parts {
                let is_sensor = part.kind[0] != 0;
                let same = |b: &Body| b.is_sensor == is_sensor && b.layer == part.layer;
                let Some(body) = self.bodies.iter().position(same) else {
                    return invalid("A shape has no layer");
                };
                let first = *known.entry(&part.materials).or_insert_with(|| {
                    rows.extend(&part.materials);
                    rows.len() - part.materials.len()
                });
                entries.extend(number.to_le_bytes());
                entries.extend(part.kind);
                entries.extend((index as u16).to_le_bytes());
                entries.extend((lists[body].len() as u16).to_le_bytes());
                entries.extend((first as u32).to_le_bytes());
                entries.extend((part.materials.len() as u32).to_le_bytes());
                lists[body].push((number as u16, part));
                number += 1;
            }
        }
        let pad = |mut bytes: Vec<u8>| {
            bytes.resize(bytes.len().next_multiple_of(16), 0);
            bytes
        };
        let (table, index) = links::tables(&raws)?;
        let mut sections = self.sections.clone();
        let own = [
            raws,
            table,
            index,
            pad(entries),
            rows.iter().flat_map(|r| r.0).collect(),
            pad(rows.iter().flat_map(|r| r.1).collect()),
        ];
        for (slot, bytes) in sections.iter_mut().zip(own) {
            *slot = bytes;
        }
        let used: Vec<usize> = (0..lists.len()).filter(|i| !lists[*i].is_empty()).collect();
        let mut layers: [Vec<u32>; 2] = Default::default();
        for (to, &i) in used.iter().enumerate() {
            let body = &self.bodies[i];
            layers[usize::from(body.is_sensor)].push(body.layer);
            sections.insert(FIRST + to, pad(self.block(body, &lists[i])?));
        }
        if sections.iter().skip(SECTIONS).any(|s| !s.is_empty()) {
            return invalid("This collision has too many layers");
        }
        sections.resize(SECTIONS, Vec::new());
        let mut out = self.head.clone();
        let mut put = |at: usize, value: u32| {
            out[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        for (at, layers) in LAYERS.into_iter().zip(&layers) {
            for i in 0..SECTIONS {
                put(at + i * 4, layers.get(i).copied().unwrap_or(0xff00_0000));
            }
        }
        let sensors = parts().filter(|p| p.kind[0] != 0).count();
        let counts = [
            total - sensors,
            sensors,
            layers[0].len(),
            layers[1].len(),
            self.objects.len(),
            total,
            rows.len(),
            rows.len(),
        ];
        for (i, count) in counts.into_iter().enumerate() {
            put(COUNTS + i * 4, count as u32);
        }
        let mut place = self.places[0];
        let tail = self.places.iter().filter(|p| **p != 0).count() - FIRST - self.count;
        for (i, section) in sections.iter().enumerate() {
            // dahinter kommen noch ein paar, auch wenn sie leer sind
            let known = i < FIRST + used.len() + tail;
            put(PLACES + i * 4, if known { place as u32 } else { 0 });
            put(SIZES + i * 4, section.len() as u32);
            place += section.len();
        }
        out.extend(sections.concat());
        Ok(out)
    }

    fn block(&self, body: &Body, list: &[(u16, &Part)]) -> Result<Vec<u8>> {
        let count = list.len();
        let mut root = body.root.clone();
        let boxes: Vec<(Vec3, Vec3)> = list.iter().map(|(_, p)| (p.low, p.high)).collect();
        let nodes = tree(&boxes);
        let (low, high) = around(boxes.iter().flat_map(|b| [b.0, b.1]));
        let size: Vec3 = std::array::from_fn(|k| high[k] - low[k]);
        let radius = size.iter().map(|s| s * s).sum::<f32>().sqrt() / 2.0;

        // jede form nur einmal, auch wenn sie aus verschiedenen dateien kommt
        let mut shapes: Vec<&Arc<Shape>> = Vec::new();
        let mut which = Vec::new();
        for (_, part) in list {
            let same = |s: &&Arc<Shape>| {
                Arc::ptr_eq(s, &part.shape)
                    || !Arc::ptr_eq(&s.origin, &part.shape.origin) && s.items == part.shape.items
            };
            which.push(shapes.iter().position(same).unwrap_or_else(|| {
                shapes.push(&part.shape);
                shapes.len() - 1
            }));
        }
        let bits = |shape: &Shape| u32::from(shape.items[0].bytes[KEY_BITS]);
        let keys: u32 = which.iter().map(|i| 1u32 << bits(shapes[*i]).min(20)).sum();

        let mut out = Vec::new();
        let mut items: Vec<(&str, u32, usize, usize)> = Vec::new();
        let align = |out: &mut Vec<u8>| out.resize(out.len().next_multiple_of(16), 0);
        root[KEY_BITS] = (usize::BITS - count.leading_zeros()) as u8;
        let mut put = |at: usize, bytes: &[u8]| root[at..at + bytes.len()].copy_from_slice(bytes);
        put(INSTANCES + 8, &(count as u32).to_le_bytes());
        put(INSTANCES + 16, &u32::MAX.to_le_bytes());
        put(INSTANCES + 20, &(count as u32).to_le_bytes());
        for k in 0..3 {
            put(BOX + k * 4, &low[k].to_le_bytes());
            put(BOX + 16 + k * 4, &high[k].to_le_bytes());
        }
        put(RADIUS, &radius.to_le_bytes());
        put(KEYS, &keys.to_le_bytes());
        put(TREE + 8, &((nodes.len() / NODE) as u32).to_le_bytes());
        out.extend(&root);
        items.push(("hknpCompoundShape", havok::ONE_ITEM, 0, 1));
        align(&mut out);
        let instances = out.len();
        items.push((
            "hkFreeListArrayElement",
            havok::MANY_ITEMS,
            instances,
            count,
        ));
        out.resize(instances + count * INSTANCE, 0);
        align(&mut out);
        let first = out.len();
        items.push((
            "hkcdSimdTree::Node",
            havok::MANY_ITEMS,
            first,
            nodes.len() / NODE,
        ));
        out.extend(nodes);
        let link = |out: &mut Vec<u8>, at: usize, to: usize, short: bool| {
            let way = to as i64 - at as i64;
            let size = if short { 4 } else { 8 };
            out[at..at + size].copy_from_slice(&way.to_le_bytes()[..size]);
        };
        link(&mut out, INSTANCES, instances, false);
        link(&mut out, TREE, first, false);
        let mut places = Vec::new();
        for shape in &shapes {
            let mut own = Vec::new();
            for item in &shape.items {
                align(&mut out);
                own.push(out.len());
                items.push((&item.kind, item.flags, out.len(), item.count));
                out.extend(&item.bytes);
            }
            for (item, start) in shape.items.iter().zip(&own) {
                for &(at, short, to) in &item.links {
                    link(&mut out, start + at, own[to], short);
                }
            }
            places.push(own[0]);
        }
        align(&mut out);
        for (i, ((tag, part), shape)) in list.iter().zip(&which).enumerate() {
            let at = instances + i * INSTANCE;
            let numbers = part.rotation.iter().chain(&part.position);
            let mut bytes: Vec<u8> = numbers.flat_map(|v| v.to_le_bytes()).collect();
            bytes.extend(part.flags);
            bytes.extend(part.scale.iter().flat_map(|v| v.to_le_bytes()));
            bytes.extend(tag.to_le_bytes());
            bytes.extend(&part.rest[..2]);
            bytes.extend([0; 8]);
            bytes.extend(&part.rest[2..]);
            out[at..at + INSTANCE].copy_from_slice(&bytes);
            link(&mut out, at + 48, places[*shape], false);
        }

        let needed: BTreeSet<&str> = items.iter().map(|i| i.0).collect();
        let own = std::iter::once(&body.origin);
        let others = shapes.iter().map(|s| &s.origin);
        let more = self.bodies.iter().map(|b| &b.origin);
        let mut origins = own.chain(others).chain(more);
        let Some(origin) = origins.find(|o| havok::knows(o, &needed)) else {
            return invalid("No collision layer here can hold this kind of shape");
        };
        havok::pack(origin, &out, &items)
    }
}

/// Unverändert neu schreiben und dann nochmal lesen. Sagt, was danach anders war.
#[doc(hidden)]
pub fn same_again(data: &[u8]) -> Result<Vec<&'static str>> {
    let old = Scene::read(data)?;
    let bytes = old.write()?;
    let new = Scene::read(&bytes)?;
    let mut out = Vec::new();
    let mut check = |ok: bool, name| {
        if !ok && !out.contains(&name) {
            out.push(name);
        }
    };
    check(old.objects.len() == new.objects.len(), "objects");
    check(old.sections == new.sections, "sections");
    check(bytes[..0x10] == data[..0x10], "head");
    let places = |s: &Scene| s.places.iter().filter(|p| **p != 0).count();
    check(places(&old) == places(&new), "places");
    check(
        old.head[LAYERS[0]..COUNTS + 24] == new.head[LAYERS[0]..COUNTS + 24],
        "layers",
    );
    for (a, b) in old.objects.iter().zip(&new.objects) {
        check(a.raw == b.raw, "object");
        check(a.parts.len() == b.parts.len(), "parts");
        for (a, b) in a.parts.iter().zip(&b.parts) {
            check(a.shape.items == b.shape.items, "shape");
            check(a.rotation == b.rotation, "rotation");
            check((a.position, a.scale) == (b.position, b.scale), "place");
            check((a.low, a.high) == (b.low, b.high), "box");
            check((a.kind, a.layer) == (b.kind, b.layer), "layer");
            check((a.flags, a.rest) == (b.flags, b.rest), "flags");
            check(a.materials == b.materials, "materials");
        }
    }
    Ok(out)
}
