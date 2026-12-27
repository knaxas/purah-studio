//! Spielstände (`progress.sav`, `caption.sav` und so): alle Werte haben feste Plätze
use std::{collections::HashMap, sync::LazyLock};

use crate::{
    Result,
    bytes::Reader,
    gamedata::hash,
    invalid,
    text::{Doc, Kind, parse_int},
    tree::{Fields, Node, Slot},
};

/// Die Dateien kennen nur Prüfsummen. Wo kein Name bekannt ist, steht die Prüfsumme da.
static NAMES: LazyLock<HashMap<u32, &'static str>> = LazyLock::new(|| {
    let names = include_str!("save_names.txt").lines();
    names.map(|n| (hash(n), n)).collect()
});

const FIRST: usize = 0x20;
const KINDS: [&str; 33] = [
    "Bool",
    "BoolArray",
    "Int",
    "IntArray",
    "Float",
    "FloatArray",
    "Enum",
    "EnumArray",
    "Vector2",
    "Vector2Array",
    "Vector3",
    "Vector3Array",
    "String16",
    "String16Array",
    "String32",
    "String32Array",
    "String64",
    "String64Array",
    "Binary",
    "BinaryArray",
    "UInt",
    "UIntArray",
    "Int64",
    "Int64Array",
    "UInt64",
    "UInt64Array",
    "WString16",
    "WString16Array",
    "WString32",
    "WString32Array",
    "WString64",
    "WString64Array",
    "Bool64bitKey",
];
const KEYS: usize = 32;

pub fn is_save(data: &[u8]) -> bool {
    let r = Reader::little(data);
    let table = r.offset(8).unwrap_or(0);
    data.starts_with(&[4, 3, 2, 1])
        && (FIRST + 8..=data.len()).contains(&table)
        && data[12..FIRST].iter().all(|b| *b == 0)
        && r.u32(FIRST).is_ok_and(|v| v == 0)
}

fn name(value: u32) -> String {
    match NAMES.get(&value) {
        Some(name) => (*name).into(),
        None => format!("0x{value:08x}"),
    }
}

/// Gegenstück zu `name`
pub(crate) fn number(doc: &Doc) -> Result<u32> {
    let Kind::Scalar { text, .. } = &doc.kind else {
        return doc.error("A name is expected here");
    };
    match text.strip_prefix("0x") {
        Some(digits) => match u32::from_str_radix(digits, 16) {
            Ok(value) => Ok(value),
            Err(_) => doc.error("Eight hex digits are expected here"),
        },
        None => Ok(hash(text)),
    }
}

fn single(r: Reader<'_>, kind: usize, at: usize) -> Result<Node> {
    let reals = |count: usize| {
        let items = (0..count).map(|i| Ok(Node::f32(at + i * 4, r.u32(at + i * 4)?)));
        Ok(Node::List(items.collect::<Result<_>>()?))
    };
    Ok(match kind {
        2 => Node::s32(at, r.u32(at)?),
        4 => Node::f32(at, r.u32(at)?),
        6 => Node::Leaf(Doc::string(name(r.u32(at)?)), Some((at, Slot::Hash))),
        8 => reals(2)?,
        10 => reals(3)?,
        12 | 14 | 16 => Node::fit(at, 16 << ((kind - 12) / 2), r)?,
        20 => Node::u32(at, r.u32(at)?),
        22 => Node::int(at, 8, true, r)?,
        24 => Node::int(at, 8, false, r)?,
        26 | 28 | 30 => Node::fit_wide(at, 16 << ((kind - 26) / 2), r)?,
        _ => return invalid("The save file uses an unknown kind of value"),
    })
}

fn width(kind: usize) -> usize {
    match kind {
        8 | 22 | 24 => 8,
        10 => 12,
        12 | 14 | 16 => 16 << ((kind - 12) / 2),
        26 | 28 | 30 => 32 << ((kind - 26) / 2),
        _ => 4,
    }
}

fn list(r: Reader<'_>, kind: usize, at: usize) -> Result<Node> {
    let count = r.offset(at)?;
    let at = at + 4;
    let items = (0..count).map(|i| match kind {
        0 => Node::bit(at + i / 8, i % 8, r),
        _ => single(r, kind, at + i * width(kind)),
    });
    Ok(Node::List(items.collect::<Result<_>>()?))
}

struct Entry {
    kind: usize,
    hash: u32,
    at: usize,
}

fn entries(r: Reader<'_>) -> Result<Vec<Entry>> {
    let mut kind = 0;
    let mut out = Vec::new();
    for at in (FIRST..r.offset(8)?).step_by(8) {
        let hash = r.u32(at)?;
        if hash == 0 {
            kind = r.offset(at + 4)?;
            if kind >= KINDS.len() {
                return invalid("The save file uses an unknown kind of value");
            }
        } else {
            out.push(Entry { kind, hash, at });
        }
    }
    Ok(out)
}

pub(crate) fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let mut groups: Vec<Fields> = KINDS.iter().map(|_| Fields::default()).collect();
    for entry in entries(r)? {
        let at = entry.at + 4;
        let kind = entry.kind;
        let node = match kind {
            0 => Node::bool(at, r.u32(at)?, 1),
            2 | 4 | 6 | 20 => single(r, kind, at)?,
            18 | 19 => Node::fixed("(binary)"),
            KEYS => {
                let keys = keys(data, r.offset(at)?)?.into_iter();
                Node::List(keys.map(Node::fixed).collect())
            }
            _ if kind % 2 == 1 => list(r, kind - 1, r.offset(at)?)?,
            _ => single(r, kind, r.offset(at)?)?,
        };
        groups[kind].add(name(entry.hash), node);
    }
    let mut out = Fields::default();
    for (name, group) in KINDS.iter().zip(groups) {
        out.add(*name, group.done());
    }
    Ok(out.done())
}

/// Dinge auf der Karte, die schon passiert sind: sortiert, eine Null am Ende
fn keys(data: &[u8], at: usize) -> Result<Vec<u64>> {
    let r = Reader::little(data);
    let mut out = Vec::new();
    while at + out.len() * 8 + 8 <= data.len() {
        match r.u64(at + out.len() * 8)? {
            0 => break,
            key => out.push(key),
        }
    }
    Ok(out)
}

fn field<'a>(doc: &'a mut Doc, name: &str) -> Option<&'a mut Doc> {
    match &mut doc.kind {
        Kind::Map(items) => items.iter_mut().find(|i| i.0 == name).map(|i| &mut i.1),
        _ => None,
    }
}

/// Schreibt die Schlüsselliste neu, falls sich da was geändert hat. Alles andere hat feste Plätze.
pub(crate) fn reshape(data: &[u8], doc: &mut Doc) -> Result<Vec<u8>> {
    let mut out = data.to_vec();
    for entry in entries(Reader::little(data))? {
        if entry.kind != KEYS {
            continue;
        }
        let at = Reader::little(data).offset(entry.at + 4)?;
        let old = keys(data, at)?;
        let group = field(doc, KINDS[KEYS]).and_then(|g| field(g, &name(entry.hash)));
        let mut new = Vec::new();
        match group.as_ref().map(|g| (&g.kind, g)) {
            None => {}
            Some((Kind::List(items), _)) => {
                for item in items {
                    match parse_int::<u64>(item)? {
                        0 => return item.error("0 is not a map object"),
                        key => new.push(key),
                    }
                }
            }
            Some((_, g)) => return g.error("A list of numbers is expected here"),
        }
        new.sort_unstable();
        new.dedup();
        if let Some(group) = group {
            let items = new.iter().map(Doc::plain);
            group.kind = Kind::List(items.collect());
        }
        // hinter der null steht noch was, das rutscht mit
        let used = data[at..]
            .iter()
            .rposition(|b| *b != 0)
            .map_or(0, |i| i + 1);
        let tail = data[at..at + used].get(old.len() * 8..).unwrap_or(&[]);
        if at + new.len() * 8 + tail.len() + 8 > data.len() {
            return invalid("There is no room for so many map objects");
        }
        out[at..].fill(0);
        let mut to = at;
        for key in new {
            out[to..to + 8].copy_from_slice(&key.to_le_bytes());
            to += 8;
        }
        out[to..to + tail.len()].copy_from_slice(tail);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Codec;

    /// Kleiner Spielstand mit einem Wert von fast jeder Art
    fn sample() -> Vec<u8> {
        let mut table: Vec<[u32; 2]> = Vec::new();
        let mut rest: Vec<u8> = Vec::new();
        let kinds: [(u32, &str, &[u8]); 9] = [
            (0, "IsGet.Item_Fruit_A", &[]),
            (1, "Bits", &[3, 0, 0, 0, 0b101, 0, 0, 0]),
            (2, "PlayerStatus.CurrentRupee", &[]),
            (6, "Enum", &[]),
            (10, "Pos", &[0; 12]),
            (17, "Pouch.Weapon.Content.Name", &[1; 0]),
            (24, "Big", &[7; 8]),
            (27, "Horse", &[1; 0]),
            (32, "Keys", &[]),
        ];
        let size = 0x20 + (33 + kinds.len()) * 8;
        for kind in 0..33 {
            table.push([0, kind]);
            for (_, name, data) in kinds.iter().filter(|k| k.0 == kind) {
                let mut value = 5;
                if kind == 0 {
                    value = 1;
                } else if kind == 6 {
                    value = hash("Unknown");
                } else if kind != 2 {
                    value = (size + rest.len()) as u32;
                }
                table.push([hash(name), value]);
                rest.extend(*data);
                if kind == 17 || kind == 27 {
                    rest.extend([1, 0, 0, 0]);
                    rest.extend(if kind == 17 { [b'A'; 1] } else { [b'B'; 1] });
                    rest.extend(vec![0; if kind == 17 { 63 } else { 31 }]);
                }
            }
        }
        for key in [10u64, 20, 0, 99, 0, 0, 0] {
            rest.extend(key.to_le_bytes());
        }
        let mut out = vec![0; 0x20];
        out[..4].copy_from_slice(&[4, 3, 2, 1]);
        out[4] = 1;
        out[8..12].copy_from_slice(&(size as u32).to_le_bytes());
        for [hash, value] in table {
            out.extend(hash.to_le_bytes());
            out.extend(value.to_le_bytes());
        }
        out.extend(rest);
        out
    }

    #[test]
    fn values_change_in_place() {
        let data = sample();
        let (codec, text) = Codec::open(&data).unwrap().unwrap();
        assert_eq!(codec.encode(&text).unwrap(), data);
        let mut new = text.clone();
        for (from, to) in [
            ("CurrentRupee: 5", "CurrentRupee: 999"),
            ("[true, false, true]", "[true, true, false]"),
            ("Item_Fruit_A: true", "Item_Fruit_A: false"),
            ("[A]", "[Weapon_Sword_070]"),
            ("[B]", "[Epönä]"),
            ("Unknown", "Zelda"),
            ("[10, 20]", "[10, 15, 20]"),
        ] {
            assert!(new.contains(from), "{from} fehlt in\n{new}");
            new = new.replacen(from, to, 1);
        }
        let changed = codec.encode(&new).unwrap();
        assert_eq!(changed.len(), data.len());
        assert_eq!(Codec::open(&changed).unwrap().unwrap().1, new);
        // was hinter der schlüsselliste steht, rutscht mit
        assert_eq!(changed[changed.len() - 24..][..8], 99u64.to_le_bytes());
        let long = text.replace("[A]", &format!("[{}]", "a".repeat(64)));
        assert!(codec.encode(&long).is_err());
        let many: Vec<String> = (1..9).map(|i| i.to_string()).collect();
        let many = text.replace("[10, 20]", &format!("[{}]", many.join(", ")));
        assert!(codec.encode(&many).is_err());
        for len in 0..data.len() {
            if let Some(Ok((codec, text))) = Codec::open(&data[..len]) {
                let _ = codec.encode(&text);
            }
        }
    }
}
