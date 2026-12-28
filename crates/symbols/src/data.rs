use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::Version;

/// Welche Dateien es zu einer Version gibt
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    pub table: Option<PathBuf>,
    pub functions: Option<PathBuf>,
}

/// `121` → `1.2.1`
fn version_name(text: &str) -> Option<String> {
    let digits: Vec<&str> = text.split("").filter(|d| !d.is_empty()).collect();
    let valid = digits.len() == 3 && text.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| digits.join("."))
}

fn walk(folder: &Path, depth: usize, out: &mut BTreeMap<String, Files>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if depth > 0 && !name.starts_with('.') && !name.ends_with(".rep") {
                walk(&path, depth - 1, out);
            }
            continue;
        }
        if let Some(code) = name
            .strip_prefix("lotuskit_TOTK_")
            .and_then(|n| n.strip_suffix(".tsv"))
        {
            if let Some(version) = version_name(code) {
                out.entry(version).or_default().table = Some(path);
            }
        } else if name == "functions.tsv" || name == "functions.txt" {
            // die version steht nur im ordnernamen
            let folder = folder.file_name().unwrap_or_default().to_string_lossy();
            if let Some(version) = version_name(&folder) {
                let files = out.entry(version).or_default();
                if files.functions.is_none() || name == "functions.tsv" {
                    files.functions = Some(path);
                }
            }
        }
    }
}

/// Schaut erst in die Ordner, die man angibt, und dann in das, was der Editor selbst analysiert hat.
pub fn find_data(folders: &[PathBuf], own: &Path) -> BTreeMap<String, Files> {
    let mut out = BTreeMap::new();
    for folder in folders {
        walk(folder, 3, &mut out);
    }
    for entry in fs::read_dir(own).into_iter().flatten().flatten() {
        let functions = entry.path().join("code/functions.tsv");
        if functions.is_file() {
            let version = entry.file_name().to_string_lossy().into_owned();
            let files: &mut Files = out.entry(version).or_default();
            files.functions.get_or_insert(functions);
        }
    }
    out
}

/// Ein Name mit seinem Offset in jeder Version
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub offsets: Vec<Option<u32>>,
}

/// Sucht in allen Versionen, gleiche Namen kommen in eine Zeile
pub fn search_all(versions: &[Version], text: &str, limit: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut known = BTreeMap::new();
    for (i, version) in versions.iter().enumerate() {
        for (offset, name) in version.search(text.trim(), limit) {
            let at = *known.entry(name.to_owned()).or_insert_with(|| {
                rows.push(Row {
                    name: name.to_owned(),
                    offsets: vec![None; versions.len()],
                });
                rows.len() - 1
            });
            rows[at].offsets[i].get_or_insert(offset);
        }
    }
    rows.truncate(limit);
    // bei der suche nach nem offset fehlen die anderen versionen sonst
    for row in &mut rows {
        for (i, version) in versions.iter().enumerate() {
            row.offsets[i] = row.offsets[i].or_else(|| version.offset_of(&row.name));
        }
    }
    rows
}

/// Kennt eine andere Version den Offset als Symbol, die eigene aber nicht, ist er wohl falsch.
pub fn wrong_version<'a>(
    versions: &'a [Version],
    targets: &[String],
    offset: u32,
) -> Option<(&'a str, &'a str)> {
    let (own, other): (Vec<_>, Vec<_>) = versions.iter().partition(|v| targets.contains(&v.name));
    let known = |v: &&Version| {
        v.symbols.contains_key(&offset)
            || v.functions
                .binary_search_by_key(&offset, |f| f.offset)
                .is_ok()
    };
    if own.is_empty() || own.iter().any(known) {
        return None;
    }
    other
        .iter()
        .find_map(|v| Some((v.name.as_str(), v.symbols.get(&offset)?.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(name: &str, offset: u32) -> Version {
        Version {
            name: name.into(),
            symbols: [(offset, "Framework::procCalc_".to_owned())].into(),
            ..Default::default()
        }
    }

    #[test]
    fn versions_are_joined_and_checked() {
        let versions = [version("1.0.0", 0x9dcda4), version("1.2.1", 0x1234560)];
        let rows = search_all(&versions, "0x009dcda4", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].offsets, [Some(0x9dcda4), Some(0x1234560)]);
        let own = ["1.2.1".to_owned()];
        assert_eq!(wrong_version(&versions, &own, 0x9dcda4).unwrap().0, "1.0.0");
        assert_eq!(wrong_version(&versions, &own, 0x1234560), None);
        assert_eq!(wrong_version(&versions, &own, 0x5555550), None);
    }

    #[test]
    fn data_is_found_by_folder_name() {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "g/symbols/lotuskit_TOTK_121.tsv",
            "g/decomp/100/functions.tsv",
        ] {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let found = find_data(&[dir.path().into()], &dir.path().join("fehlt"));
        assert!(found["1.2.1"].table.is_some());
        assert!(found["1.0.0"].functions.is_some());
    }
}
