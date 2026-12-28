use crate::{Result, fail, set_u32, slice, sound::Sound, u16_at, u32_at};

const NOTHING: u32 = u32::MAX;

/// Name, Beschreibung und wo der Ton bisher lag
type Piece = (String, Vec<u8>, Option<usize>);

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Wo der Ton liegt, None bei reinen Namenseinträgen
    pub sound: Option<usize>,
}

/// Ein Haufen Töne: vorne Namen und Eigenschaften, dahinter die einzelnen BWAV-Dateien
#[derive(Clone)]
pub struct Bars {
    data: Vec<u8>,
    pub entries: Vec<Entry>,
}

impl Bars {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(b"BARS")
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        if !Self::detect(data) || u16_at(data, 8)? != 0xfeff {
            return fail("This is not a BARS file");
        }
        let count = u32_at(data, 0xc)? as usize;
        let table = 0x10 + count.saturating_mul(4);
        slice(data, table, count.saturating_mul(8))?;
        let mut entries = Vec::new();
        for i in 0..count {
            let info = u32_at(data, table + i * 8)? as usize;
            let sound = u32_at(data, table + i * 8 + 4)?;
            if slice(data, info, 4)? != b"AMTA" {
                return fail(format!(
                    "The sound description is missing at byte {info:#x}"
                ));
            }
            let place = info + 0x24;
            let name = place.saturating_add(u32_at(data, place)? as usize);
            let rest = data.get(name..).unwrap_or_default();
            let len = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
            if sound != NOTHING {
                slice(data, sound as usize, 0x10)?;
            }
            entries.push(Entry {
                name: String::from_utf8_lossy(&rest[..len]).into_owned(),
                sound: (sound != NOTHING).then_some(sound as usize),
            });
        }
        Ok(Self {
            data: data.to_vec(),
            entries,
        })
    }

    fn end(&self, start: usize) -> usize {
        let sounds = self.entries.iter().filter_map(|e| e.sound);
        sounds
            .filter(|s| *s > start)
            .min()
            .unwrap_or(self.data.len())
    }

    pub fn sound(&self, index: usize) -> Result<Sound> {
        let Some(start) = self.entries.get(index).and_then(|e| e.sound) else {
            return fail("This entry has no sound");
        };
        Sound::open(&self.data[start..self.end(start)])
    }

    /// Setzt eine neue BWAV ein. Teilen sich mehrere Einträge den Ton, gilt es für alle.
    pub fn replace(&self, index: usize, sound: &[u8]) -> Result<Vec<u8>> {
        let Some(start) = self.entries.get(index).and_then(|e| e.sound) else {
            return fail("This entry has no sound");
        };
        let end = self.end(start);
        let mut fresh = sound.to_vec();
        if end < self.data.len() {
            fresh.resize(fresh.len().next_multiple_of(64), 0);
        }
        let mut data = self.data[..start].to_vec();
        data.extend(&fresh);
        data.extend(&self.data[end..]);
        let table = 0x10 + self.entries.len() * 4;
        for (i, entry) in self.entries.iter().enumerate() {
            if let Some(old) = entry.sound.filter(|s| *s > start) {
                let new = old - end + start + fresh.len();
                set_u32(&mut data, table + i * 8 + 4, new as u32);
            }
        }
        let size = data.len() as u32;
        set_u32(&mut data, 4, size);
        Ok(data)
    }

    fn info(&self, index: usize) -> Result<&[u8]> {
        let table = 0x10 + self.entries.len() * 4;
        let at = u32_at(&self.data, table + index * 8)? as usize;
        slice(&self.data, at, u32_at(&self.data, at + 8)? as usize)
    }

    /// Neuer Eintrag, Eigenschaften und Ton kommen von einem, den es schon gibt
    pub fn add(&self, like: usize, name: &str) -> Result<Vec<u8>> {
        if name.is_empty() || name.contains('\0') {
            return fail("Please enter a name");
        }
        if self.entries.iter().any(|e| e.name == name) {
            return fail(format!("“{name}” already exists"));
        }
        let old = self.info(like)?;
        let place = 0x24 + u32_at(old, 0x24)? as usize;
        // der name ist immer das letzte
        let mut info = slice(old, 0, place)?.to_vec();
        info.extend(name.as_bytes());
        info.push(0);
        info.resize(info.len().next_multiple_of(4), 0);
        let size = info.len() as u32;
        set_u32(&mut info, 8, size);
        set_u32(&mut info, 0x28, crc32fast::hash(name.as_bytes()));
        let mut list = self.pieces()?;
        list.push((name.to_owned(), info, self.entries[like].sound));
        self.build(list)
    }

    pub fn remove(&self, index: usize) -> Result<Vec<u8>> {
        let mut list = self.pieces()?;
        if index >= list.len() || list.len() == 1 {
            return fail("This entry cannot be removed");
        }
        list.remove(index);
        self.build(list)
    }

    fn pieces(&self) -> Result<Vec<Piece>> {
        let entries = self.entries.iter().enumerate();
        entries
            .map(|(i, e)| Ok((e.name.clone(), self.info(i)?.to_vec(), e.sound)))
            .collect()
    }

    fn build(&self, mut list: Vec<Piece>) -> Result<Vec<u8>> {
        // das spiel sucht nach dem hash, deshalb sortiert
        list.sort_by_key(|p| crc32fast::hash(p.0.as_bytes()));
        let mut data = self.data[..0x10].to_vec();
        set_u32(&mut data, 0xc, list.len() as u32);
        for (name, ..) in &list {
            data.extend(crc32fast::hash(name.as_bytes()).to_le_bytes());
        }
        let table = data.len();
        data.resize(table + list.len() * 8, 0);
        for (i, (_, info, _)) in list.iter().enumerate() {
            let at = data.len() as u32;
            set_u32(&mut data, table + i * 8, at);
            data.extend(info);
        }
        let mut places: Vec<(usize, usize)> = Vec::new();
        for (i, (_, _, sound)) in list.iter().enumerate() {
            let place = match sound {
                None => NOTHING,
                Some(old) => match places.iter().find(|p| p.0 == *old) {
                    Some(known) => known.1 as u32,
                    None => {
                        let at = data.len().next_multiple_of(64);
                        data.resize(at, 0);
                        data.extend(&self.data[*old..self.end(*old)]);
                        places.push((*old, at));
                        at as u32
                    }
                },
            };
            set_u32(&mut data, table + i * 8 + 4, place);
        }
        let size = data.len() as u32;
        set_u32(&mut data, 4, size);
        Ok(data)
    }

    #[doc(hidden)]
    pub fn same_again(&self) -> Result<Vec<u8>> {
        self.build(self.pieces()?)
    }

    pub fn shared_with(&self, index: usize) -> usize {
        let start = self.entries[index].sound;
        let same = self.entries.iter().filter(|e| e.sound == start);
        if start.is_none() { 0 } else { same.count() - 1 }
    }
}
