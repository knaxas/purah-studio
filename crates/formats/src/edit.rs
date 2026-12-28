//! Hier geht alles durch: Bytes rein, Text raus und wieder zurück
use std::collections::HashMap;

use crate::{
    Result,
    aamp::Aamp,
    byml::Byml,
    invalid,
    msbt::{Message, Msbt},
    restbl::Restbl,
    text::{Doc, Kind, parse_int},
    tree::{TreeFile, TreeKind},
};

pub enum Codec {
    Byml(Byml),
    Aamp(Aamp),
    Msbt(Vec<u8>),
    Restbl(Restbl),
    Tree(TreeFile),
}

impl Codec {
    /// `None` heißt: kein Textformat, also ab in den Hex-Editor.
    pub fn open(data: &[u8]) -> Option<Result<(Self, String)>> {
        let codec = if Byml::is_byml(data) {
            Byml::parse(data).map(Self::Byml)
        } else if data.starts_with(b"AAMP") {
            Aamp::parse(data).map(Self::Aamp)
        } else if data.starts_with(b"MsgStdBn") {
            Msbt::parse(data).map(|_| Self::Msbt(data.to_vec()))
        } else if data.starts_with(b"RESTBL") {
            Restbl::parse(data).map(Self::Restbl)
        } else {
            Ok(Self::Tree(TreeFile::detect(data)?))
        };
        Some(codec.and_then(|c| {
            let text = c.to_text()?;
            Ok((c, text))
        }))
    }

    pub fn has_nodes(&self) -> bool {
        matches!(self, Self::Tree(t) if matches!(t.kind, TreeKind::Ainb | TreeKind::Asb | TreeKind::Evfl))
    }

    /// Navigation und Stoff sind auch Phive, haben aber kein Netz.
    pub fn has_collision(&self) -> bool {
        matches!(self, Self::Tree(t) if t.kind == TreeKind::Phive && t.has_mesh())
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Byml(_) => "BYML",
            Self::Aamp(_) => "AAMP",
            Self::Msbt(_) => "MSBT",
            Self::Restbl(_) => "RESTBL",
            Self::Tree(t) => match t.kind {
                TreeKind::Ainb => "AINB",
                TreeKind::Evfl => "BFEVFL",
                TreeKind::Asb => "ASB",
                TreeKind::Baev => "BAEV",
                TreeKind::Bfres => "BFRES",
                TreeKind::Phive => "Phive",
                TreeKind::Flyt => "BFLYT",
                TreeKind::Flan => "BFLAN",
                TreeKind::Fcpx => "BFCPX",
                TreeKind::Cai => "Blueprint",
                TreeKind::Star => "Name list",
                TreeKind::Save => "Save file",
                TreeKind::World(kind) => kind.name(),
                TreeKind::Extra(kind) => kind.name(),
                TreeKind::Effect => "Particle effect",
            },
        }
    }

    fn to_text(&self) -> Result<String> {
        Ok(match self {
            Self::Tree(t) => t.to_text()?,
            Self::Byml(b) => b.to_text(),
            Self::Aamp(a) => a.to_text(),
            Self::Msbt(data) => {
                let messages = Msbt::parse(data)?.messages.into_iter();
                let items = messages.map(|m| (m.label, Doc::string(m.text)));
                Doc::new(Kind::Map(items.collect())).to_text()
            }
            Self::Restbl(r) => {
                let hashes = r.by_hash.iter();
                let hashes = hashes.map(|(h, s)| (format!("0x{h:08x}"), Doc::plain(s)));
                let names = r.by_name.iter().map(|(n, s)| (n.clone(), Doc::plain(s)));
                Doc::new(Kind::Map(names.chain(hashes).collect())).to_text()
            }
        })
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u8>> {
        match self {
            Self::Tree(t) => t.encode(text),
            Self::Byml(b) => b.with_text(text)?.write(),
            Self::Aamp(a) => Ok(a.with_text(text)?.write()),
            Self::Msbt(data) => {
                let mut msbt = Msbt::parse(data)?;
                let doc = Doc::parse(text)?;
                let Kind::Map(items) = &doc.kind else {
                    return doc.error("“Name: text” is expected here");
                };
                let same = items.len() == msbt.messages.len()
                    && items
                        .iter()
                        .zip(&msbt.messages)
                        .all(|(a, b)| a.0 == b.label);
                let old = std::mem::take(&mut msbt.messages);
                let by_label: HashMap<&str, &Message> =
                    old.iter().map(|m| (m.label.as_str(), m)).collect();
                for (label, value) in items {
                    let Kind::Scalar { text, .. } = &value.kind else {
                        return value.error("A text is expected here");
                    };
                    if label.is_empty() || label.len() > 255 {
                        return value.error("The name must have 1 to 255 characters");
                    }
                    // neue einträge übernehmen die eigenschaften vom eintrag drüber
                    let like = by_label.get(label.as_str()).copied();
                    let like = like.or(msbt.messages.last()).or(old.first());
                    let Some(mut message) = like.cloned() else {
                        return value.error("This file is empty, so no text can be added");
                    };
                    message.label.clone_from(label);
                    message.text.clone_from(text);
                    msbt.messages.push(message);
                }
                if !same {
                    msbt.rebuild()?;
                }
                msbt.write()
            }
            Self::Restbl(original) => {
                let mut table = original.clone();
                table.by_hash.clear();
                table.by_name.clear();
                let doc = Doc::parse(text)?;
                let Kind::Map(items) = &doc.kind else {
                    return doc.error("“Name: size” is expected here");
                };
                for (key, value) in items {
                    let size = parse_int(value)?;
                    match key.strip_prefix("0x").map(|h| u32::from_str_radix(h, 16)) {
                        Some(Ok(hash)) => _ = table.by_hash.insert(hash, size),
                        Some(Err(_)) => return value.error("Invalid hash"),
                        None => _ = table.by_name.insert(key.clone(), size),
                    }
                }
                table.write()
            }
        }
    }

    /// Einmal schreiben und wieder lesen. Kommt was anderes raus, darf man nur gucken.
    pub fn check(&self, text: &str) -> Result<()> {
        if matches!(self, Self::Tree(t) if !t.is_editable()) {
            return invalid("This kind of file can only be viewed");
        }
        let written = self.encode(text)?;
        match Self::open(&written) {
            Some(Ok((_, again))) if again == text => Ok(()),
            Some(Err(e)) => Err(e),
            _ => invalid("Saving would lose content"),
        }
    }
}

pub fn describe(name: &str, data: &[u8]) -> &'static str {
    let magics: [(&[u8], &str); 37] = [
        (b"SARC", "SARC archive"),
        (b"YB", "BYML parameters"),
        (b"BY", "BYML parameters (big endian)"),
        (b"AAMP", "AAMP parameters"),
        (b"MsgStdBn", "MSBT texts"),
        (b"MsgPrjBn", "MSBP text project"),
        (b"RESTBL", "Size table"),
        (b"AIB ", "AINB AI logic"),
        (b"BFEVFL", "Event flow"),
        (b"ASB ", "Animation control (ASB)"),
        (b"BFFH", "Havok container (animation events, physics)"),
        (b"Phive", "Physics (Phive)"),
        (b"BNTX", "Textures (BNTX)"),
        (b"BARS", "Sound archive (BARS)"),
        (b"BWAV", "Sound (BWAV)"),
        (b"FRES", "3D data (BFRES)"),
        (b"MCPK", "MeshCodec model"),
        (b"NSO0", "Switch program (NSO)"),
        (b"\x7fELF", "ELF program"),
        (b"\x28\xb5\x2f\xfd", "Zstandard data"),
        (b"FFNT", "Font (BFFNT)"),
        (b"FLYT", "Layout (BFLYT)"),
        (b"FLAN", "Layout animation (BFLAN)"),
        (b"FSHA", "Shader (BFSHA)"),
        (b"BNSH", "Shader (BNSH)"),
        (b"VSTS", "World volumes (VSTS)"),
        (b"BAHS", "Shaders of the engine (SHARCB)"),
        (
            b"Gfx2",
            "Shader for the Wii U (GSH), not used on the Switch",
        ),
        (b"VFXB", "Particle effect"),
        (b"\x1a\x45\xdf\xa3", "Video (WebM)"),
        (b"OggS", "Sound (Ogg)"),
        (b"\x89PNG", "Picture (PNG)"),
        (b"RIFF", "Sound (WAV)"),
        (b"CSTS", "Cave volumes"),
        (b"cave", "Table of a cave (CRBIN)"),
        (b"XLNK", "Links between events and sounds or effects"),
        (b"\xff\xd8\xff", "Picture (JPG)"),
    ];
    if data.get(4..8) == Some(b"6PK0") {
        return "Texture (TXTG)";
    }
    // die zwei fangen mit der nummer ihrer höhle an
    if name.ends_with(".chunk") {
        return "Meshes of a cave (CHUNK)";
    }
    if name.ends_with(".quad") {
        return "Meshes of the Depths (QUAD)";
    }
    magics
        .iter()
        .find(|(m, _)| data.starts_with(m))
        .map_or("Unknown format", |(_, name)| name)
}
