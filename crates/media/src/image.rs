use crate::{Error, Result, fail};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn to_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&self.rgba))
            .map_err(|e| Error(format!("The PNG cannot be written: {e}")))?;
        Ok(out)
    }

    /// PNG, JPG, BMP, TGA und WebP
    pub fn from_any(data: &[u8]) -> Result<Self> {
        if data.starts_with(b"\x89PNG") {
            return Self::from_png(data);
        }
        let bad = |e: image::ImageError| Error(format!("This picture cannot be read: {e}"));
        let reader = image::ImageReader::new(std::io::Cursor::new(data));
        let mut reader = reader
            .with_guessed_format()
            .map_err(|e| Error(format!("This picture cannot be read: {e}")))?;
        // TGA hat keinen erkennbaren anfang
        if reader.format().is_none() {
            reader.set_format(image::ImageFormat::Tga);
        }
        let picture = reader.decode().map_err(bad)?.into_rgba8();
        Ok(Self {
            width: picture.width() as usize,
            height: picture.height() as usize,
            rgba: picture.into_raw(),
        })
    }

    pub fn scaled(&self, width: usize, height: usize) -> Self {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let source =
            image::RgbaImage::from_raw(self.width as u32, self.height as u32, self.rgba.clone());
        let filter = image::imageops::FilterType::CatmullRom;
        let picture = source
            .map(|s| image::imageops::resize(&s, width as u32, height as u32, filter).into_raw());
        Self {
            width,
            height,
            rgba: picture.unwrap_or_else(|| vec![0; width * height * 4]),
        }
    }

    pub fn from_png(data: &[u8]) -> Result<Self> {
        let bad = |e: png::DecodingError| Error(format!("The PNG cannot be read: {e}"));
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(bad)?;
        let size = reader.output_buffer_size();
        let mut pixels = vec![0; size.ok_or_else(|| Error("The PNG is too large".into()))?];
        let info = reader.next_frame(&mut pixels).map_err(bad)?;
        pixels.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => pixels,
            png::ColorType::Rgb => pixels
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|[r, g, b]| [*r, *g, *b, 255])
                .collect(),
            png::ColorType::Grayscale => pixels.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
            png::ColorType::GrayscaleAlpha => pixels
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|[v, a]| [*v, *v, *v, *a])
                .collect(),
            png::ColorType::Indexed => return fail("This PNG has an unknown color format"),
        };
        Ok(Self {
            width: info.width as usize,
            height: info.height as usize,
            rgba,
        })
    }

    /// Halb so groß, jeweils vier Pixel gemittelt
    pub fn half(&self) -> Self {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                for c in 0..4 {
                    let mut sum = 2;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(self.width - 1);
                        let sy = (y * 2 + dy).min(self.height - 1);
                        sum += u32::from(self.rgba[(sy * self.width + sx) * 4 + c]);
                    }
                    rgba.push((sum / 4) as u8);
                }
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Block herausschneiden, über den Rand hinaus wird die letzte Zeile und Spalte wiederholt.
    pub fn block(&self, x: usize, y: usize, width: usize, height: usize) -> Vec<[u8; 4]> {
        let mut out = Vec::with_capacity(width * height);
        for dy in 0..height {
            for dx in 0..width {
                let sx = (x * width + dx).min(self.width - 1);
                let sy = (y * height + dy).min(self.height - 1);
                let at = (sy * self.width + sx) * 4;
                out.push([
                    self.rgba[at],
                    self.rgba[at + 1],
                    self.rgba[at + 2],
                    self.rgba[at + 3],
                ]);
            }
        }
        out
    }
}

/// Graues Bild mit 16 Bit, für Höhen
pub fn gray_to_png(width: usize, height: usize, values: &[u16]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Sixteen);
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&bytes))
        .map_err(|e| Error(format!("The PNG cannot be written: {e}")))?;
    Ok(out)
}

/// Breite, Höhe und Werte. Ist das Bild bunt, nehm ich nur den ersten Kanal.
pub fn gray_from_png(data: &[u8]) -> Result<(usize, usize, Vec<u16>)> {
    let bad = |e: png::DecodingError| Error(format!("The PNG cannot be read: {e}"));
    let decoder = png::Decoder::new(std::io::Cursor::new(data));
    let mut reader = decoder.read_info().map_err(bad)?;
    let size = reader.output_buffer_size();
    let mut pixels = vec![0; size.ok_or_else(|| Error("The PNG is too large".into()))?];
    let info = reader.next_frame(&mut pixels).map_err(bad)?;
    if info.bit_depth != png::BitDepth::Sixteen {
        return fail("Heights need a PNG with 16 bits per channel, 8 bits are too coarse");
    }
    let step = info.color_type.samples() * 2;
    let values = pixels[..info.buffer_size()].chunks_exact(step);
    let values = values.map(|v| u16::from_be_bytes([v[0], v[1]])).collect();
    Ok((info.width as usize, info.height as usize, values))
}
