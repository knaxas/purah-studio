use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use toolchain::{Control, run};

/// Zu wem ein Modul gehört, egal wie es im Log gerade heißt
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Module {
    Game,
    Mod,
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub module: Module,
    pub offset: u32,
}

/// Merkt sich beim Mitlesen, welche Module geladen sind und wo sie liegen.
#[derive(Clone, Debug, Default)]
pub struct Modules {
    names: Vec<String>,
    ranges: Vec<(Module, u64, u64)>,
}

fn hex(text: &str) -> Option<(u64, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(text.len());
    Some((u64::from_str_radix(&text[..end], 16).ok()?, &text[end..]))
}

impl Modules {
    pub fn read(&mut self, line: &str) {
        if let Some((_, name)) = line.split_once("PrintRoSectionInfo: ") {
            let name = name.trim_end_matches(':').to_owned();
            if name == "rtld" {
                self.names.clear();
                self.ranges.clear();
            }
            self.names.push(name);
        }
        // antwort vom gdb-stub: „  0x8504000 - 0xcb69fff ExKing.nss“
        if let Some((from, rest)) = line.trim().strip_prefix("0x").and_then(hex)
            && let Some((to, name)) = rest.strip_prefix(" - 0x").and_then(hex)
        {
            self.add(name.trim(), from, to + 1);
        }
        // exlaunch schreibt „[ code   ]: <von>-<bis>“
        if let Some((name, range)) = line.split_once("]: \t")
            && let Some((from, rest)) = hex(range)
            && let Some((to, _)) = rest.strip_prefix('-').and_then(hex)
        {
            let name = name.rsplit('[').next().unwrap_or_default().trim();
            self.add(name, from, to);
        }
    }

    fn add(&mut self, name: &str, from: u64, to: u64) {
        let module = match name.to_lowercase().as_str() {
            n if n.starts_with("ex-king") || n.starts_with("exking") || n == "main" => Module::Game,
            n if n == "code" || n.starts_with("subsdk9") => Module::Mod,
            _ => Module::Other(name.to_owned()),
        };
        self.ranges.retain(|(m, ..)| *m != module);
        self.ranges.push((module, from, to));
    }

    pub fn is_located(&self) -> bool {
        !self.ranges.is_empty()
    }

    fn by_name(&self, name: &str) -> Option<Module> {
        if name == "main" {
            return Some(Module::Game);
        }
        let number: usize = name.strip_prefix("subsdk")?.parse().ok()?;
        // ryujinx zählt die subsdks einfach durch, statt den echten namen zu nehmen
        let mut loaded: Vec<&String> = self
            .names
            .iter()
            .filter(|n| n.starts_with("subsdk"))
            .collect();
        loaded.sort();
        let real = loaded.get(number).map_or(name, |n| n.as_str());
        Some(if real == "subsdk9" {
            Module::Mod
        } else {
            Module::Other(real.to_owned())
        })
    }

    fn by_address(&self, address: u64) -> Option<Address> {
        let (module, from, _) = self
            .ranges
            .iter()
            .find(|(_, from, to)| (*from..*to).contains(&address))?;
        Some(Address {
            module: module.clone(),
            offset: (address - from) as u32,
        })
    }

    pub fn base(&self, module: &Module) -> Option<u64> {
        self.ranges.iter().find(|r| r.0 == *module).map(|r| r.1)
    }

    pub fn resolve(&self, address: u64) -> Option<Address> {
        self.by_address(address)
    }

    /// Findet `main:0x123`, `subsdk9+0x123` und ganz normale Adressen.
    pub fn find(&self, line: &str) -> Option<Address> {
        for (at, _) in line.match_indices("0x") {
            let Some((value, _)) = hex(&line[at + 2..]) else {
                continue;
            };
            let before = line[..at].strip_suffix([':', '+']);
            let name = before.map(|b| {
                let start = b
                    .rfind(|c: char| !c.is_ascii_alphanumeric())
                    .map_or(0, |i| i + 1);
                b[start..].to_lowercase()
            });
            if let Some(module) = name.and_then(|n| self.by_name(&n))
                && let Ok(offset) = u32::try_from(value)
            {
                return Some(Address { module, offset });
            }
        }
        line.match_indices("0x")
            .filter_map(|(at, _)| hex(&line[at + 2..]))
            .find_map(|(value, _)| self.by_address(value))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub function: String,
    pub file: PathBuf,
    pub line: usize,
}

/// Codezeilen zu Offsets im eigenen Mod, bei eingebauten Funktionen von innen nach außen
pub fn source_lines(devkitpro: &Path, root: &Path, offset: u32) -> Result<Vec<Place>, String> {
    let elf = root.join("code/code.elf");
    if !elf.is_file() {
        return Err("code/code.elf is missing. Please build the mod once.".into());
    }
    let program = devkitpro.join("devkitA64/bin/aarch64-none-elf-addr2line.exe");
    let mut command = Command::new(program);
    command
        .args(["-C", "-f", "-i", "-e"])
        .arg(&elf)
        .arg(format!("{offset:#x}"));
    let output = run(&mut command, &Control::default(), Duration::from_secs(20))
        .map_err(|e| e.to_string())?;
    let lines: Vec<&str> = output.text.lines().collect();
    let places = lines.as_chunks::<2>().0.iter().filter_map(|pair| {
        let place = pair[1].split(" (discriminator").next()?;
        let (file, line) = place.rsplit_once(':')?;
        Some(Place {
            function: pair[0].to_owned(),
            file: real_path(file, root)?,
            line: line.parse().ok().filter(|l| *l > 0)?,
        })
    });
    Ok(places.collect())
}

/// Im ELF stehen die Pfade vom subst-Laufwerk, wichtig ist nur der Teil ab `code/`.
fn real_path(text: &str, root: &Path) -> Option<PathBuf> {
    let text = text.replace('\\', "/");
    let at = text.find("/code/")?;
    let path = root.join(&text[at + 1..]);
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => _ = clean.pop(),
            std::path::Component::CurDir => {}
            part => clean.push(part),
        }
    }
    clean.is_file().then_some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_ryujinx_are_translated() {
        let mut m = Modules::default();
        for name in ["rtld", "main", "subsdk0", "sdk", "subsdk3", "subsdk9"] {
            m.read(&format!(
                "00:00:00.388 |I| Loader PrintRoSectionInfo: {name}:"
            ));
        }
        fn find(m: &Modules, line: &str) -> Option<(Module, u32)> {
            m.find(line).map(|a| (a.module, a.offset))
        }
        assert_eq!(
            find(&m, "   0x0000000008a1b2c3\tmain:0x9dcda4\tfoo"),
            Some((Module::Game, 0x9dcda4))
        );
        assert_eq!(
            find(&m, "   0x0d8b4000\tsubsdk2:0x1000\t"),
            Some((Module::Mod, 0x1000))
        );
        assert_eq!(
            find(&m, "subsdk1:0x10"),
            Some((Module::Other("subsdk3".into()), 0x10))
        );
        assert_eq!(find(&m, "Zeile ohne Adresse"), None);
        m.read("[TotKMultiplayer|exlaunch] [ code        ]: \t000000000d8b3000-000000000e153000");
        assert_eq!(
            find(&m, "PC: 0x000000000d8b3010"),
            Some((Module::Mod, 0x10))
        );
        assert_eq!(find(&m, "X0: 0x0000000000000000"), None);
    }
}
