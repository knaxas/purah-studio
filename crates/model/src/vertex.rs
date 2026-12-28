use crate::{Result, fail};

/// So steht es in der Datei: vorne die Art, hinten die Aufteilung
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format(pub u16);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub format: Format,
    pub offset: usize,
    pub buffer: usize,
}

impl Format {
    /// Wie viele Werte und wie viele Bits jeder davon hat
    fn layout(self) -> Option<(usize, usize)> {
        Some(match self.0 & 0xff {
            0x02 => (1, 8),
            0x09 => (2, 8),
            0x0a => (1, 16),
            0x0b => (4, 8),
            0x0e => (4, 10),
            0x12 => (2, 16),
            0x14 => (1, 32),
            0x15 => (4, 16),
            0x17 => (2, 32),
            0x18 => (3, 32),
            0x19 => (4, 32),
            _ => return None,
        })
    }

    pub fn count(self) -> usize {
        self.layout().map_or(0, |(count, _)| count)
    }

    pub fn is_integer(self) -> bool {
        matches!(self.0 >> 8, 3 | 4)
    }

    fn widths(self) -> Result<([usize; 4], usize)> {
        match self.layout() {
            Some((_, 10)) => Ok(([10, 10, 10, 2], 4)),
            Some((count, bits)) => Ok(([bits; 4], count)),
            None => fail(format!("The vertex format {:#06x} is unknown", self.0)),
        }
    }

    pub fn read(self, data: &[u8]) -> Result<[f32; 4]> {
        let (widths, count) = self.widths()?;
        let mut out = [0.0; 4];
        let mut bit = 0;
        for (slot, width) in out.iter_mut().zip(widths).take(count) {
            let mut raw = [0u8; 8];
            let from = data.get(bit / 8..).unwrap_or_default();
            let len = from.len().min(8);
            raw[..len].copy_from_slice(&from[..len]);
            let value = (u64::from_le_bytes(raw) >> (bit % 8)) as u32;
            let value = value & (u32::MAX >> (32 - width));
            bit += width;
            let signed = (value << (32 - width)) as i32 >> (32 - width);
            *slot = match self.0 >> 8 {
                1 => value as f32 / ((1u64 << width) - 1) as f32,
                2 => (signed as f32 / ((1u64 << (width - 1)) - 1) as f32).max(-1.0),
                3 => value as f32,
                4 => signed as f32,
                5 if width == 16 => half_to_float(value as u16),
                5 if width == 32 => f32::from_bits(value),
                _ => return fail(format!("The vertex format {:#06x} is unknown", self.0)),
            };
        }
        Ok(out)
    }

    pub fn write(self, value: [f32; 4], out: &mut [u8]) -> Result<()> {
        let (widths, count) = self.widths()?;
        let mut packed = [0u32; 4];
        let mut bit = 0;
        for (value, width) in value.into_iter().zip(widths).take(count) {
            let raw = match self.0 >> 8 {
                1 => (value.clamp(0.0, 1.0) * ((1u64 << width) - 1) as f32).round() as u32,
                2 => (value.clamp(-1.0, 1.0) * ((1u64 << (width - 1)) - 1) as f32).round() as i32
                    as u32,
                3 => value.clamp(0.0, ((1u64 << width) - 1) as f32) as u32,
                4 => value as i32 as u32,
                5 if width == 16 => float_to_half(value).into(),
                5 if width == 32 => value.to_bits(),
                _ => return fail(format!("The vertex format {:#06x} is unknown", self.0)),
            } & (u32::MAX >> (32 - width));
            packed[bit / 32] |= raw << (bit % 32);
            bit += width;
        }
        let bytes = packed.map(u32::to_le_bytes);
        let bytes = bytes.as_flattened();
        out[..bit / 8].copy_from_slice(&bytes[..bit / 8]);
        Ok(())
    }

    pub fn size(self) -> usize {
        self.widths().map_or(0, |(widths, count)| {
            widths[..count].iter().sum::<usize>() / 8
        })
    }

    pub fn can_hold(self, value: f32) -> bool {
        match self.0 >> 8 {
            1 => (0.0..=1.0).contains(&value),
            2 => (-1.0..=1.0).contains(&value),
            5 if matches!(self.layout(), Some((_, 16))) => value.abs() < 65520.0,
            _ => true,
        }
    }
}

pub fn half_to_float(half: u16) -> f32 {
    let sign = if half & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from(half >> 10 & 31);
    let fraction = f32::from(half & 0x3ff) / 1024.0;
    sign * match exponent {
        0 => fraction * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + fraction) * 2f32.powi(e - 15),
    }
}

pub fn float_to_half(value: f32) -> u16 {
    let sign = (value.to_bits() >> 16 & 0x8000) as u16;
    let size = value.abs();
    if size.is_nan() || size >= 65520.0 {
        return sign | 0x7bff;
    }
    if size < 2f32.powi(-14) {
        return sign | (size * 2f32.powi(24)).round() as u16;
    }
    let bits = size.to_bits() + 0x1000 - u32::from(size.to_bits() & 0x3fff == 0x1000) * 0x1000;
    sign | ((bits >> 13) - (112 << 10)) as u16
}
