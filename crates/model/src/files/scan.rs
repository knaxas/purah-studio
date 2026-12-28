//! `.stl` und `.ply`: nur Dreiecke, höchstens noch Farben
use super::{Bytes, HashMap, Path, Pictures, Weld, Z_UP, broken, fan, turn_normal, turn_point};
use crate::{
    Error, Result, fail,
    figure::{Figure, Part},
    math::{self, Vec3},
};

pub fn stl(data: &[u8]) -> Result<Figure> {
    let mut corners: Vec<Vec3> = Vec::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let count = data
        .get(80..84)
        .map(|raw| u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize);
    let binary = count.is_some_and(|count| data.len() >= 84 + count * 50 && count > 0);
    // manche binären fangen auch mit „solid“ an, darum zählt erst mal die größe
    if binary && (data.len() == 84 + count.unwrap_or(0) * 50 || !data.starts_with(b"solid")) {
        let mut r = Bytes::new(&data[84..], "STL");
        // ein programm schreibt vorne die farbe für alle hin, ein anderes hat rot und blau vertauscht
        let magic = data[..80].windows(6).position(|w| w == b"COLOR=");
        let whole = magic.and_then(|at| data.get(at + 6..at + 9));
        let whole = whole.map_or([0.8; 3], |c| {
            [c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0)
        });
        for _ in 0..count.unwrap_or(0) {
            let _normal: Vec3 = r.floats()?;
            for _ in 0..3 {
                let p = r.floats()?;
                corners.push(turn_point(&Z_UP, p));
            }
            let bits = r.u16()?;
            let part = |at: u16| f32::from(bits >> at & 31) / 31.0;
            let own = [part(0), part(5), part(10)];
            colors.push(match (magic.is_some(), bits >> 15) {
                (true, 0) => own,
                (false, 1) => [own[2], own[1], own[0]],
                _ => whole,
            });
        }
    } else {
        let text = String::from_utf8_lossy(data);
        let mut words = text.split_ascii_whitespace();
        while let Some(word) = words.next() {
            if word.eq_ignore_ascii_case("vertex") {
                let mut p = [0.0; 3];
                for slot in &mut p {
                    let value = words.next().and_then(|w| w.parse().ok());
                    *slot = value.ok_or(Error("This STL file is damaged".into()))?;
                }
                corners.push(turn_point(&Z_UP, p));
            }
        }
    }
    if !corners.len().is_multiple_of(3) {
        return broken("STL");
    }
    colors.resize(corners.len() / 3, [0.8; 3]);
    let list = palette(colors.iter().copied());
    let mut welds: Vec<Weld> = list.iter().map(|_| Weld::new("stl")).collect();
    for (face, color) in corners.as_chunks::<3>().0.iter().zip(&colors) {
        for p in face {
            welds[closest(&list, *color)].corner(*p, None, [0.0; 2], Vec::new);
        }
    }
    let parts = welds.into_iter().zip(list).map(|(weld, color)| Part {
        color,
        ..weld.done()
    });
    Ok(Figure {
        parts: parts.collect(),
        ..Figure::default()
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Kind {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
}

struct Field {
    name: String,
    /// Bei Listen zuerst, wie die Länge gespeichert ist
    list: Option<Kind>,
    kind: Kind,
}

enum Body<'a> {
    Text(std::str::SplitAsciiWhitespace<'a>),
    Binary(Bytes<'a>, bool),
}

impl Body<'_> {
    fn next(&mut self, kind: Kind) -> Result<f64> {
        match self {
            Self::Text(words) => {
                let value = words.next().and_then(|w| w.parse().ok());
                value.ok_or(Error("This PLY file is damaged".into()))
            }
            Self::Binary(r, big) => {
                macro_rules! number {
                    ($type:ty) => {{
                        let raw = r.array()?;
                        if *big {
                            <$type>::from_be_bytes(raw) as f64
                        } else {
                            <$type>::from_le_bytes(raw) as f64
                        }
                    }};
                }
                Ok(match kind {
                    Kind::I8 => number!(i8),
                    Kind::U8 => number!(u8),
                    Kind::I16 => number!(i16),
                    Kind::U16 => number!(u16),
                    Kind::I32 => number!(i32),
                    Kind::U32 => number!(u32),
                    Kind::F32 => number!(f32),
                    Kind::F64 => number!(f64),
                })
            }
        }
    }
}

pub fn ply(data: &[u8], path: &Path) -> Result<Figure> {
    let damaged = || Error("This PLY file is damaged".into());
    if !data.starts_with(b"ply") {
        return Err(damaged());
    }
    let mut lists: Vec<(String, usize, Vec<Field>)> = Vec::new();
    let (mut at, mut format, mut picture) = (0, String::new(), String::new());
    loop {
        let rest = data.get(at..).ok_or_else(damaged)?;
        let end = rest.iter().position(|&b| b == b'\n').ok_or_else(damaged)?;
        at += end + 1;
        let line = String::from_utf8_lossy(&rest[..end]);
        let line = line.trim();
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        match words[..] {
            ["end_header"] => break,
            ["format", name, ..] => name.clone_into(&mut format),
            ["comment", "TextureFile", ..] => {
                line["comment TextureFile".len()..]
                    .trim()
                    .clone_into(&mut picture);
            }
            ["element", name, count] => {
                let count = count.parse().map_err(|_| damaged())?;
                lists.push((name.to_owned(), count, Vec::new()));
            }
            ["property", "list", size, kind, name] => {
                let (size, kind) = Kind::of(size).zip(Kind::of(kind)).ok_or_else(damaged)?;
                lists.last_mut().ok_or_else(damaged)?.2.push(Field {
                    name: name.to_owned(),
                    list: Some(size),
                    kind,
                });
            }
            ["property", kind, name] => {
                lists.last_mut().ok_or_else(damaged)?.2.push(Field {
                    name: name.to_owned(),
                    list: None,
                    kind: Kind::of(kind).ok_or_else(damaged)?,
                });
            }
            _ => {}
        }
    }
    let text;
    let mut body = match format.as_str() {
        "ascii" => {
            text = String::from_utf8_lossy(&data[at..]);
            Body::Text(text.split_ascii_whitespace())
        }
        "binary_little_endian" => Body::Binary(Bytes::new(&data[at..], "PLY"), false),
        "binary_big_endian" => Body::Binary(Bytes::new(&data[at..], "PLY"), true),
        _ => return Err(damaged()),
    };
    let (mut points, mut normals, mut maps) = (Vec::new(), Vec::new(), Vec::new());
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut faces: Vec<(Vec<usize>, Vec<f32>)> = Vec::new();
    let mut face_colors: Vec<[f32; 3]> = Vec::new();
    for (name, count, fields) in &lists {
        let has = |name: &str| fields.iter().any(|f| f.name == name);
        let (has_normal, has_map, has_color) = (
            has("nx"),
            has("s") || has("u") || has("texture_u"),
            has("red"),
        );
        for _ in 0..*count {
            let (mut p, mut n, mut map, mut color) = ([0.0; 3], [0.0; 3], [0.0; 2], [1.0; 3]);
            let mut face = (Vec::new(), Vec::new());
            for field in fields {
                if let Some(size) = field.list {
                    let len = body.next(size)?;
                    if !(0.0..=65536.0).contains(&len) {
                        return Err(damaged());
                    }
                    for _ in 0..len as usize {
                        let value = body.next(field.kind)?;
                        match field.name.as_str() {
                            "vertex_indices" | "vertex_index" => face.0.push(value as usize),
                            "texcoord" => face.1.push(value as f32),
                            _ => {}
                        }
                    }
                    continue;
                }
                let value = body.next(field.kind)? as f32;
                let shade = if field.kind.is_float() {
                    value
                } else {
                    value / 255.0
                };
                match field.name.as_str() {
                    "x" => p[0] = value,
                    "y" => p[1] = value,
                    "z" => p[2] = value,
                    "nx" => n[0] = value,
                    "ny" => n[1] = value,
                    "nz" => n[2] = value,
                    "s" | "u" | "texture_u" => map[0] = value,
                    "t" | "v" | "texture_v" => map[1] = 1.0 - value,
                    "red" => color[0] = shade,
                    "green" => color[1] = shade,
                    "blue" => color[2] = shade,
                    _ => {}
                }
            }
            if name == "vertex" {
                points.push(turn_point(&Z_UP, p));
                if has_normal {
                    normals.push(turn_normal(&Z_UP, n));
                }
                if has_map {
                    maps.push(map);
                }
                if has_color {
                    colors.push(color);
                }
            } else if name == "face" {
                faces.push(face);
                if has_color {
                    face_colors.push(color);
                }
            }
        }
    }
    if faces.is_empty() {
        return fail("This PLY file has only loose points and no surface");
    }
    let mut figure = Figure::default();
    let palette = match picture.is_empty() {
        true => palette(colors.iter().chain(&face_colors).copied()),
        false => Vec::new(),
    };
    let mut welds: Vec<Weld> = (0..palette.len().max(1))
        .map(|_| Weld::new("ply"))
        .collect();
    for (face, (corners, own)) in faces.iter().enumerate() {
        if corners.iter().any(|&i| i >= points.len()) {
            return Err(damaged());
        }
        for triangle in fan(corners.len()) {
            let mut color = [0.0; 3];
            if let Some(own) = face_colors.get(face) {
                color = *own;
            } else if !palette.is_empty() {
                let all = triangle.map(|k| colors[corners[k]]);
                color = std::array::from_fn(|c| all.iter().map(|v| v[c]).sum::<f32>() / 3.0);
            }
            let weld = &mut welds[closest(&palette, color)];
            for k in triangle {
                let i = corners[k];
                let map = match own.get(k * 2..k * 2 + 2) {
                    Some(m) => [m[0], 1.0 - m[1]],
                    None => maps.get(i).copied().unwrap_or_default(),
                };
                weld.corner(points[i], normals.get(i).copied(), map, Vec::new);
            }
        }
    }
    let found = Pictures::default().find(&mut figure, path, &picture, "");
    for (i, weld) in welds.into_iter().enumerate() {
        let mut part = weld.done();
        if let Some(color) = palette.get(i) {
            part.color = *color;
        } else if found.is_some() {
            part.picture = found;
            part.color = [1.0; 3];
        }
        figure.parts.push(part);
    }
    Ok(figure)
}

/// Höchstens so viele Farben bleiben übrig, jede wird ein eigenes Teil
const COLORS: usize = 64;

/// Welche Farben am häufigsten sind. Mehr passt aus der Ferne eh nicht sauber auf ein Bild.
fn palette(colors: impl Iterator<Item = [f32; 3]>) -> Vec<[f32; 3]> {
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for color in colors {
        let rough = color.map(|v| (v.clamp(0.0, 1.0) * 31.0).round() as u8);
        *counts.entry(rough).or_default() += 1;
    }
    let mut all: Vec<_> = counts.into_iter().collect();
    all.sort_by_key(|&(color, count)| (std::cmp::Reverse(count), color));
    let mut out: Vec<[f32; 3]> = Vec::new();
    // erst nur welche, die sich auch wirklich unterscheiden
    for gap in [0.12, 0.05, 0.0] {
        for (color, _) in &all {
            let color = color.map(|v| f32::from(v) / 31.0);
            if out.len() < COLORS && out.iter().all(|o| math::distance(*o, color) > gap) {
                out.push(color);
            }
        }
    }
    out
}

fn closest(list: &[[f32; 3]], color: [f32; 3]) -> usize {
    let way = |i: &usize| math::distance(list[*i], color);
    (0..list.len())
        .min_by(|a, b| way(a).total_cmp(&way(b)))
        .unwrap_or(0)
}
