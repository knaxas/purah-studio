pub use crate::wav::Audio;
use crate::{
    Error, Result,
    adpcm::{self, Coefficients},
    fail, opus, parallel, set_u16, set_u32, slice, u16_at, u32_at,
};

const INFO: usize = 0x10;
const INFO_SIZE: usize = 0x4c;
const NO_LOOP: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Pcm16,
    Adpcm,
    Opus,
}

/// Eine BWAV-Datei
#[derive(Clone)]
pub struct Sound {
    data: Vec<u8>,
    pub codec: Codec,
    pub channels: usize,
    pub rate: u32,
    /// Länge des ganzen Klangs
    pub samples: usize,
    /// So viel davon steckt in dieser Datei, der Rest liegt im Stream-Ordner.
    pub present: usize,
    pub is_prefetch: bool,
    /// Anfang und Ende der Schleife
    pub looped: Option<(u32, u32)>,
}

impl Sound {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(b"BWAV")
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        if !Self::detect(data) || u16_at(data, 4)? != 0xfeff {
            return fail("This is not a BWAV file");
        }
        let channels = usize::from(u16_at(data, 0xe)?);
        if !(1..=32).contains(&channels) {
            return fail(format!("{channels} channels are invalid"));
        }
        slice(data, INFO, channels * INFO_SIZE)?;
        let codec = match u16_at(data, INFO)? {
            0 => Codec::Pcm16,
            1 => Codec::Adpcm,
            2 => Codec::Opus,
            other => return fail(format!("Sound format {other} is unknown")),
        };
        let end = u32_at(data, INFO + 0x3c)?;
        Ok(Self {
            codec,
            channels,
            rate: u32_at(data, INFO + 4)?,
            samples: u32_at(data, INFO + 8)? as usize,
            present: u32_at(data, INFO + 0xc)? as usize,
            is_prefetch: u16_at(data, 0xc)? != 0,
            looped: (end != NO_LOOP).then_some((u32_at(data, INFO + 0x40)?, end)),
            data: data.to_vec(),
        })
    }

    fn start(&self, channel: usize) -> Result<usize> {
        Ok(u32_at(&self.data, INFO + channel * INFO_SIZE + 0x34)? as usize)
    }

    fn decode_with_start(&self) -> Result<Audio> {
        let channels = (0..self.channels).map(|c| {
            let at = self.start(c)?;
            let raw = slice(&self.data, at, opus::size(&self.data, at)?)?;
            let mut samples = opus::decode_all(raw, self.present)?;
            samples.resize(self.present, 0);
            Ok(samples)
        });
        Ok(Audio {
            rate: self.rate,
            channels: channels.collect::<Result<_>>()?,
        })
    }

    pub fn decode(&self) -> Result<Audio> {
        if self.present == 0 {
            return fail("The sound is not in this file but in the folder Sound/Resource/Stream");
        }
        // der anfang liegt auch bei Opus als normaler ton da
        let codec = match self.codec {
            Codec::Opus if self.is_prefetch => Codec::Pcm16,
            codec => codec,
        };
        let decode = |c: usize| -> Result<Vec<i16>> {
            let at = self.start(c)?;
            match codec {
                Codec::Pcm16 => {
                    let raw = slice(&self.data, at, self.present.saturating_mul(2))?;
                    Ok(raw
                        .as_chunks()
                        .0
                        .iter()
                        .map(|b| i16::from_le_bytes(*b))
                        .collect())
                }
                Codec::Adpcm => {
                    let info = INFO + c * INFO_SIZE + 0x10;
                    let mut table = Coefficients::default();
                    for (i, v) in table.iter_mut().flatten().enumerate() {
                        *v = u16_at(&self.data, info + i * 2)? as i16;
                    }
                    // am dateiende ist der letzte block oft nur angefangen
                    let size = adpcm::size(self.present);
                    let mut raw = slice(&self.data, at, 0)?.to_vec();
                    raw.extend(self.data[at..].iter().take(size));
                    if raw.len() + 8 < size {
                        return fail("The sound is shorter than stated");
                    }
                    raw.resize(size, 0);
                    Ok(adpcm::decode(&raw, &table, self.present))
                }
                Codec::Opus => {
                    let raw = slice(&self.data, at, opus::size(&self.data, at)?)?;
                    let mut samples = opus::decode(raw, self.present)?;
                    // manche originale sind ein paar werte kürzer als sie behaupten
                    if samples.len() + 5760 < self.present {
                        return fail("The sound is shorter than stated");
                    }
                    samples.resize(self.present, 0);
                    Ok(samples)
                }
            }
        };
        let channels: Result<Vec<_>> = parallel(self.channels, decode).into_iter().collect();
        Ok(Audio {
            rate: self.rate,
            channels: channels?,
        })
    }

    pub fn can_replace(&self) -> Result<()> {
        if self.present == 0 {
            return fail("The sound is in the folder Sound/Resource/Stream and is replaced there");
        }
        if self.codec == Codec::Opus && self.is_prefetch {
            return fail(
                "Replace the full sound in the folder Sound/Resource/Stream, then update its beginning here",
            );
        }
        Ok(())
    }

    /// Baut die Datei mit neuem Ton. Format, Rate und Kanalzahl bleiben wie im Original.
    pub fn replace(&self, audio: Audio) -> Result<Vec<u8>> {
        self.can_replace()?;
        let audio = audio.with_channels(self.channels)?.with_rate(self.rate);
        let total = audio.len();
        if total == 0 || total > u32::MAX as usize / 2 {
            return fail("The WAV file is empty or too long");
        }
        let encode = |c: usize| -> Result<(Vec<u8>, Coefficients)> {
            let samples = &audio.channels[c];
            Ok(match self.codec {
                Codec::Pcm16 => {
                    let raw = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
                    (raw, Coefficients::default())
                }
                Codec::Adpcm => {
                    let table = adpcm::coefficients(samples);
                    (adpcm::encode(samples, &table), table)
                }
                Codec::Opus => {
                    let at = self.start(c)?;
                    let old = slice(&self.data, at, opus::size(&self.data, at)?)?;
                    let style = opus::Style::of(old)?;
                    (opus::encode(samples, &style)?, Coefficients::default())
                }
            })
        };
        let channels: Result<Vec<_>> = parallel(self.channels, encode).into_iter().collect();
        let channels = channels?;
        let present = if self.is_prefetch {
            self.present.min(total)
        } else {
            total
        };

        let mut data = self.data[..INFO + self.channels * INFO_SIZE].to_vec();
        let mut hash = crc32fast::Hasher::new();
        let mut whole = data.len().next_multiple_of(64);
        for (c, (raw, table)) in channels.iter().enumerate() {
            hash.update(raw);
            let here = match self.codec {
                Codec::Adpcm => adpcm::size(present),
                Codec::Pcm16 => present * 2,
                Codec::Opus => raw.len(),
            };
            let at = data.len().next_multiple_of(64);
            data.resize(at, 0);
            data.extend(&raw[..here]);
            let info = INFO + c * INFO_SIZE;
            set_u32(&mut data, info + 8, total as u32);
            set_u32(&mut data, info + 0xc, present as u32);
            set_u32(&mut data, info + 0x30, whole as u32);
            set_u32(&mut data, info + 0x34, at as u32);
            if self.codec == Codec::Adpcm {
                for (i, v) in table.iter().flatten().enumerate() {
                    set_u16(&mut data, info + 0x10 + i * 2, *v as u16);
                }
                set_u16(&mut data, info + 0x44, raw[0].into());
                set_u32(&mut data, info + 0x46, 0);
            }
            if let Some((start, end)) = self.looped {
                // schleife bis zum schluss bleibt bis zum schluss
                let new_end = if end as usize >= self.samples {
                    total as u32
                } else {
                    end.min(total as u32)
                };
                set_u32(&mut data, info + 0x3c, new_end);
                set_u32(
                    &mut data,
                    info + 0x40,
                    if start < new_end { start } else { 0 },
                );
            }
            whole = (whole + raw.len()).next_multiple_of(64);
        }
        set_u32(&mut data, 8, hash.finalize());
        Ok(data)
    }

    /// Macht aus dem ganzen Klang den Anfang, der in den Tonsammlungen liegt.
    pub fn beginning(&self, samples: usize) -> Result<Vec<u8>> {
        if self.is_prefetch || self.present != self.samples {
            return fail("The full sound is needed for this");
        }
        let present = samples.min(self.samples);
        let mut data = slice(&self.data, 0, INFO + self.channels * INFO_SIZE)?.to_vec();
        let audio = match self.codec {
            // hier bleibt der vorlauf vom kodierer drin, ist im original auch so
            Codec::Opus => Some(self.decode_with_start()?),
            _ => None,
        };
        set_u16(&mut data, 0xc, 1);
        for c in 0..self.channels {
            let from = self.start(c)?;
            let raw = match &audio {
                Some(audio) => {
                    let samples = audio.channels[c].iter().take(present);
                    samples.flat_map(|v| v.to_le_bytes()).collect()
                }
                None => {
                    let size = match self.codec {
                        Codec::Adpcm => adpcm::size(present),
                        _ => present * 2,
                    };
                    let mut raw: Vec<u8> = self.data[from..].iter().take(size).copied().collect();
                    raw.resize(size, 0);
                    raw
                }
            };
            let at = data.len().next_multiple_of(64);
            data.resize(at, 0);
            data.extend(raw);
            let info = INFO + c * INFO_SIZE;
            set_u32(&mut data, info + 0xc, present as u32);
            set_u32(&mut data, info + 0x30, from as u32);
            set_u32(&mut data, info + 0x34, at as u32);
        }
        Ok(data)
    }

    /// Schleife von `start` bis `end`, `None` spielt den Klang nur einmal.
    pub fn with_loop(&self, area: Option<(u32, u32)>) -> Result<Vec<u8>> {
        if let Some((start, end)) = area
            && (start >= end || end as usize > self.samples)
        {
            return fail(format!(
                "The loop must start before its end, the end is at most {}",
                self.samples
            ));
        }
        let (start, end) = area.unwrap_or((0, NO_LOOP));
        let mut data = self.data.clone();
        for c in 0..self.channels {
            let info = INFO + c * INFO_SIZE;
            set_u32(&mut data, info + 0x3c, end);
            set_u32(&mut data, info + 0x40, start);
        }
        Ok(data)
    }

    pub fn checksum(&self) -> u32 {
        u32_at(&self.data, 8).unwrap_or(0)
    }

    /// Rechnet die Prüfsumme neu, das geht nur, wenn die Datei komplett ist
    pub fn actual_checksum(&self) -> Result<u32> {
        let mut hash = crc32fast::Hasher::new();
        for c in 0..self.channels {
            let at = self.start(c)?;
            let size = match self.codec {
                Codec::Pcm16 => self.present * 2,
                Codec::Adpcm => adpcm::size(self.present),
                Codec::Opus => opus::size(&self.data, at)?,
            };
            let rest = self
                .data
                .get(at..)
                .ok_or_else(|| Error("Sound is missing".into()))?;
            hash.update(&rest[..size.min(rest.len())]);
        }
        Ok(hash.finalize())
    }
}

impl std::fmt::Display for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pcm16 => "PCM 16 bit",
            Self::Adpcm => "DSP-ADPCM",
            Self::Opus => "Opus",
        })
    }
}
