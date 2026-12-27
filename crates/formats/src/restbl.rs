use std::collections::BTreeMap;

use crate::{
    Error, Result,
    bytes::{Reader, Writer},
    invalid,
};

/// Größentabelle: Wie viel Speicher das Spiel für jede Datei reserviert
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restbl {
    version: u32,
    name_len: usize,
    pub by_hash: BTreeMap<u32, u32>,
    /// Nur für Namen, deren Hash schon vergeben ist
    pub by_name: BTreeMap<String, u32>,
}

impl Restbl {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"RESTBL") {
            return Err(Error::WrongMagic("RESTBL"));
        }
        let r = Reader::little(data);
        let name_len = r.offset(10)?;
        let (hashes, names) = (r.offset(14)?, r.offset(18)?);
        let mut by_hash = BTreeMap::new();
        for i in 0..hashes {
            by_hash.insert(r.u32(22 + i * 8)?, r.u32(26 + i * 8)?);
        }
        let base = 22 + hashes * 8;
        let mut by_name = BTreeMap::new();
        for i in 0..names {
            let at = base + i * (name_len + 4);
            by_name.insert(r.c_str(at)?.to_owned(), r.u32(at + name_len)?);
        }
        Ok(Self {
            version: r.u32(6)?,
            name_len,
            by_hash,
            by_name,
        })
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new(false);
        w.bytes(b"RESTBL");
        w.u32(self.version);
        w.u32(self.name_len as u32);
        w.u32(self.by_hash.len() as u32);
        w.u32(self.by_name.len() as u32);
        for (hash, size) in &self.by_hash {
            w.u32(*hash);
            w.u32(*size);
        }
        for (name, size) in &self.by_name {
            if name.len() >= self.name_len {
                return invalid(format!("The name is too long: {name}"));
            }
            w.bytes(name.as_bytes());
            w.data.resize(w.len() + self.name_len - name.len(), 0);
            w.u32(*size);
        }
        Ok(w.data)
    }

    /// `name` ohne `.zs`, zum Beispiel `Pack/Actor/Player.pack`
    pub fn get(&self, name: &str) -> Option<u32> {
        self.by_name
            .get(name)
            .or_else(|| self.by_hash.get(&crc32fast::hash(name.as_bytes())))
            .copied()
    }

    pub fn set(&mut self, name: &str, size: u32) {
        match self.by_name.get_mut(name) {
            Some(entry) => *entry = size,
            None => _ = self.by_hash.insert(crc32fast::hash(name.as_bytes()), size),
        }
    }
}
