//! Macht aus Patch-Dateien (.pchtxt) IPS-Dateien und legt Cheats an die richtige Stelle.
use std::{collections::BTreeMap, fs, path::Path};

use gamedump::VersionList;
use project::Mod;

use crate::asm::assemble;

pub const PATCHES: &str = "patches";
pub const CHEATS: &str = "cheats";

/// In der NSO-Datei steht vor dem Code noch ein Kopf.
const HEADER: u32 = 0x100;

pub const PATCH_EXAMPLE: &str = "\
// Small changes to the game's own code, without a compiler.
// They end up in the mod when you build it. One file can hold several versions.
//
// Every line is an offset and what should stand there:
//   00123450 nop                     an instruction
//   00123450 1F2003D5                or the bytes
//   00123450 \"text\"                  or a text
// Jump targets are offsets too: b 0x123454
// The offsets here are made up. Put in your own and remove the // in front.

@version 1.0.0
@enabled
// 00123450 nop

@version 1.2.1
@enabled
// 00123450 nop
";

pub const CHEAT_EXAMPLE: &str = "\
[Example, does nothing]
20000000
";

type Error = String;

/// Ein Block für eine Spielversion: Adresse und neue Bytes
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    pub build_id: String,
    pub changes: BTreeMap<u32, Vec<u8>>,
}

fn build_id(text: &str) -> Option<String> {
    let text = text.trim().to_uppercase();
    let hex = text.chars().all(|c| c.is_ascii_hexdigit());
    (hex && (16..=64).contains(&text.len()) && text.len() % 2 == 0).then_some(text)
}

fn id_of(version: &str, versions: &VersionList) -> Result<String, Error> {
    let known = versions.versions.iter().find(|v| v.name == version);
    known.and_then(|v| v.build_id.clone()).ok_or(format!(
        "The build ID of version {version} is not known, use @nsobid- with the ID"
    ))
}

/// Alles ab `//`, das nicht in Anführungszeichen steht, fällt weg.
fn without_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut last = ' ';
    for (i, c) in line.char_indices() {
        match c {
            '"' if last != '\\' => quoted = !quoted,
            '/' if !quoted && line[i + 1..].starts_with('/') => return &line[..i],
            _ => {}
        }
        last = c;
    }
    line
}

fn content(text: &str, at: u32) -> Result<Vec<u8>, Error> {
    if let Some(inner) = text.strip_prefix('"') {
        let inner = inner
            .strip_suffix('"')
            .ok_or("the \" at the end is missing")?;
        let mut out = Vec::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            let c = match c {
                '\\' => match chars.next() {
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some('0') => '\0',
                    Some(c @ ('"' | '\\')) => c,
                    _ => return Err("unknown sign after \\".into()),
                },
                c => c,
            };
            out.extend(c.encode_utf8(&mut [0; 4]).bytes());
        }
        out.push(0);
        return Ok(out);
    }
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.chars().all(|c| c.is_ascii_hexdigit()) && !digits.is_empty() {
        if digits.len() % 2 == 1 {
            return Err("one digit is missing".into());
        }
        let byte = |i| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|e| e.to_string());
        return (0..digits.len()).step_by(2).map(byte).collect();
    }
    if at % 4 != 0 {
        return Err("instructions only fit at multiples of 4".into());
    }
    Ok(assemble(text, at)?.to_le_bytes().to_vec())
}

/// Adressen im Ergebnis zählen ab dem Anfang vom Code, wie überall im Editor.
pub fn read(text: &str, versions: &VersionList) -> Result<Vec<Patch>, (usize, Error)> {
    let mut out: Vec<Patch> = Vec::new();
    let mut on = true;
    // ohne @flag zählt pchtxt den kopf der nso-datei mit, bei @version ist das egal
    let mut shift = 0i64;
    for (i, line) in text.lines().enumerate() {
        let error = |e: Error| (i + 1, e);
        let line = without_comment(line).trim();
        if line.is_empty() || line.starts_with(['#', '[']) {
            continue;
        }
        if let Some(word) = line.strip_prefix('@') {
            let (name, rest) = word.split_once(char::is_whitespace).unwrap_or((word, ""));
            let id = match name {
                "enabled" => {
                    on = true;
                    None
                }
                "disabled" => {
                    on = false;
                    None
                }
                "stop" => break,
                "version" => {
                    shift = i64::from(HEADER);
                    Some(id_of(rest.trim(), versions).map_err(error)?)
                }
                "flag" => {
                    if let Some(value) = rest.trim().strip_prefix("offset_shift") {
                        let value = value.trim();
                        let number = match value.strip_prefix("0x") {
                            Some(hex) => i64::from_str_radix(hex, 16).ok(),
                            None => value.parse().ok(),
                        };
                        let number = number.filter(|n| (0..1 << 32).contains(n));
                        shift = number.ok_or_else(|| error(format!("{value} is no number")))?;
                    }
                    None
                }
                _ => match name.strip_prefix("nsobid-") {
                    Some(id) => {
                        shift = 0;
                        let id = build_id(id).ok_or_else(|| error(format!("{id} is no build ID")));
                        Some(id?)
                    }
                    None => None,
                },
            };
            if let Some(build_id) = id {
                on = true;
                out.push(Patch {
                    build_id,
                    ..Patch::default()
                });
            }
            continue;
        }
        if !on {
            continue;
        }
        let (address, rest) = line
            .split_once(char::is_whitespace)
            .ok_or_else(|| error("this needs an offset and something after it".into()))?;
        let digits = address.trim_start_matches("0x");
        let address = i64::from_str_radix(digits, 16)
            .map_err(|_| error(format!("{address} is not an offset")))?;
        let at = u32::try_from(address + shift - i64::from(HEADER));
        let at = at.map_err(|_| error(format!("{address:#x} is outside of the code")))?;
        let patch = out
            .last_mut()
            .ok_or_else(|| error("a line with @version or @nsobid- has to come first".into()))?;
        let data = content(rest.trim(), at).map_err(error)?;
        patch.changes.insert(at, data);
    }
    Ok(out)
}

/// IPS32, das verstehen Atmosphère und die Emulatoren.
pub fn ips(changes: &BTreeMap<u32, Vec<u8>>) -> Vec<u8> {
    let mut out = b"IPS32".to_vec();
    for (at, data) in changes {
        for (i, part) in data.chunks(0xffff).enumerate() {
            let at = at + HEADER + i as u32 * 0xffff;
            out.extend(at.to_be_bytes());
            out.extend((part.len() as u16).to_be_bytes());
            out.extend(part);
        }
    }
    out.extend(b"EEOF");
    out
}

/// Prüft, ob es nach Cheats aussieht: Namen in Klammern und achtstellige Hexzahlen.
fn check_cheats(text: &str) -> Result<(), (usize, Error)> {
    let mut named = false;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim().trim_start_matches('\u{feff}');
        let title = line.starts_with('[') && line.ends_with(']')
            || line.starts_with('{') && line.ends_with('}');
        if line.is_empty() || title {
            named |= title;
            continue;
        }
        let word = |w: &str| w.len() == 8 && w.chars().all(|c| c.is_ascii_hexdigit());
        if !line.split_whitespace().all(word) {
            let text = "a cheat line is made of numbers with 8 hex digits";
            return Err((i + 1, text.into()));
        }
        if !named {
            return Err((i + 1, "a name in [ ] has to come first".into()));
        }
    }
    Ok(())
}

fn files(folder: &Path, ending: &str) -> Result<Vec<(String, String)>, Error> {
    let mut out = Vec::new();
    if !folder.is_dir() {
        return Ok(out);
    }
    for name in project::index(folder).map_err(|e| e.to_string())? {
        if name.to_lowercase().ends_with(ending) {
            let data = fs::read(folder.join(&name)).map_err(|e| format!("{name}: {e}"))?;
            out.push((name, String::from_utf8_lossy(&data).into_owned()));
        }
    }
    Ok(out)
}

/// Alles für den fertigen Mod: Pfad darin und Inhalt. Fehler haben Datei und Zeile.
pub fn collect(project: &Mod) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let versions = VersionList::bundled();
    let mut all: BTreeMap<String, BTreeMap<u32, Vec<u8>>> = BTreeMap::new();
    for (name, text) in files(&project.root.join(PATCHES), ".pchtxt")? {
        let patches = read(&text, &versions);
        let patches = patches.map_err(|(line, e)| format!("{PATCHES}/{name}:{line}: {e}"))?;
        for patch in patches {
            let own = all.entry(patch.build_id).or_default();
            for (at, data) in patch.changes {
                let end = at + data.len() as u32;
                let overlap = own
                    .range(..end)
                    .any(|(a, d)| a + d.len() as u32 > at && (*a != at || *d != data));
                if overlap {
                    return Err(format!(
                        "{PATCHES}/{name}: {at:#x} is already changed by another patch"
                    ));
                }
                own.insert(at, data);
            }
        }
    }
    let mut out: Vec<(String, Vec<u8>)> = all
        .iter()
        .filter(|(_, changes)| !changes.is_empty())
        .map(|(id, changes)| (format!("exefs/{id}.ips"), ips(changes)))
        .collect();
    for (name, text) in files(&project.root.join(CHEATS), ".txt")? {
        let place = |e| format!("{CHEATS}/{name}: {e}");
        check_cheats(&text).map_err(|(line, e)| format!("{CHEATS}/{name}:{line}: {e}"))?;
        let stem = name[..name.len() - 4]
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let id = match build_id(stem) {
            Some(id) => id,
            None => id_of(stem, &versions).map_err(place)?,
        };
        out.push((format!("{CHEATS}/{}.txt", &id[..16]), text.into_bytes()));
    }
    Ok(out)
}

/// Legt eine Datei mit Beispielen an und gibt ihren Pfad zurück.
pub fn create(project: &Mod, cheats: bool, version: &str) -> Result<std::path::PathBuf, Error> {
    let (folder, name, text) = if cheats {
        id_of(version, &VersionList::bundled())?;
        (CHEATS, format!("{version}.txt"), CHEAT_EXAMPLE)
    } else {
        (PATCHES, format!("{}.pchtxt", project.name), PATCH_EXAMPLE)
    };
    let path = project.root.join(folder).join(name);
    if !path.exists() {
        fs::create_dir_all(project.root.join(folder)).map_err(|e| e.to_string())?;
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "082CE09B06E33A123CB1E2770F5F9147709033DB";

    #[test]
    fn patches_become_ips() {
        let versions = VersionList::bundled();
        let text = format!(
            "# Name\n@nsobid-{ONE}\n@flag print_values\n@flag offset_shift 0x100\n\
             @enabled\n00000010 1F2003D5 // nix\n00000020 \"a//b\\n\"\n@disabled\n00000030 FF\n\
             @version 1.2.1\n0x40 b 0x50 // weg\n@stop\nquatsch"
        );
        let all = read(&text, &versions).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].build_id, ONE);
        assert_eq!(all[0].changes[&0x10], [0x1f, 0x20, 0x03, 0xd5]);
        assert_eq!(all[0].changes[&0x20], b"a//b\n\0");
        assert_eq!(all[0].changes.len(), 2);
        assert_eq!(all[1].changes[&0x40], [4, 0, 0, 0x14]);
        let data = ips(&all[0].changes);
        let mut wanted = b"IPS32\0\0\x01\x10\0\x04\x1f\x20\x03\xd5".to_vec();
        wanted.extend(b"\0\0\x01\x20\0\x06a//b\n\0EEOF");
        assert_eq!(data, wanted);
        for (text, line) in [
            ("10 nop", 1),
            ("@version 1.0.0\n10 nap", 2),
            ("@version 1.0.0\n\nzz nop", 3),
            ("@version 1.0.0\n12 nop", 2),
            ("@version 1.0.0\n10 123", 2),
            ("@version 9.9.9", 1),
            ("@nsobid-xyz", 1),
            ("@nsobid-082CE09B06E33A12\n10 00", 2),
            ("@version 1.0.0\n10 \"a", 2),
        ] {
            assert_eq!(read(text, &versions).unwrap_err().0, line, "{text}");
        }
        assert!(read(PATCH_EXAMPLE, &versions).unwrap().len() == 2);
        assert!(check_cheats(CHEAT_EXAMPLE).is_ok());
        assert_eq!(check_cheats("[a]\n04000000 123").unwrap_err().0, 2);
        assert_eq!(check_cheats("04000000 12345678").unwrap_err().0, 1);
    }

    #[test]
    fn a_mod_with_patches_and_cheats_is_built() {
        let dir = tempfile::tempdir().unwrap();
        let kind = project::ModKind::Romfs;
        let project = project::create_mod(dir.path(), "Flicken", kind, None).unwrap();
        fs::create_dir_all(project.romfs()).unwrap();
        fs::write(project.romfs().join("a.txt"), "x").unwrap();
        create(&project, true, "1.0.0").unwrap();
        let path = create(&project, false, "1.0.0").unwrap();
        fs::write(&path, "@version 1.0.0\n100 ret").unwrap();
        fs::write(path.with_file_name("b.pchtxt"), "@version 1.0.0\n104 nop").unwrap();
        let build = || {
            let options = crate::Options::default();
            crate::build(&project, None, &options, &Default::default(), |_| {})
        };
        build().unwrap();
        let dist = project.dist();
        assert_eq!(
            project::index(&dist).unwrap(),
            [
                "cheats/082CE09B06E33A12.txt",
                &format!("exefs/{ONE}.ips"),
                "romfs/a.txt",
            ]
        );
        for (format, wanted) in [
            (crate::Format::Emulator, format!("Flicken/exefs/{ONE}.ips")),
            (
                crate::Format::Atmosphere,
                format!("atmosphere/exefs_patches/Flicken/{ONE}.ips"),
            ),
        ] {
            let target = dir.path().join("a.zip");
            crate::export_zip(&project, format, &target).unwrap();
            let mut zip = zip::ZipArchive::new(fs::File::open(&target).unwrap()).unwrap();
            assert!(zip.by_name(&wanted).is_ok(), "{wanted}");
        }
        // zwei patches auf der gleichen stelle, das kann nur schiefgehen
        fs::write(
            path.with_file_name("b.pchtxt"),
            "@version 1.0.0\n102 00000000",
        )
        .unwrap();
        assert!(build().unwrap_err().to_string().contains("already changed"));
    }
}
