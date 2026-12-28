//! Leser für alles, was weder glTF noch FBX ist
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use crate::{
    Error, Result, fail,
    figure::{Figure, Joint, Part, beside, guess, upright},
    math::{self, Matrix, Vec3},
};

mod blend;
mod dae;
mod max;
mod mmd;
mod print;
mod psk;
mod scan;
mod usd;
mod usdc;
mod zipped;

/// Von „Z ist oben“ auf „Y ist oben“
const Z_UP: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0, 0.0],
];

pub(crate) fn read(path: &Path, ending: &str) -> Result<Figure> {
    match ending {
        "blend" => return blend::read(path),
        "zip" => return zipped::read(path),
        _ => {}
    }
    let data = std::fs::read(path)
        .map_err(|e| Error(format!("{} cannot be read: {e}", path.display())))?;
    match ending {
        "dae" => dae::read(&data, path),
        "stl" => scan::stl(&data),
        "ply" => scan::ply(&data, path),
        "pmx" => mmd::pmx(&data, path),
        "pmd" => mmd::pmd(&data, path),
        "psk" | "pskx" => psk::read(&data, path),
        "3ds" => max::read(&data, path),
        "3mf" => print::read(&data),
        _ => usd::read(&data, path),
    }
}

fn broken<T>(what: &str) -> Result<T> {
    fail(format!("This {what} file is damaged"))
}

/// Merkt sich gleiche Ecken, sonst sind es dreimal so viele Punkte.
#[derive(Default)]
struct Weld {
    part: Part,
    known: HashMap<[u32; 8], u32>,
    /// So viele Punkte haben keine Normale
    bare: usize,
}

impl Weld {
    fn new(name: &str) -> Self {
        Self {
            part: Part {
                name: name.to_owned(),
                normals: Some(Vec::new()),
                color: [0.8; 3],
                ..Part::default()
            },
            ..Self::default()
        }
    }

    fn corner(
        &mut self,
        point: Vec3,
        normal: Option<Vec3>,
        map: [f32; 2],
        weights: impl FnOnce() -> Vec<(usize, f32)>,
    ) {
        let n = normal.unwrap_or_default();
        let key = [
            point[0], point[1], point[2], n[0], n[1], n[2], map[0], map[1],
        ];
        let next = self.part.points.len() as u32;
        // -0 und 0 sind dasselbe
        let index = *self
            .known
            .entry(key.map(|v| (v + 0.0).to_bits()))
            .or_insert(next);
        self.part.triangles.push(index);
        if index == next {
            self.bare += usize::from(math::dot(n, n) < 1e-6);
            self.part.points.push(point);
            self.part.normals.get_or_insert_default().push(n);
            self.part.map.push(map);
            self.part.weights.push(weights());
        }
    }

    fn done(mut self) -> Part {
        if self.bare * 2 > self.part.points.len() {
            self.part.normals = None;
        }
        if self.part.weights.iter().all(Vec::is_empty) {
            self.part.weights.clear();
        }
        self.part
    }
}

fn turn_point(m: &Matrix, p: Vec3) -> Vec3 {
    math::point(m, p)
}

fn turn_normal(m: &Matrix, n: Vec3) -> Vec3 {
    math::normalize(math::direction(&upright(m), n))
}

fn origin(m: &Matrix) -> Vec3 {
    [m[0][3], m[1][3], m[2][3]]
}

fn is_mirrored(m: &Matrix) -> bool {
    let [a, b, c] = m.map(|row| [row[0], row[1], row[2]]);
    math::dot(a, math::cross(b, c)) < 0.0
}

/// Sucht Bilder neben der Datei und nimmt jedes nur einmal.
#[derive(Default)]
struct Pictures(HashMap<String, Option<usize>>);

impl Pictures {
    fn find(
        &mut self,
        figure: &mut Figure,
        file: &Path,
        name: &str,
        material: &str,
    ) -> Option<usize> {
        let key = format!("{name}\n{material}");
        if let Some(known) = self.0.get(&key) {
            return *known;
        }
        let relative = || {
            let own = PathBuf::from(name.replace('\\', "/"));
            let own = file.parent()?.join(own);
            std::fs::read(own).ok()
        };
        let data = (!name.is_empty())
            .then(|| relative().or_else(|| beside(file, name)))
            .flatten()
            .or_else(|| guess(file, material));
        if data.is_none() && !name.is_empty() {
            figure.notes.push(format!(
                "The picture “{name}” was not found. Put it next to the file"
            ));
        }
        let index = data.map(|data| {
            figure.pictures.push(data);
            figure.pictures.len() - 1
        });
        self.0.insert(key, index);
        index
    }
}

fn joint(name: impl Into<String>, parent: Option<usize>, at: Vec3) -> Joint {
    Joint {
        name: name.into(),
        parent,
        at,
    }
}

/// Liest einfach der Reihe nach, so sind fast alle Binärdateien gebaut.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
    what: &'static str,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8], what: &'static str) -> Self {
        Self { data, at: 0, what }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(len);
        match end.and_then(|end| self.data.get(self.at..end)) {
            Some(raw) => {
                self.at += len;
                Ok(raw)
            }
            None => broken(self.what),
        }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32> {
        self.array().map(i32::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32> {
        self.array().map(f32::from_le_bytes)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.f32()?;
        }
        Ok(out)
    }

    /// Eine Anzahl, zu der auch wirklich genug Daten da sind
    fn count(&mut self, each: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        if count.saturating_mul(each) > self.data.len() - self.at {
            return broken(self.what);
        }
        Ok(count)
    }

    fn rest(&self) -> usize {
        self.data.len() - self.at
    }
}

/// Text mit fester Länge, dahinter liegt oft Müll
fn fixed(raw: &[u8]) -> &[u8] {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    &raw[..end]
}

/// Vielecke in Dreiecke, das reicht für alles, was nicht ganz krumm ist
fn fan(count: usize) -> impl Iterator<Item = [usize; 3]> {
    (2..count).map(|k| [0, k - 1, k])
}
