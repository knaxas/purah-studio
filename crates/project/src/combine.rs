//! Fremde Mods reinholen, Mods zusammenwerfen und auf andere Spielversionen bringen
use std::{
    fs,
    path::{Path, PathBuf},
};

use formats::merge::merge;

use crate::{GamePath, Workspace, actor::in_parallel, index};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub changed: Vec<String>,
    /// Dateien, die nur mitgeschleppt wurden und die der Mod gar nicht braucht
    pub unneeded: Vec<String>,
    pub conflicts: Vec<String>,
    pub errors: Vec<String>,
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (title, items) in [
            ("Could not be read", &self.errors),
            (
                "Changed by both, the imported value was used",
                &self.conflicts,
            ),
            ("Taken over", &self.changed),
            ("Left out, identical to the game", &self.unneeded),
        ] {
            if !items.is_empty() {
                out += &format!("{title} ({}):\n  {}\n\n", items.len(), items.join("\n  "));
            }
        }
        if out.is_empty() {
            out.push_str("There was nothing to take over.\n");
        }
        out
    }
}

/// Findet den romfs-Ordner in einem fertigen Mod, egal wie tief er steckt.
pub fn find_romfs(folder: &Path) -> Option<PathBuf> {
    let mut open = vec![(folder.to_owned(), 0)];
    while let Some((dir, depth)) = open.pop() {
        if dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("romfs"))
        {
            return Some(dir);
        }
        if depth < 4 {
            let inner = fs::read_dir(&dir).into_iter().flatten().flatten();
            let folders = inner.filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
            open.extend(folders.map(|e| (e.path(), depth + 1)));
        }
    }
    let known = ["Pack", "Mals", "RSDB", "Model", "Bancs", "System"];
    known
        .iter()
        .any(|n| folder.join(n).is_dir())
        .then(|| folder.to_owned())
}

/// `X.Product.100.y` und `X.Product.121.y` sind dieselbe Datei in zwei Spielversionen.
fn without_version(name: &str) -> String {
    match name.split_once(".Product.") {
        Some((start, rest)) => {
            let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{start}.Product.{rest}")
        }
        None => name.to_owned(),
    }
}

impl Workspace {
    /// Führt alles aus `romfs` in den offenen Mod ein. `base` ist das Spiel, für das der andere
    /// Mod gemacht wurde.
    pub fn take_over(&self, romfs: &Path, base: &Workspace) -> Result<Report> {
        if self.overlay.is_none() {
            return Err("Open a mod first.".into());
        }
        let theirs = Workspace {
            dump: base.dump.clone(),
            overlay: Some(romfs.to_owned()),
            dictionaries: base.dictionaries.clone(),
        };
        let names = index(romfs).map_err(|e| format!("{}: {e}", romfs.display()))?;
        let own: Vec<String> = index(&self.dump)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|n| n.contains(".Product."))
            .collect();
        // die größentabelle rechnet das bauen selbst neu aus
        let names: Vec<String> = names
            .into_iter()
            .filter(|n| !n.contains(".rsizetable"))
            .collect();
        let parts = in_parallel(&names, |name| {
            let mut part = Report::default();
            let target = if self.dump.join(name).is_file() {
                name.clone()
            } else {
                let plain = without_version(name);
                let same = own.iter().find(|n| without_version(n) == plain);
                same.unwrap_or(name).clone()
            };
            if let Err(e) = self.take_file(&theirs, base, name, &target, &mut part) {
                part.errors.push(format!("{name}: {e}"));
            }
            Ok(part)
        })?;
        let mut report = Report::default();
        for part in parts {
            report.changed.extend(part.changed);
            report.unneeded.extend(part.unneeded);
            report.conflicts.extend(part.conflicts);
            report.errors.extend(part.errors);
        }
        Ok(report)
    }

    fn take_file(
        &self,
        theirs: &Workspace,
        base: &Workspace,
        name: &str,
        target: &str,
        report: &mut Report,
    ) -> Result<()> {
        let (from, to) = (GamePath(name.to_owned()), GamePath(target.to_owned()));
        let new = theirs.read(&from)?;
        let old = base.read_original(&from).ok();
        if old.as_ref() == Some(&new) {
            report.unneeded.push(target.to_owned());
            return Ok(());
        }
        let merged = match self.read(&to) {
            Ok(own) => merge(target, old.as_deref(), &own, &new, &mut report.conflicts),
            Err(_) => new,
        };
        if self.read(&to).ok().as_ref() != Some(&merged) {
            self.write(&to, merged)?;
            report.changed.push(target.to_owned());
        }
        Ok(())
    }

    /// Wirft Dateien aus dem Mod, die genau wie im Spiel sind.
    pub fn drop_unchanged(&self) -> Result<Vec<String>> {
        let Some(overlay) = &self.overlay else {
            return Err("Open a mod first.".into());
        };
        let names = index(overlay).map_err(|e| e.to_string())?;
        let same = in_parallel(&names, |name| {
            let path = GamePath(name.clone());
            let new = self.read(&path);
            Ok(new.is_ok() && new.ok() == self.read_original(&path).ok())
        })?;
        let same = names.into_iter().zip(same).filter(|(_, s)| *s);
        let same: Vec<String> = same.map(|(n, _)| n).collect();
        for name in &same {
            fs::remove_file(overlay.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(same)
    }
}
