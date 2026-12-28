//! Was neue Objekte außer dem Eintrag auf der Karte noch brauchen: einen Platz in der Physik vom
//! Kartenstück und einen im Spielstand. Ohne Physik laufen Gegner nur auf der Stelle, und durch
//! Häuser läuft Link einfach durch.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use formats::{
    byml::{Byml, Node},
    gamedata,
    scene::{Part, Scene},
};
use model::math;

use crate::{
    GamePath, Workspace, create, index,
    map::{Vec3, number, vector},
};

type Result<T> = std::result::Result<T, String>;

/// Merker, der auch nach dem Blutmond bleibt
pub(crate) const CHEST: i32 = 80;

/// Lage auf der ganzen Karte, auch von Teilen in zusammengefassten Objekten
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: [f32; 4],
    pub scale: Vec3,
}

fn turn(q: [f32; 4], v: Vec3) -> Vec3 {
    math::direction(&math::compose([1.0; 3], q, [0.0; 3]), v)
}

fn back([x, y, z, w]: [f32; 4]) -> [f32; 4] {
    [-x, -y, -z, w]
}

pub(crate) fn both(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

impl Pose {
    pub fn of(actor: &Node) -> Self {
        Self {
            position: vector(actor.get("Translate")).unwrap_or_default(),
            rotation: math::from_euler(vector(actor.get("Rotate")).unwrap_or_default()),
            scale: vector(actor.get("Scale")).unwrap_or([1.0; 3]),
        }
    }

    /// Etwas, das von hier aus gezählt an `inner` steht
    pub fn with(&self, inner: &Self) -> Self {
        let sized = std::array::from_fn(|k| inner.position[k] * self.scale[k]);
        let moved = turn(self.rotation, sized);
        Self {
            position: std::array::from_fn(|k| self.position[k] + moved[k]),
            rotation: both(self.rotation, inner.rotation),
            scale: std::array::from_fn(|k| self.scale[k] * inner.scale[k]),
        }
    }

    /// Andersrum: wo etwas von hier aus gesehen steht
    pub fn from_here(&self, world: &Self) -> Self {
        let way = math::sub(world.position, self.position);
        let way = turn(back(self.rotation), way);
        Self {
            position: std::array::from_fn(|k| way[k] / self.scale[k]),
            rotation: both(back(self.rotation), world.rotation),
            scale: std::array::from_fn(|k| world.scale[k] / self.scale[k]),
        }
    }

    pub fn is_near(&self, other: &Self) -> bool {
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        let same: f32 = (0..4).map(|k| self.rotation[k] * other.rotation[k]).sum();
        near(&self.position, &other.position)
            && near(&self.scale, &other.scale)
            && same.abs() > 0.999_999
    }
}

/// Datei mit den Teilen, wenn es ein zusammengefasstes Objekt ist
pub fn merged(actor: &Node) -> Option<GamePath> {
    let path = actor.get("Dynamic")?.get("BancPath")?.text()?;
    Some(GamePath(format!("{path}.zs")))
}

#[derive(Clone)]
struct Placed {
    srt: u32,
    name: String,
    pose: Pose,
    is_part: bool,
}

type All = HashMap<u64, Placed>;

fn actors(byml: &Byml) -> &[Node] {
    match byml.root.get("Actors") {
        Some(Node::Array(actors)) => actors,
        _ => &[],
    }
}

fn placed(actor: &Node, parent: Option<&Pose>) -> Option<(u64, Placed)> {
    let own = Pose::of(actor);
    let one = Placed {
        srt: number(actor.get("SRTHash")).unwrap_or(0) as u32,
        name: actor.get("Gyaml").and_then(Node::text)?.to_owned(),
        pose: parent.map_or(own, |parent| parent.with(&own)),
        is_part: parent.is_some(),
    };
    Some((number(actor.get("Hash"))?, one))
}

/// Liest eine Kartendatei, wie sie jetzt ist oder wie sie im Spiel war.
type Read<'a> = &'a dyn Fn(&GamePath) -> Option<Byml>;

/// Alles aus einer Kartendatei. Bei zusammengefassten Objekten kommen die Teile nur dazu, wenn
/// `wanted` das will, sonst dauert es ewig.
fn everything(byml: &Byml, read: Read<'_>, wanted: &dyn Fn(u64, &GamePath) -> bool) -> All {
    let mut out = All::new();
    for actor in actors(byml) {
        let Some((hash, one)) = placed(actor, None) else {
            continue;
        };
        if let Some(path) = merged(actor).filter(|path| wanted(hash, path))
            && let Some(inner) = read(&path)
        {
            let parts = actors(&inner).iter();
            out.extend(parts.filter_map(|a| placed(a, Some(&one.pose))));
        }
        out.insert(hash, one);
    }
    out
}

/// Die Physikdatei für eine Stelle. Draußen gibt es pro Quadrat 16 davon, sonst nur eine.
pub(crate) fn physics(file: &GamePath, [x, _, z]: Vec3) -> Option<GamePath> {
    let name = file.0.strip_prefix("Banc/")?.split(".bcett").next()?;
    let name = name
        .strip_suffix("_Static")
        .or_else(|| name.strip_suffix("_Dynamic"))?;
    let mut name = name.to_owned();
    if let Some((field @ ("MainField" | "MinusField"), square)) = name.split_once('/')
        && let [column @ b'A'..=b'J', b'-', row @ b'1'..=b'8'] = square.as_bytes()
    {
        // was über den rand ragt, zählt zum letzten stück im eigenen quadrat
        let part = |at: f32, start: f32| ((at - start) / 250.0).floor().clamp(0.0, 3.0);
        let x = part(x, f32::from(column - b'A') * 1000.0 - 5000.0);
        let z = part(z, f32::from(row - b'1') * 1000.0 - 4000.0);
        name = format!("{field}/{field}_{square}_X{x}_Z{z}");
    }
    let name = format!("Phive/StaticCompoundBody/{name}.Nin_NX_NVN.bphsc.zs");
    Some(GamePath(name))
}

/// Irgendein Objekt im Spiel, von dem man die Kollision abschauen kann
#[derive(Clone)]
struct Donor {
    file: Arc<GamePath>,
    hash: u64,
    pose: Pose,
}

type Donors = HashMap<String, Vec<Donor>>;

const ENOUGH: usize = 6;

/// Lässt alle Kerne an der Liste arbeiten.
fn all_at_once<T: Sync, R: Send>(list: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = thread::available_parallelism().map_or(4, |n| n.get().min(16));
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(list.len()));
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut own = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(one) = list.get(i) else { break };
                    own.push((i, work(one)));
                }
                let mut done = done.lock().unwrap_or_else(|e| e.into_inner());
                done.extend(own);
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

fn read_first(workspace: &Workspace, path: &GamePath) -> Option<Byml> {
    Byml::parse(&workspace.read_original(path).ok()?).ok()
}

fn collect(found: Vec<Vec<(String, Donor)>>) -> Donors {
    let mut out = Donors::new();
    for (name, donor) in found.into_iter().flatten() {
        let list = out.entry(name).or_default();
        if list.len() < ENOUGH {
            list.push(donor);
        }
    }
    out
}

/// Vorbilder aus dem ganzen Spiel für einen Dump
struct Models {
    dump: PathBuf,
    /// Steht einzeln auf der Karte. Leere Liste heißt: gibt es, ist aber nichts Festes.
    single: Donors,
    /// Zusammengefasste Objekte: Datei mit den Teilen, Kartendatei und Lage
    groups: Vec<(GamePath, Arc<GamePath>, Pose)>,
    /// Gibt es nur als Teil. Das sind 76000 Dateien, darum erst wenn man es wirklich braucht.
    parts: OnceLock<Donors>,
}

impl Models {
    fn get(workspace: &Workspace) -> Arc<Self> {
        static KNOWN: Mutex<Option<Arc<Models>>> = Mutex::new(None);
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(models) = known.as_ref().filter(|m| m.dump == workspace.dump) {
            return models.clone();
        }
        let files = field_files(workspace, "Banc");
        let found = all_at_once(&files, |path| {
            let (mut single, mut loose, mut groups) = (Vec::new(), HashSet::new(), Vec::new());
            let byml = read_first(workspace, path);
            let file = Arc::new(path.clone());
            for actor in byml.as_ref().map_or(&[][..], actors) {
                let Some((hash, one)) = placed(actor, None) else {
                    continue;
                };
                let (pose, file) = (one.pose, file.clone());
                if let Some(inner) = merged(actor) {
                    groups.push((inner, file, pose));
                } else if is_fixed(actor) {
                    single.push((one.name, Donor { file, hash, pose }));
                } else {
                    loose.insert(one.name);
                }
            }
            (single, loose, groups)
        });
        let (mut fixed, mut loose, mut groups) = (Vec::new(), HashSet::new(), Vec::new());
        for (a, b, c) in found {
            fixed.push(a);
            loose.extend(b);
            groups.extend(c);
        }
        let mut single = collect(fixed);
        for name in loose {
            single.entry(name).or_default();
        }
        let models = Arc::new(Self {
            dump: workspace.dump.clone(),
            single,
            groups,
            parts: OnceLock::new(),
        });
        *known = Some(models.clone());
        models
    }

    fn find(&self, workspace: &Workspace, name: &str) -> &[Donor] {
        if let Some(list) = self.single.get(name) {
            return list;
        }
        // eigene sachen aus dem mod kennt das spiel sowieso nicht
        let pack = GamePath(format!("Pack/Actor/{name}.pack.zs"));
        if workspace.read_original(&pack).is_err() {
            return &[];
        }
        let parts = self.parts.get_or_init(|| self.parts(workspace));
        parts.get(name).map_or(&[], |list| list)
    }

    fn parts(&self, workspace: &Workspace) -> Donors {
        let head = format!("1\t{}\t{}", self.dump.display(), self.groups.len());
        let name = format!("{:08x}.tsv", gamedata::hash(&self.dump.to_string_lossy()));
        let path = crate::data_dir().join("parts").join(name);
        let old = std::fs::read_to_string(&path).ok();
        if let Some(rest) = old.as_ref().and_then(|t| t.strip_prefix(&head)) {
            let lines = rest.lines().skip(1);
            return collect(vec![lines.filter_map(Donor::from_line).collect()]);
        }
        let found = all_at_once(&self.groups, |(path, file, whole)| {
            let byml = read_first(workspace, path);
            let list = byml.as_ref().map_or(&[][..], actors).iter();
            let list = list.filter(|a| is_fixed(a));
            let list = list.filter_map(|a| placed(a, Some(whole)));
            let donor = |(hash, one): (u64, Placed)| {
                let (file, pose) = (file.clone(), one.pose);
                (!self.single.contains_key(&one.name))
                    .then_some((one.name, Donor { file, hash, pose }))
            };
            list.filter_map(donor).collect()
        });
        let found = collect(found);
        let mut text = head;
        for (name, donor) in found
            .iter()
            .flat_map(|(n, l)| l.iter().map(move |d| (n, d)))
        {
            text.push('\n');
            text.push_str(&donor.to_line(name));
        }
        // klappt das nicht, dauert es nächstes mal halt wieder
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
            let _ = std::fs::write(&path, text);
        }
        found
    }
}

impl Donor {
    fn to_line(&self, name: &str) -> String {
        let Pose {
            position: [x, y, z],
            rotation: [a, b, c, d],
            scale: [i, j, k],
        } = self.pose;
        let place = [x, y, z, a, b, c, d, i, j, k].map(|v| v.to_string());
        let place = place.join(" ");
        format!("{name}\t{}\t{}\t{place}", self.file, self.hash)
    }

    fn from_line(line: &str) -> Option<(String, Self)> {
        let mut cells = line.split('\t');
        let (name, file, hash) = (cells.next()?, cells.next()?, cells.next()?);
        let place: Vec<f32> = cells
            .next()?
            .split(' ')
            .filter_map(|v| v.parse().ok())
            .collect();
        let &[x, y, z, a, b, c, d, i, j, k] = &place[..] else {
            return None;
        };
        let donor = Self {
            file: Arc::new(GamePath(file.into())),
            hash: hash.parse().ok()?,
            pose: Pose {
                position: [x, y, z],
                rotation: [a, b, c, d],
                scale: [i, j, k],
            },
        };
        Some((name.to_owned(), donor))
    }
}

fn is_fixed(actor: &Node) -> bool {
    actor.get("Bakeable") == Some(&Node::Bool(true))
}

/// Sucht alle Vorbilder schon mal zusammen, damit das Speichern später nicht warten muss.
pub fn warm_up(workspace: &Workspace) {
    let models = Models::get(workspace);
    models.parts.get_or_init(|| models.parts(workspace));
}

/// Alle Kartendateien unter einem Ordner, ohne die zusammengefassten Objekte
fn field_files(workspace: &Workspace, folder: &str) -> Vec<GamePath> {
    let mut out = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in workspace.list(&folder).unwrap_or_default() {
            if entry.path.0.ends_with(".bcett.byml.zs") {
                out.push(entry.path);
            } else if entry.is_container && !entry.path.0.contains('.') && !is_merged(&entry.path) {
                folders.push(entry.path.0);
            }
        }
    }
    out.sort();
    out
}

pub fn is_merged(path: &GamePath) -> bool {
    path.0.contains("/Merged")
}

fn moved(parts: &[Part], from: &Pose, to: &Pose) -> Vec<Part> {
    let one = |part: &Part| {
        let own = Pose {
            position: part.position,
            rotation: part.rotation,
            scale: part.scale,
        };
        let new = to.with(&from.from_here(&own));
        part.at(new.rotation, new.position, new.scale)
    };
    parts.iter().map(one).collect()
}

/// Kollision vom ganzen Umbau. Jede Kachel wird nur einmal gelesen und geschrieben.
struct Tiles<'a> {
    workspace: &'a Workspace,
    original: HashMap<GamePath, Option<Scene>>,
    now: BTreeMap<GamePath, Option<(Scene, bool)>>,
}

impl Tiles<'_> {
    fn original(&mut self, path: &GamePath) -> Option<&Scene> {
        let read = || Scene::read(&self.workspace.read_original(path).ok()?).ok();
        let slot = self.original.entry(path.clone());
        slot.or_insert_with(read).as_ref()
    }

    fn now(&mut self, path: &GamePath) -> Result<Option<&mut (Scene, bool)>> {
        if !self.now.contains_key(path) {
            let scene = if self.workspace.exists(path) {
                let data = self.workspace.read(path)?;
                let scene = Scene::read(&data).map_err(|e| format!("{path}: {e}"))?;
                Some((scene, false))
            } else {
                None
            };
            self.now.insert(path.clone(), scene);
        }
        Ok(self.now.get_mut(path).and_then(Option::as_mut))
    }

    fn remove(&mut self, path: &GamePath, hash: u64) -> Result<()> {
        if let Some((scene, changed)) = self.now(path)?
            && scene.has(hash)
        {
            scene.remove(hash);
            *changed = true;
        }
        Ok(())
    }

    fn set(
        &mut self,
        path: &GamePath,
        hash: u64,
        srt: Option<u32>,
        parts: Vec<Part>,
    ) -> Result<()> {
        let Some((scene, changed)) = self.now(path)? else {
            return Ok(());
        };
        let old = scene.parts(hash);
        let same = old.len() == parts.len() && old.iter().zip(&parts).all(|(a, b)| a.is_near(b));
        if !scene.has(hash) || !same {
            scene.set(hash, srt, parts);
            *changed = true;
        }
        Ok(())
    }

    /// Formen von einem anderen Objekt der gleichen Sorte
    fn borrow(&mut self, name: &str, to: &Pose) -> Vec<Part> {
        let models = Models::get(self.workspace);
        for donor in models.find(self.workspace, name) {
            let Some(path) = physics(&donor.file, donor.pose.position) else {
                continue;
            };
            let parts = self
                .original(&path)
                .map_or(&[][..], |s| s.parts(donor.hash));
            if !parts.is_empty() {
                let parts = moved(parts, &donor.pose, to);
                return parts.into_iter().map(Part::alone).collect();
            }
        }
        Vec::new()
    }

    fn save(self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for (path, tile) in self.now {
            if let Some((scene, true)) = tile {
                let data = scene.write().map_err(|e| format!("{path}: {e}"))?;
                self.workspace.write(&path, data)?;
                out.push(format!("{path} (collision)"));
            }
        }
        Ok(out)
    }
}

/// Meldet alles an, was in diesen Kartendateien neu, verschoben oder weg ist. `last` ist, was vor
/// dem Speichern drin stand.
pub fn connect(
    workspace: &Workspace,
    files: &[GamePath],
    last: &HashMap<GamePath, Byml>,
) -> Result<Vec<String>> {
    // teile gehören zu dem objekt, das sie zusammenfasst, und das steht in einer anderen datei
    let parts: HashSet<&GamePath> = files.iter().filter(|f| is_merged(f)).collect();
    let mut all: BTreeSet<GamePath> = files.iter().filter(|f| !is_merged(f)).cloned().collect();
    let fields: BTreeSet<String> = parts
        .iter()
        .filter_map(|p| Some(p.0.split("/Merged").next()?.to_owned()))
        .collect();
    for field in fields {
        for path in field_files(workspace, &field) {
            let byml = workspace.read_byml(&path)?;
            let owns = |a: &Node| merged(a).is_some_and(|p| parts.contains(&p));
            if actors(&byml).iter().any(owns) {
                all.insert(path);
            }
        }
    }
    let now = |path: &GamePath| workspace.read_byml(path).ok();
    let before = |path: &GamePath| Byml::parse(&workspace.read_original(path).ok()?).ok();
    let earlier = |path: &GamePath| last.get(path).cloned().or_else(|| now(path));

    let mut tiles = Tiles {
        workspace,
        original: HashMap::new(),
        now: BTreeMap::new(),
    };
    let mut fresh = Vec::new();
    for file in &all {
        let current = workspace.read_byml(file)?;
        let first = before(file);
        let previous = earlier(file);
        // teile nur da, wo sich das ganze oder die teile selbst geändert haben
        let whole = |byml: Option<&Byml>| -> HashMap<u64, Pose> {
            let list = byml.map_or(&[][..], actors).iter();
            let list = list.filter(|a| merged(a).is_some());
            list.filter_map(|a| Some((number(a.get("Hash"))?, Pose::of(a))))
                .collect()
        };
        let states = [Some(&current), first.as_ref(), previous.as_ref()].map(whole);
        let wanted = |hash: u64, path: &GamePath| {
            let pose = |i: usize| states[i].get(&hash);
            parts.contains(path)
                || workspace.is_modified(path)
                || (1..3).any(|i| match (pose(0), pose(i)) {
                    (Some(a), Some(b)) => !a.is_near(b),
                    (a, b) => a.is_some() != b.is_some(),
                })
        };
        let current = everything(&current, &now, &wanted);
        let first = first.map(|b| everything(&b, &before, &wanted));
        let first = first.unwrap_or_default();
        let previous = previous.map(|b| everything(&b, &earlier, &wanted));
        let previous = previous.unwrap_or_default();

        let mut hashes: Vec<u64> = current.keys().chain(first.keys()).copied().collect();
        hashes.extend(previous.keys());
        hashes.sort_unstable();
        hashes.dedup();
        for hash in hashes {
            let (new, old) = (current.get(&hash), first.get(&hash));
            let last = previous.get(&hash);
            let same = |a: Option<&Placed>, b: Option<&Placed>| match (a, b) {
                (Some(a), Some(b)) => a.pose.is_near(&b.pose) && a.name == b.name,
                (a, b) => a.is_some() == b.is_some(),
            };
            if same(new, old) && same(new, last) {
                continue;
            }
            let place = |one: Option<&Placed>| physics(file, one?.pose.position);
            let to = place(new);
            for from in [place(old), place(last)].into_iter().flatten() {
                if to.as_ref() != Some(&from) {
                    tiles.remove(&from, hash)?;
                }
            }
            let (Some(new), Some(to)) = (new, to) else {
                continue;
            };
            let same_kind = old.filter(|old| old.name == new.name);
            if let (Some(old), Some(from)) = (same_kind, place(old)) {
                // manches hat gar keine physik, das bleibt auch nach dem verschieben so
                let Some(scene) = tiles.original(&from).filter(|s| s.has(hash)) else {
                    continue;
                };
                let own = moved(scene.parts(hash), &old.pose, &new.pose);
                let own = match from == to {
                    true => own,
                    false => own.into_iter().map(Part::alone).collect(),
                };
                tiles.set(&to, hash, (!new.is_part).then_some(new.srt), own)?;
            } else {
                let own = tiles.borrow(&new.name, &new.pose);
                tiles.set(&to, hash, Some(new.srt), own)?;
                if !new.is_part {
                    fresh.push((hash, new.name.clone()));
                }
            }
        }
    }
    let mut out = tiles.save()?;
    fresh.sort();
    out.extend(remember(workspace, &fresh)?);
    Ok(out)
}

/// Meldet alle Kartendateien vom Mod an, auch von Hand geänderte und welche aus alten Versionen.
pub fn connect_all(workspace: &Workspace) -> Result<Vec<String>> {
    let Some(overlay) = &workspace.overlay else {
        return Ok(Vec::new());
    };
    let names = index(overlay).map_err(|e| e.to_string())?;
    let files: Vec<_> = crate::map::files(names).into_iter().map(GamePath).collect();
    connect(workspace, &files, &HashMap::new())
}

/// Das Spiel merkt sich besiegte Gegner bis zum Blutmond und geöffnete Truhen für immer.
fn remember(workspace: &Workspace, fresh: &[(u64, String)]) -> Result<Option<String>> {
    let own = |name: &str| create::category(workspace, name);
    let mut groups: HashMap<&str, Option<i32>> = HashMap::new();
    let mut wanted = Vec::new();
    for (hash, name) in fresh {
        let reset = *groups.entry(name).or_insert_with(|| {
            let known = |name: &str| match name {
                n if n.starts_with("Enemy") || n.starts_with("Weapon") => Some(88),
                n if n.starts_with("TBox") => Some(CHEST),
                _ => None,
            };
            known(name).or_else(|| known(&own(name)?))
        });
        wanted.extend(reset.map(|reset| (*hash, reset)));
    }
    remember_as(workspace, &wanted)
}

pub(crate) fn remember_as(workspace: &Workspace, wanted: &[(u64, i32)]) -> Result<Option<String>> {
    if wanted.is_empty() {
        return Ok(None);
    }
    let files = workspace.list("GameData")?;
    let mut names = files.into_iter().map(|e| e.path);
    let Some(path) = names.find(|p| p.name().starts_with("GameDataList")) else {
        return Ok(None);
    };
    let mut list = workspace.read_byml(&path)?;
    let mut count = 0;
    for (hash, reset) in wanted {
        let new = gamedata::remember_object(&mut list, *hash, *reset);
        count += usize::from(new.map_err(|e| format!("{path}: {e}"))?);
    }
    if count == 0 {
        return Ok(None);
    }
    workspace.write_byml(&path, &list)?;
    Ok(Some(format!("{path} ({count} new objects)")))
}
