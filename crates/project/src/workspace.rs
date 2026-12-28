use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use formats::{
    restbl::Restbl,
    sarc::Sarc,
    zs::{self, Dictionaries},
};

use crate::write_atomic;

/// Datei im Spiel, nach `//` geht es ins Archiv rein: `Pack/Actor/Player.pack.zs//Component/X.bgyml`
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GamePath(pub String);

impl GamePath {
    pub fn outer(&self) -> &str {
        self.0.split("//").next().unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    pub fn join(&self, inner: &str) -> Self {
        Self(format!("{}//{inner}", self.0))
    }

    fn is_safe(&self) -> bool {
        let outer = self.outer();
        !outer.is_empty()
            && !outer.contains([':', '\\'])
            && outer
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
    }
}

impl fmt::Display for GamePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: GamePath,
    pub is_container: bool,
    pub modified: bool,
}

type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
/// Unten die Spieldateien, darüber die geänderten aus dem Mod. Geschrieben wird immer nur in den Mod.
pub struct Workspace {
    pub dump: PathBuf,
    pub overlay: Option<PathBuf>,
    pub dictionaries: Arc<Dictionaries>,
}

impl Workspace {
    pub fn open(dump: &Path, overlay: Option<PathBuf>) -> Result<Self> {
        Ok(Self {
            dictionaries: Arc::new(Dictionaries::from_romfs(dump).map_err(|e| e.to_string())?),
            dump: dump.to_owned(),
            overlay,
        })
    }

    fn overlay_path(&self, outer: &str) -> Option<PathBuf> {
        Some(self.overlay.as_ref()?.join(outer))
    }

    /// Nur für ganze Spieldateien, nicht in Archiven
    /// Wo die Datei wirklich liegt, im Mod oder im Dump
    pub(crate) fn source_file(&self, path: &GamePath) -> Option<PathBuf> {
        let own = self.overlay_path(&path.0).filter(|p| p.is_file());
        own.or_else(|| Some(self.dump.join(&path.0)).filter(|p| p.is_file()))
    }

    pub fn exists(&self, path: &GamePath) -> bool {
        self.is_modified(path) || self.dump.join(path.outer()).is_file()
    }

    /// So wie die Datei gerade im Mod liegt, `None` wenn der Mod sie nicht hat.
    pub(crate) fn own(&self, outer: &str) -> Option<Vec<u8>> {
        fs::read(self.overlay_path(outer)?).ok()
    }

    pub(crate) fn put_back(&self, outer: &str, data: Option<&[u8]>) -> Result<()> {
        let path = self.overlay_path(outer).ok_or("No mod is open.")?;
        let done = match data {
            Some(data) => write_atomic(&path, data),
            None => fs::remove_file(&path),
        };
        done.map_err(|e| format!("{} cannot be written: {e}", path.display()))
    }

    pub fn is_modified(&self, path: &GamePath) -> bool {
        self.overlay_path(path.outer()).is_some_and(|p| p.exists())
    }

    /// Wann der Mod die Datei zuletzt geändert hat
    pub fn changed_at(&self, path: &GamePath) -> Option<SystemTime> {
        fs::metadata(self.overlay_path(path.outer())?)
            .ok()?
            .modified()
            .ok()
    }

    fn load(&self, outer: &str, original: bool) -> Result<Vec<u8>> {
        let own = self
            .overlay_path(outer)
            .filter(|p| !original && p.is_file());
        let path = own.unwrap_or_else(|| self.dump.join(outer));
        fs::read(&path).map_err(|e| format!("{} cannot be read: {e}", path.display()))
    }

    pub fn read(&self, path: &GamePath) -> Result<Vec<u8>> {
        self.read_from(path, false)
    }

    pub fn read_original(&self, path: &GamePath) -> Result<Vec<u8>> {
        self.read_from(path, true)
    }

    /// Packt alles aus, bis nur noch die Datei selbst übrig ist.
    fn read_from(&self, path: &GamePath, original: bool) -> Result<Vec<u8>> {
        if !path.is_safe() {
            return Err(format!("Invalid path: {path}"));
        }
        let mut parts = path.0.split("//");
        let mut data = self.unpack(self.load(parts.next().unwrap_or_default(), original)?)?;
        for part in parts {
            let sarc = Sarc::parse(&data).map_err(|e| e.to_string())?;
            let file = sarc.files.into_iter().find(|f| f.name == part);
            let file = file.ok_or_else(|| format!("{part} is not in the archive"))?;
            data = self.unpack(file.data)?;
        }
        Ok(data)
    }

    fn unpack(&self, data: Vec<u8>) -> Result<Vec<u8>> {
        if zs::is_compressed(&data) {
            return self
                .dictionaries
                .decompress(&data)
                .map_err(|e| e.to_string());
        }
        Ok(data)
    }

    pub fn write(&self, path: &GamePath, data: Vec<u8>) -> Result<()> {
        self.change(path, Some(data))
    }

    /// Löscht eine Datei aus einem Archiv. Ganze Spieldateien kann ein Mod nur ersetzen, nicht löschen.
    pub fn remove(&self, path: &GamePath) -> Result<()> {
        if !path.0.contains("//") {
            return Err("Only files in archives can be deleted.".into());
        }
        self.change(path, None)
    }

    fn change(&self, path: &GamePath, data: Option<Vec<u8>>) -> Result<()> {
        let Some(target) = self.overlay_path(path.outer()) else {
            return Err("Open a mod first to save. The dump is never changed.".into());
        };
        if !path.is_safe() {
            return Err(format!("Invalid path: {path}"));
        }
        let parts: Vec<&str> = path.0.split("//").collect();
        let old = self.load(parts[0], false).ok();
        let packed = self.replace(old, parts[0], &parts[1..], data)?;
        let parent = target.parent().unwrap_or(&target);
        fs::create_dir_all(parent)
            .and_then(|()| write_atomic(&target, &packed))
            .map_err(|e| format!("{} cannot be written: {e}", target.display()))
    }

    fn replace(
        &self,
        old: Option<Vec<u8>>,
        name: &str,
        inner: &[&str],
        data: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let error = |e: formats::Error| e.to_string();
        let id = match &old {
            Some(old) if zs::is_compressed(old) => Some(zs::dictionary_id(old).map_err(error)?),
            Some(_) => None,
            None if name.ends_with(".zs") => Some(default_dictionary(name)),
            None => None,
        };
        let raw = match inner.split_first() {
            None => data.unwrap_or_default(),
            Some((part, rest)) => {
                let old = old.ok_or_else(|| format!("{name} does not exist"))?;
                let mut sarc = Sarc::parse(&self.unpack(old)?).map_err(error)?;
                if rest.is_empty() && data.is_none() {
                    if !sarc.remove(part) {
                        return Err(format!("{part} is not in the archive"));
                    }
                } else {
                    let old = sarc.get(part).map(|f| f.data.clone());
                    let new = self.replace(old, part, rest, data)?;
                    sarc.set(part, new);
                }
                sarc.write().map_err(error)?
            }
        };
        match id {
            Some(id) => self.dictionaries.compress(&raw, id).map_err(error),
            None => Ok(raw),
        }
    }

    /// Kopiert eine Datei unter neuem Namen in den Mod, gepackt wird sie wie vorher.
    pub fn copy(&self, from: &GamePath, to: &GamePath) -> Result<()> {
        if self.read(to).is_ok() {
            return Err(format!("{to} already exists."));
        }
        self.write(to, self.read(from)?)
    }

    /// Holt das Original zurück. In einem Archiv gilt das nur für diese eine Datei.
    pub fn reset(&self, path: &GamePath) -> Result<()> {
        let own = self.overlay_path(path.outer());
        let Some(own) = own.filter(|p| path.is_safe() && p.is_file()) else {
            return Err("This file is not changed.".into());
        };
        if path.0.contains("//") {
            match self.read_original(path) {
                Ok(data) => self.write(path, data)?,
                Err(_) => self.remove(path)?,
            }
            let outer = GamePath(path.outer().to_owned());
            let same = self
                .read_original(&outer)
                .is_ok_and(|old| self.read(&outer).is_ok_and(|new| same_archive(&old, &new)));
            if !same {
                return Ok(());
            }
        } else if !self.dump.join(path.outer()).is_file() {
            return Err("This file is not in the game, it only belongs to the mod.".into());
        }
        fs::remove_file(own).map_err(|e| e.to_string())
    }

    /// Löscht eine Datei, die es nur im Mod gibt.
    pub fn delete_own(&self, path: &GamePath) -> Result<()> {
        match self.overlay_path(path.outer()) {
            Some(own) if path.is_safe() && !self.dump.join(path.outer()).exists() => {
                fs::remove_file(own).map_err(|e| e.to_string())
            }
            _ => Err("This file belongs to the game.".into()),
        }
    }

    pub fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let mut found: BTreeMap<String, (bool, bool)> = BTreeMap::new();
        let mut roots = vec![(self.dump.join(folder), false)];
        roots.extend(self.overlay_path(folder).map(|p| (p, true)));
        for (dir, modified) in roots {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                let name = entry.file_name().to_string_lossy().into_owned();
                let slot = found.entry(name).or_default();
                *slot = (is_dir, slot.1 || modified);
            }
        }
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut out: Vec<Entry> = found
            .into_iter()
            .map(|(name, (is_container, modified))| Entry {
                path: GamePath(format!("{prefix}{name}")),
                is_container,
                modified,
            })
            .collect();
        out.sort_by_key(|e| !e.is_container);
        Ok(out)
    }

    pub fn list_archive(&self, path: &GamePath) -> Result<Vec<GamePath>> {
        let sarc = Sarc::parse(&self.read(path)?).map_err(|e| e.to_string())?;
        let mut names: Vec<_> = sarc.files.iter().map(|f| path.join(&f.name)).collect();
        names.sort();
        Ok(names)
    }

    /// Macht Modelle heil, an denen das Spiel wegen einer alten Version von hier abstürzt.
    pub fn repair_models(&self) -> Result<Vec<GamePath>> {
        let Some(overlay) = &self.overlay else {
            return Ok(Vec::new());
        };
        let mut done = Vec::new();
        for name in index(overlay).map_err(|e| e.to_string())? {
            if !name.ends_with(".mc") {
                continue;
            }
            let path = GamePath(name);
            if let Some(new) = formats::mcpk::repair(&self.read(&path)?) {
                self.write(&path, new)?;
                done.push(path);
            }
        }
        Ok(done)
    }

    /// Trägt größere Dateien in die Größentabelle vom Mod ein. Kleiner mach ich da nie was:
    /// zu groß frisst nur bisschen Speicher, bei zu klein stürzt das Spiel ab.
    pub fn update_sizes(&self) -> Result<Vec<String>> {
        let Some(overlay) = &self.overlay else {
            return Ok(Vec::new());
        };
        let folder = "System/Resource";
        let table = fs::read_dir(self.dump.join(folder))
            .map_err(|e| format!("The size table is missing in the dump: {e}"))?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| n.ends_with(".rsizetable.zs"))
            .ok_or("The size table is missing in the dump")?;
        let table = GamePath(format!("{folder}/{table}"));
        let parse = |data: Vec<u8>| Restbl::parse(&data).map_err(|e| e.to_string());
        let mut restbl = parse(self.read(&table)?)?;
        // immer vom original aus rechnen, sonst wächst der eintrag bei jedem bauen weiter
        let original = parse(self.read_original(&table)?)?;
        let mut changed = Vec::new();
        for name in index(overlay).map_err(|e| e.to_string())? {
            if name == table.0 || name.ends_with(".rsizetable.zs") {
                continue;
            }
            // beim gelände zählt die gepackte größe, und der name steht mit .zs drin
            if name.ends_with(".ta.zs") {
                let size = fs::metadata(overlay.join(&name)).map_err(|e| e.to_string())?;
                let needed = u32::try_from(size.len().next_multiple_of(32) + 256);
                let needed = needed.map_err(|_| format!("{name} is too big"))?;
                let current = restbl.get(&name).unwrap_or(0);
                if needed > current {
                    restbl.set(&name, needed);
                    changed.push(format!("{name}: {current} → {needed} bytes"));
                }
                continue;
            }
            let path = GamePath(name);
            let new = self.read(&path)?;
            let old = self.read_original(&path).ok();
            self.compare_sizes(
                path.0.as_str(),
                &new,
                old.as_deref(),
                (&original, &mut restbl),
                &mut changed,
            );
        }
        if !changed.is_empty() {
            self.write(&table, restbl.write().map_err(|e| e.to_string())?)?;
        }
        Ok(changed)
    }

    fn compare_sizes(
        &self,
        name: &str,
        new: &[u8],
        old: Option<&[u8]>,
        (original, restbl): (&Restbl, &mut Restbl),
        changed: &mut Vec<String>,
    ) {
        if old == Some(new) {
            return;
        }
        let key = size_key(name);
        let entry = original.get(key);
        let grown = weight(new).saturating_sub(old.map_or(0, weight));
        // genaue größe kennt nur das spiel, also zuwachs mal 4 plus luft
        let needed = match entry {
            Some(size) if old.is_some() && grown == 0 => size as usize,
            Some(size) if old.is_some() => size as usize + grown * 4 + 0x400,
            _ => weight(new) * 4 + 0x2000,
        };
        let needed = u32::try_from(needed.next_multiple_of(8)).unwrap_or(u32::MAX);
        let current = restbl.get(key);
        if current.map_or(old.is_none(), |size| needed > size) {
            restbl.set(key, needed);
            changed.push(format!("{key}: {} → {needed} bytes", current.unwrap_or(0)));
        }
        let Ok(sarc) = Sarc::parse(new) else { return };
        let before = old.and_then(|o| Sarc::parse(o).ok());
        for file in &sarc.files {
            let old = before
                .as_ref()
                .and_then(|s| s.get(&file.name))
                .and_then(|f| self.unpack(f.data.clone()).ok());
            if let Ok(new) = self.unpack(file.data.clone()) {
                self.compare_sizes(
                    &file.name,
                    &new,
                    old.as_deref(),
                    (original, restbl),
                    changed,
                );
            }
        }
    }
}

/// So heißt sie in der Größentabelle, da fehlt das `.zs` und so
pub fn size_key(name: &str) -> &str {
    let name = name.strip_suffix(".zs").unwrap_or(name);
    name.strip_suffix(".mc").unwrap_or(name)
}

fn weight(data: &[u8]) -> usize {
    if formats::mcpk::is_mcpk(data) {
        return formats::mcpk::buffer_size(data).unwrap_or(data.len());
    }
    data.len()
}

/// Gleicher Inhalt, auch wenn die Dateien anders angeordnet sind
fn same_archive(old: &[u8], new: &[u8]) -> bool {
    let (Ok(old), Ok(new)) = (Sarc::parse(old), Sarc::parse(new)) else {
        return old == new;
    };
    let has = |f: &formats::sarc::File| new.get(&f.name).is_some_and(|n| n.data == f.data);
    old.files.len() == new.files.len() && old.files.iter().all(has)
}

pub fn is_archive(name: &str) -> bool {
    let name = name.strip_suffix(".zs").unwrap_or(name);
    [
        ".pack", ".sarc", ".blarc", ".genvb", ".bkres", ".bfarc", ".ta",
    ]
    .iter()
    .any(|e| name.ends_with(e))
}

fn default_dictionary(name: &str) -> u32 {
    if name.ends_with(".pack.zs") {
        3
    } else if name.ends_with(".bcett.byml.zs") {
        2
    } else {
        1
    }
}

/// Alle Dateien unter einem Ordner, relativ und mit `/`
pub fn index(root: &Path) -> io::Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                walk(&entry.path(), &format!("{name}/"), out)?;
            } else {
                out.push(name);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, "", &mut out)?;
    }
    out.sort_unstable();
    Ok(out)
}
