//! Menüs: Aufbau (`.bflyt`) und ihre Bewegungen (`.bflan`), Version 9
use std::collections::HashMap;

use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    text::{Doc, Kind, parse_f32, parse_int},
    tree::{Fields, Node},
};

/// Art, Anfang und Größe mit Kopf
#[derive(Clone, Copy, Debug)]
struct Section {
    kind: [u8; 4],
    at: usize,
    size: usize,
}

fn sections(data: &[u8]) -> Result<Vec<Section>> {
    let r = Reader::little(data);
    if r.u16(4)? != 0xfeff || r.u32(8)? != 0x0900_0000 || r.offset(12)? != data.len() {
        return invalid("This menu version is unknown");
    }
    let mut at = r.offset(6)? & 0xffff;
    let mut out = Vec::new();
    for _ in 0..r.u16(16)? {
        let size = r.offset(at + 4)?;
        if size < 8 {
            return Err(Error::Truncated(at));
        }
        r.slice(at, size)?;
        out.push(Section {
            kind: r.array(at)?,
            at,
            size,
        });
        at += size;
    }
    if at != data.len() {
        return invalid("The menu file has an unknown layout");
    }
    Ok(out)
}

const PANES: [&[u8; 4]; 8] = [
    b"pan1", b"pic1", b"txt1", b"wnd1", b"prt1", b"bnd1", b"ali1", b"scr1",
];

fn floats(r: &Reader<'_>, at: usize, count: usize) -> Result<Node> {
    let list = (0..count).map(|i| Ok(Node::f32(at + i * 4, r.u32(at + i * 4)?)));
    Ok(Node::List(list.collect::<Result<_>>()?))
}

fn color(r: &Reader<'_>, at: usize) -> Result<Node> {
    Ok(Node::hex(at, r.slice(at, 4)?))
}

fn names(r: &Reader<'_>, s: &Section) -> Result<Vec<String>> {
    let base = s.at + 12;
    let count = usize::from(r.u16(s.at + 8)?);
    let name = |i| Ok(r.c_str(base + r.offset(base + i * 4)?)?.to_owned());
    (0..count).map(name).collect()
}

fn wide(r: &Reader<'_>, at: usize, len: usize) -> Result<String> {
    let units = r.slice(at, len)?.as_chunks::<2>().0.iter();
    let units: Vec<u16> = units.map(|c| u16::from_le_bytes(*c)).collect();
    let text = String::from_utf16_lossy(&units);
    Ok(text.trim_end_matches('\0').to_owned())
}

fn pick(names: &[String], index: u16) -> String {
    let index = usize::from(index);
    names.get(index).cloned().unwrap_or_else(|| "-".into())
}

fn pane(
    r: &Reader<'_>,
    s: &Section,
    id: usize,
    materials: &[String],
    fonts: &[String],
) -> Result<Node> {
    let at = s.at;
    let mut out = Fields::default();
    out.add("Id", Node::fixed(id));
    let kind = match &s.kind {
        b"pic1" => "Picture",
        b"txt1" => "Text",
        b"wnd1" => "Window",
        b"prt1" => "Part",
        b"bnd1" => "Bounds",
        b"ali1" => "Alignment",
        b"scr1" => "Scissor",
        _ => "Pane",
    };
    out.add("Kind", Node::fixed(kind));
    out.add("Name", Node::fit(at + 12, 24, *r)?);
    out.add("Flags", Node::int(at + 8, 1, false, *r)?);
    out.add("Origin", Node::int(at + 9, 1, false, *r)?);
    out.add("Alpha", Node::int(at + 10, 1, false, *r)?);
    out.add("Position", floats(r, at + 0x2c, 3)?);
    out.add("Rotation", floats(r, at + 0x38, 3)?);
    out.add("Scale", floats(r, at + 0x44, 2)?);
    out.add("Size", floats(r, at + 0x4c, 2)?);
    let base = at + 0x54;
    let picture = |out: &mut Fields, base: usize| -> Result<()> {
        let colors = (0..4)
            .map(|i| color(r, base + i * 4))
            .collect::<Result<_>>()?;
        out.add("Colors", Node::List(colors));
        out.add("Material", Node::int(base + 16, 2, false, *r)?);
        out.add(
            "MaterialName",
            Node::name(pick(materials, r.u16(base + 16)?)),
        );
        for i in 0..usize::from(r.u8(base + 18)?) {
            out.add(format!("TextureMap{i}"), floats(r, base + 20 + i * 32, 8)?);
        }
        Ok(())
    };
    match &s.kind {
        b"pic1" => picture(&mut out, base)?,
        b"txt1" => {
            let len = usize::from(r.u16(base + 2)?);
            let text = r.offset(base + 16)?;
            if text != 0 && len > 0 {
                out.add("Text", Node::wide(base, wide(r, at + text, len)?));
            }
            out.add("MaxLength", Node::int(base, 2, false, *r)?);
            out.add("Material", Node::int(base + 4, 2, false, *r)?);
            out.add(
                "MaterialName",
                Node::name(pick(materials, r.u16(base + 4)?)),
            );
            out.add("Font", Node::int(base + 6, 2, false, *r)?);
            out.add("FontName", Node::name(pick(fonts, r.u16(base + 6)?)));
            out.add("Alignment", Node::int(base + 8, 1, false, *r)?);
            out.add("LineAlignment", Node::int(base + 9, 1, false, *r)?);
            out.add("Italic", Node::f32(base + 12, r.u32(base + 12)?));
            out.add("ColorTop", color(r, base + 20)?);
            out.add("ColorBottom", color(r, base + 24)?);
            out.add("FontSize", floats(r, base + 28, 2)?);
            out.add("LetterSpacing", Node::f32(base + 36, r.u32(base + 36)?));
            out.add("LineSpacing", Node::f32(base + 40, r.u32(base + 40)?));
            out.add("ShadowPosition", floats(r, base + 48, 2)?);
            out.add("ShadowScale", floats(r, base + 56, 2)?);
            out.add("ShadowColorTop", color(r, base + 64)?);
            out.add("ShadowColorBottom", color(r, base + 68)?);
            out.add("ShadowItalic", Node::f32(base + 72, r.u32(base + 72)?));
        }
        b"wnd1" => {
            for (i, name) in ["Stretch", "FrameSize"].into_iter().enumerate() {
                let list = (0..4).map(|k| Node::int(base + i * 8 + k * 2, 2, false, *r));
                out.add(name, Node::List(list.collect::<Result<_>>()?));
            }
            picture(&mut out, at + r.offset(base + 20)?)?;
            let table = at + r.offset(base + 24)?;
            let mut frames = Vec::new();
            for i in 0..usize::from(r.u8(base + 16)?) {
                let at = at + r.offset(table + i * 4)?;
                let mut frame = Fields::default();
                frame.add("Material", Node::int(at, 2, false, *r)?);
                frame.add("MaterialName", Node::name(pick(materials, r.u16(at)?)));
                frame.add("Flip", Node::int(at + 2, 1, false, *r)?);
                frames.push(frame.done());
            }
            out.add("Frames", Node::List(frames));
        }
        b"prt1" => {
            let count = r.offset(base)?;
            let name = base + 12 + count.min(1000) * 40;
            out.add("Magnify", floats(r, base + 4, 2)?);
            let len = r.c_bytes(name)?.len();
            // danach wird auf vier aufgefüllt, so lang darf der neue name sein
            out.add("Part", Node::fit(name, (len + 1).next_multiple_of(4), *r)?);
            let mut properties = Vec::new();
            for i in 0..count.min(1000) {
                properties.push(Node::fit(base + 12 + i * 40, 24, *r)?);
            }
            out.add("Overrides", Node::List(properties));
        }
        b"ali1" => out.add("Data", Node::hex(base, r.slice(base, s.size - 0x54)?)),
        _ => {}
    }
    Ok(out.done())
}

fn user_data(r: &Reader<'_>, s: &Section) -> Result<Node> {
    let mut out = Fields::default();
    for i in 0..usize::from(r.u16(s.at + 8)?) {
        let at = s.at + 12 + i * 12;
        let name = r.c_str(at + r.offset(at)?)?;
        let (place, count) = (at + r.offset(at + 4)?, usize::from(r.u16(at + 8)?));
        out.add(
            name,
            match r.u8(at + 10)? {
                0 => Node::text(at + 4, r.c_str(place)?),
                1 => {
                    let list = (0..count).map(|k| Node::int(place + k * 4, 4, true, *r));
                    Node::List(list.collect::<Result<_>>()?)
                }
                2 => floats(r, place, count)?,
                kind => Node::fixed(format!("(type {kind})")),
            },
        );
    }
    Ok(out.done())
}

fn materials(r: &Reader<'_>, s: &Section) -> Result<(Vec<String>, Node)> {
    let count = usize::from(r.u16(s.at + 8)?);
    let start = |i: usize| Ok::<_, Error>(s.at + r.offset(s.at + 12 + i * 4)?);
    let (mut names, mut list) = (Vec::new(), Vec::new());
    for i in 0..count {
        let at = start(i)?;
        let end = if i + 1 < count {
            start(i + 1)?
        } else {
            s.at + s.size
        };
        let rest = end.checked_sub(at + 28).ok_or(Error::Truncated(at))?;
        let mut one = Fields::default();
        one.add("Id", Node::fixed(i));
        one.add("Name", Node::fit(at, 28, *r)?);
        one.add("Data", Node::hex(at + 28, r.slice(at + 28, rest)?));
        names.push(String::from_utf8_lossy(until_zero(r.slice(at, 28)?)).into_owned());
        list.push(one.done());
    }
    Ok((names, Node::List(list)))
}

fn until_zero(bytes: &[u8]) -> &[u8] {
    bytes.split(|b| *b == 0).next().unwrap_or(bytes)
}

fn string_list(names: &[String]) -> Node {
    Node::List(names.iter().map(Node::name).collect())
}

pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let all = sections(data)?;
    let mut out = Fields::default();
    let (mut fonts, mut names_of) = (Vec::new(), Vec::new());
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    let mut groups = Vec::new();
    for (id, s) in all.iter().enumerate() {
        match &s.kind {
            b"lyt1" => {
                out.add("Name", Node::name(r.c_str(s.at + 28)?));
                out.add("Size", floats(&r, s.at + 12, 2)?);
                out.add("PartSize", floats(&r, s.at + 20, 2)?);
            }
            b"txl1" => out.add("Textures", string_list(&names(&r, s)?)),
            b"fnl1" => {
                fonts = names(&r, s)?;
                out.add("Fonts", string_list(&fonts));
            }
            b"mat1" => {
                let (names, list) = materials(&r, s)?;
                names_of = names;
                out.add("Materials", list);
            }
            b"pas1" => stack.push(Vec::new()),
            b"pae1" => {
                let children = stack.pop().filter(|_| !stack.is_empty());
                let Some(children) = children else {
                    return invalid("The panes of this menu are mixed up");
                };
                if let Some(Node::Map(parent)) = stack.last_mut().and_then(|l| l.last_mut()) {
                    parent.push(("Children".into(), Node::List(children)));
                }
            }
            b"usd1" => {
                let node = user_data(&r, s)?;
                match stack.last_mut().and_then(|l| l.last_mut()) {
                    _ if node.is_empty() => {}
                    Some(Node::Map(owner)) => owner.push(("UserData".into(), node)),
                    _ => out.add("UserData", node),
                }
            }
            b"grp1" => {
                let count = usize::from(r.u16(s.at + 42)?);
                let mut group = Fields::default();
                group.add("Name", Node::fit(s.at + 8, 33, r)?);
                let panes = (0..count).map(|i| Node::fit(s.at + 44 + i * 24, 24, r));
                group.add("Panes", Node::List(panes.collect::<Result<_>>()?));
                groups.push(group.done());
            }
            kind if PANES.contains(&kind) => {
                let node = pane(&r, s, id, &names_of, &fonts)?;
                if let Some(list) = stack.last_mut() {
                    list.push(node);
                }
            }
            _ => {}
        }
    }
    out.add("Panes", Node::List(stack.swap_remove(0)));
    out.add("Groups", Node::List(groups));
    Ok(out.done())
}

fn same_id(doc: &Doc) -> Result<usize> {
    match doc.get("Id") {
        Some(id) => parse_int(id),
        None => doc.error("“Id” is missing. It tells which original this entry is based on"),
    }
}

fn items<'a>(doc: &'a Doc, key: &str) -> Result<&'a [Doc]> {
    match doc.get(key).map(|d| &d.kind) {
        None => Ok(&[]),
        Some(Kind::List(list)) => Ok(list),
        Some(_) => doc.error(format!("“{key}” must be a list")),
    }
}

/// Baut die Datei mit Teilen der alten so um, dass ihre Form zum Text passt. Kopien bekommen im
/// Text ihre neue Nummer, danach werden nur noch Werte verglichen.
pub fn reshape(data: &[u8], doc: &mut Doc) -> Result<Vec<u8>> {
    let all = sections(data)?;
    let r = Reader::little(data);
    let is_pane = |s: &Section| PANES.contains(&&s.kind);
    let Some(first) = all.iter().position(is_pane) else {
        return doc.error("This menu has no panes");
    };
    let last = all.iter().rposition(|s| is_pane(s) || s.kind == *b"pae1");
    let last = last.unwrap_or(first);
    let mut out: Vec<Vec<u8>> = Vec::new();
    let raw = |s: &Section| data[s.at..s.at + s.size].to_vec();
    for s in &all[..first] {
        let list = match &s.kind {
            b"txl1" => Some("Textures"),
            b"fnl1" => Some("Fonts"),
            _ => None,
        };
        out.push(match list {
            Some(key) => {
                let new = strings(items(doc, key)?)?;
                let old = names(&r, s)?;
                if new.len() < old.len() {
                    return doc.error(format!("{key} can only be added, others count on them"));
                }
                if new == old {
                    raw(s)
                } else {
                    name_section(s.kind, &new)
                }
            }
            None if s.kind == *b"mat1" => material_section(data, s, items(doc, "Materials")?)?,
            None => raw(s),
        });
    }
    // was direkt hinter einem fenster steht, gehört dazu
    let mut owned: HashMap<usize, Vec<Vec<u8>>> = HashMap::new();
    let mut owner = first;
    for (i, s) in all.iter().enumerate().take(last + 1).skip(first) {
        if is_pane(s) {
            owner = i;
        }
        if !matches!(&s.kind, b"pas1" | b"pae1") {
            owned.entry(owner).or_default().push(raw(s));
        }
    }
    fn walk(
        docs: &mut [Doc],
        owned: &HashMap<usize, Vec<Vec<u8>>>,
        out: &mut Vec<Vec<u8>>,
    ) -> Result<()> {
        for doc in docs {
            let id = same_id(doc)?;
            let Some(parts) = owned.get(&id) else {
                return doc.error(format!("There is no pane with Id {id}"));
            };
            let new = out.len();
            out.extend(parts.iter().cloned());
            let Kind::Map(fields) = &mut doc.kind else {
                continue;
            };
            for (key, value) in fields {
                if key == "Id" {
                    value.kind = Doc::plain(new).kind;
                }
                if let ("Children", Kind::List(children)) = (key.as_str(), &mut value.kind)
                    && !children.is_empty()
                {
                    out.push(b"pas1\x08\0\0\0".to_vec());
                    walk(children, owned, out)?;
                    out.push(b"pae1\x08\0\0\0".to_vec());
                }
            }
        }
        Ok(())
    }
    if let Kind::Map(fields) = &mut doc.kind {
        for (key, value) in fields {
            if let ("Panes", Kind::List(panes)) = (key.as_str(), &mut value.kind) {
                walk(panes, &owned, &mut out)?;
            }
            if let ("Materials", Kind::List(list)) = (key.as_str(), &mut value.kind) {
                for (i, material) in list.iter_mut().enumerate() {
                    if let Kind::Map(fields) = &mut material.kind
                        && let Some((_, id)) = fields.iter_mut().find(|f| f.0 == "Id")
                    {
                        id.kind = Doc::plain(i).kind;
                    }
                }
            }
        }
    }
    out.extend(all[last + 1..].iter().map(raw));
    let Ok(count) = u16::try_from(out.len()) else {
        return doc.error("The menu has too many panes");
    };
    let mut new = data[..all[0].at].to_vec();
    new[16..18].copy_from_slice(&count.to_le_bytes());
    new.extend(out.concat());
    let size = new.len() as u32;
    new[12..16].copy_from_slice(&size.to_le_bytes());
    Ok(new)
}

fn strings(docs: &[Doc]) -> Result<Vec<String>> {
    let one = |d: &Doc| match &d.kind {
        Kind::Scalar { text, .. } if !text.contains('\0') => Ok(text.clone()),
        _ => d.error("A name is expected here"),
    };
    docs.iter().map(one).collect()
}

fn finish(mut section: Vec<u8>) -> Vec<u8> {
    section.resize(section.len().next_multiple_of(4), 0);
    let size = section.len() as u32;
    section[4..8].copy_from_slice(&size.to_le_bytes());
    section
}

fn name_section(kind: [u8; 4], names: &[String]) -> Vec<u8> {
    let mut out = [&kind[..], &[0; 4], &(names.len() as u32).to_le_bytes()].concat();
    let mut place = names.len() * 4;
    for name in names {
        out.extend((place as u32).to_le_bytes());
        place += name.len() + 1;
    }
    for name in names {
        out.extend(name.as_bytes());
        out.push(0);
    }
    finish(out)
}

fn material_section(data: &[u8], s: &Section, docs: &[Doc]) -> Result<Vec<u8>> {
    let r = Reader::little(data);
    let count = usize::from(r.u16(s.at + 8)?);
    let mut starts = Vec::new();
    for i in 0..count {
        starts.push(r.offset(s.at + 12 + i * 4)?);
    }
    starts.push(s.size);
    if docs.len() < count {
        return invalid("Materials can only be added, panes count on them");
    }
    let mut out = [&s.kind[..], &[0; 4], &(docs.len() as u32).to_le_bytes()].concat();
    out.resize(12 + docs.len() * 4, 0);
    for (i, doc) in docs.iter().enumerate() {
        let id = same_id(doc)?;
        if id >= count {
            return doc.error(format!("There is no material with Id {id}"));
        }
        let place = out.len() as u32;
        out[12 + i * 4..16 + i * 4].copy_from_slice(&place.to_le_bytes());
        let len = starts[id + 1].checked_sub(starts[id]);
        out.extend(r.slice(s.at + starts[id], len.ok_or(Error::Truncated(s.at))?)?);
    }
    Ok(finish(out))
}

/// Hängt einen Text hinten an seinen Abschnitt. Wird von hinten nach vorne aufgerufen, dann
/// stimmen die übrigen Adressen noch.
pub fn add_text(data: &mut Vec<u8>, at: usize, text: &str, is_wide: bool) -> Result<()> {
    let all = sections(data)?;
    let Some(s) = all.iter().find(|s| (s.at..s.at + s.size).contains(&at)) else {
        return Err(Error::Truncated(at));
    };
    let mut bytes: Vec<u8> = if is_wide {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        text.as_bytes().to_vec()
    };
    bytes.resize(bytes.len() + if is_wide { 2 } else { 1 }, 0);
    let end = s.at + s.size;
    // sonst zählt ab dem eintrag, bei fenstertexten ab dem abschnitt
    let (field, base) = if is_wide {
        (at + 16, s.at)
    } else {
        (at, at - 4)
    };
    if is_wide {
        let Ok(len) = u16::try_from(bytes.len()) else {
            return invalid("This text is too long");
        };
        let limit = u16::from_le_bytes([data[at], data[at + 1]]).max(len);
        data[at..at + 2].copy_from_slice(&limit.to_le_bytes());
        data[at + 2..at + 4].copy_from_slice(&len.to_le_bytes());
    } else {
        data[at + 4..at + 6].copy_from_slice(&(text.len() as u16).to_le_bytes());
    }
    data[field..field + 4].copy_from_slice(&((end - base) as u32).to_le_bytes());
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let size = (s.size + bytes.len()) as u32;
    data[s.at + 4..s.at + 8].copy_from_slice(&size.to_le_bytes());
    data.splice(end..end, bytes);
    let total = data.len() as u32;
    data[12..16].copy_from_slice(&total.to_le_bytes());
    Ok(())
}

const TAGS: [(&[u8; 4], &str); 9] = [
    (b"FLPA", "Placement"),
    (b"FLVI", "Visibility"),
    (b"FLVC", "VertexColor"),
    (b"FLMC", "MaterialColor"),
    (b"FLTS", "TextureTransform"),
    (b"FLTP", "TexturePattern"),
    (b"FLIM", "IndirectTexture"),
    (b"FLPS", "FontShadow"),
    (b"FLDS", "DropShadow"),
];

const PLACEMENT: [&str; 10] = [
    "PositionX",
    "PositionY",
    "PositionZ",
    "RotationX",
    "RotationY",
    "RotationZ",
    "ScaleX",
    "ScaleY",
    "Width",
    "Height",
];

fn curve(r: &Reader<'_>, at: usize, names: &[&str]) -> Result<Node> {
    let mut out = Fields::default();
    out.add("Index", Node::int(at, 1, false, *r)?);
    out.add("Target", Node::int(at + 1, 1, false, *r)?);
    if let Some(name) = names.get(usize::from(r.u8(at + 1)?)) {
        out.add("TargetName", Node::fixed(name));
    }
    let kind = r.u16(at + 2)?;
    let first = at + r.offset(at + 8)?;
    let mut keys = Vec::new();
    for i in 0..usize::from(r.u16(at + 4)?) {
        keys.push(Node::List(match kind {
            1 => {
                let at = first + i * 8;
                vec![Node::f32(at, r.u32(at)?), Node::int(at + 4, 2, false, *r)?]
            }
            2 => {
                let part = |k: usize| {
                    let at = first + i * 12 + k * 4;
                    Ok::<_, Error>(Node::f32(at, r.u32(at)?))
                };
                vec![part(0)?, part(1)?, part(2)?]
            }
            _ => return invalid(format!("Unknown curve at byte {at:#x}")),
        }));
    }
    // frame, wert und bei weichen kurven noch die steigung
    out.add(
        "Curve",
        Node::fixed(if kind == 1 { "Steps" } else { "Smooth" }),
    );
    out.add("Keys", Node::List(keys));
    Ok(out.done())
}

pub fn read_animation(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let mut out = Fields::default();
    for s in sections(data)? {
        let at = s.at;
        if s.kind == *b"pat1" {
            out.add("Name", Node::name(r.c_str(at + r.offset(at + 12)?)?));
            out.add("Order", Node::int(at + 8, 2, false, r)?);
            out.add("Start", Node::int(at + 24, 2, true, r)?);
            out.add("End", Node::int(at + 26, 2, true, r)?);
            out.add("AffectsChildren", Node::byte_bool(at + 28, r.u8(at + 28)?));
            let first = at + r.offset(at + 16)?;
            let count = usize::from(r.u16(at + 10)?);
            let groups = (0..count).map(|i| Node::fit(first + i * 36, 33, r));
            out.add("Groups", Node::List(groups.collect::<Result<_>>()?));
        }
        if s.kind != *b"pai1" {
            continue;
        }
        out.add("Frames", Node::int(at + 8, 2, false, r)?);
        out.add("Loop", Node::byte_bool(at + 10, r.u8(at + 10)?));
        let mut textures = Vec::new();
        for i in 0..usize::from(r.u16(at + 12)?) {
            textures.push(Node::name(r.c_str(at + 20 + r.offset(at + 20 + i * 4)?)?));
        }
        out.add("Textures", Node::List(textures));
        let table = at + r.offset(at + 16)?;
        let mut entries = Vec::new();
        for i in 0..usize::from(r.u16(at + 14)?) {
            let at = at + r.offset(table + i * 4)?;
            let mut entry = Fields::default();
            let kind = r.u8(at + 29)?;
            entry.add("Id", Node::fixed(i));
            entry.add("Name", Node::fit(at, 28, r)?);
            let what = match kind {
                0 => "Pane",
                1 => "Material",
                2 => "UserData",
                _ => return invalid(format!("Unknown entry at byte {at:#x}")),
            };
            entry.add("Kind", Node::fixed(what));
            for i in 0..usize::from(r.u8(at + 28)?) {
                let mut tag = at + r.offset(at + 32 + i * 4)?;
                if kind == 2 {
                    tag = at + r.offset(tag)?;
                }
                let magic: [u8; 4] = r.array(tag)?;
                let known = TAGS.iter().find(|t| *t.0 == magic).map(|t| t.1);
                let name = known.unwrap_or("Values");
                let names: &[&str] = if name == "Placement" { &PLACEMENT } else { &[] };
                let mut curves = Vec::new();
                for i in 0..usize::from(r.u8(tag + 4)?) {
                    curves.push(curve(&r, tag + r.offset(tag + 8 + i * 4)?, names)?);
                }
                entry.add(name, Node::List(curves));
            }
            entries.push(entry.done());
        }
        out.add("Entries", Node::List(entries));
    }
    Ok(out.done())
}

/// Wie bei den Menüs: erst die Form anpassen, dann vergleichen
pub fn reshape_animation(data: &[u8], doc: &mut Doc) -> Result<Vec<u8>> {
    let r = Reader::little(data);
    let all = sections(data)?;
    let Some(s) = all.iter().find(|s| s.kind == *b"pai1").copied() else {
        return doc.error("This file contains no animation");
    };
    let old = usize::from(r.u16(s.at + 14)?);
    let table = s.at + r.offset(s.at + 16)?;
    let entries = items(doc, "Entries")?;
    let textures = strings(items(doc, "Textures")?)?;
    let mut out = data[s.at..s.at + 20].to_vec();
    let mut names = Vec::new();
    for name in &textures {
        let place = textures.len() * 4 + names.len();
        out.extend((place as u32).to_le_bytes());
        names.extend(name.as_bytes());
        names.push(0);
    }
    out.extend(names);
    out.resize(out.len().next_multiple_of(4), 0);
    let (Ok(count), Ok(pictures)) = (u16::try_from(entries.len()), u16::try_from(textures.len()))
    else {
        return doc.error("There are too many entries");
    };
    out[12..14].copy_from_slice(&pictures.to_le_bytes());
    out[14..16].copy_from_slice(&count.to_le_bytes());
    let first = out.len();
    out[16..20].copy_from_slice(&(first as u32).to_le_bytes());
    out.resize(first + entries.len() * 4, 0);
    for (i, doc) in entries.iter().enumerate() {
        let id = same_id(doc)?;
        if id >= old {
            return doc.error(format!("There is no entry with Id {id}"));
        }
        let place = out.len();
        out[first + i * 4..first + i * 4 + 4].copy_from_slice(&(place as u32).to_le_bytes());
        let start = s.at + r.offset(table + id * 4)?;
        if r.u8(start + 29)? == 2 {
            // die werte von nutzerdaten sind anders verschachtelt, die gehen nur am stück
            let mut end = s.at + s.size;
            for k in 0..old {
                let other = s.at + r.offset(table + k * 4)?;
                if other > start {
                    end = end.min(other);
                }
            }
            out.extend(r.slice(start, end - start)?);
            continue;
        }
        out.extend(entry(&r, start, doc)?);
    }
    let mut new = Vec::new();
    for section in &all {
        if section.at == s.at {
            new.extend(finish(std::mem::take(&mut out)));
        } else {
            new.extend(&data[section.at..section.at + section.size]);
        }
    }
    let mut new = [&data[..all[0].at], &new].concat();
    let size = new.len() as u32;
    new[12..16].copy_from_slice(&size.to_le_bytes());
    if let Kind::Map(fields) = &mut doc.kind
        && let Some((_, list)) = fields.iter_mut().find(|f| f.0 == "Entries")
        && let Kind::List(list) = &mut list.kind
    {
        for (i, entry) in list.iter_mut().enumerate() {
            if let Kind::Map(fields) = &mut entry.kind
                && let Some((_, id)) = fields.iter_mut().find(|f| f.0 == "Id")
            {
                id.kind = Doc::plain(i).kind;
            }
        }
    }
    Ok(new)
}

fn entry(r: &Reader<'_>, start: usize, doc: &Doc) -> Result<Vec<u8>> {
    let mut out = r.slice(start, 32)?.to_vec();
    let mut tags = Vec::new();
    if let Kind::Map(fields) = &doc.kind {
        for (key, value) in fields {
            match (TAGS.iter().find(|t| t.1 == key), &value.kind) {
                (Some((magic, _)), Kind::List(curves)) => tags.push((*magic, curves)),
                _ if ["Id", "Name", "Kind"].contains(&key.as_str()) => {}
                _ => return value.error(format!("“{key}” does not exist here")),
            }
        }
    }
    out[28] = tags.len() as u8;
    out.resize(32 + tags.len() * 4, 0);
    for (i, (magic, curves)) in tags.into_iter().enumerate() {
        let tag = out.len();
        out[32 + i * 4..36 + i * 4].copy_from_slice(&(tag as u32).to_le_bytes());
        out.extend(magic);
        out.extend((curves.len() as u8 as u32).to_le_bytes());
        out.resize(tag + 8 + curves.len() * 4, 0);
        for (k, curve) in curves.iter().enumerate() {
            let at = out.len();
            let place = tag + 8 + k * 4;
            out[place..place + 4].copy_from_slice(&((at - tag) as u32).to_le_bytes());
            let get = |key: &str| match curve.get(key) {
                Some(value) => Ok(value),
                None => curve.error(format!("“{key}” is missing")),
            };
            let smooth = match &get("Curve")?.kind {
                Kind::Scalar { text, .. } if text == "Smooth" => true,
                Kind::Scalar { text, .. } if text == "Steps" => false,
                _ => return curve.error("The curve must be Smooth or Steps"),
            };
            let keys = items(curve, "Keys")?;
            let Ok(count) = u16::try_from(keys.len()) else {
                return curve.error("There are too many keys");
            };
            out.push(parse_int(get("Index")?)?);
            out.push(parse_int(get("Target")?)?);
            out.extend(if smooth { 2u16 } else { 1 }.to_le_bytes());
            out.extend(count.to_le_bytes());
            out.extend([0, 0]);
            out.extend(12u32.to_le_bytes());
            for key in keys {
                let Kind::List(parts) = &key.kind else {
                    return key.error("A list of numbers is expected here");
                };
                match parts.as_slice() {
                    [frame, value] if !smooth => {
                        out.extend(parse_f32(frame)?.to_le_bytes());
                        out.extend(parse_int::<u16>(value)?.to_le_bytes());
                        out.extend([0, 0]);
                    }
                    [frame, value, slope] if smooth => {
                        for part in [frame, value, slope] {
                            out.extend(parse_f32(part)?.to_le_bytes());
                        }
                    }
                    _ => {
                        return key.error(
                            "Steps need [frame, value], smooth curves [frame, value, slope]",
                        );
                    }
                }
            }
        }
    }
    Ok(out)
}
