use crate::{Result, fail, set_u32, slice, sound::Sound, u16_at, u32_at};

const NOTHING: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Wo der Ton liegt, None bei reinen Namenseinträgen
    pub sound: Option<usize>,
}

/// Tonsammlung: Namen und Eigenschaften, dahinter die einzelnen BWAV-Dateien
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

    pub fn shared_with(&self, index: usize) -> usize {
        let start = self.entries[index].sound;
        let same = self.entries.iter().filter(|e| e.sound == start);
        if start.is_none() { 0 } else { same.count() - 1 }
    }
}
