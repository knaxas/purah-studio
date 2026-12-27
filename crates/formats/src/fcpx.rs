//! Schriftverbund (`.bfcpx`): welche Schriften zusammen eine ergeben, mit Größe und Zeichenbereich
use crate::{
    Result,
    baev::{list, need, only},
    bytes::Reader,
    text::{Doc, Kind, parse_f32, parse_int},
    tree::Node,
};

/// Alle Adressen in der Datei zählen ab hier.
const BASE: usize = 0x18;
const ENTRY: usize = 0x28;

pub(crate) fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let mut fonts = Vec::new();
    for i in 0..r.offset(0x24)? {
        let at = 0x38 + i * ENTRY;
        let mut ranges = Vec::new();
        let first = BASE + r.offset(at + 0x24)?;
        for k in 0..r.offset(at + 0x20)? {
            let (from, to) = (r.u32(first + k * 8)?, r.u32(first + k * 8 + 4)?);
            ranges.push(Node::fixed(format!("U+{from:04X}-U+{to:04X}")));
        }
        let name = r.c_str(BASE + r.offset(at + 12)?)?;
        let short = |at: usize| Ok::<_, crate::Error>(r.u16(at)? as i16);
        fonts.push(Node::Map(vec![
            ("Font".into(), Node::name(name)),
            ("Scale".into(), Node::f32(0, r.u32(at + 4)?)),
            ("Left".into(), Node::fixed(short(at + 0x10)?)),
            ("Right".into(), Node::fixed(short(at + 0x12)?)),
            ("Scale2".into(), Node::f32(0, r.u32(at + 0x14)?)),
            ("Offset".into(), Node::fixed(r.u32(at + 0x18)? as i32)),
            (
                "Flags".into(),
                Node::fixed(format!("0x{:08x}", r.u32(at + 0x1c)?)),
            ),
            ("Characters".into(), Node::List(ranges)),
        ]));
    }
    Ok(Node::Map(vec![
        ("Size".into(), Node::f32(0, r.u32(0x1c)?)),
        ("Line".into(), Node::fixed(r.u32(0x20)? as i32)),
        ("Fonts".into(), Node::List(fonts)),
    ]))
}

fn range(doc: &Doc) -> Result<[u32; 2]> {
    let Kind::Scalar { text, .. } = &doc.kind else {
        return doc.error("“U+0020-U+007D” is expected here");
    };
    let mut parts = text.split('-').map(|p| {
        let digits = p.trim().strip_prefix("U+")?;
        u32::from_str_radix(digits, 16).ok()
    });
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Some(from)), Some(Some(to)), None) if from <= to => Ok([from, to]),
        _ => doc.error("“U+0020-U+007D” is expected here"),
    }
}

pub(crate) fn build(data: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    only(doc, &["Size", "Line", "Fonts"])?;
    let fonts = list(doc.get("Fonts"))?;
    let mut out = data[..0x38].to_vec();
    let mut put = |at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0x1c, parse_f32(need(doc, "Size")?)?.to_bits());
    put(0x20, parse_int::<i32>(need(doc, "Line")?)? as u32);
    put(0x24, fonts.len() as u32);
    let (mut entries, mut ranges, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for font in fonts {
        only(
            font,
            &[
                "Font",
                "Scale",
                "Left",
                "Right",
                "Scale2",
                "Offset",
                "Flags",
                "Characters",
            ],
        )?;
        let real = |key: &str| Ok::<_, crate::Error>(parse_f32(need(font, key)?)?.to_bits());
        let name = need(font, "Font")?;
        let Kind::Scalar { text, .. } = &name.kind else {
            return name.error("A font name is expected here");
        };
        let flags = need(font, "Flags")?;
        let Kind::Scalar { text: digits, .. } = &flags.kind else {
            return flags.error("A number like 0x00cb0400 is expected here");
        };
        let digits = digits.trim_start_matches("0x");
        let Ok(bits) = u32::from_str_radix(digits, 16) else {
            return flags.error("A number like 0x00cb0400 is expected here");
        };
        let sides = [
            parse_int::<i16>(need(font, "Left")?)? as u16,
            parse_int::<i16>(need(font, "Right")?)? as u16,
        ];
        let own = list(font.get("Characters"))?;
        entries.push([
            0,
            real("Scale")?,
            0,
            names.len() as u32,
            u32::from(sides[0]) | u32::from(sides[1]) << 16,
            real("Scale2")?,
            parse_int::<i32>(need(font, "Offset")?)? as u32,
            bits,
            own.len() as u32,
            ranges.len() as u32 * 8,
        ]);
        for doc in own {
            ranges.push(range(doc)?);
        }
        names.extend(text.as_bytes());
        names.push(0);
        names.resize(names.len().next_multiple_of(4), 0);
    }
    let first = (0x38 - BASE + entries.len() * ENTRY) as u32;
    let texts = first + ranges.len() as u32 * 8;
    for mut entry in entries {
        entry[3] += texts;
        entry[9] += first;
        out.extend(entry.iter().flat_map(|v| v.to_le_bytes()));
    }
    out.extend(ranges.iter().flatten().flat_map(|v| v.to_le_bytes()));
    out.extend(names);
    let size = out.len() as u32;
    out[12..16].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}
