use crate::{
    Error, Result, astc, fail,
    image::Image,
    parallel, set_u32, slice,
    tiling::{Tiling, default_block_height},
    u16_at, u32_at, u64_at,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pixels {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    Astc(usize, usize),
    R8,
    Rg8,
    Rgba8,
    Rgba16F,
}

const ASTC: [(usize, usize); 14] = [
    (4, 4),
    (5, 4),
    (5, 5),
    (6, 5),
    (6, 6),
    (8, 5),
    (8, 6),
    (8, 8),
    (10, 5),
    (10, 6),
    (10, 8),
    (10, 10),
    (12, 10),
    (12, 12),
];

impl Pixels {
    fn block(self) -> (usize, usize, usize) {
        match self {
            Self::Bc1 | Self::Bc4 => (4, 4, 8),
            Self::Bc2 | Self::Bc3 | Self::Bc5 | Self::Bc7 => (4, 4, 16),
            Self::Astc(w, h) => (w, h, 16),
            Self::R8 => (1, 1, 1),
            Self::Rg8 => (1, 1, 2),
            Self::Rgba8 => (1, 1, 4),
            Self::Rgba16F => (1, 1, 8),
        }
    }

    pub fn is_writable(self) -> bool {
        !matches!(self, Self::Bc2 | Self::Bc7 | Self::Rgba16F)
    }

    fn from_txtg(id: u16) -> Option<Self> {
        Some(match id {
            0x101..=0x10c => Self::Astc(4, 4),
            0x202 | 0x203 | 0x302 | 0x305 => Self::Bc1,
            0x505 => Self::Bc3,
            0x602 | 0x605..=0x609 => Self::Bc4,
            0x702..=0x709 => Self::Bc5,
            0x901 => Self::Bc7,
            0xa0a => Self::Rgba8,
            0xb0b => Self::Rg8,
            0xc0c => Self::R8,
            _ => return None,
        })
    }

    fn from_bntx(id: u32) -> Option<Self> {
        Some(match id >> 8 {
            0x02 => Self::R8,
            0x09 => Self::Rg8,
            0x0b => Self::Rgba8,
            0x15 => Self::Rgba16F,
            0x1a => Self::Bc1,
            0x1b => Self::Bc2,
            0x1c => Self::Bc3,
            0x1d => Self::Bc4,
            0x1e => Self::Bc5,
            0x20 => Self::Bc7,
            id @ 0x2d..=0x3a => {
                let (w, h) = ASTC[id as usize - 0x2d];
                Self::Astc(w, h)
            }
            _ => return None,
        })
    }

    fn decode(self, data: &[u8], width: usize, height: usize) -> Image {
        let (bw, bh, size) = self.block();
        let columns = width.div_ceil(bw);
        let rows = parallel(height.div_ceil(bh), |row| {
            let lines = bh.min(height - row * bh);
            let mut out = vec![0; width * lines * 4];
            let mut block = [0u32; 144];
            for column in 0..columns {
                let at = (row * columns + column) * size;
                self.decode_block(&data[at..at + size], &mut block);
                for y in 0..lines {
                    for x in 0..bw.min(width - column * bw) {
                        let to = (y * width + column * bw + x) * 4;
                        let [b, g, r, a] = block[y * bw + x].to_le_bytes();
                        out[to..to + 4].copy_from_slice(&[r, g, b, a]);
                    }
                }
            }
            out
        });
        Image {
            width,
            height,
            rgba: rows.concat(),
        }
    }

    fn decode_block(self, data: &[u8], out: &mut [u32; 144]) {
        let color = |r: u8, g: u8, b: u8, a: u8| u32::from_le_bytes([b, g, r, a]);
        match self {
            Self::Bc1 => texture2ddecoder::decode_bc1a_block(data, out),
            Self::Bc2 => texture2ddecoder::decode_bc2_block(data, out),
            Self::Bc3 => texture2ddecoder::decode_bc3_block(data, out),
            Self::Bc4 => {
                texture2ddecoder::decode_bc4_block(data, out);
                for v in &mut out[..16] {
                    let r = v.to_le_bytes()[2];
                    *v = color(r, r, r, 255);
                }
            }
            Self::Bc5 => {
                texture2ddecoder::decode_bc5_block(data, out);
                for v in &mut out[..16] {
                    let [_, g, r, _] = v.to_le_bytes();
                    *v = color(r, g, 0, 255);
                }
            }
            Self::Bc7 => texture2ddecoder::decode_bc7_block(data, out),
            Self::Astc(w, h) => texture2ddecoder::decode_astc_block(data, w, h, out),
            Self::R8 => out[0] = color(data[0], data[0], data[0], 255),
            Self::Rg8 => out[0] = color(data[0], data[1], 0, 255),
            Self::Rgba8 => out[0] = color(data[0], data[1], data[2], data[3]),
            Self::Rgba16F => {
                let [r, g, b, a] = std::array::from_fn(|i| {
                    let v = half(u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]));
                    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                });
                out[0] = color(r, g, b, a);
            }
        }
    }

    fn encode(self, image: &Image) -> Result<Vec<u8>> {
        let (bw, bh, _) = self.block();
        let columns = image.width.div_ceil(bw);
        let astc = astc::Encoder::new(bw, bh);
        let bc = |format: texpresso::Format, x: usize, y: usize| {
            let block = image.block(x, y, 4, 4);
            let mut pixels = [[0; 4]; 16];
            pixels.copy_from_slice(&block);
            let mut out = vec![0; format.block_size()];
            let params = texpresso::Params::default();
            format.compress_block_masked(pixels, u32::MAX, params, &mut out);
            out
        };
        if !self.is_writable() {
            return fail("The editor cannot write this image format");
        }
        let rows = parallel(image.height.div_ceil(bh), |y| {
            let block = |x: usize| match self {
                Self::Bc1 => bc(texpresso::Format::Bc1, x, y),
                Self::Bc3 => bc(texpresso::Format::Bc3, x, y),
                Self::Bc4 => bc(texpresso::Format::Bc4, x, y),
                Self::Bc5 => bc(texpresso::Format::Bc5, x, y),
                Self::Astc(w, h) => astc.block(&image.block(x, y, w, h)).to_vec(),
                Self::R8 => image.block(x, y, 1, 1)[0][..1].to_vec(),
                Self::Rg8 => image.block(x, y, 1, 1)[0][..2].to_vec(),
                _ => image.block(x, y, 1, 1)[0].to_vec(),
            };
            (0..columns).flat_map(block).collect::<Vec<u8>>()
        });
        Ok(rows.concat())
    }
}

impl std::fmt::Display for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Astc(w, h) => write!(f, "ASTC {w}x{h}"),
            other => f.write_str(&format!("{other:?}").to_uppercase()),
        }
    }
}

fn half(v: u16) -> f32 {
    let sign = if v >> 15 == 1 { -1.0 } else { 1.0 };
    let (exponent, fraction) = (i32::from(v >> 10 & 31), f32::from(v & 1023) / 1024.0);
    sign * match exponent {
        0 => fraction * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + fraction) * 2f32.powi(e - 15),
    }
}

/// Wo eine Fläche in der Datei liegt
#[derive(Clone, Copy, Debug)]
struct Surface {
    layer: usize,
    mip: usize,
    at: usize,
    size: usize,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    pub mips: usize,
    /// None, wenn das Format unbekannt ist
    pub pixels: Option<Pixels>,
    pub format: u32,
    block_height: usize,
    surfaces: Vec<Surface>,
}

impl Texture {
    fn tiling(&self, pixels: Pixels, mip: usize) -> Tiling {
        let (bw, bh, size) = pixels.block();
        let (width, height) = self.size(mip);
        let (row, rows) = (width.div_ceil(bw) * size, height.div_ceil(bh));
        if mip == 0 {
            return Tiling {
                row,
                rows,
                block_height: self.block_height,
            };
        }
        Tiling::for_mip(row, rows, self.block_height)
    }

    pub fn size(&self, mip: usize) -> (usize, usize) {
        ((self.width >> mip).max(1), (self.height >> mip).max(1))
    }

    fn pixels(&self) -> Result<Pixels> {
        let unknown = || Error(format!("The image format {:#x} is unknown", self.format));
        self.pixels.ok_or_else(unknown)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Container {
    Txtg,
    Bntx,
}

/// Eine TXTG- oder BNTX-Datei
#[derive(Clone)]
pub struct Textures {
    data: Vec<u8>,
    container: Container,
    pub list: Vec<Texture>,
}

const TABLE: usize = 0x50;

impl Textures {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(b"BNTX") || data.get(4..8) == Some(b"6PK0")
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        let (container, list) = if data.starts_with(b"BNTX") {
            (Container::Bntx, bntx(data)?)
        } else {
            (Container::Txtg, vec![txtg(data)?])
        };
        for t in &list {
            let sizes = [t.width, t.height, t.layers, t.mips];
            if sizes.contains(&0) || t.width > 16384 || t.height > 16384 || t.mips > 15 {
                return fail("The image size is invalid");
            }
        }
        Ok(Self {
            data: data.to_vec(),
            container,
            list,
        })
    }

    pub fn name(&self) -> &'static str {
        match self.container {
            Container::Txtg => "TXTG",
            Container::Bntx => "BNTX",
        }
    }

    fn tiled(&self, surface: &Surface, limit: usize) -> Result<Vec<u8>> {
        let raw = slice(&self.data, surface.at, surface.size)?;
        match self.container {
            Container::Bntx => Ok(raw.to_vec()),
            Container::Txtg => zstd::bulk::decompress(raw, limit.next_multiple_of(1 << 20))
                .map_err(|e| Error(format!("The image data cannot be unpacked: {e}"))),
        }
    }

    pub fn image(&self, index: usize, layer: usize, mip: usize) -> Result<Image> {
        let missing = || Error("This mip level does not exist".into());
        let texture = self.list.get(index).ok_or_else(missing)?;
        let pixels = texture.pixels()?;
        let mut surfaces = texture.surfaces.iter();
        let surface = surfaces.find(|s| s.layer == layer && s.mip == mip);
        let tiling = texture.tiling(pixels, mip);
        let needed = tiling.size();
        let tiled = self.tiled(surface.ok_or_else(missing)?, needed)?;
        let linear = tiling.to_linear(&tiled).ok_or_else(|| {
            Error(format!(
                "Image data is missing ({} instead of {needed} bytes)",
                tiled.len()
            ))
        })?;
        let (width, height) = texture.size(mip);
        // der dekodierer steigt bei kaputten blöcken mit nem panic aus
        std::panic::catch_unwind(|| pixels.decode(&linear, width, height))
            .map_err(|_| Error("The image data is damaged".into()))
    }

    /// Tauscht eine Ebene samt aller kleineren Stufen aus. Größe und Format bleiben.
    pub fn replace(&self, index: usize, layer: usize, image: &Image) -> Result<Vec<u8>> {
        let texture = self.list.get(index);
        let texture = texture.ok_or_else(|| Error("This texture does not exist".into()))?;
        let pixels = texture.pixels()?;
        if (image.width, image.height) != (texture.width, texture.height) {
            return fail(format!(
                "The image must be {}x{} pixels, but it is {}x{}",
                texture.width, texture.height, image.width, image.height
            ));
        }
        let mut image = image.clone();
        let mut fresh = Vec::new();
        for mip in 0..texture.mips {
            if mip > 0 {
                image = image.half();
            }
            let position = texture
                .surfaces
                .iter()
                .position(|s| s.layer == layer && s.mip == mip)
                .ok_or_else(|| Error("This layer does not exist".into()))?;
            let tiling = texture.tiling(pixels, mip);
            let needed = tiling.size();
            let mut tiled = self.tiled(&texture.surfaces[position], needed)?;
            if tiled.len() < needed {
                return fail("Image data is missing, the file is damaged");
            }
            tiling.to_tiled(&pixels.encode(&image)?, &mut tiled);
            fresh.push((position, tiled));
        }
        if self.container == Container::Bntx {
            let mut data = self.data.clone();
            for (position, tiled) in fresh {
                let at = texture.surfaces[position].at;
                data[at..at + tiled.len()].copy_from_slice(&tiled);
            }
            return Ok(data);
        }
        let count = texture.surfaces.len();
        let start = TABLE + count * 12;
        let mut data = self.data[..start].to_vec();
        for (i, surface) in texture.surfaces.iter().enumerate() {
            let packed = match fresh.iter().find(|(p, _)| *p == i) {
                Some((_, tiled)) => zstd::bulk::compress(tiled, 16)
                    .map_err(|e| Error(format!("Packing failed: {e}")))?,
                None => self.data[surface.at..surface.at + surface.size].to_vec(),
            };
            set_u32(&mut data, TABLE + count * 4 + i * 8, packed.len() as u32);
            data.extend(packed);
        }
        Ok(data)
    }
}

fn txtg(data: &[u8]) -> Result<Texture> {
    let width = usize::from(u16_at(data, 8)?);
    let height = usize::from(u16_at(data, 0xa)?);
    let layers = usize::from(u16_at(data, 0xc)?);
    let mips = usize::from(slice(data, 0xe, 1)?[0]);
    let format = u16_at(data, 0x3c)?;
    let count = layers * mips;
    let mut at = TABLE + count * 12;
    let mut surfaces = Vec::new();
    for i in 0..count {
        let size = u32_at(data, TABLE + count * 4 + i * 8)? as usize;
        slice(data, at, size)?;
        surfaces.push(Surface {
            layer: u16_at(data, TABLE + i * 4)?.into(),
            mip: slice(data, TABLE + i * 4 + 2, 1)?[0].into(),
            at,
            size,
        });
        at += size;
    }
    let mut texture = Texture {
        name: String::new(),
        width,
        height,
        layers,
        mips,
        pixels: None,
        format: format.into(),
        block_height: 1,
        surfaces,
    };
    let Some(pixels) = Pixels::from_txtg(format) else {
        return Ok(texture);
    };
    let mut set = |pixels: Pixels| {
        texture.block_height = default_block_height(height.div_ceil(pixels.block().1));
        texture.pixels = Some(pixels);
        (0..mips.min(15)).all(|mip| {
            let surface = texture.surfaces.iter().find(|s| s.mip == mip);
            surface.is_some_and(|s| {
                unpacked_size(&data[s.at..s.at + s.size])
                    == Some(texture.tiling(pixels, mip).size())
            })
        })
    };
    // welche blockgröße ASTC hat, verrät nur die datenmenge
    if let Pixels::Astc(..) = pixels {
        if !ASTC.iter().any(|(w, h)| set(Pixels::Astc(*w, *h))) {
            texture.pixels = None;
        }
    } else {
        set(pixels);
    }
    Ok(texture)
}

fn unpacked_size(packed: &[u8]) -> Option<usize> {
    if let Ok(Some(size)) = zstd::zstd_safe::get_frame_content_size(packed) {
        return usize::try_from(size).ok();
    }
    let mut counter = Counter(0);
    zstd::stream::copy_decode(packed, &mut counter).ok()?;
    Some(counter.0)
}

struct Counter(usize);

impl std::io::Write for Counter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 += data.len();
        if self.0 > 1 << 30 {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn bntx(data: &[u8]) -> Result<Vec<Texture>> {
    let count = u32_at(data, 0x24)? as usize;
    let table = u64_at(data, 0x28)?;
    slice(data, table, count.saturating_mul(8))?;
    (0..count)
        .map(|i| {
            let at = u64_at(data, table + i * 8)?;
            if slice(data, at, 4)? != b"BRTI" {
                return fail(format!("The image description is missing at byte {at:#x}"));
            }
            let mips = usize::from(u16_at(data, at + 0x16)?);
            let word = |o: usize| u32_at(data, at + o).map(|v| v as usize);
            let (layers, size) = (word(0x30)?, word(0x50)?);
            let format = u32_at(data, at + 0x1c)?;
            let name = u64_at(data, at + 0x60)?;
            let name = slice(data, name + 2, u16_at(data, name)?.into())?;
            let offsets = u64_at(data, at + 0x70)?;
            if layers > 4096 || mips > 15 {
                return fail("The image size is invalid");
            }
            let step = size / layers.max(1);
            let start = u64_at(data, offsets)?;
            let mut surfaces = Vec::new();
            for mip in 0..mips {
                let from = u64_at(data, offsets + mip * 8)?;
                let end = if mip + 1 < mips {
                    u64_at(data, offsets + mip * 8 + 8)?
                } else {
                    start + step
                };
                for layer in 0..layers {
                    let surface = Surface {
                        layer,
                        mip,
                        at: from + layer * step,
                        size: end.saturating_sub(from),
                    };
                    slice(data, surface.at, surface.size)?;
                    surfaces.push(surface);
                }
            }
            Ok(Texture {
                name: String::from_utf8_lossy(name).into_owned(),
                width: word(0x24)?,
                height: word(0x28)?,
                layers,
                mips,
                pixels: Pixels::from_bntx(format),
                format,
                block_height: 1 << (u32_at(data, at + 0x34)? & 7),
                surfaces,
            })
        })
        .collect()
}
