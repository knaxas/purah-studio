//! WebM, davon nur die Eckdaten. Abspielen kann das ein richtiger Player besser.
use crate::{Error, Result, fail, slice};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Video {
    pub width: u64,
    pub height: u64,
    pub seconds: f64,
    /// Einer pro Spur, zum Beispiel `V_VP9`
    pub codecs: Vec<String>,
    scale: u64,
}

fn number(data: &[u8], at: usize, keep_marker: bool) -> Result<(u64, usize)> {
    let first = slice(data, at, 1)?[0];
    let size = first.leading_zeros() as usize + 1;
    if size > 8 {
        return fail("The video file is damaged");
    }
    let mut value = u64::from(first);
    if !keep_marker {
        value &= (1u64 << (8 - size)) - 1;
    }
    for b in slice(data, at + 1, size - 1)? {
        value = value << 8 | u64::from(*b);
    }
    Ok((value, size))
}

fn integer(raw: &[u8]) -> u64 {
    raw.iter().take(8).fold(0, |v, b| v << 8 | u64::from(*b))
}

impl Video {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        let mut video = Self {
            scale: 1_000_000,
            ..Self::default()
        };
        video.walk(data)?;
        if video.codecs.is_empty() {
            return fail("This video file contains no tracks");
        }
        video.seconds *= video.scale as f64 / 1e9;
        Ok(video)
    }

    fn walk(&mut self, data: &[u8]) -> Result<()> {
        let mut at = 0;
        while at < data.len() {
            let (id, used) = number(data, at, true)?;
            at += used;
            let (size, used) = number(data, at, false)?;
            at += used;
            let size = usize::try_from(size).unwrap_or(usize::MAX);
            let body = &data[at..at.saturating_add(size).min(data.len())];
            match id {
                0x1853_8067 | 0x1549_a966 | 0x1654_ae6b | 0xae | 0xe0 => self.walk(body)?,
                0x2a_d7b1 => self.scale = integer(body),
                0x4489 => {
                    self.seconds = match body.len() {
                        4 => f32::from_bits(integer(body) as u32).into(),
                        _ => f64::from_bits(integer(body)),
                    }
                }
                0x86 => self
                    .codecs
                    .push(String::from_utf8_lossy(body).trim_end_matches('\0').into()),
                0xb0 => self.width = integer(body),
                0xba => self.height = integer(body),
                // ab hier kommen nur noch bilder
                0x1f43_b675 => return Ok(()),
                _ => {}
            }
            at = at
                .checked_add(size)
                .ok_or_else(|| Error("The video file is damaged".into()))?;
        }
        Ok(())
    }
}
