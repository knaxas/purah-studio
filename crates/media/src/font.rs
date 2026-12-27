//! Schriften (BFOTF, BFTTF): normale OTF- und TTF-Dateien, nur mit einem Schlüssel verwurstet
use crate::{Result, fail, slice};

const MAGIC: u32 = 0x7f9a_0218;

#[derive(Clone)]
pub struct Font {
    /// Die normale Schriftdatei
    pub data: Vec<u8>,
    key: u32,
}

fn word(data: &[u8], at: usize) -> Result<u32> {
    let raw = slice(data, at, 4)?;
    Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn is_font(data: &[u8]) -> bool {
    data.starts_with(b"OTTO") || data.starts_with(&[0, 1, 0, 0]) || data.starts_with(b"true")
}

fn scramble(data: &[u8], key: u32) -> Vec<u8> {
    let key = key.to_be_bytes();
    let bytes = data.iter().zip(key.iter().cycle());
    bytes.map(|(a, b)| a ^ b).collect()
}

impl Font {
    pub fn detect(data: &[u8]) -> bool {
        let Ok(first) = word(data, 0) else {
            return false;
        };
        let start = data.get(8..12);
        start.is_some_and(|start| is_font(&scramble(start, first ^ MAGIC)))
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        let key = word(data, 0)? ^ MAGIC;
        let size = (word(data, 4)? ^ key) as usize;
        let font = scramble(slice(data, 8, size)?, key);
        if !is_font(&font) {
            return fail("This is not a font");
        }
        Ok(Self { data: font, key })
    }

    pub fn ending(&self) -> &'static str {
        ending(&self.data)
    }

    pub fn replace(&self, font: &[u8]) -> Result<Vec<u8>> {
        if !is_font(font) {
            return fail("Only OTF and TTF fonts work");
        }
        if ending(font) != self.ending() {
            return fail(format!("The game expects a .{} font here", self.ending()));
        }
        let padded = font.len().next_multiple_of(4);
        let mut out = (MAGIC ^ self.key).to_be_bytes().to_vec();
        out.extend((font.len() as u32 ^ self.key).to_be_bytes());
        out.extend(scramble(font, self.key));
        // aufgefüllt wird mit verwursteten nullen
        let key = self.key.to_be_bytes();
        out.extend((font.len()..padded).map(|i| key[i % 4]));
        Ok(out)
    }
}

fn ending(font: &[u8]) -> &'static str {
    if font.starts_with(b"OTTO") {
        "otf"
    } else {
        "ttf"
    }
}
