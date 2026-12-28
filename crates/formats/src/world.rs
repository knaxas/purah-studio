//! Kleine Weltdateien: Höhlenkästen, Gras, Gebiete, Bruchstücke, Sichtlisten und ferne Bäume.
//! Was hier neu geschrieben wird, sieht unverändert genauso aus wie das Original.
use crate::{
    Result,
    baev::{list, need, only},
    bytes::Reader,
    invalid,
    text::{Doc, parse_f32, parse_int},
    tree::{Node, Slot},
    volume,
};

const TREE: usize = 56;
/// 80 Zellen in vier Lagen, jede Zelle hat nochmal 16 kleine
const CELLS: usize = 320;
const SMALL: usize = 16;
const FOREST: usize = 4 + CELLS * (SMALL + 1) * 4;
const GRASS: usize = 64;
const SHAPES: [&str; 4] = ["Shapes1", "Shapes2", "Shapes3", "Shapes4"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum World {
    Cave,
    Grass,
    GrassInfo,
    Areas,
    Pieces,
    Seen,
    Forest,
    Tree,
    Trees,
    Volume,
}

impl World {
    pub fn detect(data: &[u8]) -> Option<Self> {
        let r = Reader::little(data);
        let count = r.offset(4).ok()?;
        let len = data.len();
        let fits =
            |start: usize, size: usize| count.checked_mul(size).is_some_and(|n| n + start == len);
        Some(match data.get(..4)? {
            b"CSTS" => Self::Cave,
            b"VSTS" if volume::detect(data) => Self::Volume,
            b"GSTS" if len == 40 => Self::GrassInfo,
            b"GSTS"
                if len > 12
                    && r.offset(8) == Ok(len - 12)
                    && (len - 12).is_multiple_of(GRASS * GRASS) =>
            {
                Self::Grass
            }
            [0x33, 0x22, 0x11, 0] => Self::Areas,
            [5, 0, 0, 0] if count == 0 && len == 24 => Self::Seen,
            [5, 0, 0, 0] if count > 0 && count < len / 8 - 2 && sorted(r, count) => Self::Seen,
            [0x66 | 0x67, 0, 0xff, 0xff] => {
                if fits(12, 32) {
                    Self::Tree
                } else if fits(8, 152) {
                    Self::Trees
                } else if len >= FOREST && (len - FOREST).is_multiple_of(TREE) {
                    Self::Forest
                } else {
                    return None;
                }
            }
            _ if pieces(data).is_ok() => Self::Pieces,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cave => "Cave volumes",
            Self::Grass | Self::GrassInfo => "Grass",
            Self::Areas => "Area map",
            Self::Pieces => "Breakable pieces",
            Self::Seen => "Culling",
            Self::Forest | Self::Tree | Self::Trees => "Distant trees",
            Self::Volume => "World volumes",
        }
    }
}

/// Die Nummern sind aufsteigend, höchstens ein paar Gruppen fangen von vorne an.
fn sorted(r: Reader<'_>, count: usize) -> bool {
    let ids = (0..count.min(4)).map(|i| r.u64(8 + i * 8).unwrap_or(0));
    ids.is_sorted_by(|a, b| a < b)
}

fn floats(at: usize, r: Reader<'_>, count: usize) -> Result<Node> {
    let items = (0..count).map(|i| Ok(Node::f32(at + i * 4, r.u32(at + i * 4)?)));
    Ok(Node::List(items.collect::<Result<_>>()?))
}

fn number(at: usize, r: Reader<'_>) -> Result<Node> {
    Ok(Node::u32(at, r.u32(at)?))
}

pub(crate) fn map(fields: Vec<(&str, Node)>) -> Node {
    Node::Map(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub(crate) fn read(kind: World, data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    match kind {
        World::Cave => cave(r, data.len()),
        World::Areas => areas(r, data.len()),
        World::Seen => {
            let ids = (0..r.offset(4)?).map(|i| Ok(Node::fixed(id(r.u64(8 + i * 8)?))));
            Ok(map(vec![(
                "Objects",
                Node::List(ids.collect::<Result<_>>()?),
            )]))
        }
        World::Pieces => {
            let (all, rest) = pieces(data)?;
            let numbers = |v: &[u32]| Node::List(v.iter().map(Node::fixed).collect());
            let all = all.into_iter().map(|(near, flag, more)| {
                map(vec![
                    ("Touches", numbers(&near)),
                    ("Flag", Node::fixed(flag)),
                    ("More", numbers(&more)),
                ])
            });
            let rest = rest.iter().map(|v| numbers(v));
            Ok(map(vec![
                ("Pieces", Node::List(all.collect())),
                ("Values", Node::List(rest.collect())),
            ]))
        }
        World::Grass => {
            // je nach gebiet 4, 8 oder 12 bytes pro feld
            let size = (data.len() - 12) / (GRASS * GRASS);
            let cell = |i: usize| {
                let at = 12 + i * size;
                Ok(Node::hex(at, r.slice(at, size)?))
            };
            let row = |z: usize| {
                let cells = (0..GRASS).map(|x| cell(z * GRASS + x));
                Ok(Node::List(cells.collect::<Result<_>>()?))
            };
            let rows = (0..GRASS).map(row).collect::<Result<_>>()?;
            Ok(map(vec![("Rows", Node::List(rows))]))
        }
        World::GrassInfo => {
            let more = (0..5)
                .map(|i| number(20 + i * 4, r))
                .collect::<Result<_>>()?;
            Ok(map(vec![
                ("Center", floats(8, r, 3)?),
                ("Values", Node::List(more)),
            ]))
        }
        World::Tree => {
            // zwei bauarten, bei der zweiten steckt noch eine kommazahl drin
            let real = r.u32(8)? == 1;
            let row = |i: usize| {
                let at = 12 + i * 32;
                let reals = if real { 3 } else { 2 };
                let more = (1 + reals..8).map(|k| number(at + k * 4, r));
                Ok(map(vec![
                    ("First", number(at, r)?),
                    ("Size", floats(at + 4, r, reals)?),
                    ("Values", Node::List(more.collect::<Result<_>>()?)),
                ]))
            };
            let rows = (0..r.offset(4)?).map(row).collect::<Result<_>>()?;
            Ok(map(vec![("Pictures", Node::List(rows))]))
        }
        World::Trees => {
            let row = |i: usize| {
                let at = 8 + i * 152;
                let short = |at| {
                    Ok(Node::Leaf(
                        Doc::plain(r.u16(at)?),
                        Some((at, Slot::Int(2, false))),
                    ))
                };
                let head = (0..12).map(|k| short(at + k * 2)).collect::<Result<_>>()?;
                let name = Doc::string(r.c_str(at + 24)?);
                Ok(map(vec![
                    ("Actor", Node::Leaf(name, Some((at + 24, Slot::Fit(128))))),
                    ("Values", Node::List(head)),
                ]))
            };
            let rows = (0..r.offset(4)?).map(row).collect::<Result<_>>()?;
            Ok(map(vec![("Trees", Node::List(rows))]))
        }
        World::Forest => forest(r, data.len()),
        World::Volume => volume::read(r, data.len()),
    }
}

/// Bei `None` reicht es, einzelne Werte an Ort und Stelle zu ersetzen.
pub(crate) fn build(kind: World, data: &[u8], doc: &Doc) -> Option<Result<Vec<u8>>> {
    Some(match kind {
        World::Cave => build_cave(data, doc),
        World::Areas => build_areas(data, doc),
        World::Seen => build_seen(data, doc),
        World::Pieces => build_pieces(doc),
        World::Forest => build_forest(data, doc),
        World::Grass | World::GrassInfo | World::Tree | World::Trees | World::Volume => {
            return None;
        }
    })
}

fn put(out: &mut Vec<u8>, value: usize) {
    out.extend((value as u32).to_le_bytes());
}

fn put_floats(out: &mut Vec<u8>, doc: &Doc, count: usize) -> Result<()> {
    let items = list(Some(doc))?;
    if items.len() != count {
        return doc.error(format!("{count} numbers are expected here"));
    }
    for item in items {
        out.extend(parse_f32(item)?.to_le_bytes());
    }
    Ok(())
}

fn id(value: u64) -> String {
    format!("0x{value:016x}")
}

fn cave(r: Reader<'_>, len: usize) -> Result<Node> {
    if r.u32(4)? != 0x0300_0000 {
        return invalid("This version of cave volumes is unknown");
    }
    let count = r.offset(8)?;
    let boxes = (0..count).map(|i| {
        let at = 12 + i * 36;
        Ok(map(vec![
            ("Center", floats(at + 24, r, 3)?),
            ("Half", floats(at, r, 3)?),
            ("Rotation", floats(at + 12, r, 3)?),
        ]))
    });
    let mut fields = vec![("Boxes", Node::List(boxes.collect::<Result<_>>()?))];
    let mut at = 12 + count * 36;
    for name in SHAPES {
        let count = r.offset(at)?;
        let items = (0..count).map(|i| floats(at + 4 + i * 64, r, 16));
        fields.push((name, Node::List(items.collect::<Result<_>>()?)));
        at += 4 + count * 64;
    }
    if at != len {
        return invalid("These cave volumes have an unknown layout");
    }
    Ok(map(fields))
}

fn build_cave(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Boxes", SHAPES[0], SHAPES[1], SHAPES[2], SHAPES[3]])?;
    let mut out = data[..8].to_vec();
    let boxes = list(doc.get("Boxes"))?;
    put(&mut out, boxes.len());
    for item in boxes {
        only(item, &["Center", "Half", "Rotation"])?;
        for name in ["Half", "Rotation", "Center"] {
            put_floats(&mut out, need(item, name)?, 3)?;
        }
    }
    for name in SHAPES {
        let items = list(doc.get(name))?;
        put(&mut out, items.len());
        for item in items {
            put_floats(&mut out, item, 16)?;
        }
    }
    Ok(out)
}

fn areas(r: Reader<'_>, len: usize) -> Result<Node> {
    let count = r.offset(4)?;
    let start = 16 + count * 4;
    if len < start || r.u32(8)? != 1 || r.u32(12)? != 0 {
        return invalid("This area map has an unknown layout");
    }
    let end = (len - start) / 2;
    let mut rows: Vec<(usize, Vec<[u16; 2]>)> = Vec::new();
    for i in 0..count {
        let from = r.offset(16 + i * 4)?;
        let to = if i + 1 < count {
            r.offset(20 + i * 4)?
        } else {
            end
        };
        if from > to || to > end || !(to - from).is_multiple_of(2) {
            return invalid("The rows of this area map are out of order");
        }
        let runs =
            (from / 2..to / 2).map(|k| Ok([r.u16(start + k * 4)?, r.u16(start + k * 4 + 2)?]));
        let runs = runs.collect::<Result<Vec<_>>>()?;
        match rows.last_mut() {
            Some(last) if last.1 == runs => last.0 += 1,
            _ => rows.push((1, runs)),
        }
    }
    let rows = rows.into_iter().map(|(count, runs)| {
        let runs = runs
            .iter()
            .map(|v| Node::List(v.iter().map(Node::fixed).collect()));
        map(vec![
            ("Rows", Node::fixed(count)),
            ("Areas", Node::List(runs.collect())),
        ])
    });
    Ok(map(vec![("Map", Node::List(rows.collect()))]))
}

fn build_areas(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Map"])?;
    let count = Reader::little(data).offset(4)?;
    let mut width = None;
    let (mut offsets, mut runs) = (Vec::new(), Vec::<u8>::new());
    for row in list(doc.get("Map"))? {
        only(row, &["Rows", "Areas"])?;
        let mut line = Vec::new();
        let mut sum = 0;
        for run in list(Some(need(row, "Areas")?))? {
            let [area, length] = list(Some(run))? else {
                return run.error("An area number and a length are expected here");
            };
            let length: u16 = parse_int(length)?;
            sum += usize::from(length);
            line.extend(parse_int::<u16>(area)?.to_le_bytes());
            line.extend(length.to_le_bytes());
        }
        if *width.get_or_insert(sum) != sum {
            return row.error(format!(
                "The lengths add up to {sum}, but the first row has {}",
                width.unwrap_or(0)
            ));
        }
        for _ in 0..parse_int::<u32>(need(row, "Rows")?)? {
            if offsets.len() == count {
                return row.error(format!("The map has exactly {count} rows"));
            }
            offsets.push(runs.len() / 2);
            runs.extend(&line);
        }
    }
    if offsets.len() != count {
        return doc.error(format!(
            "The map needs {count} rows, this is {}",
            offsets.len()
        ));
    }
    let mut out = data[..16].to_vec();
    offsets.into_iter().for_each(|at| put(&mut out, at));
    out.extend(runs);
    Ok(out)
}

fn build_seen(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Objects"])?;
    let ids = list(doc.get("Objects"))?;
    let mut out = data.to_vec();
    if ids.len() != Reader::little(data).offset(4)? {
        return doc.error("The number of objects cannot change, only the ids");
    }
    for (i, item) in ids.iter().enumerate() {
        out[8 + i * 8..16 + i * 8].copy_from_slice(&parse_int::<u64>(item)?.to_le_bytes());
    }
    Ok(out)
}

type Piece = (Vec<u32>, u32, Vec<u32>);

fn pieces(data: &[u8]) -> Result<(Vec<Piece>, Vec<[u32; 2]>)> {
    let r = Reader::little(data);
    let count = r.offset(0)?;
    if count == 0 || count > data.len() / 12 || !data.len().is_multiple_of(4) {
        return invalid("These are no breakable pieces");
    }
    let mut at = 4;
    let mut next = || {
        at += 4;
        r.u32(at - 4)
    };
    let mut out = Vec::new();
    for _ in 0..count {
        let mut group = || {
            let size = next()? as usize;
            let items = (0..size.min(data.len())).map(|_| {
                next().and_then(|v| match (v as usize) < count {
                    true => Ok(v),
                    false => invalid("There is no such piece"),
                })
            });
            items.collect::<Result<Vec<_>>>()
        };
        let near = group()?;
        let flag = next()?;
        let mut group = || {
            let size = next()? as usize;
            (0..size.min(data.len()))
                .map(|_| next())
                .collect::<Result<Vec<_>>>()
        };
        let more = group()?;
        if flag > 1 {
            return invalid("These are no breakable pieces");
        }
        out.push((near, flag, more));
    }
    let size = next()? as usize;
    let values = (0..size.min(data.len())).map(|_| Ok([next()?, next()?]));
    let values = values.collect::<Result<_>>()?;
    if at != data.len() {
        return invalid("These are no breakable pieces");
    }
    Ok((out, values))
}

fn build_pieces(doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Pieces", "Values"])?;
    let all = list(doc.get("Pieces"))?;
    if all.is_empty() {
        return doc.error("At least one piece is needed");
    }
    let mut out = Vec::new();
    put(&mut out, all.len());
    for piece in all {
        only(piece, &["Touches", "Flag", "More"])?;
        let near = list(piece.get("Touches"))?;
        put(&mut out, near.len());
        for item in near {
            let number: u32 = parse_int(item)?;
            if number as usize >= all.len() {
                return item.error("There is no piece with this number, the first one is 0");
            }
            put(&mut out, number as usize);
        }
        let flag = need(piece, "Flag")?;
        let value: u32 = parse_int(flag)?;
        if value > 1 {
            return flag.error("Only 0 or 1 is possible here");
        }
        put(&mut out, value as usize);
        let more = list(piece.get("More"))?;
        put(&mut out, more.len());
        for item in more {
            put(&mut out, parse_int::<u32>(item)? as usize);
        }
    }
    let values = list(doc.get("Values"))?;
    put(&mut out, values.len());
    for pair in values {
        let [a, b] = list(Some(pair))? else {
            return pair.error("Two numbers are expected here");
        };
        put(&mut out, parse_int::<u32>(a)? as usize);
        put(&mut out, parse_int::<u32>(b)? as usize);
    }
    Ok(out)
}

fn forest(r: Reader<'_>, len: usize) -> Result<Node> {
    let mut at = FOREST;
    let mut cells = Vec::new();
    for cell in 0..CELLS {
        let mut sum = 0;
        for small in 0..SMALL {
            let index = cell * SMALL + small;
            let count = r.offset(4 + (CELLS + index) * 4)?;
            sum += count;
            if count == 0 {
                continue;
            }
            if count > (len - at) / TREE {
                return invalid("This tree map has an unknown layout");
            }
            let trees = (0..count).map(|i| {
                let at = at + i * TREE;
                Ok(map(vec![
                    ("Tree", number(at, r)?),
                    ("Position", floats(at + 4, r, 3)?),
                    ("Rotation", floats(at + 16, r, 3)?),
                    ("Scale", Node::f32(at + 28, r.u32(at + 28)?)),
                    ("Lean", floats(at + 32, r, 2)?),
                    ("Object", Node::fixed(id(r.u64(at + 40)?))),
                    ("Values", floats(at + 48, r, 2)?),
                ]))
            });
            let trees = trees.collect::<Result<_>>()?;
            cells.push(map(vec![
                ("Cell", Node::fixed(index)),
                ("Trees", Node::List(trees)),
            ]));
            at += count * TREE;
        }
        if sum != r.offset(4 + cell * 4)? {
            return invalid("The cells of this tree map do not add up");
        }
    }
    if at != len {
        return invalid("This tree map has an unknown layout");
    }
    Ok(map(vec![("Cells", Node::List(cells))]))
}

fn build_forest(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Cells"])?;
    let mut counts = vec![0u32; CELLS * (SMALL + 1)];
    let mut trees = Vec::new();
    let mut before = None;
    for cell in list(doc.get("Cells"))? {
        only(cell, &["Cell", "Trees"])?;
        let number = need(cell, "Cell")?;
        let index: usize = parse_int(number)?;
        if index >= CELLS * SMALL || before.is_some_and(|b| b >= index) {
            return number.error(format!(
                "Cells go up from 0 to {}, each one only once",
                CELLS * SMALL - 1
            ));
        }
        before = Some(index);
        let items = list(cell.get("Trees"))?;
        counts[CELLS + index] = items.len() as u32;
        counts[index / SMALL] += items.len() as u32;
        for tree in items {
            only(
                tree,
                &[
                    "Tree", "Position", "Rotation", "Scale", "Lean", "Object", "Values",
                ],
            )?;
            put(&mut trees, parse_int::<u32>(need(tree, "Tree")?)? as usize);
            put_floats(&mut trees, need(tree, "Position")?, 3)?;
            put_floats(&mut trees, need(tree, "Rotation")?, 3)?;
            trees.extend(parse_f32(need(tree, "Scale")?)?.to_le_bytes());
            put_floats(&mut trees, need(tree, "Lean")?, 2)?;
            trees.extend(parse_int::<u64>(need(tree, "Object")?)?.to_le_bytes());
            put_floats(&mut trees, need(tree, "Values")?, 2)?;
        }
    }
    let mut out = data[..4].to_vec();
    counts.into_iter().for_each(|n| put(&mut out, n as usize));
    out.extend(trees);
    Ok(out)
}
