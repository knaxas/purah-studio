//! Partikeleffekte (`VFXB`). Die stecken in den `.esetb.byml` in einem Haufen Bytes.
use crate::{
    Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

const NONE: usize = 0xffff_ffff;
const NAME: usize = 96;
/// So lang ist ein Emitter, wenn man seinen Kopf nicht mitzählt
const SIZE: usize = 4288;
/// Kurven über die Lebenszeit: Name, wo die Anzahl steht, wo die acht Zeilen sind
const CURVES: [(&str, usize, usize, bool); 7] = [
    ("Color", 0x80, 0x690, true),
    ("Opacity", 0x84, 0x710, false),
    ("Color2", 0x88, 0x790, true),
    ("Opacity2", 0x8c, 0x810, false),
    ("Size", 0x90, 0x8d0, true),
    ("Curve6", 0x94, 0x950, true),
    ("Curve7", 0x98, 0x9d0, true),
];
/// Welche Zeilen aus vier Werten Kommazahlen sind, bei 5975 Beispielen im Spiel nachgezählt
const REAL: [(usize, usize); 9] = [
    (0xe0, 0x140),
    (0x140, 0x148),
    (0x4a0, 0x690),
    (0x890, 0x8d0),
    (0xbb0, 0xc80),
    (0xcb0, 0xd30),
    (0xd60, 0xdc0),
    (0xf00, 0xf34),
    (0xf40, 0xf88),
];

struct Head {
    child: usize,
    next: usize,
    body: usize,
}

fn head(r: Reader<'_>, at: usize) -> Result<Head> {
    let link = |i: usize| -> Result<usize> {
        let value = r.offset(at + i * 4)?;
        Ok(if value == NONE { NONE } else { at + value })
    };
    Ok(Head {
        child: link(2)?,
        next: link(3)?,
        body: link(5)?,
    })
}

/// Eine Kette von Blöcken, die alle `name` heißen
fn chain(r: Reader<'_>, mut at: usize, name: &[u8; 4]) -> Result<Vec<(usize, Head)>> {
    let mut out = Vec::new();
    while at != NONE {
        let own = head(r, at)?;
        if r.slice(at, 4)? != name || own.next <= at || out.len() > 100_000 {
            return invalid("This particle effect has an unknown layout");
        }
        let next = own.next;
        out.push((at, own));
        at = next;
    }
    Ok(out)
}

pub(crate) fn is_effect(data: &[u8]) -> bool {
    data.starts_with(b"VFXB    ")
}

pub(crate) fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let start = usize::from(r.u16(0x16)?);
    if r.slice(start, 4)? != b"ESTA" {
        return invalid("This particle effect has an unknown layout");
    }
    let mut sets = Vec::new();
    for (_, set) in chain(r, head(r, start)?.child, b"ESET")? {
        sets.push(Node::Map(vec![
            ("Name".into(), Node::fit(set.body + 16, 64, r)?),
            ("Emitters".into(), emitters(r, set.child, 0)?),
        ]));
    }
    Ok(Node::Map(vec![("Sets".into(), Node::List(sets))]))
}

fn emitters(r: Reader<'_>, at: usize, deep: usize) -> Result<Node> {
    if deep > 8 {
        return invalid("This particle effect is damaged");
    }
    let mut out = Vec::new();
    for (_, own) in chain(r, at, b"EMTR")? {
        let at = own.body;
        r.slice(at, SIZE)?;
        let mut fields = Fields::default();
        fields.add("Name", Node::fit(at + 16, NAME, r)?);
        for (name, count, rows, wide) in CURVES {
            let count = r.offset(at + count)?;
            if count > 8 {
                return invalid("This particle effect has an unknown layout");
            }
            let row = |i: usize| -> Result<Node> {
                let at = at + rows + i * 16;
                let real = |k: usize| Ok(Node::f32(at + k * 4, r.u32(at + k * 4)?));
                let value = if wide {
                    Node::List((0..3).map(real).collect::<Result<_>>()?)
                } else {
                    real(0)?
                };
                Ok(Node::Map(vec![
                    ("Time".into(), real(3)?),
                    ("Value".into(), value),
                ]))
            };
            fields.add(
                name,
                Node::List((0..count).map(row).collect::<Result<_>>()?),
            );
        }
        fields.add("Values", values(r, at)?);
        if own.child != NONE {
            fields.add("Children", emitters(r, own.child, deep + 1)?);
        }
        out.push(fields.done());
    }
    Ok(Node::List(out))
}

/// Alles, was noch keinen Namen hat. Zeilen nur mit Nullen bleiben weg.
fn values(r: Reader<'_>, at: usize) -> Result<Node> {
    let mut rows = Vec::new();
    for row in (0x80..SIZE).step_by(16) {
        let curve = |c: &(&str, usize, usize, bool)| {
            (c.2..c.2 + 128).contains(&row) || row == 0x80 || row == 0x90
        };
        let raw = r.slice(at + row, 16)?;
        if CURVES.iter().any(curve) || raw.iter().all(|b| *b == 0) {
            continue;
        }
        let cell = |k: usize| {
            let own = row + k * 4;
            let (at, value) = (at + own, r.u32(at + own)?);
            let size = f32::from_bits(value).abs();
            let real = REAL.iter().any(|(a, b)| (*a..*b).contains(&own))
                || (1e-5..1e6).contains(&size) && value & 0xff_ffff != 0x01_0101;
            Ok(if real {
                Node::f32(at, value)
            } else {
                Node::s32(at, value)
            })
        };
        let cells = (0..4).map(cell).collect::<Result<_>>()?;
        rows.push((format!("0x{row:03x}"), Node::List(cells)));
    }
    Ok(Node::Map(rows))
}
