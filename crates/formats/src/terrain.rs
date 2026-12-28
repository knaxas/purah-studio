//! Gelände: die Höhenkacheln (`.hght`) und die Liste, welche Kachel wo liegt (`.tscb`)
use crate::{Error, Result, bytes::Reader, invalid};

/// Kacheln haben 256 Schritte und rundherum zwei Punkte Rand, die auch der Nachbar hat.
pub const SIDE: usize = 260;
pub const BORDER: usize = 2;
const COUNT: usize = SIDE * SIDE;
const FULL: usize = COUNT * 2;
const BIAS: u16 = 0x78;

#[derive(Clone, Debug, PartialEq)]
pub struct Heights {
    /// Zeile für Zeile
    pub values: Vec<u16>,
    /// Der erste Wert jeder Zeile passt im Original nie zum Nachbarn, der bleibt einfach so.
    first: Vec<u16>,
    rest: Vec<u8>,
}

impl Heights {
    pub fn detect(data: &[u8]) -> bool {
        data.len() == FULL + 87_380
    }

    pub fn read(data: &[u8]) -> Result<Self> {
        if !Self::detect(data) {
            return invalid("This is not a height tile");
        }
        let nibble = |i: usize| u16::from(data[i / 2] >> (i % 2 * 4) & 15);
        let mut values = Vec::with_capacity(COUNT);
        let mut first = Vec::with_capacity(SIDE);
        for y in 0..SIDE {
            let mut sum = 0u16;
            for x in 0..SIDE {
                let i = y * SIDE + x;
                let low = nibble(i) | nibble(COUNT + i) << 4;
                let step = low | u16::from(data[COUNT + i]) << 8;
                if x == 0 {
                    first.push(step);
                }
                sum = sum.wrapping_add(step.wrapping_sub(BIAS));
                values.push(sum);
            }
        }
        Ok(Self {
            values,
            first,
            rest: data[FULL..].to_vec(),
        })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = vec![0; FULL];
        for y in 0..SIDE {
            let mut old = 0u16;
            for x in 0..SIDE {
                let i = y * SIDE + x;
                let mut now = self.values[i];
                if x == 0 {
                    now = self.first[y].wrapping_sub(BIAS);
                }
                let step = now.wrapping_sub(old).wrapping_add(BIAS);
                old = now;
                out[i / 2] |= (step as u8 & 15) << (i % 2 * 4);
                let second = COUNT + i;
                out[second / 2] |= (step as u8 >> 4) << (second % 2 * 4);
                out[COUNT + i] = (step >> 8) as u8;
            }
        }
        out.extend(&self.rest);
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub name: String,
    /// Mitte in Metern
    pub x: f32,
    pub z: f32,
    pub size: f32,
}

impl Tile {
    /// In diesem Archiv liegt die Kachel, immer zu viert.
    pub fn archive(&self) -> Option<String> {
        let number = u32::from_str_radix(self.name.get(2..)?, 16).ok()?;
        Some(format!("{}{:08X}", self.name.get(1..2)?, number & !3))
    }

    /// Weltposition von einem Punkt der Kachel
    pub fn place(&self, column: usize, row: usize) -> [f32; 2] {
        let step = self.size / 256.0;
        let at =
            |i: usize, middle: f32| middle - self.size / 2.0 + (i as f32 - BORDER as f32) * step;
        [at(column, self.x), at(row, self.z)]
    }
}

/// Womit eine Materialnummer aus `.mate` gemalt wird
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Ebene in `MaterialAlb`, das ist nicht dieselbe Nummer
    pub layer: u8,
    /// Wie oft sich das Bild pro Meter wiederholt
    pub repeat: f32,
}

pub struct Scene {
    pub tiles: Vec<Tile>,
    pub grounds: Vec<Material>,
    /// So viele Meter sind der größte Höhenwert.
    pub height: f32,
}

impl Scene {
    pub fn read(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"TSCB") {
            return Err(Error::WrongMagic("TSCB"));
        }
        let r = Reader::little(data);
        let real = |at: usize| r.u32(at).map(f32::from_bits);
        let (scale, height) = (real(0x10)?, real(0x14)?);
        let list = 0x78 + r.offset(0x78)?;
        let tiles = (0..r.offset(0x38)?).map(|i| {
            let at = list + i * 4;
            let at = at + r.offset(at)?;
            let name = at + 96;
            Ok(Tile {
                name: r.c_str(name + r.offset(name)?)?.to_owned(),
                x: real(at)? * scale,
                z: real(at + 4)? * scale,
                size: real(at + 8)? * scale,
            })
        });
        let list = 0x74 + r.offset(0x74)?;
        let grounds = (0..r.offset(0x34)?).map(|i| {
            let at = list + i * 4;
            let at = at + r.offset(at)?;
            Ok(Material {
                layer: r.u32(at)? as u8,
                repeat: real(at + 16)?,
            })
        });
        Ok(Self {
            tiles: tiles.collect::<Result<_>>()?,
            grounds: grounds.collect::<Result<_>>()?,
            height,
        })
    }
}

/// Bodenmaterial (`.mate`): zwei Materialien pro Punkt und wie stark das zweite durchkommt
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub first: Vec<u8>,
    pub second: Vec<u8>,
    pub blend: Vec<u8>,
    pub extra: Vec<u8>,
}

impl Paint {
    pub fn read(data: &[u8]) -> Result<Self> {
        if data.len() != COUNT * 4 {
            return invalid("This is not a ground material tile");
        }
        let mut parts = data.chunks(COUNT).map(|part| {
            let rows = part.chunks(SIDE).flat_map(|row| {
                row.iter().scan(0u8, |sum, v| {
                    *sum = sum.wrapping_add(*v);
                    Some(*sum)
                })
            });
            rows.collect::<Vec<u8>>()
        });
        let mut next = || parts.next().unwrap_or_default();
        Ok(Self {
            first: next(),
            second: next(),
            blend: next(),
            extra: next(),
        })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(COUNT * 4);
        for part in [&self.first, &self.second, &self.blend, &self.extra] {
            for row in part.chunks(SIDE) {
                let mut old = 0u8;
                for v in row {
                    out.push(v.wrapping_sub(old));
                    old = *v;
                }
            }
        }
        out
    }
}

/// Wasser und Gras sind gröber, gleicher Rand
pub const COARSE: usize = 68;
const WATER: usize = COARSE * COARSE * 8;

/// Wasser (`.water.extm`), pro Punkt Höhe, zweimal Strömung und das Material
#[derive(Clone, Debug, PartialEq)]
pub struct Water {
    pub cells: Vec<[u16; 4]>,
}

impl Water {
    pub fn read(data: &[u8]) -> Result<Self> {
        if data.len() != WATER + 1365 * 4 {
            return invalid("This is not a water tile");
        }
        let cells = data[..WATER].as_chunks::<8>().0.iter();
        let cells = cells.map(|c| [0, 2, 4, 6].map(|i| u16::from_le_bytes([c[i], c[i + 1]])));
        Ok(Self {
            cells: cells.collect(),
        })
    }

    pub fn write(&self) -> Vec<u8> {
        let cells = self.cells.iter().flatten();
        let mut out: Vec<u8> = cells.flat_map(|v| v.to_le_bytes()).collect();
        // danach kommen höchster und tiefster wert, immer gröber bis nur noch einer da ist
        let mut side = 32;
        let mut ranges = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let near = (0..9).map(|i| {
                    let (x, y) = (x * 2 + BORDER + i % 3, y * 2 + BORDER + i / 3);
                    self.cells[y * COARSE + x][0]
                });
                let range = near.fold((0, u16::MAX), |r, v| (r.0.max(v), r.1.min(v)));
                ranges.push(range);
            }
        }
        loop {
            for (high, low) in &ranges {
                out.extend(high.to_le_bytes());
                out.extend(low.to_le_bytes());
            }
            if side == 1 {
                return out;
            }
            let half = side / 2;
            let joined = (0..half * half).map(|i| {
                let at = i / half * 2 * side + i % half * 2;
                let near = [at, at + 1, at + side, at + side + 1].map(|i| ranges[i]);
                near.iter()
                    .fold((0, u16::MAX), |r, v| (r.0.max(v.0), r.1.min(v.1)))
            });
            ranges = joined.collect();
            side = half;
        }
    }
}
