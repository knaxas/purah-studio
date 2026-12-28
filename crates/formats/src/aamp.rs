use std::collections::HashMap;

use crate::{
    Error, Result,
    bytes::{Reader, Writer},
    invalid,
    text::{Doc, Kind, parse_f32, parse_hex, parse_int, write_f32, write_hex},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i32),
    U32(u32),
    /// f32, Vektoren, Farben, Quaternionen und Kurven, alles einfach roh
    Words(u8, Vec<u32>),
    String(u8, String),
    Buffer(u8, Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct List {
    pub lists: Vec<(u32, List)>,
    pub objects: Vec<(u32, Vec<(u32, Value)>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aamp {
    flags: u32,
    pio_version: u32,
    kind: String,
    root_name: u32,
    pub root: List,
}

const TYPES: [&str; 21] = [
    "bool", "f32", "int", "vec2", "vec3", "vec4", "color", "str32", "str64", "curve1", "curve2",
    "curve3", "curve4", "buf_int", "buf_f32", "str256", "quat", "u32", "buf_u32", "buf_bin", "str",
];

fn word_count(kind: u8) -> Option<usize> {
    Some(match kind {
        1 => 1,
        3 => 2,
        4 => 3,
        5 | 6 | 16 => 4,
        9..=12 => 32 * (kind as usize - 8),
        _ => return None,
    })
}

impl Aamp {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"AAMP") {
            return Err(Error::WrongMagic("AAMP"));
        }
        let r = Reader::little(data);
        if r.u32(4)? != 2 {
            return invalid("Only AAMP version 2 is supported");
        }
        let root = 0x30 + r.offset(0x14)?;
        Ok(Self {
            flags: r.u32(8)?,
            pio_version: r.u32(0x10)?,
            kind: r.c_str(0x30)?.to_owned(),
            root_name: r.u32(root)?,
            root: read_list(r, root, 0)?,
        })
    }

    pub fn write(&self) -> Vec<u8> {
        write(self)
    }

    pub fn to_text(&self) -> String {
        list_doc(&self.root).to_text()
    }

    pub fn with_text(&self, text: &str) -> Result<Self> {
        Ok(Self {
            root: list_from(&Doc::parse(text)?)?,
            ..self.clone()
        })
    }
}

fn read_list(r: Reader<'_>, at: usize, depth: usize) -> Result<List> {
    if depth > 64 {
        return invalid("The AAMP file is nested too deeply");
    }
    let half = |o: usize| Ok::<_, Error>(r.u16(o)? as usize);
    let mut list = List::default();
    let base = at + half(at + 4)? * 4;
    for i in 0..half(at + 6)? {
        let child = base + i * 12;
        list.lists
            .push((r.u32(child)?, read_list(r, child, depth + 1)?));
    }
    let base = at + half(at + 8)? * 4;
    for i in 0..half(at + 10)? {
        let object = base + i * 8;
        let params = object + half(object + 4)? * 4;
        let mut values = Vec::new();
        for j in 0..half(object + 6)? {
            let param = params + j * 8;
            let data = param + r.u24(param + 4)? as usize * 4;
            values.push((r.u32(param)?, read_value(r, r.u8(param + 7)?, data)?));
        }
        list.objects.push((r.u32(object)?, values));
    }
    Ok(list)
}

fn read_value(r: Reader<'_>, kind: u8, at: usize) -> Result<Value> {
    if let Some(count) = word_count(kind) {
        let words = (0..count).map(|i| r.u32(at + i * 4));
        return Ok(Value::Words(kind, words.collect::<Result<_>>()?));
    }
    Ok(match kind {
        0 => Value::Bool(r.u32(at)? != 0),
        2 => Value::Int(r.u32(at)? as i32),
        17 => Value::U32(r.u32(at)?),
        7 | 8 | 15 | 20 => Value::String(kind, r.c_str(at)?.to_owned()),
        13 | 14 | 18 | 19 => {
            let size = if kind == 19 { 1 } else { 4 };
            let Some(count) = at.checked_sub(4) else {
                return invalid("AAMP buffer without a length");
            };
            Value::Buffer(kind, r.slice(at, r.offset(count)? * size)?.to_vec())
        }
        _ => return invalid(format!("Unknown AAMP type {kind}")),
    })
}

fn write(aamp: &Aamp) -> Vec<u8> {
    // reihenfolge wie im original: erst alle listen, dann objekte, dann parameter
    let mut lists: Vec<(u32, &List)> = vec![(aamp.root_name, &aamp.root)];
    let mut children = Vec::new();
    let mut i = 0;
    while i < lists.len() {
        children.push(lists.len());
        lists.extend(lists[i].1.lists.iter().map(|(n, l)| (*n, l)));
        i += 1;
    }
    let mut kind = aamp.kind.clone().into_bytes();
    kind.push(0);
    kind.resize(kind.len().next_multiple_of(4), 0);
    let lists_at = 0x30 + kind.len();
    let objects_at = lists_at + lists.len() * 12;
    let objects: usize = lists.iter().map(|(_, l)| l.objects.len()).sum();
    let params_at = objects_at + objects * 8;

    let mut w = Writer::new(false);
    w.data.resize(0x30, 0);
    w.bytes(&kind);
    let mut object = 0;
    for (i, (name, list)) in lists.iter().enumerate() {
        let at = lists_at + i * 12;
        w.u32(*name);
        w.u16(((lists_at + children[i] * 12 - at) / 4) as u16);
        w.u16(list.lists.len() as u16);
        w.u16(((objects_at + object * 8 - at) / 4) as u16);
        w.u16(list.objects.len() as u16);
        object += list.objects.len();
    }
    let all: Vec<_> = lists.iter().flat_map(|(_, l)| &l.objects).collect();
    let mut param = 0;
    for (i, (name, values)) in all.iter().enumerate() {
        w.u32(*name);
        w.u16(((params_at + param * 8 - objects_at - i * 8) / 4) as u16);
        w.u16(values.len() as u16);
        param += values.len();
    }
    let data_at = params_at + param * 8;
    let (mut data, mut strings) = (Writer::new(false), Writer::new(false));
    let mut known: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut known_strings: HashMap<&str, usize> = HashMap::new();
    let mut slots = Vec::new();
    for (name, value) in all.iter().flat_map(|(_, v)| v) {
        let (kind, is_string, at) = match value {
            Value::String(kind, text) => {
                let at = *known_strings.entry(text).or_insert_with(|| {
                    let at = strings.len();
                    strings.bytes(text.as_bytes());
                    strings.u8(0);
                    strings.align(4);
                    at
                });
                (*kind, true, at)
            }
            Value::Buffer(kind, bytes) => {
                let count = if *kind == 19 {
                    bytes.len()
                } else {
                    bytes.len() / 4
                };
                data.u32(count as u32);
                let at = data.len();
                data.bytes(bytes);
                data.align(4);
                (*kind, false, at)
            }
            value => {
                let (kind, words) = match value {
                    Value::Bool(v) => (0, vec![(*v).into()]),
                    Value::Int(v) => (2, vec![*v as u32]),
                    Value::U32(v) => (17, vec![*v]),
                    Value::Words(kind, words) => (*kind, words.clone()),
                    Value::String(..) | Value::Buffer(..) => unreachable!("oben behandelt"),
                };
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                let at = *known.entry(bytes).or_insert_with_key(|bytes| {
                    let at = data.len();
                    data.bytes(bytes);
                    at
                });
                (kind, false, at)
            }
        };
        slots.push((*name, kind, is_string, at));
    }
    let strings_at = data_at + data.len();
    for (i, (name, kind, is_string, at)) in slots.iter().enumerate() {
        let target = at + if *is_string { strings_at } else { data_at };
        w.u32(*name);
        w.u24(((target - params_at - i * 8) / 4) as u32);
        w.u8(*kind);
    }
    let (data_len, strings_len) = (data.len(), strings.len());
    w.bytes(&data.data);
    w.bytes(&strings.data);
    let total = w.len();
    w.data[..4].copy_from_slice(b"AAMP");
    for (at, v) in [
        (4, 2),
        (8, aamp.flags),
        (0xc, total as u32),
        (0x10, aamp.pio_version),
        (0x14, kind.len() as u32),
        (0x18, lists.len() as u32),
        (0x1c, objects as u32),
        (0x20, param as u32),
        (0x24, data_len as u32),
        (0x28, strings_len as u32),
    ] {
        w.set_u32(at, v);
    }
    w.data
}

fn key(hash: u32) -> String {
    format!("0x{hash:08x}")
}

fn list_doc(list: &List) -> Doc {
    let objects = list.objects.iter().map(|(name, values)| {
        let values = values.iter().map(|(n, v)| (key(*n), value_doc(v)));
        (key(*name), Doc::new(Kind::Map(values.collect())))
    });
    let lists = list.lists.iter().map(|(n, l)| (key(*n), list_doc(l)));
    Doc::new(Kind::Map(vec![
        ("objects".into(), Doc::new(Kind::Map(objects.collect()))),
        ("lists".into(), Doc::new(Kind::Map(lists.collect()))),
    ]))
}

fn value_doc(value: &Value) -> Doc {
    match value {
        Value::Bool(v) => Doc::plain(v),
        Value::Int(v) => Doc::plain(v),
        Value::U32(v) => Doc::plain(v).tagged("u32"),
        Value::Words(1, words) => write_f32(f32::from_bits(words[0])),
        Value::Words(kind, words) => {
            let curve = (9..=12).contains(kind);
            let items = words.iter().enumerate().map(|(i, w)| {
                if curve && i % 32 < 2 {
                    Doc::plain(w)
                } else {
                    write_f32(f32::from_bits(*w))
                }
            });
            Doc::new(Kind::List(items.collect())).tagged(TYPES[*kind as usize])
        }
        Value::String(20, text) => Doc::string(text),
        Value::String(kind, text) => Doc::string(text).tagged(TYPES[*kind as usize]),
        Value::Buffer(kind, data) => Doc::string(write_hex(data)).tagged(TYPES[*kind as usize]),
    }
}

fn entries(doc: &Doc) -> Result<Vec<(u32, &Doc)>> {
    let Kind::Map(items) = &doc.kind else {
        return doc.error("A group is expected here");
    };
    let parse = |(name, d): &'_ (String, Doc)| match name
        .strip_prefix("0x")
        .map(|h| u32::from_str_radix(h, 16))
    {
        Some(Ok(hash)) => Ok(hash),
        Some(Err(_)) => d.error("Invalid hash"),
        None => Ok(crc32fast::hash(name.as_bytes())),
    };
    items.iter().map(|i| Ok((parse(i)?, &i.1))).collect()
}

fn list_from(doc: &Doc) -> Result<List> {
    let mut list = List::default();
    if let Some(objects) = doc.get("objects") {
        for (name, values) in entries(objects)? {
            let values = entries(values)?
                .into_iter()
                .map(|(n, v)| Ok((n, value_from(v)?)));
            list.objects.push((name, values.collect::<Result<_>>()?));
        }
    }
    if let Some(lists) = doc.get("lists") {
        for (name, child) in entries(lists)? {
            list.lists.push((name, list_from(child)?));
        }
    }
    Ok(list)
}

fn value_from(doc: &Doc) -> Result<Value> {
    let kind = match doc.tag.as_deref() {
        None => match &doc.kind {
            Kind::Scalar { text, quoted } if *quoted => return Ok(Value::String(20, text.clone())),
            Kind::Scalar { text, .. } => match text.as_str() {
                "true" => return Ok(Value::Bool(true)),
                "false" => return Ok(Value::Bool(false)),
                "inf" | "-inf" => 1,
                t if !t.starts_with(|c: char| c.is_ascii_digit() || c == '-') => {
                    return Ok(Value::String(20, text.clone()));
                }
                t if !t.starts_with("0x") && t.contains(['.', 'e']) => 1,
                _ => 2,
            },
            _ => return doc.error("The type is missing here, for example !vec3"),
        },
        Some(tag) => match TYPES.iter().position(|t| *t == tag) {
            Some(i) => i as u8,
            None => return doc.error(format!("Unknown type !{tag}")),
        },
    };
    Ok(match kind {
        1 => Value::Words(1, vec![parse_f32(doc)?.to_bits()]),
        2 => Value::Int(parse_int(doc)?),
        17 => Value::U32(parse_int(doc)?),
        7 | 8 | 15 | 20 => match &doc.kind {
            Kind::Scalar { text, .. } => Value::String(kind, text.clone()),
            _ => return doc.error("A text is expected here"),
        },
        13 | 14 | 18 | 19 => {
            let data = parse_hex(doc)?;
            if kind != 19 && data.len() % 4 != 0 {
                return doc.error("The length must be divisible by 4");
            }
            Value::Buffer(kind, data)
        }
        _ => {
            let Kind::List(items) = &doc.kind else {
                return doc.error("A list of numbers is expected here");
            };
            if Some(items.len()) != word_count(kind) {
                return doc.error("The amount of numbers does not match the type");
            }
            let curve = (9..=12).contains(&kind);
            let words = items.iter().enumerate().map(|(i, d)| {
                if curve && i % 32 < 2 {
                    parse_int(d)
                } else {
                    parse_f32(d).map(f32::to_bits)
                }
            });
            Value::Words(kind, words.collect::<Result<_>>()?)
        }
    })
}
