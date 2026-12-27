//! Opus in der Verpackung der Konsole, immer ein Strom pro Kanal
use unsafe_libopus as unsafe_opus;

use crate::{Error, Result, fail, slice, u32_at};

const HEADER: usize = 0x20;
const MAX_FRAME: usize = 5760;

pub fn size(data: &[u8], at: usize) -> Result<usize> {
    let start = u32_at(data, at + 0x10)? as usize;
    Ok(start + 8 + u32_at(data, at + start + 4)? as usize)
}

struct Decoder(*mut unsafe_opus::OpusDecoder);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: kommt aus opus_decoder_create und wird nur hier freigegeben
        unsafe { unsafe_opus::opus_decoder_destroy(self.0) }
    }
}

struct Encoder(*mut unsafe_opus::OpusEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: kommt aus opus_encoder_create und wird nur hier freigegeben
        unsafe { unsafe_opus::opus_encoder_destroy(self.0) }
    }
}

fn check_rate(rate: u32) -> Result<i32> {
    if ![48000, 24000, 16000, 12000, 8000].contains(&rate) {
        return fail(format!("Opus does not work with {rate} Hz"));
    }
    Ok(rate as i32)
}

pub fn decode(data: &[u8], samples: usize) -> Result<Vec<i16>> {
    let skip = u32_at(data, 0x1c)? as usize;
    let mut out = decode_all(data, samples + skip)?;
    out.drain(..skip.min(out.len()));
    Ok(out)
}

pub fn decode_all(data: &[u8], samples: usize) -> Result<Vec<i16>> {
    if u32_at(data, 0)? != 0x8000_0001 || slice(data, 9, 1)? != [1] {
        return fail("The Opus stream has an unknown layout");
    }
    let rate = check_rate(u32_at(data, 0xc)?)?;
    let start = u32_at(data, 0x10)? as usize;
    let packets = slice(data, start + 8, u32_at(data, start + 4)? as usize)?;
    let mut error = 0;
    // SAFETY: Rate und Kanalzahl sind geprüft, den Fehlerfall fängt der Nullzeiger ab
    let decoder = Decoder(unsafe { unsafe_opus::opus_decoder_create(rate, 1, &mut error) });
    if decoder.0.is_null() {
        return fail("The Opus decoder does not start");
    }
    let mut out = Vec::new();
    let mut frame = [0i16; MAX_FRAME];
    let mut at = 0;
    while at + 8 <= packets.len() && out.len() < samples {
        let size = u32::from_be_bytes(packets[at..at + 4].try_into().expect("4 Bytes")) as usize;
        let packet = slice(packets, at + 8, size)?;
        // SAFETY: Paket und Ausgabe sind so lang wie angegeben
        let count = unsafe {
            unsafe_opus::opus_decode(
                decoder.0,
                packet.as_ptr(),
                packet.len() as i32,
                frame.as_mut_ptr(),
                MAX_FRAME as i32,
                0,
            )
        };
        if count <= 0 || packet.is_empty() {
            return fail(format!("An Opus packet is damaged (code {count})"));
        }
        out.extend(&frame[..count as usize]);
        at += 8 + size;
    }
    out.truncate(samples);
    Ok(out)
}

/// Einstellungen des Originals, damit der Ersatz genauso aufgebaut ist
pub struct Style {
    rate: i32,
    frame: usize,
    /// 0 heißt, jedes Paket ist unterschiedlich groß
    fixed: u16,
    bits_per_second: i32,
}

impl Style {
    pub fn of(data: &[u8]) -> Result<Self> {
        let rate = check_rate(u32_at(data, 0xc)?)?;
        let start = u32_at(data, 0x10)? as usize;
        let packets = slice(data, start + 8, u32_at(data, start + 4)? as usize)?;
        let first = slice(packets, 0, 9)?;
        let size = u32::from_be_bytes(first[..4].try_into().expect("4 Bytes")) as usize;
        let packet = slice(packets, 8, size)?;
        // SAFETY: Das Paket ist mindestens ein Byte lang
        let frame = if size == 0 {
            0
        } else {
            unsafe { unsafe_opus::opus_packet_get_nb_samples(packet.as_ptr(), size as i32, rate) }
        };
        if frame <= 0 {
            return fail("The Opus stream has an unknown layout");
        }
        let (mut at, mut count, mut bytes) = (0, 0usize, 0);
        while at + 8 <= packets.len() {
            let size = u32::from_be_bytes(packets[at..at + 4].try_into().expect("4 Bytes"));
            bytes += size as usize;
            count += 1;
            at += 8 + size as usize;
        }
        Ok(Self {
            rate,
            frame: frame as usize,
            fixed: crate::u16_at(data, 0xa)?,
            bits_per_second: (bytes as u64 * 8 * rate as u64 / (count * frame as usize) as u64)
                .clamp(16_000, 256_000) as i32,
        })
    }
}

pub fn encode(samples: &[i16], style: &Style) -> Result<Vec<u8>> {
    let mut error = 0;
    let mode = unsafe_opus::OPUS_APPLICATION_RESTRICTED_LOWDELAY;
    // SAFETY: Die Rate ist geprüft, den Fehlerfall fängt der Nullzeiger ab
    let encoder =
        Encoder(unsafe { unsafe_opus::opus_encoder_create(style.rate, 1, mode, &mut error) });
    if encoder.0.is_null() {
        return fail("The Opus encoder does not start");
    }
    let mut skip = 0i32;
    // SAFETY: Der Kodierer lebt, die Werte haben den Typ, den die jeweilige Anfrage braucht
    let ok = unsafe {
        unsafe_opus::opus_encoder_ctl!(
            encoder.0,
            unsafe_opus::OPUS_SET_BITRATE_REQUEST,
            style.bits_per_second
        ) | unsafe_opus::opus_encoder_ctl!(
            encoder.0,
            unsafe_opus::OPUS_SET_VBR_REQUEST,
            i32::from(style.fixed == 0)
        ) | unsafe_opus::opus_encoder_ctl!(
            encoder.0,
            unsafe_opus::OPUS_GET_LOOKAHEAD_REQUEST,
            &mut skip
        )
    };
    if ok != unsafe_opus::OPUS_OK {
        return fail("The Opus encoder rejects the settings");
    }
    let mut packets = Vec::new();
    let limit = if style.fixed == 0 {
        1275
    } else {
        usize::from(style.fixed).saturating_sub(8).clamp(8, 1275)
    };
    let total = samples.len() + skip as usize;
    for start in (0..total).step_by(style.frame) {
        let mut input = vec![0; style.frame];
        let rest = samples.get(start..).unwrap_or_default();
        let count = rest.len().min(style.frame);
        input[..count].copy_from_slice(&rest[..count]);
        let mut packet = [0u8; 1275];
        let mut range = 0u32;
        // SAFETY: Eingabe hat genau ein Paket Länge, die Ausgabe mindestens `limit` Bytes
        let size = unsafe {
            let size = unsafe_opus::opus_encode(
                encoder.0,
                input.as_ptr(),
                style.frame as i32,
                packet.as_mut_ptr(),
                limit as i32,
            );
            unsafe_opus::opus_encoder_ctl!(
                encoder.0,
                unsafe_opus::OPUS_GET_FINAL_RANGE_REQUEST,
                &mut range
            );
            size
        };
        let size = usize::try_from(size)
            .map_err(|_| Error(format!("Opus could not encode (code {size})")))?;
        packets.extend((size as u32).to_be_bytes());
        packets.extend(range.to_be_bytes());
        packets.extend(&packet[..size]);
    }
    let mut out = Vec::new();
    for v in [0x8000_0001, 0x18, u32::from(style.fixed) << 16 | 0x100] {
        out.extend(v.to_le_bytes());
    }
    for v in [style.rate as u32, HEADER as u32, 0, 0, skip as u32] {
        out.extend(v.to_le_bytes());
    }
    out.extend(0x8000_0004u32.to_le_bytes());
    out.extend((packets.len() as u32).to_le_bytes());
    out.extend(packets);
    Ok(out)
}
