use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    /// Module wie `subsdk9`
    pub modules: Vec<String>,
    pub files: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collision {
    pub file: String,
    pub mods: Vec<String>,
}

/// Alle Mods von einem Emulator und alles, wo sich mehrere davon in die Quere kommen
pub fn scan(folder: &Path) -> (Vec<Installed>, Vec<Collision>) {
    let mut mods = Vec::new();
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut folders: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    folders.sort_by_key(fs::DirEntry::file_name);
    for entry in folders {
        let name = entry.file_name().to_string_lossy().into_owned();
        let files = project::index(&entry.path()).unwrap_or_default();
        let files: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();
        for file in &files {
            // main.npdm bringt jeder code-mod mit, das beißt sich nicht mehr als das subsdk selbst
            if (file.starts_with("romfs/") || file.starts_with("exefs/"))
                && file != "exefs/main.npdm"
            {
                owners.entry(file.clone()).or_default().push(name.clone());
            }
        }
        let modules = files.iter().filter_map(|f| f.strip_prefix("exefs/"));
        mods.push(Installed {
            name,
            modules: modules
                .filter(|m| *m != "main.npdm")
                .map(str::to_owned)
                .collect(),
            files: files.len(),
        });
    }
    let collisions = owners.into_iter().filter(|(_, mods)| mods.len() > 1);
    let mut collisions: Vec<_> = collisions
        .map(|(file, mods)| Collision { file, mods })
        .collect();
    collisions.sort_by_key(|c| !c.file.starts_with("exefs/"));
    (mods, collisions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shared_files_collide() {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "A/exefs/subsdk9",
            "A/exefs/main.npdm",
            "A/romfs/x.zs",
            "B/exefs/subsdk9",
            "B/exefs/main.npdm",
            "B/romfs/y.zs",
        ] {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let (mods, collisions) = scan(dir.path());
        assert_eq!(mods.len(), 2);
        assert_eq!(collisions.len(), 1);
        assert_eq!(collisions[0].file, "exefs/subsdk9");
        assert_eq!(collisions[0].mods, ["A", "B"]);
    }
}
