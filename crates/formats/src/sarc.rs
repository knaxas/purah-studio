use std::collections::HashMap;

use crate::{
    Error, Result,
    bytes::{Reader, Writer},
    invalid,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub data: Vec<u8>,
    pub align: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sarc {
    pub big: bool,
    pub multiplier: u32,
    pub data_align: usize,
    pub files: Vec<File>,
}

const MAX_ALIGN: usize = 0x2000;

fn hash(name: &str, multiplier: u32) -> u32 {
    name.bytes().fold(0, |h: u32, b| {
        h.wrapping_mul(multiplier)
            .wrapping_add(b as i8 as i32 as u32)
    })
}

fn extension(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or_default()
}

fn files_floor(starts: &[usize]) -> usize {
    if starts.iter().all(|s| s % 8 == 0) {
        8
    } else {
        4
    }
}

fn natural_align(at: usize) -> usize {
    if at == 0 {
        MAX_ALIGN
    } else {
        (1 << at.trailing_zeros().min(13)).min(MAX_ALIGN)
    }
}

impl Sarc {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"SARC") {
            return Err(Error::WrongMagic("SARC"));
        }
        let mut r = Reader::little(data);
        r.big = r.array::<2>(6)? == [0xfe, 0xff];
        let base = r.offset(0xc)?;
        let sfat = r.u16(4)? as usize;
        if r.slice(sfat, 4)? != b"SFAT" {
            return invalid("The SARC archive has no file table");
        }
        let count = r.u16(sfat + 6)? as usize;
        let multiplier = r.u32(sfat + 8)?;
        let nodes = sfat + r.u16(sfat + 4)? as usize;
        let sfnt = nodes + count * 0x10;
        if r.slice(sfnt, 4)? != b"SFNT" {
            return invalid("The SARC archive has no name table");
        }
        let names = sfnt + r.u16(sfnt + 4)? as usize;
        let mut files = Vec::with_capacity(count);
        let mut previous_end = 0;
        let mut starts = Vec::with_capacity(count);
        for i in 0..count {
            let node = nodes + i * 0x10;
            let attributes = r.u32(node + 4)?;
            let (start, end) = (r.offset(node + 8)?, r.offset(node + 12)?);
            if end < start {
                return invalid("The SARC archive contains an invalid file length");
            }
            if attributes >> 24 == 0 {
                return invalid("The SARC archive contains files without names");
            }
            let name = r.c_str(names + (attributes & 0xff_ffff) as usize * 4)?;
            // ausrichtung steht nirgends, also die kleinste nehmen, die die lücke erklärt
            let mut align = 4;
            while align < natural_align(start)
                && usize::next_multiple_of(previous_end, align) != start
            {
                align *= 2;
            }
            previous_end = end;
            starts.push(start);
            files.push(File {
                name: name.to_owned(),
                data: r.slice(base + start, end - start)?.to_vec(),
                align,
            });
        }
        // zufällig passende lücken verraten nichts, also zählt die beste datei der gleichen art.
        // im spiel liegt alles mindestens auf 8
        let floor = files_floor(&starts);
        let mut best: HashMap<String, usize> = HashMap::new();
        for file in &files {
            let slot = best.entry(extension(&file.name).to_owned()).or_default();
            *slot = file.align.max(*slot);
        }
        for (file, start) in files.iter_mut().zip(&starts) {
            let wanted = best[extension(&file.name)].max(floor);
            if start % wanted == 0 {
                file.align = wanted.max(file.align);
            }
        }
        let header_end = files
            .last()
            .map(|_| ())
            .and_then(|()| {
                let node = nodes + (count - 1) * 0x10;
                let last = (0..count)
                    .filter_map(|i| r.u32(nodes + i * 0x10 + 4).ok())
                    .map(|a| names + (a & 0xff_ffff) as usize * 4)
                    .max()
                    .unwrap_or(node);
                Some(last + r.c_bytes(last).ok()?.len() + 1)
            })
            .unwrap_or(names);
        let mut data_align = 4;
        while data_align < natural_align(base) && header_end.next_multiple_of(data_align) != base {
            data_align *= 2;
        }
        Ok(Self {
            big: r.big,
            multiplier,
            data_align,
            files,
        })
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut files: Vec<(u32, &File)> = self
            .files
            .iter()
            .map(|f| (hash(&f.name, self.multiplier), f))
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        if let Some(pair) = files.windows(2).find(|w| w[0].1.name == w[1].1.name) {
            return invalid(format!("“{}” is in the archive twice", pair[0].1.name));
        }
        let Ok(count) = u16::try_from(files.len()) else {
            return invalid("A SARC archive holds at most 65535 files");
        };

        let mut w = Writer::new(self.big);
        w.bytes(b"SARC");
        w.u16(0x14);
        w.u16(0xfeff);
        w.bytes(&[0; 8]);
        w.u16(0x100);
        w.u16(0);
        w.bytes(b"SFAT");
        w.u16(0xc);
        w.u16(count);
        w.u32(self.multiplier);
        let (mut name_at, mut data_at) = (0, 0usize);
        let mut same_hash = 1;
        for (i, (hash, file)) in files.iter().enumerate() {
            same_hash = if i > 0 && files[i - 1].0 == *hash {
                same_hash + 1
            } else {
                1
            };
            data_at = data_at.next_multiple_of(file.align.max(1));
            w.u32(*hash);
            w.u32((same_hash << 24) | (name_at / 4));
            w.u32(data_at as u32);
            data_at += file.data.len();
            w.u32(data_at as u32);
            name_at += (file.name.len() as u32 + 1).next_multiple_of(4);
        }
        w.bytes(b"SFNT");
        w.u16(8);
        w.u16(0);
        for (_, file) in &files {
            w.bytes(file.name.as_bytes());
            w.u8(0);
            w.align(4);
        }
        let align = files.iter().map(|(_, f)| f.align).max().unwrap_or(4);
        w.align(align.max(self.data_align));
        let base = w.len();
        for (_, file) in &files {
            let at = (w.len() - base).next_multiple_of(file.align.max(1));
            w.data.resize(base + at, 0);
            w.bytes(&file.data);
        }
        let total = w.len();
        w.set_u32(8, total as u32);
        w.set_u32(0xc, base as u32);
        Ok(w.data)
    }

    pub fn get(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|f| f.name == name)
    }

    pub fn set(&mut self, name: &str, data: Vec<u8>) {
        match self.files.iter_mut().find(|f| f.name == name) {
            Some(file) => file.data = data,
            None => {
                let extension = name.rsplit('.').next();
                let like = self
                    .files
                    .iter()
                    .filter(|f| f.name.rsplit('.').next() == extension);
                let align = like.map(|f| f.align).max().unwrap_or(8);
                self.files.push(File {
                    name: name.to_owned(),
                    data,
                    align,
                });
            }
        }
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.files.len();
        self.files.retain(|f| f.name != name);
        self.files.len() != before
    }
}
