//! Lauter kleine Sachen ohne eigenes Zuhause: Vibration, Unschärfe, Schnitte, Karten und Töne
use crate::{
    Result,
    baev::{list, need, only},
    byml::{self, Byml},
    bytes::Reader,
    invalid,
    text::{Doc, parse_int},
    tree::Node,
};

/// So viele Zeilen hat die Unschärfe pro Bild der Animation
const STEPS: usize = 10;
const NAME: usize = 64;
const SOUNDS: usize = 16 + 65536 * 8;
/// Fünf Zeiger und siebzehn Kommazahlen
const SOUND: usize = 5 * 4 + 17 * 4;
const CHUNKS: [&[u8; 4]; 6] = [b"TREE", b"GRP ", b"MAND", b"PASE", b"GCCD", b"STRG"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    Rumble,
    Blur,
    Cuts,
    Heights,
    Tiles,
    Distances,
    Groups,
    Shader,
}

impl Extra {
    pub fn detect(data: &[u8]) -> Option<Self> {
        let r = Reader::little(data);
        Some(match data.get(..4)? {
            b"GECR" => Self::Cuts,
            b"TSCB" => Self::Tiles,
            b"ATRA" => Self::Distances,
            b"AGST" => Self::Groups,
            b"BNSH" | b"FSHA" | b"BAHS" | b"Gfx2" => Self::Shader,
            _ if is_rumble(r, data.len()).unwrap_or(false) => Self::Rumble,
            _ if is_heights(r, data.len()).unwrap_or(false) => Self::Heights,
            _ if blurs(r, data.len()).is_ok() => Self::Blur,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rumble => "Vibration",
            Self::Blur => "Weapon blur",
            Self::Cuts => "Cutscene cuts",
            Self::Heights => "Map heights",
            Self::Tiles => "Ground tiles",
            Self::Distances => "Sound distances",
            Self::Groups => "Sound groups",
            Self::Shader => "Shader",
        }
    }

    pub fn is_editable(self) -> bool {
        self != Self::Shader
    }
}

fn is_rumble(r: Reader<'_>, len: usize) -> Result<bool> {
    let head = r.offset(0)?;
    let known = matches!(head, 4 | 12 | 16) && r.u16(4)? == 3 && r.u16(6)? > 0;
    Ok(known && r.offset(4 + head)? + 8 + head == len)
}

fn is_heights(r: Reader<'_>, len: usize) -> Result<bool> {
    let (w, h) = (r.offset(0)?, r.offset(4)?);
    let fits = (2..5000).contains(&w) && (2..5000).contains(&h) && w * h * 8 + 16 == len;
    Ok(fits && r.u64(8)? == 0)
}

fn map(fields: Vec<(&str, Node)>) -> Node {
    Node::Map(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn floats(r: Reader<'_>, at: usize, count: usize) -> Result<Node> {
    let items = (0..count).map(|i| Ok(Node::f32(at + i * 4, r.u32(at + i * 4)?)));
    Ok(Node::List(items.collect::<Result<_>>()?))
}

fn rows(count: usize, row: impl FnMut(usize) -> Result<Node>) -> Result<Node> {
    Ok(Node::List((0..count).map(row).collect::<Result<_>>()?))
}

pub(crate) fn read(kind: Extra, data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    match kind {
        Extra::Rumble => rumble(r),
        Extra::Blur => {
            let list = blurs(r, data.len())?.into_iter().map(|(at, count)| {
                let edge = |i| floats(r, at + NAME + 12 + i * 48, 12);
                Ok(map(vec![
                    ("Name", Node::fit(at, NAME, r)?),
                    ("From", Node::fixed(r.u32(at + NAME)?)),
                    ("To", Node::fixed(r.u32(at + NAME + 4)?)),
                    ("Edges", rows(count, edge)?),
                ]))
            });
            let list = list.collect::<Result<_>>()?;
            Ok(map(vec![("Attacks", Node::List(list))]))
        }
        Extra::Cuts => cuts(r, data.len()),
        Extra::Heights => {
            let (w, h) = (r.offset(0)?, r.offset(4)?);
            let cell = |i| floats(r, 16 + i * 8, 2);
            Ok(map(vec![(
                "Rows",
                rows(h, |y| rows(w, |x| cell(y * w + x)))?,
            )]))
        }
        Extra::Tiles => tiles(r),
        Extra::Distances => distances(r, data.len()),
        Extra::Groups => groups(data),
        Extra::Shader => shader(data),
    }
}

pub(crate) fn build(kind: Extra, data: &[u8], doc: &Doc) -> Option<Result<Vec<u8>>> {
    match kind {
        Extra::Rumble => Some(build_rumble(data, doc)),
        Extra::Groups => Some(build_groups(data, doc)),
        _ => None,
    }
}

fn rumble(r: Reader<'_>) -> Result<Node> {
    let head = r.offset(0)?;
    let mut fields = vec![("Rate", Node::fixed(r.u16(6)?))];
    for (i, name) in ["LoopStart", "LoopEnd", "LoopPause"]
        .into_iter()
        .enumerate()
    {
        if head >= 8 + i * 4 {
            fields.push((name, Node::fixed(r.u32(8 + i * 4)?)));
        }
    }
    let start = 8 + head;
    let row = |i: usize| {
        let bytes = r.slice(start + i * 4, 4)?;
        Ok(Node::List(bytes.iter().map(Node::fixed).collect()))
    };
    // stärke und tonhöhe vom tiefen motor, dann vom hohen
    fields.push(("Samples", rows(r.offset(4 + head)? / 4, row)?));
    Ok(map(fields))
}

fn build_rumble(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    let r = Reader::little(data);
    let head = r.offset(0)?;
    let loops = ["LoopStart", "LoopEnd", "LoopPause"];
    let loops = &loops[..(head - 4) / 4];
    let mut names = vec!["Rate"];
    names.extend(loops);
    names.push("Samples");
    only(doc, &names)?;
    let mut out = data[..6].to_vec();
    out.extend(parse_int::<u16>(need(doc, "Rate")?)?.to_le_bytes());
    for name in loops {
        out.extend(parse_int::<u32>(need(doc, name)?)?.to_le_bytes());
    }
    let samples = list(doc.get("Samples"))?;
    out.extend((samples.len() as u32 * 4).to_le_bytes());
    for sample in samples {
        let values = list(Some(sample))?;
        if values.len() != 4 {
            return sample.error("Four numbers are expected here");
        }
        for value in values {
            out.push(parse_int::<u8>(value)?);
        }
    }
    Ok(out)
}

/// Wo jeder Schlag anfängt und wie viele Zeilen er hat
fn blurs(r: Reader<'_>, len: usize) -> Result<Vec<(usize, usize)>> {
    let bad = || invalid("This is no weapon blur");
    let count = r.offset(0)?;
    if count == 0 || count > len / (NAME + 16) || r.offset(4)? != 4 + count * 4 {
        return bad();
    }
    let mut out = Vec::new();
    let mut end = 4 + count * 4;
    for i in 0..count {
        let at = r.offset(4 + i * 4)?;
        if at != end {
            return bad();
        }
        let (from, to) = (r.offset(at + NAME)?, r.offset(at + NAME + 4)?);
        let rows = r.offset(at + NAME + 8)?;
        if to.checked_sub(from).and_then(|n| n.checked_mul(STEPS)) != Some(rows) || rows > len {
            return bad();
        }
        end = at + NAME + 12 + rows * 48;
        out.push((at, rows));
    }
    if end == len { Ok(out) } else { bad() }
}

fn cuts(r: Reader<'_>, len: usize) -> Result<Node> {
    if r.u32(4)? != 0x1002 || r.offset(12)? + 16 > len {
        return invalid("This version of cutscene cuts is unknown");
    }
    let cut = |i: usize| {
        let at = 16 + r.offset(16 + i * 4)?;
        let mut start = at + 8;
        let part = |_| {
            let own = start;
            let size = r.offset(own + 8)?;
            r.slice(own + 12, size)?;
            start += 12 + size;
            let point = |k| floats(r, own + 12 + k * 12, 3);
            Ok(map(vec![
                ("From", Node::u32(own, r.u32(own)?)),
                ("To", Node::u32(own + 4, r.u32(own + 4)?)),
                ("Points", rows(size / 12, point)?),
            ]))
        };
        let count = r.offset(at + 4)?.min(len);
        Ok(map(vec![
            ("Frame", Node::f32(at, r.u32(at)?)),
            ("Parts", rows(count, part)?),
        ]))
    };
    Ok(map(vec![("Cuts", rows(r.offset(8)?.min(len), cut)?)]))
}

fn tiles(r: Reader<'_>) -> Result<Node> {
    let list = 0x78 + r.offset(0x78)?;
    let tile = |i: usize| {
        let at = list + i * 4;
        let at = at + r.offset(at)?;
        let name = at + 96;
        Ok(map(vec![
            ("Name", Node::name(r.c_str(name + r.offset(name)?)?)),
            ("X", Node::f32(at, r.u32(at)?)),
            ("Z", Node::f32(at + 4, r.u32(at + 4)?)),
            ("Size", Node::f32(at + 8, r.u32(at + 8)?)),
            ("Values", floats(r, at + 12, 8)?),
        ]))
    };
    let count = r.offset(0x38)?.min(r.data.len());
    Ok(map(vec![
        ("Scale", Node::f32(0x10, r.u32(0x10)?)),
        ("Height", Node::f32(0x14, r.u32(0x14)?)),
        ("Tiles", rows(count, tile)?),
    ]))
}

/// Erst eine Tabelle mit den Prüfsummen der Namen, dahinter fünf Kurvenstücke pro Ton
fn distances(r: Reader<'_>, len: usize) -> Result<Node> {
    if r.u32(4)? != 2 || len < SOUNDS || !(len - SOUNDS).is_multiple_of(SOUND) {
        return invalid("This version of sound distances is unknown");
    }
    let count = (len - SOUNDS) / SOUND;
    let mut names = vec![0; count];
    for i in 0..65536 {
        let at = 16 + i * 8;
        let (index, name) = (usize::from(r.u16(at + 2)?), r.u32(at + 4)?);
        if name != 0
            && let Some(slot) = names.get_mut(index)
        {
            *slot = name;
        }
    }
    let row = |i: usize| {
        let at = SOUNDS + i * 20;
        let curve = |k: usize| {
            let link = r.u32(at + k * 4)?;
            let size = [0, 4, 2, 4, 2, 5].get((link >> 24) as usize).copied();
            floats(r, at + (link & 0xff_ffff) as usize, size.unwrap_or(0))
        };
        Ok(map(vec![
            ("Sound", Node::fixed(format!("0x{:08x}", names[i]))),
            ("Curves", rows(5, curve)?),
        ]))
    };
    Ok(map(vec![("Sounds", rows(count, row)?)]))
}

/// Jeder Block fängt mit seinem Namen und seiner Länge an.
fn chunks(data: &[u8]) -> Result<Vec<&[u8]>> {
    let r = Reader::little(data);
    let mut out = Vec::new();
    for (i, name) in CHUNKS.iter().enumerate() {
        let at = r.offset(12 + i * 4)?;
        if r.slice(at, 4)? != *name {
            return invalid("These sound groups have an unknown layout");
        }
        out.push(r.slice(at + 8, r.offset(at + 4)?)?);
    }
    Ok(out)
}

fn from_doc(doc: Doc) -> Node {
    use crate::text::Kind;
    match doc.kind {
        Kind::Map(items) => {
            let items = items.into_iter().map(|(k, d)| (k, from_doc(d)));
            Node::Map(items.collect())
        }
        Kind::List(items) => Node::List(items.into_iter().map(from_doc).collect()),
        Kind::Scalar { .. } => Node::Leaf(doc, None),
    }
}

fn groups(data: &[u8]) -> Result<Node> {
    let chunks = chunks(data)?;
    let mut names = Vec::new();
    let r = Reader::little(chunks[5]);
    let mut at = 0;
    while at < chunks[5].len() {
        let name = r.c_str(at)?;
        at += name.len() + 1;
        if !(name.is_empty() && at >= chunks[5].len()) {
            names.push(Node::name(name));
        }
    }
    let block =
        |i: usize| -> Result<Node> { Ok(from_doc(byml::to_doc(&Byml::parse(chunks[i])?.root))) };
    Ok(map(vec![
        ("Names", Node::List(names)),
        ("Mixing", block(2)?),
        ("Rules", block(3)?),
        ("Settings", block(4)?),
    ]))
}

fn build_groups(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    let r = Reader::little(data);
    let parts = chunks(data)?;
    only(doc, &["Names", "Mixing", "Rules", "Settings"])?;
    let old = groups(data)?;
    let wanted = need(doc, "Names")?;
    if let Node::Map(items) = &old {
        items[0].1.same(wanted)?;
    }
    let mut out = data[..r.offset(12)?].to_vec();
    for (i, name) in CHUNKS.iter().enumerate() {
        let new = match i {
            2..=4 => {
                let field = ["Mixing", "Rules", "Settings"][i - 2];
                let new = byml::from_doc(need(doc, field)?)?;
                let old = Byml::parse(parts[i])?;
                if new == old.root {
                    parts[i].to_vec()
                } else {
                    Byml { root: new, ..old }.write()?
                }
            }
            _ => parts[i].to_vec(),
        };
        out.resize(out.len().next_multiple_of(4), 0);
        let at = out.len() as u32;
        out[12 + i * 4..16 + i * 4].copy_from_slice(&at.to_le_bytes());
        out.extend(*name);
        out.extend((new.len() as u32).to_le_bytes());
        out.extend(new);
    }
    let whole = out.len() as u32;
    out[8..12].copy_from_slice(&whole.to_le_bytes());
    Ok(out)
}

/// Shader sind fertige Programme für den Grafikchip, lesbar sind darin nur die Namen.
fn shader(data: &[u8]) -> Result<Node> {
    let mut names: Vec<String> = Vec::new();
    let pool = memchr::memmem::find(data, b"_STR\0\0\0\0");
    match pool.filter(|_| !data.starts_with(b"BAHS") && !data.starts_with(b"Gfx2")) {
        Some(pool) => {
            let r = Reader::little(data);
            let mut at = pool + 20;
            for _ in 0..=r.offset(pool + 16)?.min(data.len()) {
                let len = usize::from(r.u16(at)?);
                let text = String::from_utf8_lossy(r.slice(at + 2, len)?);
                names.push(text.into_owned());
                at = (at + 3 + len).next_multiple_of(2);
            }
        }
        None => {
            let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
            let mut at = 0;
            while at < data.len() {
                let len = data[at..].iter().take_while(|b| word(b)).count();
                let text = &data[at..at + len];
                let real = len > 5 && text[0].is_ascii_alphabetic() && text.contains(&b'_')
                    || len > 5 && matches!(text, [b'a' | b'c' | b'u', b'A'..=b'Z', ..]);
                if real && data.get(at + len) == Some(&0) {
                    names.push(String::from_utf8_lossy(text).into_owned());
                }
                at += len + 1;
            }
        }
    }
    names.retain(|n| !n.is_empty());
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|n| seen.insert(n.clone()));
    let kind = match &data[..4] {
        b"BNSH" => "Compiled shader (BNSH)",
        b"FSHA" => "Compiled shaders of the materials (BFSHA)",
        b"BAHS" => "Compiled shaders of the engine (SHARCB)",
        _ => "Shader for the Wii U, the Switch does not use it",
    };
    Ok(map(vec![
        ("Kind", Node::name(kind)),
        ("Bytes", Node::fixed(data.len())),
        (
            "Names",
            Node::List(names.into_iter().map(Node::name).collect()),
        ),
    ]))
}
