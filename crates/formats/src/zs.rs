use std::{collections::BTreeMap, io::Read, path::Path};

use zstd::{
    bulk::Compressor,
    dict::{DecoderDictionary, EncoderDictionary},
    stream::read::Decoder,
};

use crate::{Error, Result, bytes::Reader, invalid, sarc::Sarc};

pub const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
const LEVEL: i32 = 16;
const LIMIT: u64 = 2 << 30;

pub fn is_compressed(data: &[u8]) -> bool {
    data.starts_with(&MAGIC)
}

struct Dictionary {
    decoder: DecoderDictionary<'static>,
    encoder: EncoderDictionary<'static>,
}

/// Die Wörterbücher aus `ZsDic.pack.zs`, nach ID
#[derive(Default)]
pub struct Dictionaries {
    by_id: BTreeMap<u32, Dictionary>,
}

/// dict-id steht im frame header, auf den dateinamen is kein verlass
pub fn dictionary_id(data: &[u8]) -> Result<u32> {
    if !is_compressed(data) {
        return Err(Error::WrongMagic("Zstandard"));
    }
    let r = Reader::little(data);
    let descriptor = r.u8(4)?;
    let at = if descriptor & 0x20 == 0 { 6 } else { 5 };
    Ok(match descriptor & 3 {
        0 => 0,
        1 => r.u8(at)?.into(),
        2 => r.u16(at)?.into(),
        _ => r.u32(at)?,
    })
}

impl Dictionaries {
    pub fn from_romfs(romfs: &Path) -> Result<Self> {
        let path = romfs.join("Pack/ZsDic.pack.zs");
        let data = std::fs::read(&path)
            .map_err(|e| Error::Invalid(format!("{} is missing: {e}", path.display())))?;
        let pack = Sarc::parse(&Self::default().decompress(&data)?)?;
        let mut by_id = BTreeMap::new();
        for file in pack.files {
            let id = Reader::little(&file.data).u32(4)?;
            by_id.insert(
                id,
                Dictionary {
                    decoder: DecoderDictionary::copy(&file.data),
                    encoder: EncoderDictionary::copy(&file.data, LEVEL),
                },
            );
        }
        Ok(Self { by_id })
    }

    fn get(&self, id: u32) -> Result<Option<&Dictionary>> {
        if id == 0 {
            return Ok(None);
        }
        match self.by_id.get(&id) {
            Some(d) => Ok(Some(d)),
            None => invalid(format!("The Zstd dictionary {id} is missing")),
        }
    }

    pub fn decompress(&self, data: &[u8]) -> Result<Vec<u8>> {
        let error = |e: std::io::Error| Error::Invalid(format!("Zstd data is damaged: {e}"));
        let mut out = Vec::new();
        match self.get(dictionary_id(data)?)? {
            None => Decoder::new(data)
                .and_then(|d| d.take(LIMIT).read_to_end(&mut out))
                .map_err(error)?,
            Some(dictionary) => Decoder::with_prepared_dictionary(data, &dictionary.decoder)
                .and_then(|d| d.take(LIMIT).read_to_end(&mut out))
                .map_err(error)?,
        };
        Ok(out)
    }

    pub fn compress(&self, data: &[u8], id: u32) -> Result<Vec<u8>> {
        let error = |e: std::io::Error| Error::Invalid(format!("Zstd error: {e}"));
        let mut compressor = match self.get(id)? {
            None => Compressor::new(LEVEL).map_err(error)?,
            Some(d) => Compressor::with_prepared_dictionary(&d.encoder).map_err(error)?,
        };
        compressor.compress(data).map_err(error)
    }
}
