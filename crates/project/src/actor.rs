//! Neue Actors: ein vorhandener wird kopiert und überall eingetragen, wo das Spiel nachschaut.
use std::collections::{BTreeMap, BTreeSet};

use formats::{
    byml::{Byml, Node},
    gamedata,
    msbt::Msbt,
    sarc::Sarc,
    tags::{Tags, actor_path},
};

use crate::{GamePath, Workspace};

type Result<T> = std::result::Result<T, String>;

const TABLES: [&str; 5] = [
    "ActorInfo",
    "GameActorInfo",
    "PouchActorInfo",
    "AttachmentActorInfo",
    "EnhancementMaterialInfo",
];

/// Werte, die ein eigener Actor auch wirklich für sich allein haben soll
const OWN_VALUES: [&str; 9] = [
    "Actor/",
    "Life/",
    "Drop/",
    "GameParameter/",
    "GameBalance/AttackParam/",
    "Component/LifeParam/",
    "Component/DropParam/",
    "Component/WeaponParam/",
    "Component/ArmorParam/",
];

#[derive(Clone, Debug, Default)]
pub struct NewActor {
    pub from: String,
    pub name: String,
    /// Name und Beschreibung in allen Sprachen, leer heißt: genau wie beim Vorbild
    pub title: String,
    pub caption: String,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn replace_strings(node: &mut Node, change: &impl Fn(&str) -> Option<String>) -> bool {
    match node {
        Node::String(s) => match change(s) {
            Some(new) => {
                *s = new;
                true
            }
            None => false,
        },
        Node::Array(items) => items
            .iter_mut()
            .fold(false, |c, n| replace_strings(n, change) | c),
        Node::Map(items) => items
            .iter_mut()
            .fold(false, |c, (_, n)| replace_strings(n, change) | c),
        Node::Hash32(items) => items
            .iter_mut()
            .fold(false, |c, (_, n)| replace_strings(n, change) | c),
        Node::Hash64(items) => items
            .iter_mut()
            .fold(false, |c, (_, n)| replace_strings(n, change) | c),
        _ => false,
    }
}

fn row_id(row: &Node) -> Option<&str> {
    row.get("__RowId")?.text()
}

/// `Life/LifeParameters/X.game__…` ohne die Endung, so passt es zu allen Schreibweisen
fn stem(name: &str) -> &str {
    name.strip_suffix(".bgyml").unwrap_or(name)
}

/// `?Life/X.bgyml` und `Work/Life/X.gyml` meinen beide dieselbe Datei
pub(crate) fn reference(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('?').or_else(|| s.strip_prefix("Work/"))?;
    inner
        .strip_suffix(".bgyml")
        .or_else(|| inner.strip_suffix(".gyml"))
}

fn references(node: &Node) -> BTreeSet<String> {
    let found = std::cell::RefCell::new(BTreeSet::new());
    replace_strings(&mut node.clone(), &|s| {
        found.borrow_mut().extend(reference(s).map(str::to_owned));
        None
    });
    found.into_inner()
}

/// Was nach dem Actor-Namen kommt, wenn die Datei nach ihm heißt
fn own_ending<'a>(name: &'a str, actor: &str) -> Option<&'a str> {
    let rest = name.rsplit('/').next()?.strip_prefix(actor)?;
    rest.starts_with(['.', '_']).then_some(rest)
}

/// Sprachdateien sind groß, nacheinander dauert das ewig.
pub(crate) fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let cores = std::thread::available_parallelism().map_or(4, usize::from);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..cores.min(8).min(items.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut own = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            return own;
                        };
                        own.push((i, work(item)));
                    }
                })
            })
            .collect();
        let done = threads.into_iter().map(std::thread::ScopedJoinHandle::join);
        done.collect::<std::thread::Result<Vec<_>>>()
    })
    .map_err(|_| "Something went wrong while working on several files.".to_owned())?
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

pub fn pack(actor: &str) -> GamePath {
    GamePath(format!("Pack/Actor/{actor}.pack.zs"))
}

pub fn check_actor_name(name: &str) -> Result<()> {
    let valid = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if name.is_empty() || name.len() > 60 || !valid {
        return Err("The name may only contain plain letters, digits and _.".into());
    }
    Ok(())
}

/// Das Bild im Archiv heißt wie der Actor, die Kopie braucht also auch dort ihren Namen.
fn rename_icon(data: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let textures = media::texture::Textures::open(data).ok()?;
    let names = textures.list.iter().enumerate().map(|(i, t)| {
        let rest = t.name.strip_prefix(from);
        let name = rest.map_or_else(|| t.name.clone(), |rest| format!("{to}{rest}"));
        (i, name)
    });
    textures.arrange(&names.collect::<Vec<_>>()).ok()
}

impl Workspace {
    pub fn actors(&self) -> Result<Vec<String>> {
        let entries = self.list("Pack/Actor")?;
        let names = entries.iter().filter_map(|e| {
            let name = e.path.name().strip_suffix(".pack.zs")?;
            Some(name.to_owned())
        });
        Ok(names.collect())
    }

    /// Sucht eine Datei wie `ActorInfo.Product.100.rstbl.byml.zs` ohne die Versionsnummer.
    pub fn table(&self, name: &str) -> Result<GamePath> {
        let start = format!("{name}.Product.");
        let entries = self.list("RSDB")?;
        let found = entries
            .into_iter()
            .find(|e| e.path.name().starts_with(&start));
        found
            .map(|e| e.path)
            .ok_or_else(|| format!("The table {name} is missing in the game files"))
    }

    pub fn read_byml(&self, path: &GamePath) -> Result<Byml> {
        Byml::parse(&self.read(path)?).map_err(|e| format!("{path}: {e}"))
    }

    pub fn write_byml(&self, path: &GamePath, byml: &Byml) -> Result<()> {
        self.write(path, byml.write().map_err(text)?)
    }

    /// Legt den Actor an und sagt, was alles passiert ist.
    pub fn create_actor(&self, new: &NewActor) -> Result<Vec<String>> {
        check_actor_name(&new.name)?;
        if self.overlay.is_none() {
            return Err("Open a mod first.".into());
        }
        let target = pack(&new.name);
        if self.read(&target).is_ok() {
            return Err(format!("{} already exists.", new.name));
        }
        let mut report = Vec::new();
        let (data, count) = self.copy_pack(new)?;
        let mut changes = vec![(target, data)];
        report.push(format!("Actor archive with {count} files of its own"));
        for table in TABLES {
            if let Some((path, byml)) = self.copy_row(table, new)? {
                changes.push((path, byml.write().map_err(text)?));
                report.push(format!("Entry in {table}"));
            }
        }
        let path = self.table("Tag")?;
        let byml = self.read_byml(&path)?;
        let mut tags = Tags::read(&byml).map_err(text)?;
        if let Some(own) = tags.entries.get(&actor_path(&new.from)).cloned() {
            report.push(format!("{} tags", own.len()));
            tags.entries.insert(actor_path(&new.name), own);
            changes.push((path, tags.write(&byml).write().map_err(text)?));
        }
        if let Some(path) = self
            .list("GameData")?
            .into_iter()
            .map(|e| e.path)
            .find(|p| {
                p.name().starts_with("GameDataList.Product.") && p.name().ends_with(".byml.zs")
            })
        {
            let mut byml = self.read_byml(&path)?;
            let count = gamedata::copy_actor(&mut byml, &new.from, &new.name).map_err(text)?;
            if count > 0 {
                report.push(format!("{count} values in the save data"));
                changes.push((path, byml.write().map_err(text)?));
            }
        }
        let files = self.list("Mals")?;
        let texts = in_parallel(&files, |entry| {
            let data = self.copy_texts(&entry.path, new)?;
            Ok(data.map(|data| (entry.path.clone(), data)))
        })?;
        let languages = texts.iter().flatten().count();
        changes.extend(texts.into_iter().flatten());
        if languages > 0 {
            report.push(format!("Name and description in {languages} languages"));
        }
        let icon = |name: &str| GamePath(format!("UI/Tex/Icon/{name}.bntx.zs"));
        for ending in ["", "_Attached"] {
            let from = icon(&format!("{}{ending}", new.from));
            if let Ok(data) = self.read(&from) {
                let data = rename_icon(&data, &new.from, &new.name).unwrap_or(data);
                changes.push((icon(&format!("{}{ending}", new.name)), data));
                report.push(format!("Icon {}{ending}", new.name));
            }
        }
        // erst schreiben, wenn wirklich alles geklappt hat
        in_parallel(&changes, |(path, data)| self.write(path, data.clone()))?;
        Ok(report)
    }

    fn copy_pack(&self, new: &NewActor) -> Result<(Vec<u8>, usize)> {
        let data = self
            .read(&pack(&new.from))
            .map_err(|_| format!("{} does not exist.", new.from))?;
        let mut sarc = Sarc::parse(&data).map_err(text)?;
        let main = format!("Actor/{}.engine__actor__ActorParam", new.from);
        let mut trees = BTreeMap::new();
        for file in &sarc.files {
            if file.name.ends_with(".bgyml") {
                let byml = Byml::parse(&file.data).map_err(|e| format!("{}: {e}", file.name))?;
                trees.insert(stem(&file.name).to_owned(), byml);
            }
        }
        if !trees.contains_key(&main) {
            return Err(format!(
                "{} cannot be copied, its archive is unusual.",
                new.from
            ));
        }
        let links: BTreeMap<&str, BTreeSet<String>> = trees
            .iter()
            .map(|(name, byml)| (name.as_str(), references(&byml.root)))
            .collect();

        // die eltern in Actor/ bleiben gemeinsam, alles andere darf eine eigene kopie werden
        let mut reached = BTreeSet::from([main.as_str()]);
        let mut open = vec![main.as_str()];
        while let Some(name) = open.pop() {
            for target in &links[name] {
                if let Some((target, _)) = links.get_key_value(target.as_str())
                    && !target.starts_with("Actor/")
                    && reached.insert(target)
                {
                    open.push(target);
                }
            }
        }
        let mut own: BTreeSet<&str> = links
            .keys()
            .copied()
            .filter(|n| {
                own_ending(n, &new.from).is_some()
                    || (reached.contains(n) && OWN_VALUES.iter().any(|v| n.starts_with(v)))
            })
            .collect();
        loop {
            let more: Vec<&str> = reached
                .iter()
                .copied()
                .filter(|n| !own.contains(n) && links[n].iter().any(|t| own.contains(t.as_str())))
                .collect();
            if more.is_empty() {
                break;
            }
            own.extend(more);
        }
        let renamed: BTreeMap<String, String> = own
            .iter()
            .map(|name| {
                let (folder, base) = name.rsplit_once('/').unwrap_or(("", name));
                let to = match own_ending(name, &new.from) {
                    Some(ending) => format!("{folder}/{}{ending}", new.name),
                    None => format!("{folder}/{}_{base}", new.name),
                };
                ((*name).to_owned(), to)
            })
            .collect();
        let still_used: BTreeSet<&String> = links
            .iter()
            .filter(|(name, _)| !own.contains(*name))
            .flat_map(|(_, targets)| targets)
            .collect();
        for (from, to) in &renamed {
            let mut byml = trees[from].clone();
            replace_strings(&mut byml.root, &|s| {
                let plain = reference(s)?;
                let start = s.find(plain)?;
                let to = renamed.get(plain)?;
                Some(format!("{}{to}{}", &s[..start], &s[start + plain.len()..]))
            });
            if !still_used.contains(from) {
                sarc.remove(&format!("{from}.bgyml"));
            }
            sarc.set(&format!("{to}.bgyml"), byml.write().map_err(text)?);
        }
        Ok((sarc.write().map_err(text)?, renamed.len()))
    }

    fn copy_row(&self, table: &str, new: &NewActor) -> Result<Option<(GamePath, Byml)>> {
        let Ok(path) = self.table(table) else {
            return Ok(None);
        };
        let mut byml = self.read_byml(&path)?;
        let Node::Array(rows) = &mut byml.root else {
            return Err(format!("{path} is not a table"));
        };
        let own_path = |name: &str| actor_path(name).concat();
        let from = [new.from.clone(), own_path(&new.from)];
        let to = [new.name.clone(), own_path(&new.name)];
        let is_old = |row: &&Node| row_id(row).is_some_and(|id| from.iter().any(|f| f == id));
        let Some(mut row) = rows.iter().find(is_old).cloned() else {
            return Ok(None);
        };
        if let Node::Map(fields) = &mut row {
            for (name, value) in fields {
                if let Node::String(s) = value
                    && (name == "__RowId" || name == "ActorName")
                    && let Some(i) = from.iter().position(|f| f == s)
                {
                    s.clone_from(&to[i]);
                }
            }
        }
        let id = row_id(&row).unwrap_or_default().to_owned();
        let at = rows.partition_point(|r| row_id(r).unwrap_or_default() < id.as_str());
        if rows.get(at).and_then(row_id) == Some(&id) {
            return Err(format!("{} already exists in {table}.", new.name));
        }
        rows.insert(at, row);
        Ok(Some((path, byml)))
    }

    fn copy_texts(&self, path: &GamePath, new: &NewActor) -> Result<Option<Vec<u8>>> {
        let mut sarc = Sarc::parse(&self.read(path)?).map_err(text)?;
        let mut changed = false;
        for file in &mut sarc.files {
            if !file.name.starts_with("ActorMsg/") {
                continue;
            }
            let mut msbt = Msbt::parse(&file.data).map_err(text)?;
            let mut own = false;
            for (ending, wish) in [("_Name", &new.title), ("_Caption", &new.caption)] {
                let label = format!("{}{ending}", new.from);
                let Some(like) = msbt.messages.iter().position(|m| m.label == label) else {
                    continue;
                };
                let words = if wish.is_empty() {
                    msbt.messages[like].text.clone()
                } else {
                    wish.clone()
                };
                msbt.add(&format!("{}{ending}", new.name), &words, Some(like))
                    .map_err(text)?;
                own = true;
            }
            if own {
                file.data = msbt.write().map_err(text)?;
                changed = true;
            }
        }
        if !changed {
            return Ok(None);
        }
        sarc.write().map(Some).map_err(text)
    }
}
