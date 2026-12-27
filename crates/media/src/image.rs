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
