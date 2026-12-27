//! Modelle mit der Endung `.mc`: vorne die BFRES als Zstd ohne Kennung, dahinter die Geometrie.
use crate::{Error, Result, bytes::Reader, invalid};

const HEADER: usize = 12;
/// reicht dem spiel für alles, was hier rauskommt
const WORK_MEMORY: usize = 0x14_0000;
/// So viele Dreiecke passen auf jeden Fall in einen Nebenstrom von 128 KB
const TRIANGLES: usize = 10_000;
const CHUNK: usize = 0x20000;

pub fn is_mcpk(data: &[u8]) -> bool {
    data.starts_with(b"MCPK")
}

/// So viel Speicher legt das Spiel für die entpackte Datei an.
pub fn buffer_size(data: &[u8]) -> Result<usize> {
    let flags = Reader::little(data).offset(8)?;
    (flags >> 5)
        .checked_shl(flags as u32 & 0xf)
        .ok_or(Error::Truncated(8))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub index_size: usize,
    pub vertex_size: usize,
    pub align: usize,
    pub codec: u16,
    /// Hier fängt die gepackte Geometrie in der Datei an, ab `FMSH`
    pub section: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub body: Vec<u8>,
    pub buffer_size: usize,
    pub geometry: Option<Geometry>,
}

impl Package {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_mcpk(data) {
            return Err(Error::WrongMagic("MCPK"));
        }
        let mut stream = crate::zs::MAGIC.to_vec();
        stream.extend(data.get(HEADER..).ok_or(Error::Truncated(HEADER))?);
        let damaged = |_| Error::Invalid("The model data is damaged".into());
        let size = zstd::zstd_safe::find_frame_compressed_size(&stream).map_err(damaged)?;
        let limit = buffer_size(data)?.clamp(1 << 16, 1 << 30);
        let body = zstd::bulk::decompress(&stream[..size], limit)
            .map_err(|e| Error::Invalid(format!("The model cannot be unpacked: {e}")))?;
        let has_geometry = data[8] & 0x10 != 0;
        let geometry = if has_geometry {
            let at = (HEADER + size - 4).next_multiple_of(4);
            let r = Reader::little(data);
            if r.slice(at, 4)? != b"FMSH" {
                return invalid("The geometry of this model is missing");
            }
            Some(Geometry {
                index_size: r.offset(at + 0x10)?,
                vertex_size: r.offset(at + 0x14)?,
                align: r.u8(at + 0x18)?.max(r.u8(at + 0x19)?).into(),
                codec: r.u16(at + 0x1a)?,
                section: at,
            })
        } else {
            None
        };
        Ok(Self {
            body,
            buffer_size: buffer_size(data)?,
            geometry,
        })
    }
}

fn low_first(mut value: usize, out: &mut Vec<u8>) {
    while value > 0x7f {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Dieselbe Art Zahl, aber mit den großen Stellen zuerst
fn high_first(value: usize, out: &mut Vec<u8>) {
    let parts = (usize::BITS - value.leading_zeros()).div_ceil(7).max(1);
    for i in (0..parts).rev() {
        let more = if i > 0 { 0x80 } else { 0 };
        out.push((value >> (i * 7)) as u8 & 0x7f | more);
    }
}

/// Hier beginnt die Geometrie im entpackten Puffer.
pub fn geometry_start(body: usize, align: usize) -> usize {
    (body.next_multiple_of(8) + 0x120).next_multiple_of(align.max(1))
}

/// Eine Dreiecksliste. `wide` heißt 4 statt 2 Bytes pro Nummer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Triangles {
    pub indices: Vec<u32>,
    pub wide: bool,
}

impl Triangles {
    pub fn size(&self) -> usize {
        self.indices.len() * if self.wide { 4 } else { 2 }
    }
}

/// Bits, die im Block von hinten nach vorne gelesen werden
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn add(&mut self, value: u32, count: u32) {
        self.0.extend((0..count).rev().map(|i| value >> i & 1 == 1));
    }

    fn reversed(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = self
            .0
            .chunks(8)
            .map(|part| {
                (0..8).fold(0, |byte, i| {
                    byte << 1 | u8::from(part.get(i) == Some(&true))
                })
            })
            .collect();
        bytes.reverse();
        bytes
    }
}

/// Packt ein Modell. Komprimiert wird die Geometrie nicht, aber der Aufbau ist derselbe, den
/// auch die Originale für schwierige Netze nehmen.
pub fn pack(body: &[u8], triangles: &[Triangles], vertices: &[u8]) -> Result<Vec<u8>> {
    let index_size = triangles
        .iter()
        .map(|t| t.size().next_multiple_of(8))
        .sum::<usize>();
    let vertex_size = vertices.len().next_multiple_of(8);
    if index_size + vertex_size == 0 {
        return with_section(body, None);
    }
    for list in triangles {
        let limit = if list.wide { 1 << 21 } else { 1 << 16 };
        if !list.indices.len().is_multiple_of(3) || list.indices.iter().any(|&i| i >= limit) {
            return invalid("The mesh has too many vertices");
        }
    }
    let mut parts = triangles
        .iter()
        .flat_map(|t| t.indices.chunks(TRIANGLES * 3).map(|part| (part, t.wide)));
    let mut chunks = vertices.chunks(CHUNK);
    let mut frames = Vec::new();
    loop {
        let (list, chunk) = (parts.next(), chunks.next());
        if list.is_none() && chunk.is_none() {
            break;
        }
        frames.push(frame(list, chunk.unwrap_or_default()));
    }

    // jeder block kündigt den nächsten an, also von hinten bauen
    let mut packed: Vec<Vec<u8>> = Vec::with_capacity(frames.len());
    let mut next = 0;
    for (data, bits) in frames.into_iter().rev() {
        let mut out = Vec::with_capacity(data.len() + 16);
        low_first(next, &mut out);
        low_first(0, &mut out);
        out.extend(data);
        out.extend(bits);
        next = out.len();
        packed.push(out);
    }
    let largest = packed.iter().map(Vec::len).max().unwrap_or(0);
    let mut section = b"FMSH".to_vec();
    for word in [1, WORK_MEMORY, largest, index_size, vertex_size] {
        section.extend((word as u32).to_le_bytes());
    }
    section.extend([8, 8, 0x86, 0]);
    section.extend(&(next as u32).to_le_bytes()[..3]);
    section.extend([0; 3]);
    section.extend(packed.into_iter().rev().flatten());
    with_section(body, Some(&section))
}

fn frame(list: Option<(&[u32], bool)>, vertices: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut out = Vec::new();
    let mut bits = Bits::default();
    out.push(if vertices.is_empty() { 2 } else { 3 });
    match list {
        None => out.push(0),
        Some((indices, wide)) => {
            out.push(1);
            out.push(if wide { 2 } else { 1 });
            out.push(1);
            high_first(indices.len(), &mut out);
            out.push(0);
        }
    }
    // die punkte gehen als acht bytes breite kästchen durch, was drin ist, ist hier egal
    let (stride, count) = match vertices.len().div_ceil(8) {
        0 => (0, 1),
        count => (8, count),
    };
    high_first(count, &mut out);
    out.extend([stride, 0]);
    bits.add(0x11, 5);
    bits.add(7 << 4, 11);
    if let Some((indices, _)) = list {
        let count = indices.len() / 3;
        high_first(count, &mut out);
        bits.add(1, 1);
        out.extend(std::iter::repeat_n(0xff, count));
        bits.add(1, 2);
        let mut side = Vec::with_capacity(count * 8);
        let mut last = 0i32;
        for corners in indices.as_chunks::<3>().0 {
            side.push(0xff);
            for &corner in corners {
                let step = corner as i32 - last;
                last = corner as i32;
                low_first(((step << 1) ^ (step >> 31)) as u32 as usize, &mut side);
            }
        }
        high_first(side.len(), &mut out);
        bits.add(1, 1);
        out.extend(side);
    }
    if !vertices.is_empty() {
        bits.add(1, 1);
        out.extend(vertices);
        out.resize(
            out.len() + vertices.len().next_multiple_of(8) - vertices.len(),
            0,
        );
    }
    (out, bits.reversed())
}

/// Neuer Inhalt vorne, die gepackte Geometrie bleibt unangetastet.
pub fn with_body(data: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let section = Package::parse(data)?.geometry.map(|g| g.section);
    with_section(body, section.map(|at| &data[at..]))
}

fn with_section(body: &[u8], section: Option<&[u8]>) -> Result<Vec<u8>> {
    let error = |e: std::io::Error| Error::Invalid(format!("Packing failed: {e}"));
    let buffer = match section {
        None => body.len(),
        Some(section) => {
            let r = Reader::little(section);
            let [indices, vertices] = [r.offset(0x10)?, r.offset(0x14)?];
            let align = usize::from(r.u8(0x18)?.max(r.u8(0x19)?)).max(1);
            geometry_start(body.len(), align) + indices.next_multiple_of(align) + vertices
        }
    }
    .next_multiple_of(4096);
    let mut compressor = zstd::bulk::Compressor::new(15).map_err(error)?;
    use zstd::zstd_safe::CParameter;
    for parameter in [
        CParameter::WindowLog(17),
        CParameter::ContentSizeFlag(false),
        CParameter::ChecksumFlag(false),
    ] {
        compressor.set_parameter(parameter).map_err(error)?;
    }
    let packed = compressor.compress(body).map_err(error)?;
    let mut out = b"MCPK\x01\x01\0\0".to_vec();
    let flags = ((buffer >> 12) << 5) | usize::from(section.is_some()) << 4 | 12;
    out.extend((flags as u32).to_le_bytes());
    out.extend(&packed[4..]);
    if let Some(section) = section {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(section);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_changes_keep_the_geometry() {
        let list = |wide| Triangles {
            indices: (0..60_000).map(|i| i * 7 % 50_000).collect(),
            wide,
        };
        let vertices = vec![3; 300_004];
        let data = pack(&[7; 5000], &[list(false), list(true)], &vertices).unwrap();
        let old = Package::parse(&data).unwrap();
        assert_eq!(old.body, [7; 5000]);
        let geometry = old.geometry.unwrap();
        assert_eq!(
            (geometry.index_size, geometry.vertex_size),
            (360_000, 300_008)
        );
        let changed = with_body(&data, &[8; 9000]).unwrap();
        let new = Package::parse(&changed).unwrap();
        assert_eq!(new.body, [8; 9000]);
        assert_eq!(new.buffer_size % 4096, 0);
        let at = new.geometry.unwrap().section;
        assert_eq!(changed[at..], data[geometry.section..]);
        let empty = Package::parse(&pack(&[1; 50], &[], &[]).unwrap()).unwrap();
        assert_eq!(empty.geometry, None);
    }
}
