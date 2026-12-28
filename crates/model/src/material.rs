//! Alles, was an einem Material verstellbar ist, ohne neue Shader zu brauchen
use std::collections::HashMap;

use formats::mcpk;

use crate::{Error, Result, fail, shapes::Source};

/// Die Namen der Einstellungen stehen im Modell nur als Prüfsumme. Die Klartexte dazu liegen im
/// Spiel in einer eigenen Datei.
#[derive(Clone, Debug, Default)]
pub struct Names(HashMap<u64, String>);

pub const NAMES: &str = "Shader/ExternalBinaryString.bfres.mc";

impl Names {
    pub fn read(data: &[u8]) -> Result<Self> {
        let package = mcpk::Package::parse(data)?;
        let source = Source::new(&package.body);
        let hashes = source.pointer(0xb8)?;
        let mut names = HashMap::new();
        for (i, name) in source.names(source.pointer(0xc0)?)?.into_iter().enumerate() {
            names.insert(source.0.u64(hashes + i * 8)?, name);
        }
        Ok(Self(names))
    }

    fn of(&self, hash: u64) -> String {
        let known = self.0.get(&hash).filter(|name| !name.is_empty());
        known.map_or_else(|| format!("0x{hash:016x}"), Clone::clone)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Whole(Vec<i32>),
    Real(Vec<f32>),
    Switch(Vec<bool>),
    /// Keine Ahnung, was das ist, also nur zum Anschauen
    Raw(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Texture,
    Parameter,
    Setting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub value: Value,
    at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub material: String,
    pub entries: Vec<Entry>,
}

/// `body` ist die entpackte BFRES. Für jedes Modell und jedes Material eine Liste.
pub fn read(body: &[u8], names: &Names) -> Result<Vec<Vec<Sheet>>> {
    if !body.starts_with(b"FRES") {
        return fail("This is not a model");
    }
    let source = Source::new(body);
    let models = source.pointer(0x28)?;
    let count = source.names(source.pointer(0x30)?)?.len();
    let mut out = Vec::new();
    for i in 0..count {
        let at = models + i * 0x78;
        let materials = source.pointer(at + 0x38)?;
        let count = source.index(at + 0x6c)?;
        let sheets = (0..count).map(|k| sheet(&source, materials + k * 0xb0, names));
        out.push(sheets.collect::<Result<_>>()?);
    }
    Ok(out)
}

fn sheet(source: &Source<'_>, at: usize, names: &Names) -> Result<Sheet> {
    let r = &source.0;
    let mut entries = Vec::new();
    let textures = source.pointer(at + 0x20)?;
    let samplers = source.names(source.pointer(at + 0x38)?)?;
    for i in 0..usize::from(r.u8(at + 0xa3)?) {
        entries.push(Entry {
            kind: Kind::Texture,
            name: samplers.get(i).cloned().unwrap_or_default(),
            value: Value::Text(source.string(textures + i * 8)?),
            at: textures + i * 8,
        });
    }
    let assign = source.pointer(at + 0x10)?;
    let reflection = if assign == 0 {
        0
    } else {
        source.pointer(assign)?
    };
    if reflection != 0 {
        let hash = |dictionary: usize, i: usize| r.u64(dictionary + 8 + (i + 1) * 16 + 8);
        let data = source.pointer(at + 0x58)?;
        let list = source.pointer(reflection + 0x20)?;
        let dictionary = source.pointer(reflection + 0x28)?;
        for i in 0..if dictionary == 0 || data == 0 {
            0
        } else {
            source.index(reflection + 0x4a)?
        } {
            let mut place = data + source.index(list + i * 0x18 + 0x10)?;
            let kind = source.index(list + i * 0x18 + 0x12)?;
            let count = kind % 4 + 1;
            let words = |count: usize| (0..count).map(move |k| r.u32(place + k * 4));
            let value = match kind {
                0..=3 => Value::Switch(words(count).map(|w| Ok(w? != 0)).collect::<Result<_>>()?),
                4..=11 => Value::Whole(words(count).map(|w| Ok(w? as i32)).collect::<Result<_>>()?),
                12..=15 => Value::Real(
                    words(count)
                        .map(|w| Ok(f32::from_bits(w?)))
                        .collect::<Result<_>>()?,
                ),
                // größe, drehung und verschiebung einer textur, davor steht nur die rechenart
                32 | 33 => {
                    place += 4;
                    Value::Real(source.floats::<5>(place)?.to_vec())
                }
                _ => Value::Raw(kind.to_le_bytes().to_vec()),
            };
            entries.push(Entry {
                kind: Kind::Parameter,
                name: names.of(hash(dictionary, i)?),
                value,
                at: place,
            });
        }
        let data = source.pointer(at + 0x40)?;
        let counts = source.pointer(at + 0x48)?;
        let places = source.pointer(at + 0x50)?;
        let list = source.pointer(reflection + 0x10)?;
        let dictionary = source.pointer(reflection + 0x18)?;
        for i in 0..if dictionary == 0 || data == 0 {
            0
        } else {
            source.index(reflection + 0x48)?
        } {
            let name = names.of(hash(dictionary, i)?);
            let count = source.index(counts + i * 2)?;
            let place = data + source.index(places + i * 2)?;
            let words = (0..count).map(|k| r.u32(place + k * 4));
            match r.u8(list + i * 16 + 8)? {
                0 => entries.push(Entry {
                    kind: Kind::Setting,
                    name,
                    value: Value::Whole(words.map(|w| Ok(w? as i32)).collect::<Result<_>>()?),
                    at: place,
                }),
                1 => entries.push(Entry {
                    kind: Kind::Setting,
                    name,
                    value: Value::Real(
                        words
                            .map(|w| Ok(f32::from_bits(w?)))
                            .collect::<Result<_>>()?,
                    ),
                    at: place,
                }),
                _ => {
                    for k in 0..count {
                        let name = if count > 1 {
                            format!("{name} {}", k + 1)
                        } else {
                            name.clone()
                        };
                        entries.push(Entry {
                            kind: Kind::Setting,
                            name,
                            value: Value::Text(source.string(place + k * 8)?),
                            at: place + k * 8,
                        });
                    }
                }
            }
        }
    }
    Ok(Sheet {
        material: source.string(at + 8)?,
        entries,
    })
}

/// Ändert genau einen Wert, der Rest der Datei bleibt, wie er ist.
pub fn set(body: &mut Vec<u8>, entry: &Entry, value: &Value) -> Result<()> {
    let words: Vec<u32> = match (&entry.value, value) {
        (Value::Text(_), Value::Text(text)) => return set_text(body, entry.at, text),
        (Value::Whole(a), Value::Whole(b)) if a.len() == b.len() => {
            b.iter().map(|&v| v as u32).collect()
        }
        (Value::Real(a), Value::Real(b)) if a.len() == b.len() => {
            b.iter().map(|v| v.to_bits()).collect()
        }
        (Value::Switch(a), Value::Switch(b)) if a.len() == b.len() => {
            b.iter().map(|&v| v.into()).collect()
        }
        _ => return fail(format!("{} needs another kind of value", entry.name)),
    };
    let place = body
        .get_mut(entry.at..entry.at + words.len() * 4)
        .ok_or_else(|| Error("The material is damaged".into()))?;
    for (slot, word) in place.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *slot = word.to_le_bytes();
    }
    Ok(())
}

fn set_text(body: &mut Vec<u8>, at: usize, text: &str) -> Result<()> {
    // ein leerzeichen am ende sieht keiner, aber das spiel findet die textur dann nicht
    let text = text.trim();
    if text.is_empty() || text.contains('\0') || text.len() > 0xffff {
        return fail("This name does not work");
    }
    let mut wanted = (text.len() as u16).to_le_bytes().to_vec();
    wanted.extend(text.as_bytes());
    wanted.push(0);
    let pool = body.windows(4).position(|w| w == b"_STR").unwrap_or(0);
    let known = body[pool..].windows(wanted.len()).position(|w| w == wanted);
    let place = match known {
        Some(place) => pool + place,
        None => {
            body.resize(body.len().next_multiple_of(8), 0);
            let place = body.len();
            body.extend(wanted);
            body.resize(body.len().next_multiple_of(8), 0);
            let size = body.len() as u32;
            body[0x1c..0x20].copy_from_slice(&size.to_le_bytes());
            place
        }
    };
    let slot = body
        .get_mut(at..at + 8)
        .ok_or_else(|| Error("The material is damaged".into()))?;
    slot.copy_from_slice(&(place as u64).to_le_bytes());
    Ok(())
}
