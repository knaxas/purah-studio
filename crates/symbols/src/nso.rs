use std::{fs, path::Path};

use crate::Error;

/// Ein ausgepacktes Switch-Programm. Die Adressen fangen bei 0 an, sind also direkt die Offsets.
pub struct Nso {
    pub build_id: [u8; 20],
    pub image: Vec<u8>,
    segments: [(usize, usize); 3],
    bss: usize,
    pub text_start: u32,
    pub text: Vec<u32>,
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

impl Nso {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let data = fs::read(path).map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&data).ok_or_else(|| Error::NotNso(path.to_owned()))
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        if !data.starts_with(b"NSO0") {
            return None;
        }
        let flags = word(data, 0xc)?;
        let mut image = Vec::new();
        let mut segments = [(0, 0); 3];
        for (i, segment) in segments.iter_mut().enumerate() {
            let header = 0x10 + i * 0x10;
            let file = word(data, header)? as usize;
            let memory = word(data, header + 4)? as usize;
            let size = word(data, header + 8)? as usize;
            if memory < image.len() || memory + size > 1 << 30 {
                return None;
            }
            let packed = word(data, 0x60 + i * 4)? as usize;
            image.resize(memory, 0);
            if flags >> i & 1 == 1 {
                let raw = data.get(file..file + packed)?;
                image.extend(lz4_flex::block::decompress(raw, size).ok()?);
            } else {
                image.extend(data.get(file..file + size)?);
            }
            if image.len() != memory + size {
                return None;
            }
            *segment = (memory, size);
        }
        let (start, size) = segments[0];
        Some(Self {
            build_id: data.get(0x40..0x54)?.try_into().ok()?,
            text: image[start..start + size]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
            text_start: start as u32,
            image,
            segments,
            bss: word(data, 0x3c)? as usize,
        })
    }

    pub fn instruction(&self, offset: u32) -> Option<u32> {
        let index = offset.checked_sub(self.text_start)? / 4;
        self.text.get(index as usize).copied()
    }

    /// Das kleinste ELF, das Ghidra noch aufmacht. Die Adressen sind weiter direkt die Offsets.
    pub fn to_elf(&self) -> Option<Vec<u8>> {
        let signed = |at: usize| Some(word(&self.image, at)? as i32 as i64);
        let mod0 = word(&self.image, 4)? as usize;
        if self.image.get(mod0..mod0 + 4)? != b"MOD0" {
            return None;
        }
        let dynamic = usize::try_from(mod0 as i64 + signed(mod0 + 4)?).ok()?;
        let bss_end = usize::try_from(mod0 as i64 + signed(mod0 + 12)?).ok()?;
        let mut dynamic_end = dynamic;
        while self.image.get(dynamic_end..dynamic_end + 8)? != [0; 8] {
            dynamic_end += 16;
        }
        let dynamic_size = dynamic_end + 16 - dynamic;

        let mut body = vec![0u8; 0x1000];
        let mut headers = Vec::new();
        for (i, (memory, size)) in self.segments.into_iter().enumerate() {
            let file = body.len();
            body.extend(&self.image[memory..memory + size]);
            body.resize(body.len().next_multiple_of(0x1000), 0);
            let (flags, in_memory) = match i {
                0 => (5, size),
                1 => (4, size),
                _ => (6, (size + self.bss).max(bss_end.saturating_sub(memory))),
            };
            headers.push((1u32, flags, file, memory, size, in_memory, 0x1000u64));
            if (memory..memory + size).contains(&dynamic) {
                let at = file + dynamic - memory;
                headers.push((2, 6, at, dynamic, dynamic_size, dynamic_size, 8));
            }
        }
        headers.sort_by_key(|h| h.0);
        let mut head = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0".to_vec();
        for v in [3u16, 183] {
            head.extend(v.to_le_bytes());
        }
        head.extend(1u32.to_le_bytes());
        for v in [0u64, 64, 0] {
            head.extend(v.to_le_bytes());
        }
        head.extend(0u32.to_le_bytes());
        for v in [64u16, 56, headers.len() as u16, 64, 0, 0] {
            head.extend(v.to_le_bytes());
        }
        for (kind, flags, file, memory, size, in_memory, align) in headers {
            head.extend(kind.to_le_bytes());
            head.extend(u32::to_le_bytes(flags));
            for v in [file, memory, memory, size, in_memory] {
                head.extend((v as u64).to_le_bytes());
            }
            head.extend(align.to_le_bytes());
        }
        body[..head.len()].copy_from_slice(&head);
        Some(body)
    }
}
