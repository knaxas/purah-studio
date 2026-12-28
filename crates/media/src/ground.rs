//! Alles vom Boden, was eigentlich ein Bild ist: Höhen, Material, Wasser, Gras und die Karten im Menü.
//! Jeder Wert pro Punkt bekommt ein eigenes graues Feld, die liegen nebeneinander.
use formats::terrain::{COARSE, Heights, Paint, SIDE, Water};

use crate::{
    Error, Result, fail,
    image::{Image, gray_from_png, gray_to_png},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    Height,
    Material,
    Water,
    Grass,
    Bake,
    Menu,
    Gray,
}

/// Ein Feld, Zeile für Zeile
type Plane = Vec<u16>;

pub struct Sheet {
    /// Breite und Höhe von einem Feld
    side: [usize; 2],
    planes: Vec<Plane>,
}

impl Sheet {
    fn columns(&self) -> usize {
        self.planes.len().min(2)
    }

    pub fn size(&self) -> [usize; 2] {
        let rows = self.planes.len().div_ceil(2);
        [self.side[0] * self.columns(), self.side[1] * rows]
    }

    /// Wo ein Punkt im ganzen Bild liegt
    fn place(&self, plane: usize, i: usize) -> usize {
        let [w, h] = self.side;
        let (x, y) = (plane % 2 * w + i % w, plane / 2 * h + i / w);
        y * self.size()[0] + x
    }

    fn joined(&self, value: impl Fn(&Plane, u16) -> u16) -> Vec<u16> {
        let [w, h] = self.size();
        let mut out = vec![0; w * h];
        for (n, plane) in self.planes.iter().enumerate() {
            for (i, v) in plane.iter().enumerate() {
                out[self.place(n, i)] = value(plane, *v);
            }
        }
        out
    }
}

fn wide(v: u8) -> u16 {
    u16::from(v) * 257
}

fn narrow(v: u16) -> u8 {
    ((u32::from(v) + 128) / 257) as u8
}

fn text(e: formats::Error) -> Error {
    Error(e.to_string())
}

/// Meter in Achteln, tiefer als -4096 geht es nirgends
fn metres(v: f32) -> u16 {
    ((v + 4096.0) * 8.0).round().clamp(0.0, 65535.0) as u16
}

impl Ground {
    /// Die meisten haben keine Kennung, da muss der Name reichen.
    pub fn detect(name: &str, data: &[u8]) -> Option<Self> {
        let is = |ending: &str| name.ends_with(ending) || name.contains(&format!("{ending}."));
        let points = SIDE * SIDE;
        let coarse = COARSE * COARSE;
        let menu = || {
            let word = |i: usize| crate::u32_at(data, i).ok().map(|v| v as usize);
            let size = word(0)?.checked_mul(word(4)?)?.checked_mul(8)?;
            (size > 0 && size.checked_add(16)? == data.len()).then_some(Self::Menu)
        };
        match data.len() {
            _ if is(".hght") && Heights::detect(data) => Some(Self::Height),
            n if is(".mate") && n == points * 4 => Some(Self::Material),
            n if is(".bake.extm") && n == points => Some(Self::Bake),
            n if is(".grass.extm") && n == coarse * 4 => Some(Self::Grass),
            _ if is(".water.extm") && Water::read(data).is_ok() => Some(Self::Water),
            4096 if is(".raw") => Some(Self::Gray),
            _ if is(".bhtmp") => menu(),
            _ => None,
        }
    }

    /// Was in welchem Feld steht
    pub fn name(self) -> &'static str {
        match self {
            Self::Height => "Ground height",
            Self::Material => "Ground: material 1, material 2, blend, extra",
            Self::Water => "Water: height, flow X, flow Z, material",
            Self::Grass => "Grass: red, green, blue, height",
            Self::Bake => "Baked ground light",
            Self::Menu => "Map: height in 1/8 m from -4096 m, filled or not",
            Self::Gray => "Gray picture",
        }
    }

    pub fn sheet(self, data: &[u8]) -> Result<Sheet> {
        let bytes = |v: &[u8]| v.iter().map(|v| wide(*v)).collect::<Plane>();
        let (side, planes) = match self {
            Self::Height => ([SIDE; 2], vec![Heights::read(data).map_err(text)?.values]),
            Self::Material => {
                let p = Paint::read(data).map_err(text)?;
                let planes = [&p.first, &p.second, &p.blend, &p.extra];
                ([SIDE; 2], planes.map(|p| bytes(p)).to_vec())
            }
            Self::Water => {
                let cells = Water::read(data).map_err(text)?.cells;
                let plane = |k: usize| cells.iter().map(|c| c[k]).collect();
                ([COARSE; 2], (0..4).map(plane).collect())
            }
            Self::Grass => {
                let cells = data.as_chunks::<4>().0;
                let plane = |k: usize| cells.iter().map(|c| wide(c[k])).collect();
                ([COARSE; 2], (0..4).map(plane).collect())
            }
            Self::Bake => ([SIDE; 2], vec![bytes(data)]),
            Self::Gray => ([64; 2], vec![bytes(data)]),
            Self::Menu => {
                let side = [0, 4].map(|i| crate::u32_at(data, i));
                let [w, h] = side;
                let cells = data[16..].as_chunks::<8>().0;
                let real = |c: &[u8; 8], k: usize| {
                    f32::from_le_bytes([c[k], c[k + 1], c[k + 2], c[k + 3]])
                };
                let heights = cells.iter().map(|c| metres(real(c, 0))).collect();
                let filled = cells.iter().map(|c| u16::from(real(c, 4) > 0.5) * 65535);
                (
                    [w? as usize, h? as usize],
                    vec![heights, filled.collect::<Plane>()],
                )
            }
        };
        if planes.iter().any(|p| p.len() != side[0] * side[1]) {
            return fail("This ground file has an unknown size");
        }
        Ok(Sheet { side, planes })
    }

    /// Zum Anschauen, jedes Feld auf hell und dunkel gestreckt
    pub fn image(self, data: &[u8]) -> Result<Image> {
        let sheet = self.sheet(data)?;
        let [width, height] = sheet.size();
        let ranges: Vec<_> = sheet
            .planes
            .iter()
            .map(|p| {
                (
                    p.iter().min().copied().unwrap_or(0),
                    p.iter().max().copied().unwrap_or(0),
                )
            })
            .collect();
        let mut rgba = [0, 0, 0, 255].repeat(width * height);
        for (n, plane) in sheet.planes.iter().enumerate() {
            let (low, high) = ranges[n];
            let span = u32::from(high - low).max(1);
            for (i, v) in plane.iter().enumerate() {
                let at = sheet.place(n, i) * 4;
                rgba[at..at + 3].fill((u32::from(v - low) * 255 / span) as u8);
            }
        }
        Ok(Image {
            width,
            height,
            rgba,
        })
    }

    /// Die echten Werte als graues PNG mit 16 Bit
    pub fn to_png(self, data: &[u8]) -> Result<Vec<u8>> {
        let sheet = self.sheet(data)?;
        let [w, h] = sheet.size();
        gray_to_png(w, h, &sheet.joined(|_, v| v))
    }

    /// Nur Punkte, die im Bild anders sind, werden angefasst.
    pub fn replace(self, data: &[u8], picture: &[u8]) -> Result<Vec<u8>> {
        let sheet = self.sheet(data)?;
        let size = sheet.size();
        let small = matches!(self, Self::Material | Self::Grass | Self::Bake | Self::Gray);
        let (w, h, values) = match gray_from_png(picture) {
            Ok(v) => v,
            Err(_) if small => {
                let image = Image::from_any(picture)?;
                let values = image
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| wide(p[0]))
                    .collect();
                (image.width, image.height, values)
            }
            Err(e) => return Err(e),
        };
        if [w, h] != size {
            return fail(format!(
                "This picture is {w} x {h}, but {} x {} is needed",
                size[0], size[1]
            ));
        }
        let new = |n: usize, i: usize| values[sheet.place(n, i)];
        let bytes = |n: usize| -> Vec<u8> {
            let count = sheet.planes[n].len();
            (0..count).map(|i| narrow(new(n, i))).collect()
        };
        Ok(match self {
            Self::Height => {
                let mut tile = Heights::read(data).map_err(text)?;
                for (i, v) in tile.values.iter_mut().enumerate() {
                    *v = new(0, i);
                }
                tile.write()
            }
            Self::Material => Paint {
                first: bytes(0),
                second: bytes(1),
                blend: bytes(2),
                extra: bytes(3),
            }
            .write(),
            Self::Water => {
                let mut water = Water::read(data).map_err(text)?;
                for (i, cell) in water.cells.iter_mut().enumerate() {
                    *cell = [0, 1, 2, 3].map(|n| new(n, i));
                }
                water.write()
            }
            Self::Grass => {
                let planes = [0, 1, 2, 3].map(bytes);
                let cells = 0..planes[0].len();
                cells
                    .flat_map(|i| [0, 1, 2, 3].map(|n| planes[n][i]))
                    .collect()
            }
            Self::Bake | Self::Gray => bytes(0),
            Self::Menu => {
                let mut out = data.to_vec();
                for (i, cell) in out[16..].as_chunks_mut::<8>().0.iter_mut().enumerate() {
                    if new(0, i) != sheet.planes[0][i] {
                        let height = f32::from(new(0, i)) / 8.0 - 4096.0;
                        cell[..4].copy_from_slice(&height.to_le_bytes());
                    }
                    let filled = new(1, i) > 32767;
                    if filled != (sheet.planes[1][i] > 32767) {
                        let filled = f32::from(u8::from(filled));
                        cell[4..].copy_from_slice(&filled.to_le_bytes());
                    }
                }
                out
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_map_keeps_what_is_not_touched() {
        let mut data = vec![2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        for v in [1.03f32, 1.0, 200.7, 0.0, -3.3, 1.0, 0.0, 0.0] {
            data.extend(v.to_le_bytes());
        }
        let kind = Ground::detect("G_00-00.bhtmp.zs", &data).unwrap();
        assert_eq!(kind, Ground::Menu);
        let png = kind.to_png(&data).unwrap();
        assert_eq!(kind.replace(&data, &png).unwrap(), data);
        let (w, h, mut values) = gray_from_png(&png).unwrap();
        assert_eq!((w, h), (4, 2));
        values[0] = metres(50.0);
        let png = gray_to_png(w, h, &values).unwrap();
        let new = kind.replace(&data, &png).unwrap();
        assert_eq!(new[16..20], 50f32.to_le_bytes());
        assert_eq!(new[20..], data[20..]);
        assert!(
            kind.replace(&data, &gray_to_png(2, 2, &[0; 4]).unwrap())
                .is_err()
        );
    }
}
