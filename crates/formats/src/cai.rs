//! Baupläne der Autobau-Fähigkeit (`.cai`) und Namenslisten (`.bstar`)
use crate::{
    Result,
    baev::{list, need, only},
    bytes::Reader,
    invalid,
    text::{Doc, Kind, parse_f32, parse_int},
    tree::Node,
};

const PARTS: usize = 12;
const PART: usize = 280;
const SLOTS: usize = 21;
const JOINTS: usize = PARTS + SLOTS * PART + 8;
const BOX: usize = 6144;
const SIZE: usize = 7840;
const NAME: usize = 152;
const PLACES: [&str; 3] = ["Place", "Place2", "Place3"];
const STILL: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn reals(r: Reader<'_>, at: usize, count: usize) -> Result<Node> {
    let items = (0..count).map(|i| Ok(Node::f32(0, r.u32(at + i * 4)?)));
    Ok(Node::List(items.collect::<Result<_>>()?))
}

pub(crate) fn read(data: &[u8]) -> Result<Node> {
    if data.len() != SIZE {
        return invalid("This blueprint has an unknown layout");
    }
    let r = Reader::little(data);
    let mut parts = Vec::new();
    for i in 0..usize::from(data[9]).min(SLOTS) {
        let at = PARTS + i * PART;
        let mut fields = vec![("Actor".into(), Node::name(r.c_str(at + NAME)?))];
        for (k, name) in PLACES.iter().enumerate() {
            let at = at + k * 48;
            let same = (0..12).all(|i| r.u32(at + i * 4).is_ok_and(|v| v == STILL[i].to_bits()));
            if k == 0 || !same {
                fields.push(((*name).into(), reals(r, at, 12)?));
            }
        }
        fields.push(("Scale".into(), Node::f32(0, r.u32(at + 144)?)));
        parts.push(Node::Map(fields));
    }
    let joints = (0..usize::from(data[10]).min(SLOTS - 1)).map(|i| {
        let at = JOINTS + i * 12;
        Node::List(vec![Node::fixed(data[at]), Node::fixed(data[at + 1])])
    });
    Ok(Node::Map(vec![
        ("Parts".into(), Node::List(parts)),
        ("Joints".into(), Node::List(joints.collect())),
        ("Low".into(), reals(r, BOX, 3)?),
        ("High".into(), reals(r, BOX + 12, 3)?),
    ]))
}

fn put_reals(out: &mut [u8], doc: &Doc) -> Result<()> {
    let items = list(Some(doc))?;
    if items.len() * 4 != out.len() {
        return doc.error(format!("{} numbers are expected here", out.len() / 4));
    }
    for (to, item) in out.as_chunks_mut::<4>().0.iter_mut().zip(items) {
        *to = parse_f32(item)?.to_le_bytes();
    }
    Ok(())
}

pub(crate) fn build(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Parts", "Joints", "Low", "High"])?;
    let mut out = data.to_vec();
    let parts = list(doc.get("Parts"))?;
    let joints = list(doc.get("Joints"))?;
    if parts.is_empty() || parts.len() > SLOTS {
        return doc.error(format!("A blueprint has 1 to {SLOTS} parts"));
    }
    if joints.len() >= SLOTS {
        return doc.error(format!("A blueprint has at most {} joints", SLOTS - 1));
    }
    out[9] = parts.len() as u8;
    out[10] = joints.len() as u8;
    for (i, part) in parts.iter().enumerate() {
        only(part, &["Actor", "Place", "Place2", "Place3", "Scale"])?;
        let out = &mut out[PARTS + i * PART..][..PART];
        let actor = need(part, "Actor")?;
        let Kind::Scalar { text, .. } = &actor.kind else {
            return actor.error("An actor name is expected here");
        };
        if text.is_empty() || text.len() > 63 {
            return actor.error("The name must have 1 to 63 characters");
        }
        let name = &mut out[NAME..];
        if name[..text.len()] != *text.as_bytes() || name[text.len()] != 0 {
            name.fill(0);
            name[..text.len()].copy_from_slice(text.as_bytes());
        }
        for (k, name) in PLACES.iter().enumerate() {
            let out = &mut out[k * 48..k * 48 + 48];
            match part.get(name) {
                Some(place) => put_reals(out, place)?,
                None if k == 0 => return part.error("“Place” is missing"),
                None => {
                    for (to, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(STILL) {
                        *to = v.to_le_bytes();
                    }
                }
            }
        }
        let scale = parse_f32(need(part, "Scale")?)?;
        out[144..148].copy_from_slice(&scale.to_le_bytes());
    }
    for (i, joint) in joints.iter().enumerate() {
        let ends = list(Some(joint))?;
        let [a, b] = ends else {
            return joint.error("Two part numbers are expected here");
        };
        for (k, end) in [a, b].into_iter().enumerate() {
            let number = parse_int::<u8>(end)?;
            if usize::from(number) >= parts.len() {
                return end.error("There is no part with this number, the first one is 0");
            }
            out[JOINTS + i * 12 + k] = number;
        }
    }
    // übrige plätze dürfen auf nix mehr zeigen
    for i in joints.len()..usize::from(data[10]).min(SLOTS - 1) {
        out[JOINTS + i * 12..][..2].fill(0);
    }
    put_reals(&mut out[BOX..BOX + 12], need(doc, "Low")?)?;
    put_reals(&mut out[BOX + 12..BOX + 24], need(doc, "High")?)?;
    Ok(out)
}

pub(crate) fn read_names(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let mut at = 12;
    let mut names = Vec::new();
    for _ in 0..r.offset(8)? {
        let name = r.c_str(at)?;
        at += name.len() + 1;
        names.push(Node::name(name));
    }
    if at != data.len() {
        return invalid("This name list has an unknown layout");
    }
    Ok(Node::Map(vec![("Names".into(), Node::List(names))]))
}

pub(crate) fn build_names(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Names"])?;
    let names = list(doc.get("Names"))?;
    let mut out = data[..8].to_vec();
    out.extend((names.len() as u32).to_le_bytes());
    for name in names {
        let Kind::Scalar { text, .. } = &name.kind else {
            return name.error("A name is expected here");
        };
        if text.contains('\0') {
            return name.error("Null characters do not work here");
        }
        out.extend(text.as_bytes());
        out.push(0);
    }
    Ok(out)
}
