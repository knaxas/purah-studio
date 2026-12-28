//! Schaut, ob ein Mod Fehler hat, findet Namen überall und ändert viele Werte auf einmal.
use std::{
    collections::{BTreeMap, BTreeSet},
    str::FromStr,
    sync::atomic::{AtomicUsize, Ordering},
};

use formats::{
    byml::{Byml, Node},
    edit::Codec,
    sarc::Sarc,
};

use crate::{
    GamePath, Workspace,
    actor::{in_parallel, reference, replace_strings},
    index, is_archive,
};

type Result<T> = std::result::Result<T, String>;

/// Bilder, Töne, Gelände und so. Da steht nie Text drin, aber es ist das meiste vom Spiel.
const NO_TEXT: [&str; 11] = [
    ".txtg",
    ".bwav",
    ".bars.zs",
    ".mc",
    ".ta.zs",
    ".bkres.zs",
    ".vsts.zs",
    ".chunk",
    ".quad",
    ".crbin",
    ".webm",
];

/// Was mit dem alten Wert passiert
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Set(String),
    Add(f64),
    Multiply(f64),
}

impl FromStr for Change {
    type Err = String;

    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim();
        let number = |t: &str| {
            let value: Result<f64> = t
                .trim()
                .parse()
                .map_err(|_| format!("“{t}” is not a number"));
            value.and_then(|v| match v.is_finite() {
                true => Ok(v),
                false => Err(format!("“{t}” is not a number")),
            })
        };
        Ok(match s.split_at_checked(1) {
            Some(("*", rest)) => Self::Multiply(number(rest)?),
            Some(("/", rest)) => match number(rest)? {
                0.0 => return Err("Dividing by 0 does not work".into()),
                value => Self::Multiply(1.0 / value),
            },
            Some(("+", rest)) => Self::Add(number(rest)?),
            Some(("-", rest)) => Self::Add(-number(rest)?),
            Some(("=", rest)) => Self::Set(rest.trim().to_owned()),
            _ => Self::Set(s.to_owned()),
        })
    }
}

impl Change {
    fn number(&self, old: f64) -> Result<f64> {
        match self {
            Self::Set(s) => s.parse().map_err(|_| format!("“{s}” is not a number")),
            Self::Add(v) => Ok(old + v),
            Self::Multiply(v) => Ok(old * v),
        }
    }

    fn apply(&self, node: &Node) -> Result<Option<Node>> {
        let whole = |v: f64, min: f64, max: f64| {
            let v = v.round();
            match (min..=max).contains(&v) {
                true => Ok(v),
                false => Err(format!("{v} is too big or too small")),
            }
        };
        let (min, max) = (f64::from(i32::MIN), f64::from(i32::MAX));
        Ok(Some(match node {
            Node::S32(v) => Node::S32(whole(self.number(f64::from(*v))?, min, max)? as i32),
            Node::U32(v) => {
                let new = whole(self.number(f64::from(*v))?, 0.0, f64::from(u32::MAX))?;
                Node::U32(new as u32)
            }
            Node::F32(v) => {
                let new = self.number(f64::from(f32::from_bits(*v)))? as f32;
                Node::F32(new.to_bits())
            }
            Node::F64(v) => Node::F64(self.number(f64::from_bits(*v))?.to_bits()),
            Node::Bool(_) => match self {
                Self::Set(s) => Node::Bool(s.parse().map_err(|_| "true or false is expected")?),
                _ => return Ok(None),
            },
            Node::String(_) => match self {
                Self::Set(s) => Node::String(s.clone()),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }
}

fn change_values(
    node: &mut Node,
    name: &str,
    change: &Change,
    out: &mut Vec<String>,
) -> Result<()> {
    let mut each = |key: Option<&str>, value: &mut Node| -> Result<()> {
        if key == Some(name)
            && let Some(new) = change.apply(value)?
        {
            if new != *value {
                let text = |n: &Node| Byml {
                    big: false,
                    version: 7,
                    root: n.clone(),
                };
                let (old, new_text) = (text(value).to_text(), text(&new).to_text());
                out.push(format!("{} → {}", old.trim(), new_text.trim()));
                *value = new;
            }
            return Ok(());
        }
        change_values(value, name, change, out)
    };
    match node {
        Node::Map(items) => items.iter_mut().try_for_each(|(k, v)| each(Some(k), v)),
        Node::Array(items) => items.iter_mut().try_for_each(|v| each(None, v)),
        Node::Hash32(items) => items.iter_mut().try_for_each(|(_, v)| each(None, v)),
        Node::Hash64(items) => items.iter_mut().try_for_each(|(_, v)| each(None, v)),
        _ => Ok(()),
    }
}

impl Workspace {
    /// Ändert einen Wert in allen Dateien mit `part` im Namen. Ohne `write` nur zum Gucken.
    pub fn change_all(
        &self,
        part: &str,
        name: &str,
        change: &Change,
        write: bool,
    ) -> Result<Vec<String>> {
        if part.len() < 3 {
            return Err("The file filter needs at least 3 characters.".into());
        }
        let mut names: BTreeSet<String> = index(&self.dump)
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        if let Some(overlay) = &self.overlay {
            names.extend(index(overlay).unwrap_or_default());
        }
        let (outer, inner) = part.split_once("//").unwrap_or((part, ""));
        let names: Vec<String> = names.into_iter().filter(|n| n.contains(outer)).collect();
        // erst alles ausrechnen, damit bei einem fehler nichts halb geändert ist
        let done = in_parallel(&names, |name_of_file| {
            let path = GamePath(name_of_file.clone());
            let fits = is_archive(name_of_file) || name_of_file.contains("byml");
            if !fits {
                return Ok(None);
            }
            let data = self.read(&path)?;
            let mut report = Vec::new();
            let new = change_file(&data, name_of_file, inner, name, change, &mut report)?;
            Ok(new.map(|new| (path, new, report)))
        })?;
        let done: Vec<_> = done.into_iter().flatten().collect();
        if write {
            in_parallel(&done, |(path, data, _)| self.write(path, data.clone()))?;
        }
        Ok(done.into_iter().flat_map(|(_, _, report)| report).collect())
    }

    /// Alle Stellen, an denen `name` vorkommt, zum Beispiel ein Actor.
    /// `progress` bekommt fertige Dateien, alle Dateien und Treffer, bei `false` wird abgebrochen.
    pub fn users_of(
        &self,
        name: &str,
        part: &str,
        progress: impl Fn(usize, usize, usize) -> bool + Sync,
    ) -> Result<Vec<String>> {
        if name.len() < 3 {
            return Err("The name needs at least 3 characters.".into());
        }
        let mut names: BTreeSet<String> = index(&self.dump)
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        // eigene actors gibts nur im mod
        if let Some(overlay) = self.overlay.as_ref().filter(|o| o.is_dir()) {
            names.extend(index(overlay).map_err(|e| e.to_string())?);
        }
        let wanted = |n: &String| n.contains(part) && !NO_TEXT.iter().any(|e| n.ends_with(e));
        let names: Vec<String> = names.into_iter().filter(wanted).collect();
        let (done, hits) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let found = in_parallel(&names, |file| {
            let ready = done.fetch_add(1, Ordering::Relaxed);
            if !progress(ready, names.len(), hits.load(Ordering::Relaxed)) {
                return Err("Cancelled".into());
            }
            let mut out = Vec::new();
            if let Ok(data) = self.read(&GamePath(file.clone())) {
                uses(&data, file, name, &mut out);
            }
            hits.fetch_add(out.len(), Ordering::Relaxed);
            Ok(out)
        })?;
        Ok(found.into_iter().flatten().collect())
    }

    /// Sucht Fehler, bei denen das Spiel abstürzen würde.
    pub fn check(&self) -> Result<Vec<String>> {
        let Some(overlay) = &self.overlay else {
            return Err("Open a mod first.".into());
        };
        let names = index(overlay).map_err(|e| e.to_string())?;
        let found = in_parallel(&names, |name| {
            let mut out = Vec::new();
            let path = GamePath(name.clone());
            match self.read(&path) {
                Ok(new) => {
                    let old = self.read_original(&path).ok();
                    if old.as_ref() == Some(&new) {
                        out.push(format!("{name}: identical to the game, can be removed"));
                    } else {
                        self.check_file(name, &new, old.as_deref(), &mut out);
                    }
                    if name.ends_with(".zs")
                        && std::fs::read(overlay.join(name))
                            .is_ok_and(|d| !formats::zs::is_compressed(&d))
                    {
                        out.push(format!(
                            "{name}: must be compressed, the game cannot read it"
                        ));
                    }
                }
                Err(e) => out.push(format!("{name}: {e}")),
            }
            Ok(out)
        })?;
        let mut found: Vec<String> = found.into_iter().flatten().collect();
        self.check_actors(&names, &mut found)?;
        Ok(found)
    }

    fn check_file(&self, name: &str, new: &[u8], old: Option<&[u8]>, out: &mut Vec<String>) {
        if new.is_empty() {
            out.push(format!("{name}: is empty"));
            return;
        }
        if old.is_some_and(|old| old.len() >= 4 && !same_kind(old, new)) {
            out.push(format!(
                "{name}: is a different kind of file than in the game"
            ));
            return;
        }
        if let Some(Err(e)) = Codec::open(new) {
            out.push(format!("{name}: {e}"));
        }
        if !new.starts_with(b"SARC") {
            return;
        }
        let Ok(new) = Sarc::parse(new) else { return };
        let old = old.and_then(|o| Sarc::parse(o).ok());
        for file in &new.files {
            let before = old.as_ref().and_then(|o| o.get(&file.name));
            if before.is_none_or(|b| b.data != file.data) {
                let inner = format!("{name}//{}", file.name);
                self.check_file(&inner, &file.data, before.map(|b| b.data.as_slice()), out);
            }
        }
        if !name.starts_with("Pack/Actor/") {
            return;
        }
        let missing_in = |sarc: &Sarc| -> BTreeMap<String, String> {
            let mut missing = BTreeMap::new();
            for file in sarc.files.iter().filter(|f| f.name.ends_with(".bgyml")) {
                let Ok(mut byml) = Byml::parse(&file.data) else {
                    continue;
                };
                let seen = std::cell::RefCell::new(Vec::new());
                replace_strings(&mut byml.root, &|s| {
                    seen.borrow_mut().extend(reference(s).map(str::to_owned));
                    None
                });
                for target in seen.into_inner() {
                    if sarc.get(&format!("{target}.bgyml")).is_none() {
                        missing.insert(target, file.name.clone());
                    }
                }
            }
            missing
        };
        // auch im original fehlt manches, bei neuen actors zählen deshalb nur ihre eigenen dateien
        let known = old.as_ref().map(missing_in);
        let actor = GamePath(name.to_owned());
        let actor = actor.name().trim_end_matches(".pack.zs").to_owned();
        for (target, from) in missing_in(&new) {
            let suspicious = match &known {
                Some(known) => !known.contains_key(&target),
                None => target.contains(&actor),
            };
            if suspicious && !self.is_shared(&target) {
                out.push(format!("{name}: {from} needs {target}, which is missing"));
            }
        }
    }

    /// Gemeinsame Dateien, die das Spiel immer geladen hat
    fn is_shared(&self, target: &str) -> bool {
        let bootup = GamePath(format!("Pack/Bootup.Nin_NX_NVN.pack.zs//{target}.bgyml"));
        self.read(&bootup).is_ok() || self.dump.join(format!("{target}.bgyml")).is_file()
    }

    fn check_actors(&self, names: &[String], out: &mut Vec<String>) -> Result<()> {
        let new: Vec<&str> = names
            .iter()
            .filter(|n| !self.dump.join(n).is_file())
            .filter_map(|n| n.strip_prefix("Pack/Actor/")?.strip_suffix(".pack.zs"))
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let info = self.read_byml(&self.table("ActorInfo")?)?;
        let Node::Array(rows) = &info.root else {
            return Ok(());
        };
        let known: BTreeSet<&str> = rows
            .iter()
            .filter_map(|r| r.get("__RowId")?.text())
            .collect();
        for name in new.into_iter().filter(|n| !known.contains(n)) {
            out.push(format!(
                "{name}: the actor has no entry in ActorInfo, the game cannot create it"
            ));
        }
        Ok(())
    }
}

fn same_kind(old: &[u8], new: &[u8]) -> bool {
    Byml::is_byml(old) && Byml::is_byml(new)
        || !old[..4].iter().all(|b| b.is_ascii_graphic())
        || new.get(..4) == Some(&old[..4])
}

fn change_file(
    data: &[u8],
    file: &str,
    inner: &str,
    name: &str,
    change: &Change,
    report: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let error = |e: formats::Error| format!("{file}: {e}");
    if data.starts_with(b"SARC") {
        let mut sarc = Sarc::parse(data).map_err(error)?;
        let mut changed = false;
        for own in sarc.files.iter_mut().filter(|f| f.name.contains(inner)) {
            let path = format!("{file}//{}", own.name);
            if let Some(new) = change_file(&own.data, &path, "", name, change, report)? {
                own.data = new;
                changed = true;
            }
        }
        return match changed {
            true => sarc.write().map(Some).map_err(error),
            false => Ok(None),
        };
    }
    if !Byml::is_byml(data) || !inner.is_empty() {
        return Ok(None);
    }
    let mut byml = Byml::parse(data).map_err(error)?;
    let mut own = Vec::new();
    change_values(&mut byml.root, name, change, &mut own).map_err(|e| format!("{file}: {e}"))?;
    if own.is_empty() {
        return Ok(None);
    }
    report.extend(own.into_iter().map(|line| format!("{file}: {name} {line}")));
    byml.write().map(Some).map_err(error)
}

fn uses(data: &[u8], file: &str, name: &str, out: &mut Vec<String>) {
    if data.starts_with(b"SARC") {
        let Ok(sarc) = Sarc::parse(data) else { return };
        for own in &sarc.files {
            uses(&own.data, &format!("{file}//{}", own.name), name, out);
        }
        return;
    }
    // die rohen bytes zuerst, das meiste kann man so sofort überspringen
    let whole = |text: &str| {
        text.match_indices(name).any(|(at, _)| {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word)
        })
    };
    if !data.windows(name.len()).any(|w| w == name.as_bytes()) {
        return;
    }
    if let Some(Ok((_, text))) = Codec::open(data) {
        for (i, line) in text.lines().enumerate().filter(|(_, l)| whole(l)) {
            out.push(format!("{file}:{}: {}", i + 1, line.trim()));
        }
    }
}
