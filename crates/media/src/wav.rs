use std::f32::consts::PI;

use crate::{Error, Result, fail, slice, u16_at, u32_at};

/// Ein Kanal ist einfach eine lange Liste mit Werten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub rate: u32,
    pub channels: Vec<Vec<i16>>,
}

impl Audio {
    pub fn len(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn to_wav(&self) -> Vec<u8> {
        let count = self.channels.len();
        let size = (self.len() * count * 2) as u32;
        let mut out = b"RIFF".to_vec();
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend((count as u16).to_le_bytes());
        out.extend(self.rate.to_le_bytes());
        out.extend((self.rate * count as u32 * 2).to_le_bytes());
        out.extend((count as u16 * 2).to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        for i in 0..self.len() {
            for channel in &self.channels {
                out.extend(channel[i].to_le_bytes());
            }
        }
        out
    }

    /// WAV, MP3, OGG, FLAC, M4A und was sonst so rumliegt
    pub fn from_any(data: &[u8]) -> Result<Self> {
        use symphonia::core::{
            audio::SampleBuffer, codecs::DecoderOptions, errors::Error as Problem,
            formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
        };
        if data.starts_with(b"RIFF") {
            return Self::from_wav(data);
        }
        let bad = |e: Problem| Error(format!("This sound file cannot be read: {e}"));
        let source = std::io::Cursor::new(data.to_vec());
        let source = MediaSourceStream::new(Box::new(source), Default::default());
        let options = FormatOptions {
            enable_gapless: true,
            ..FormatOptions::default()
        };
        let probe = symphonia::default::get_probe();
        let probed = probe.format(&Hint::new(), source, &options, &MetadataOptions::default());
        let mut file = probed.map_err(bad)?.format;
        let track = file.default_track();
        let track = track.ok_or_else(|| Error("This file contains no sound".into()))?;
        let id = track.id;
        let codecs = symphonia::default::get_codecs();
        let decoder = codecs.make(&track.codec_params, &DecoderOptions::default());
        let mut decoder = decoder.map_err(bad)?;
        let mut out = Self {
            rate: 0,
            channels: Vec::new(),
        };
        loop {
            let packet = match file.next_packet() {
                Ok(packet) => packet,
                Err(Problem::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(bad(e)),
            };
            if packet.track_id() != id {
                continue;
            }
            let frame = match decoder.decode(&packet) {
                Ok(frame) => frame,
                // einzelne kaputte stücke überspringen, machen andere player auch so
                Err(Problem::DecodeError(_)) => continue,
                Err(e) => return Err(bad(e)),
            };
            let count = frame.spec().channels.count();
            out.rate = frame.spec().rate;
            out.channels.resize(count, Vec::new());
            let mut buffer = SampleBuffer::<i16>::new(frame.capacity() as u64, *frame.spec());
            buffer.copy_interleaved_ref(frame);
            for samples in buffer.samples().chunks_exact(count.max(1)) {
                for (channel, sample) in out.channels.iter_mut().zip(samples) {
                    channel.push(*sample);
                }
            }
        }
        if out.channels.first().is_none_or(Vec::is_empty) {
            return fail("This file contains no sound");
        }
        Ok(out)
    }

    pub fn from_wav(data: &[u8]) -> Result<Self> {
        if data.get(..4) != Some(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
            return fail("This is not a WAV file");
        }
        let mut at = 12;
        let mut format = None;
        while at + 8 <= data.len() {
            let size = u32_at(data, at + 4)? as usize;
            let body = at + 8;
            match &data[at..at + 4] {
                b"fmt " => {
                    let mut kind = u16_at(data, body)?;
                    if kind == 0xfffe {
                        kind = u16_at(data, body + 24)?;
                    }
                    let count = usize::from(u16_at(data, body + 2)?);
                    format = Some((
                        kind,
                        count,
                        u32_at(data, body + 4)?,
                        u16_at(data, body + 14)?,
                    ));
                }
                b"data" => {
                    let Some((kind, count, rate, bits)) = format else {
                        return fail("The WAV file has no format information");
                    };
                    if count == 0 || !(4000..=384_000).contains(&rate) {
                        return fail("The WAV file has an invalid format");
                    }
                    let raw = slice(data, body, size.min(data.len() - body))?;
                    return Self::from_samples(raw, kind, count, rate, bits);
                }
                _ => {}
            }
            at = body.saturating_add(size.next_multiple_of(2));
        }
        fail("The WAV file has no sound data")
    }

    fn from_samples(raw: &[u8], kind: u16, count: usize, rate: u32, bits: u16) -> Result<Self> {
        let read: fn(&[u8]) -> i16 = match (kind, bits) {
            (1, 8) => |b| (i16::from(b[0]) - 128) << 8,
            (1, 16) => |b| i16::from_le_bytes([b[0], b[1]]),
            (1, 24) => |b| i16::from_le_bytes([b[1], b[2]]),
            (1, 32) => |b| i16::from_le_bytes([b[2], b[3]]),
            (3, 32) => |b| (f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 32767.0) as i16,
            _ => {
                return fail(format!(
                    "This WAV format does not work (type {kind}, {bits} bit)"
                ));
            }
        };
        let size = usize::from(bits / 8);
        let mut channels = vec![Vec::with_capacity(raw.len() / size / count); count];
        for frame in raw.chunks_exact(size * count) {
            for (channel, sample) in channels.iter_mut().zip(frame.chunks_exact(size)) {
                channel.push(read(sample));
            }
        }
        Ok(Self { rate, channels })
    }

    /// Auf die Kanalzahl bringen, die im Spiel gebraucht wird
    pub fn with_channels(self, count: usize) -> Result<Self> {
        let have = self.channels.len();
        let channels = match (have, count) {
            _ if have == count => self.channels,
            (1, _) => vec![self.channels[0].clone(); count],
            (2, 1) => {
                let mix = self.channels[0].iter().zip(&self.channels[1]);
                vec![
                    mix.map(|(a, b)| ((i32::from(*a) + i32::from(*b)) / 2) as i16)
                        .collect(),
                ]
            }
            _ => {
                return Err(Error(format!(
                    "The WAV file has {have} channels, but {count} are needed"
                )));
            }
        };
        Ok(Self {
            rate: self.rate,
            channels,
        })
    }

    pub fn with_rate(self, rate: u32) -> Self {
        if rate == self.rate || rate == 0 {
            return self;
        }
        let step = f64::from(self.rate) / f64::from(rate);
        // beim runterrechnen muss das filter breiter werden, sonst zirpt es
        let cut = (1.0 / step as f32).min(1.0) * 0.97;
        let reach = (16.0 / cut).ceil() as isize;
        let channels = crate::parallel(self.channels.len(), |c| {
            let source = &self.channels[c];
            let count = (source.len() as f64 / step).round() as usize;
            let sample = |i: usize| {
                let place = i as f64 * step;
                let middle = place.floor() as isize;
                let (mut sum, mut total) = (0.0f32, 0.0f32);
                for k in middle - reach + 1..=middle + reach {
                    let d = (place - k as f64) as f32;
                    let x = PI * d * cut;
                    let sinc = if x.abs() < 1e-5 { 1.0 } else { x.sin() / x };
                    let window = 0.5 + 0.5 * (PI * d / (reach as f32 + 1.0)).cos();
                    let value = usize::try_from(k).ok().and_then(|k| source.get(k));
                    sum += f32::from(value.copied().unwrap_or(0)) * sinc * window;
                    total += sinc * window;
                }
                (sum / total).round() as i16
            };
            (0..count).map(sample).collect()
        });
        Self { rate, channels }
    }

    /// Für Windows auf höchstens zwei Kanäle zusammengemischt
    pub fn for_playback(&self) -> Self {
        if self.channels.len() <= 2 {
            return self.clone();
        }
        let side = |start: usize| -> Vec<i16> {
            let used: Vec<&Vec<i16>> = self.channels.iter().skip(start).step_by(2).collect();
            (0..self.len())
                .map(|i| {
                    let sum: i32 = used.iter().map(|c| i32::from(c[i])).sum();
                    (sum / used.len() as i32) as i16
                })
                .collect()
        };
        Self {
            rate: self.rate,
            channels: vec![side(0), side(1)],
        }
    }
}
