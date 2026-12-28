//! Alles, was auf der Karte steht: die `.bcett.byml`-Dateien aus `Banc`
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use formats::{
    byml::{self, Byml, Node},
    gamedata,
    text::Doc,
};

use model::math;

use crate::{
    GamePath, Workspace,
    connect::{self, Pose, connect},
};

type Result<T, E = String> = std::result::Result<T, E>;

pub type Vec3 = [f32; 3];

pub struct MapFile {
    pub path: GamePath,
    byml: Byml,
    pub changed: bool,
    /// Bei zusammengefassten Objekten das Ganze, zu dem diese Teile gehören
    pub parent: Option<Id>,
    /// Nach jeder Änderung eine neue Nummer, die sonst keine Datei hat
    pub stamp: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub file: usize,
    pub hash: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    pub name: String,
    pub position: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
    /// Ziel und Art der Verknüpfung
    pub links: Vec<(u64, String)>,
    /// Datei mit den Teilen, wenn es nur eine Sammlung ist
    pub merged: Option<GamePath>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rail {
    pub id: Id,
    pub name: String,
    pub closed: bool,
    pub points: Vec<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Actor(usize),
    Rail(usize),
    /// Gruppen und so weiter, direkt in der obersten Ebene
    Top(&'static str),
}

/// `None` heißt, dass es da vorher oder nachher nichts gibt.
struct Change {
    file: usize,
    place: Place,
    before: Option<Node>,
    after: Option<Node>,
}

#[derive(Default)]
pub struct Map {
    pub files: Vec<MapFile>,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    pub revision: u64,
    /// Neue Objekte und ihr Vorbild, für den Spielstand
    copies: Vec<(u64, u64)>,
    /// Um beim Kopieren die Teile nachzulesen
    workspace: Option<Workspace>,
    /// Zusammengefasstes Objekt und die Datei mit seinen Teilen
    parts: HashMap<Id, usize>,
}

const GROUPS: [&str; 3] = ["AiGroups", "SimultaneousGroups", "FarDeleteGroups"];

pub(crate) fn number(node: Option<&Node>) -> Option<u64> {
    match node? {
        Node::U64(v) => Some(*v),
        Node::S64(v) => Some(*v as u64),
        Node::U32(v) => Some((*v).into()),
        Node::S32(v) => Some(*v as u64),
        _ => None,
    }
}

pub(crate) fn vector(node: Option<&Node>) -> Option<Vec3> {
    let Node::Array(parts) = node? else {
        return None;
    };
    let mut out = [0.0; 3];
    for (slot, part) in out.iter_mut().zip(parts) {
        *slot = match part {
            Node::F32(v) => f32::from_bits(*v),
            Node::S32(v) => *v as f32,
            _ => return None,
        };
    }
    Some(out)
}

fn vector_node(v: Vec3) -> Node {
    Node::Array(v.map(|part| Node::F32(part.to_bits())).to_vec())
}

fn set(node: &mut Node, name: &str, value: Option<Node>) {
    let Node::Map(items) = node else { return };
    let at = items.iter().position(|(k, _)| k == name);
    match (at, value) {
        (Some(at), Some(value)) => items[at].1 = value,
        (Some(at), None) => _ = items.remove(at),
        (None, Some(value)) => {
            // die namen sind in byml immer sortiert
            let at = items.partition_point(|(k, _)| k.as_str() < name);
            items.insert(at, (name.into(), value));
        }
        (None, None) => {}
    }
}

fn item(id: Id, actor: &Node, whole: Option<&Pose>) -> Item {
    let links = match actor.get("Links") {
        Some(Node::Array(links)) => links
            .iter()
            .filter_map(|l| {
                let name = l.get("Name").and_then(Node::text).unwrap_or_default();
                Some((number(l.get("Dst"))?, name.to_owned()))
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut item = Item {
        id,
        name: actor
            .get("Gyaml")
            .and_then(Node::text)
            .unwrap_or("?")
            .to_owned(),
        position: vector(actor.get("Translate")).unwrap_or_default(),
        rotation: vector(actor.get("Rotate")).unwrap_or_default(),
        scale: vector(actor.get("Scale")).unwrap_or([1.0; 3]),
        links,
        merged: connect::merged(actor),
    };
    if let Some(whole) = whole {
        let pose = whole.with(&Pose::of(actor));
        item.position = pose.position;
        item.rotation = euler(&pose);
        item.scale = pose.scale;
    }
    item
}

fn euler(pose: &Pose) -> Vec3 {
    math::to_euler(pose.rotation)
}

/// Schreibt die Lage in den Eintrag, Nullen und Einsen lässt das Spiel weg.
fn put_pose(actor: &mut Node, position: Vec3, rotation: Vec3, scale: Vec3) {
    let old = vector(actor.get("Translate")).unwrap_or_default();
    let turned = vector(actor.get("Rotate")).unwrap_or_default();
    let sized = vector(actor.get("Scale")).unwrap_or([1.0; 3]);
    if position != old {
        set(actor, "Translate", Some(vector_node(position)));
        move_physics(actor, std::array::from_fn(|k| position[k] - old[k]));
    }
    if rotation != turned {
        let some = (rotation != [0.0; 3]).then(|| vector_node(rotation));
        set(actor, "Rotate", some);
    }
    if scale != sized {
        let some = (scale != [1.0; 3]).then(|| vector_node(scale));
        set(actor, "Scale", some);
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn points_to(actor: &Node, gone: &HashSet<u64>) -> bool {
    let lists = ["Links", "Rails"].map(|name| actor.get(name));
    lists.into_iter().flatten().any(|list| {
        let Node::Array(links) = list else {
            return false;
        };
        let mut ends = links.iter().filter_map(|l| number(l.get("Dst")));
        ends.any(|dst| gone.contains(&dst))
    })
}

fn drop_links(actor: &mut Node, gone: &HashSet<u64>) -> bool {
    let mut changed = false;
    for name in ["Links", "Rails"] {
        let Some(Node::Array(links)) = actor.get_mut(name) else {
            continue;
        };
        let before = links.len();
        links.retain(|link| number(link.get("Dst")).is_none_or(|dst| !gone.contains(&dst)));
        changed |= links.len() != before;
        if links.is_empty() {
            set(actor, name, None);
        }
    }
    changed
}

/// Nimmt gelöschte Objekte aus einer Gruppenliste raus.
fn drop_members(node: &mut Node, gone: &HashSet<u64>) -> bool {
    let Node::Array(groups) = node else {
        return false;
    };
    let mut changed = false;
    for group in groups.iter_mut() {
        let list = match group {
            Node::Array(list) => Some(list),
            _ => match group.get_mut("References") {
                Some(Node::Array(list)) => Some(list),
                _ => None,
            },
        };
        let Some(list) = list else { continue };
        let before = list.len();
        list.retain(|item| {
            let hash = number(item.get("Reference")).or_else(|| number(Some(item)));
            hash.is_none_or(|hash| !gone.contains(&hash))
        });
        changed |= list.len() != before;
    }
    groups.retain(|group| !matches!(group, Node::Array(list) if list.is_empty()));
    changed
}

fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl MapFile {
    fn list(&self, name: &str) -> &[Node] {
        match self.byml.root.get(name) {
            Some(Node::Array(list)) => list,
            _ => &[],
        }
    }

    pub fn count(&self) -> usize {
        self.list("Actors").len()
    }

    fn find(&self, hash: u64) -> Option<usize> {
        let mut actors = self.list("Actors").iter();
        actors.position(|a| number(a.get("Hash")) == Some(hash))
    }

    fn apply(&mut self, place: Place, value: Option<Node>, present: bool) {
        self.stamp = stamp();
        let (name, index) = match place {
            Place::Actor(index) => ("Actors", index),
            Place::Rail(index) => ("Rails", index),
            Place::Top(name) => return set(&mut self.byml.root, name, value),
        };
        if self.byml.root.get(name).is_none() {
            set(&mut self.byml.root, name, Some(Node::Array(Vec::new())));
        }
        let Some(Node::Array(list)) = self.byml.root.get_mut(name) else {
            return;
        };
        match value {
            Some(value) if present => list[index] = value,
            Some(value) => list.insert(index, value),
            None if present => _ = list.remove(index),
            None => {}
        }
    }
}

/// Alle Kartendateien, sortiert, ohne die zusammengefassten Bruchstücke
pub fn files(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = names
        .into_iter()
        .filter(|name| name.starts_with("Banc/") && name.contains(".bcett.byml"))
        .collect();
    out.sort();
    out
}

/// `G-5` steht für einen Kilometer im Quadrat.
pub fn section(x: f32, z: f32) -> Option<String> {
    let column = ((x + 5000.0) / 1000.0).floor();
    let row = ((z + 4000.0) / 1000.0).floor();
    if !(0.0..10.0).contains(&column) || !(0.0..8.0).contains(&row) {
        return None;
    }
    Some(format!(
        "{}-{}",
        (b'A' + column as u8) as char,
        row as u8 + 1
    ))
}

impl Map {
    /// Lädt weitere Dateien dazu.
    pub fn open(&mut self, workspace: &Workspace, paths: &[GamePath]) -> Result<()> {
        let known: HashSet<&GamePath> = self.files.iter().map(|f| &f.path).collect();
        let wanted: Vec<&GamePath> = paths.iter().filter(|p| !known.contains(p)).collect();
        let threads = thread::available_parallelism().map_or(4, |n| n.get().min(12));
        let part = wanted.len().div_ceil(threads).max(1);
        let read = |path: &GamePath| -> Result<MapFile> {
            Ok(MapFile {
                path: path.clone(),
                byml: workspace.read_byml(path)?,
                changed: false,
                parent: None,
                stamp: stamp(),
            })
        };
        let found: Vec<Result<MapFile>> = thread::scope(|scope| {
            let jobs: Vec<_> = wanted
                .chunks(part)
                .map(|paths| scope.spawn(move || paths.iter().map(|p| read(p)).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter()
                .flat_map(|job| {
                    job.join()
                        .unwrap_or_else(|_| vec![Err("Reading the map crashed".into())])
                })
                .collect()
        });
        for file in found {
            self.files.push(file?);
        }
        self.workspace = Some(workspace.clone());
        self.revision += 1;
        Ok(())
    }

    /// Öffnet die Teile von einem zusammengefassten Objekt, damit man sie einzeln ändern kann.
    pub fn open_parts(&mut self, whole: Id) -> Option<usize> {
        if let Some(index) = self.parts_of(whole) {
            return Some(index);
        }
        let path = connect::merged(self.actor(whole)?.1)?;
        let byml = self.workspace.as_ref()?.read_byml(&path).ok()?;
        self.insert_parts(whole, path, byml)
    }

    /// Wo die Teile von einem zusammengefassten Objekt stehen, wenn sie schon offen sind
    pub fn parts_of(&self, whole: Id) -> Option<usize> {
        self.parts.get(&whole).copied()
    }

    /// Wie `open_parts`, nur dass die Datei schon woanders gelesen wurde
    pub fn insert_parts(&mut self, whole: Id, path: GamePath, byml: Byml) -> Option<usize> {
        if let Some(index) = self.parts_of(whole) {
            return Some(index);
        }
        self.actor(whole)?;
        self.push_parts(MapFile {
            path,
            byml,
            changed: false,
            parent: Some(whole),
            stamp: stamp(),
        });
        self.revision += 1;
        Some(self.files.len() - 1)
    }

    fn push_parts(&mut self, file: MapFile) {
        if let Some(whole) = file.parent {
            self.parts.insert(whole, self.files.len());
        }
        self.files.push(file);
    }

    /// Lage vom Ganzen, wenn in der Datei nur Teile stehen
    fn whole(&self, file: usize) -> Option<Pose> {
        let parent = self.files.get(file)?.parent?;
        Some(Pose::of(self.actor(parent)?.1))
    }

    /// Nur wenn nichts geändert ist, sonst passt das Rückgängigmachen nicht mehr.
    pub fn close(&mut self, keep: impl Fn(&GamePath) -> bool) -> bool {
        if self.is_changed() {
            return false;
        }
        // die teile zeigen auf nummern, die danach nicht mehr stimmen
        self.files.retain(|f| f.parent.is_none() && keep(&f.path));
        self.parts.clear();
        self.undo.clear();
        self.redo.clear();
        self.copies.clear();
        self.revision += 1;
        true
    }

    pub fn is_changed(&self) -> bool {
        self.files.iter().any(|f| f.changed)
    }

    pub fn items(&self) -> Vec<Item> {
        (0..self.files.len())
            .flat_map(|i| self.items_in(i))
            .collect()
    }

    /// Alles aus einer Datei. Teile stehen schon da, wo sie auf der Karte wirklich sind.
    pub fn items_in(&self, index: usize) -> Vec<Item> {
        let Some(file) = self.files.get(index) else {
            return Vec::new();
        };
        let whole = self.whole(index);
        if file.parent.is_some() && whole.is_none() {
            return Vec::new();
        }
        let actors = file.list("Actors").iter();
        actors
            .filter_map(|actor| {
                let hash = number(actor.get("Hash"))?;
                Some(item(Id { file: index, hash }, actor, whole.as_ref()))
            })
            .collect()
    }

    pub fn item(&self, id: Id) -> Option<Item> {
        Some(item(id, self.actor(id)?.1, self.whole(id.file).as_ref()))
    }

    pub fn rails(&self) -> Vec<Rail> {
        let mut out = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            for rail in file.list("Rails") {
                let points = match rail.get("Points") {
                    Some(Node::Array(points)) => points
                        .iter()
                        .filter_map(|p| vector(p.get("Translate")))
                        .collect(),
                    _ => Vec::new(),
                };
                out.push(Rail {
                    id: Id {
                        file: index,
                        hash: number(rail.get("Hash")).unwrap_or(0),
                    },
                    name: rail
                        .get("Gyaml")
                        .and_then(Node::text)
                        .unwrap_or("Rail")
                        .to_owned(),
                    closed: rail.get("IsClosed") == Some(&Node::Bool(true)),
                    points,
                });
            }
        }
        out
    }

    fn actor(&self, id: Id) -> Option<(usize, &Node)> {
        let file = self.files.get(id.file)?;
        let index = file.find(id.hash)?;
        Some((index, &file.list("Actors")[index]))
    }

    /// Macht es und merkt sich, wie es vorher war.
    fn commit(&mut self, changes: Vec<Change>) {
        if changes.is_empty() {
            return;
        }
        for change in &changes {
            let file = &mut self.files[change.file];
            file.apply(change.place, change.after.clone(), change.before.is_some());
            file.changed = true;
        }
        self.undo.push(changes);
        self.redo.clear();
        self.revision += 1;
    }

    pub fn undo(&mut self) -> bool {
        let Some(changes) = self.undo.pop() else {
            return false;
        };
        for change in changes.iter().rev() {
            let file = &mut self.files[change.file];
            file.apply(change.place, change.before.clone(), change.after.is_some());
            file.changed = true;
        }
        self.redo.push(changes);
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(changes) = self.redo.pop() else {
            return false;
        };
        for change in &changes {
            let file = &mut self.files[change.file];
            file.apply(change.place, change.after.clone(), change.before.is_some());
            file.changed = true;
        }
        self.undo.push(changes);
        self.revision += 1;
        true
    }

    fn edit(&mut self, ids: &[Id], change: impl Fn(&mut Node, Option<&Pose>)) {
        let mut changes = Vec::new();
        for id in ids {
            let Some((index, actor)) = self.actor(*id) else {
                continue;
            };
            let mut after = actor.clone();
            change(&mut after, self.whole(id.file).as_ref());
            if after != *actor {
                changes.push(Change {
                    file: id.file,
                    place: Place::Actor(index),
                    before: Some(actor.clone()),
                    after: Some(after),
                });
            }
        }
        self.commit(changes);
    }

    /// Eine Extraangabe vom Objekt, zum Beispiel was in der Truhe liegt
    pub fn dynamic(&self, id: Id, name: &str) -> Option<&str> {
        self.actor(id)?.1.get("Dynamic")?.get(name)?.text()
    }

    /// Leer heißt, die Angabe kommt weg.
    pub fn set_dynamic(&mut self, id: Id, values: &[(&str, &str)]) {
        self.edit(&[id], |actor, _| {
            let mut all = match actor.get("Dynamic") {
                Some(all @ Node::Map(_)) => all.clone(),
                _ => Node::Map(Vec::new()),
            };
            for (name, value) in values {
                let new = (!value.is_empty()).then(|| Node::String((*value).into()));
                set(&mut all, name, new);
            }
            let is_empty = matches!(&all, Node::Map(all) if all.is_empty());
            set(actor, "Dynamic", (!is_empty).then_some(all));
        });
    }

    pub fn move_by(&mut self, ids: &[Id], way: Vec3) {
        // ist das ganze auch ausgewählt, ziehen die teile schon von allein mit
        let alone = |id: &&Id| {
            let parent = self.files.get(id.file).and_then(|f| f.parent);
            parent.is_none_or(|p| !ids.contains(&p))
        };
        let ids: Vec<Id> = ids.iter().filter(alone).copied().collect();
        self.edit(&ids, |actor, whole| {
            let own = Pose::of(actor);
            let new = match whole {
                None => std::array::from_fn(|k| own.position[k] + way[k]),
                Some(whole) => {
                    let mut world = whole.with(&own);
                    world.position = std::array::from_fn(|k| world.position[k] + way[k]);
                    whole.from_here(&world).position
                }
            };
            set(actor, "Translate", Some(vector_node(new)));
            move_physics(actor, std::array::from_fn(|k| new[k] - own.position[k]));
        });
    }

    pub fn place(&mut self, id: Id, position: Vec3, rotation: Vec3, scale: Vec3) {
        self.place_all(&[(id, position, rotation, scale)]);
    }

    /// Mehrere auf einmal, das ist dann auch nur ein Schritt beim Rückgängigmachen.
    pub fn place_all(&mut self, all: &[(Id, Vec3, Vec3, Vec3)]) {
        let mut changes = Vec::new();
        for (id, position, rotation, scale) in all {
            let Some((index, actor)) = self.actor(*id) else {
                continue;
            };
            let mut after = actor.clone();
            match self.whole(id.file) {
                None => put_pose(&mut after, *position, *rotation, *scale),
                Some(whole) => {
                    let own = whole.from_here(&Pose {
                        position: *position,
                        rotation: math::from_euler(*rotation),
                        scale: *scale,
                    });
                    put_pose(&mut after, own.position, euler(&own), own.scale);
                }
            }
            if after != *actor {
                changes.push(Change {
                    file: id.file,
                    place: Place::Actor(index),
                    before: Some(actor.clone()),
                    after: Some(after),
                });
            }
        }
        self.commit(changes);
    }

    /// Große Objekte haben oft ein grobes Modell für die Ferne. Das steht extra auf der Karte und
    /// muss immer mit.
    pub fn with_far(&self, ids: &[Id]) -> Vec<Id> {
        let mut out = ids.to_vec();
        let wanted: Vec<(String, Vec3)> = ids
            .iter()
            .filter_map(|id| self.item(*id))
            .map(|i| (format!("{}_Far", i.name), i.position))
            .collect();
        for (index, file) in self.files.iter().enumerate() {
            for actor in file.list("Actors") {
                let name = actor.get("Gyaml").and_then(Node::text);
                let Some(name) = name.filter(|n| n.ends_with("_Far")) else {
                    continue;
                };
                let at = vector(actor.get("Translate")).unwrap_or_default();
                let near = |p: &Vec3| math::distance(*p, at) < 0.05;
                if wanted.iter().any(|(n, p)| n == name && near(p))
                    && let Some(hash) = number(actor.get("Hash"))
                {
                    let id = Id { file: index, hash };
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
            }
        }
        out
    }

    /// Kopiert Objekte samt den Verknüpfungen untereinander. Liefert die neuen.
    pub fn duplicate(&mut self, ids: &[Id], way: Vec3) -> Vec<Id> {
        let new: HashMap<u64, u64> = ids.iter().map(|id| (id.hash, 0)).collect();
        let mut new = new;
        for (old, slot) in &mut new {
            *slot = self.free_hash(*old);
        }
        let mut out = Vec::new();
        let mut changes = Vec::new();
        let mut ends: HashMap<usize, usize> = HashMap::new();
        for id in ids {
            let Some((_, actor)) = self.actor(*id) else {
                continue;
            };
            let mut actor = actor.clone();
            rename(&mut actor, &new);
            let hash = new[&id.hash];
            let mut file = id.file;
            if let (Some(whole), Some(parent)) = (self.whole(file), self.files[file].parent) {
                // ein einzelnes teil steht als kopie für sich allein auf der karte
                let pose = whole.with(&Pose::of(&actor));
                put_pose(&mut actor, pose.position, euler(&pose), pose.scale);
                let own = Node::Map(vec![("ID".into(), Node::U64(hash))]);
                let own = Node::Map(vec![("Placement".into(), own)]);
                set(&mut actor, "Phive", Some(own));
                set(&mut actor, "SRTHash", Some(Node::U32(hash as u32)));
                file = parent.file;
            }
            if let Some(path) = connect::merged(&actor) {
                let Some(own) = self.copy_parts(*id, &path, Id { file, hash }) else {
                    continue;
                };
                let at = actor.get_mut("Dynamic");
                if let Some(at) = at.and_then(|d| d.get_mut("BancPath")) {
                    *at = Node::String(own.path.0.trim_end_matches(".zs").into());
                }
                self.push_parts(own);
            }
            let old = vector(actor.get("Translate")).unwrap_or_default();
            let position = std::array::from_fn(|k| old[k] + way[k]);
            set(&mut actor, "Translate", Some(vector_node(position)));
            move_physics(&mut actor, way);
            let count = self.files[file].count();
            let end = ends.entry(file).or_insert(count);
            changes.push(Change {
                file,
                place: Place::Actor(*end),
                before: None,
                after: Some(actor),
            });
            *end += 1;
            self.copies.push((id.hash, hash));
            out.push(Id { file, hash });
        }
        self.commit(changes);
        out
    }

    /// Teile von einem zusammengefassten Objekt für seine Kopie, jedes mit eigener Nummer
    fn copy_parts(&self, from: Id, path: &GamePath, to: Id) -> Option<MapFile> {
        let open = self.files.iter().find(|f| f.parent == Some(from));
        let mut byml = match open {
            Some(file) => file.byml.clone(),
            None => self.workspace.as_ref()?.read_byml(path).ok()?,
        };
        if let Some(Node::Array(actors)) = byml.root.get_mut("Actors") {
            for actor in actors {
                let hash = self.free_hash(number(actor.get("Hash")).unwrap_or(0));
                set(actor, "Hash", Some(Node::U64(hash)));
                let own = Node::Map(vec![("ID".into(), Node::U64(hash))]);
                set(
                    actor,
                    "Phive",
                    Some(Node::Map(vec![("Placement".into(), own)])),
                );
                set(actor, "SRTHash", Some(Node::U32(hash as u32)));
            }
        }
        let folder = path.0.rsplit_once('/')?.0;
        Some(MapFile {
            path: GamePath(format!(
                "{folder}/Mrg_{:08x}_{}.bcett.byml.zs",
                to.hash as u32, to.hash
            )),
            byml,
            changed: true,
            parent: Some(to),
            stamp: stamp(),
        })
    }

    pub fn add(&mut self, file: usize, name: &str, position: Vec3) -> Option<Id> {
        let index = self.files.get(file)?.count();
        let hash = self.free_hash(gamedata::hash(name).into());
        let entry = |name: &str, node: Node| (name.to_owned(), node);
        let actor = Node::Map(vec![
            entry("Gyaml", Node::String(name.into())),
            entry("Hash", Node::U64(hash)),
            entry(
                "Phive",
                Node::Map(vec![entry(
                    "Placement",
                    Node::Map(vec![entry("ID", Node::U64(hash))]),
                )]),
            ),
            entry("SRTHash", Node::U32(hash as u32)),
            entry("Translate", vector_node(position)),
        ]);
        self.commit(vec![Change {
            file,
            place: Place::Actor(index),
            before: None,
            after: Some(actor),
        }]);
        Some(Id { file, hash })
    }

    /// Löscht Objekte und alles, was in den offenen Dateien auf sie zeigt.
    pub fn delete(&mut self, ids: &[Id]) {
        let gone: HashSet<u64> = ids.iter().map(|id| id.hash).collect();
        let mut changes = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            let mut away = Vec::new();
            for (i, actor) in file.list("Actors").iter().enumerate() {
                let hash = number(actor.get("Hash")).unwrap_or(0);
                if gone.contains(&hash) && ids.contains(&Id { file: index, hash }) {
                    away.push(Change {
                        file: index,
                        place: Place::Actor(i),
                        before: Some(actor.clone()),
                        after: None,
                    });
                    continue;
                }
                if !points_to(actor, &gone) {
                    continue;
                }
                let mut after = actor.clone();
                if drop_links(&mut after, &gone) {
                    changes.push(Change {
                        file: index,
                        place: Place::Actor(i),
                        before: Some(actor.clone()),
                        after: Some(after),
                    });
                }
            }
            // von hinten, sonst verrutschen die stellen
            changes.extend(away.into_iter().rev());
            for name in GROUPS {
                let Some(before) = file.byml.root.get(name) else {
                    continue;
                };
                let mut after = before.clone();
                if drop_members(&mut after, &gone) {
                    changes.push(Change {
                        file: index,
                        place: Place::Top(name),
                        before: Some(before.clone()),
                        after: Some(after),
                    });
                }
            }
        }
        self.commit(changes);
    }

    pub fn link(&mut self, from: Id, to: u64, name: &str) {
        self.edit(&[from], |actor, _| {
            let entry = |name: &str, node: Node| (name.to_owned(), node);
            let link = Node::Map(vec![
                entry("Dst", Node::U64(to)),
                entry("Gyaml", Node::String(name.into())),
                entry("Name", Node::String(name.into())),
                entry("Src", Node::U64(from.hash)),
            ]);
            match actor.get_mut("Links") {
                Some(Node::Array(links)) => links.push(link),
                _ => set(actor, "Links", Some(Node::Array(vec![link]))),
            }
        });
    }

    pub fn unlink(&mut self, from: Id, index: usize) {
        self.edit(&[from], |actor, _| {
            if let Some(Node::Array(links)) = actor.get_mut("Links")
                && index < links.len()
            {
                links.remove(index);
                if links.is_empty() {
                    set(actor, "Links", None);
                }
            }
        });
    }

    /// Der ganze Eintrag als Text, da kommt man an alles ran.
    pub fn text(&self, id: Id) -> Option<String> {
        Some(byml::to_doc(self.actor(id)?.1).to_text())
    }

    pub fn set_text(&mut self, id: Id, new: &str) -> Result<()> {
        let node = byml::from_doc(&Doc::parse(new).map_err(text)?).map_err(text)?;
        let hash = number(node.get("Hash")).ok_or("The entry needs a Hash")?;
        if node.get("Gyaml").and_then(Node::text).is_none() {
            return Err("The entry needs a Gyaml with the name of the actor".into());
        }
        if hash != id.hash && self.is_used(hash) {
            return Err("This Hash is already used by another object".into());
        }
        let Some((index, before)) = self.actor(id) else {
            return Err("The object does not exist anymore".into());
        };
        let change = Change {
            file: id.file,
            place: Place::Actor(index),
            before: Some(before.clone()),
            after: Some(node),
        };
        if change.before != change.after {
            self.commit(vec![change]);
        }
        Ok(())
    }

    pub fn move_rail_point(&mut self, id: Id, point: usize, way: Vec3) {
        let Some(file) = self.files.get(id.file) else {
            return;
        };
        let mut rails = file.list("Rails").iter();
        let Some(index) = rails.position(|r| number(r.get("Hash")) == Some(id.hash)) else {
            return;
        };
        let before = file.list("Rails")[index].clone();
        let mut after = before.clone();
        if let Some(Node::Array(points)) = after.get_mut("Points")
            && let Some(point) = points.get_mut(point)
        {
            // die griffe der kurve müssen mit
            for name in ["Translate", "Control0", "Control1"] {
                if let Some(old) = vector(point.get(name)) {
                    let new = std::array::from_fn(|k| old[k] + way[k]);
                    set(point, name, Some(vector_node(new)));
                }
            }
        }
        measure(&mut after);
        self.commit(vec![Change {
            file: id.file,
            place: Place::Rail(index),
            before: Some(before),
            after: Some(after),
        }]);
    }

    fn is_used(&self, hash: u64) -> bool {
        self.files.iter().any(|file| {
            let mut all = file.list("Actors").iter().chain(file.list("Rails"));
            all.any(|a| number(a.get("Hash")) == Some(hash))
        })
    }

    fn free_hash(&self, seed: u64) -> u64 {
        use std::hash::{BuildHasher, Hasher, RandomState};
        loop {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(seed);
            let hash = hasher.finish();
            if hash > u64::from(u32::MAX) && !self.is_used(hash) {
                return hash;
            }
        }
    }

    /// Schreibt geänderte Dateien in den Mod. Neue Objekte bekommen dabei ihren Platz in der Physik
    /// und im Spielstand.
    pub fn save(&mut self, workspace: &Workspace) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut files = Vec::new();
        let mut last = HashMap::new();
        // teile von etwas, das es nicht mehr gibt, braucht keiner
        let lost: Vec<bool> = (0..self.files.len())
            .map(|i| self.files[i].parent.is_some() && self.whole(i).is_none())
            .collect();
        let files_now = self.files.iter_mut().zip(lost);
        for (file, _) in files_now.filter(|(f, lost)| f.changed && !lost) {
            if let Ok(old) = workspace.read_byml(&file.path) {
                last.insert(file.path.clone(), old);
            }
            workspace.write_byml(&file.path, &file.byml)?;
            file.changed = false;
            out.push(file.path.0.clone());
            files.push(file.path.clone());
        }
        let copies = std::mem::take(&mut self.copies);
        let copies: Vec<_> = copies.into_iter().filter(|c| self.is_used(c.1)).collect();
        if !copies.is_empty()
            && let Some(entry) = workspace
                .list("GameData")?
                .into_iter()
                .find(|e| e.path.name().starts_with("GameDataList"))
        {
            let mut list = workspace.read_byml(&entry.path)?;
            let mut count = 0;
            for (from, to) in copies {
                count += usize::from(gamedata::copy_object(&mut list, from, to).map_err(text)?);
            }
            if count > 0 {
                workspace.write_byml(&entry.path, &list)?;
                out.push(format!("{} ({count} new objects)", entry.path));
            }
        }
        out.extend(connect(workspace, &files, &last)?);
        Ok(out)
    }
}

/// Die Physik hat eigene Kopien der Position, zum Beispiel für Seile und Scharniere.
fn move_physics(actor: &mut Node, way: Vec3) {
    let Some(Node::Array(owners)) = actor
        .get_mut("Phive")
        .and_then(|p| p.get_mut("ConstraintLink"))
        .and_then(|l| l.get_mut("Owners"))
    else {
        return;
    };
    for owner in owners {
        for name in ["OwnerPose", "ReferPose"] {
            let Some(pose) = owner.get_mut(name) else {
                continue;
            };
            if let Some(old) = vector(pose.get("Trans")) {
                let new = std::array::from_fn(|k| old[k] + way[k]);
                set(pose, "Trans", Some(vector_node(new)));
            }
        }
    }
}

fn rename(node: &mut Node, new: &HashMap<u64, u64>) {
    match node {
        Node::U64(v) => {
            if let Some(hash) = new.get(v) {
                *v = *hash;
            }
        }
        Node::Array(items) => items.iter_mut().for_each(|item| rename(item, new)),
        Node::Map(items) => items.iter_mut().for_each(|(_, item)| rename(item, new)),
        _ => {}
    }
}

/// Zwischen zwei Punkten steht immer auch der Abstand.
fn measure(rail: &mut Node) {
    let closed = rail.get("IsClosed") == Some(&Node::Bool(true));
    let Some(Node::Array(points)) = rail.get_mut("Points") else {
        return;
    };
    let places: Vec<Option<Vec3>> = points.iter().map(|p| vector(p.get("Translate"))).collect();
    let count = points.len();
    for (i, point) in points.iter_mut().enumerate() {
        let next = if i + 1 < count { i + 1 } else { 0 };
        // bei kurven stimmt die gerade nicht, da bleibt der alte wert
        let curved = point.get("Control1").is_some();
        if point.get("NextDistance").is_none() || curved || (next == 0 && !closed) {
            continue;
        }
        if let (Some(a), Some(b)) = (places[i], places[next]) {
            let way: f32 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
            set(point, "NextDistance", Some(Node::F32(way.sqrt().to_bits())));
        }
    }
}

/// Höhen aus der Karte im Spielmenü, alle zehn Meter ein Wert
pub struct Ground {
    heights: Vec<f32>,
}

const TILE: usize = 100;
const COLUMNS: usize = 12;
const ROWS: usize = 10;

impl Ground {
    pub const WIDTH: usize = COLUMNS * TILE;
    pub const HEIGHT: usize = ROWS * TILE;
    pub const STEP: f32 = 10.0;
    /// Nordwestliche Ecke
    pub const START: [f32; 2] = [-6000.0, -5000.0];

    /// `layer` ist `G` für den Boden, `S` für den Himmel und `U` für den Untergrund.
    pub fn read(workspace: &Workspace, layer: char) -> Result<Self> {
        let mut heights = vec![f32::NAN; Self::WIDTH * Self::HEIGHT];
        let tile = |column: usize, row: usize| -> Option<Vec<u8>> {
            let name = format!("UI/Map/HeightMap/{layer}_{column:02}-{row:02}.bhtmp.zs");
            let data = workspace.read(&GamePath(name)).ok()?;
            let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
            let fits = word(0)? == TILE as u32 && word(4)? == TILE as u32;
            (fits && data.len() >= 16 + TILE * TILE * 8).then_some(data)
        };
        let tiles: Vec<Vec<Option<Vec<u8>>>> = thread::scope(|scope| {
            let jobs: Vec<_> = (0..ROWS)
                .map(|row| {
                    let tile = &tile;
                    scope.spawn(move || (0..COLUMNS).map(|column| tile(column, row)).collect())
                })
                .collect();
            let empty = || vec![None; COLUMNS];
            jobs.into_iter()
                .map(|job| job.join().unwrap_or_else(|_| empty()))
                .collect()
        });
        let mut found = false;
        for (row, tiles) in tiles.iter().enumerate() {
            for (column, data) in tiles.iter().enumerate() {
                let Some(data) = data else { continue };
                found = true;
                for (i, cell) in data[16..]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .take(TILE * TILE)
                    .enumerate()
                {
                    let (x, z) = (column * TILE + i % TILE, row * TILE + i / TILE);
                    let part = |at: usize| {
                        f32::from_le_bytes([cell[at], cell[at + 1], cell[at + 2], cell[at + 3]])
                    };
                    if part(4) > 0.0 {
                        heights[z * Self::WIDTH + x] = part(0);
                    }
                }
            }
        }
        if found {
            Ok(Self { heights })
        } else {
            Err("The height map of the game was not found".into())
        }
    }

    /// Ändert die Höhenkarte mit, wenn sich der Boden bewegt.
    pub(crate) fn lifted(
        workspace: &Workspace,
        layer: char,
        [left, up, right, down]: [f32; 4],
        lift: &impl Fn(f32, f32) -> f32,
    ) -> Vec<(GamePath, Vec<u8>)> {
        let size = TILE as f32 * Self::STEP;
        let range = |low: f32, high: f32, start: f32, end: usize| {
            let at = |v: f32| ((v - start) / size).floor().clamp(0.0, (end - 1) as f32) as usize;
            at(low)..=at(high)
        };
        let mut out = Vec::new();
        for row in range(up, down, Self::START[1], ROWS) {
            for column in range(left, right, Self::START[0], COLUMNS) {
                let name = format!("UI/Map/HeightMap/{layer}_{column:02}-{row:02}.bhtmp.zs");
                let path = GamePath(name);
                let Ok(mut data) = workspace.read(&path) else {
                    continue;
                };
                if data.len() < 16 + TILE * TILE * 8 {
                    continue;
                }
                let mut changed = false;
                let cells = data[16..].as_chunks_mut::<8>().0.iter_mut();
                for (i, cell) in cells.take(TILE * TILE).enumerate() {
                    let x = (column * TILE + i % TILE) as f32 + 0.5;
                    let z = (row * TILE + i / TILE) as f32 + 0.5;
                    let by = lift(
                        x * Self::STEP + Self::START[0],
                        z * Self::STEP + Self::START[1],
                    );
                    if by != 0.0 {
                        let old = f32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]]);
                        cell[..4].copy_from_slice(&(old + by).to_le_bytes());
                        changed = true;
                    }
                }
                if changed {
                    out.push((path, data));
                }
            }
        }
        out
    }

    pub fn cell(&self, x: usize, z: usize) -> Option<f32> {
        let height = *self.heights.get(z * Self::WIDTH + x)?;
        (x < Self::WIDTH && !height.is_nan()).then_some(height)
    }

    pub fn at(&self, x: f32, z: f32) -> Option<f32> {
        let x = ((x - Self::START[0]) / Self::STEP).floor();
        let z = ((z - Self::START[1]) / Self::STEP).floor();
        if x < 0.0 || z < 0.0 {
            return None;
        }
        self.cell(x as usize, z as usize)
    }

    /// Schattiertes Bild von oben, RGBA
    pub fn picture(&self) -> Vec<u8> {
        let mut out = vec![0; Self::WIDTH * Self::HEIGHT * 4];
        let known = self.heights.iter().copied().filter(|h| !h.is_nan());
        let (low, high) = known.fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(h), b.max(h)));
        let span = (high - low).max(1.0);
        for z in 0..Self::HEIGHT {
            for x in 0..Self::WIDTH {
                let Some(height) = self.cell(x, z) else {
                    continue;
                };
                let left = x.checked_sub(1).and_then(|x| self.cell(x, z));
                let above = z.checked_sub(1).and_then(|z| self.cell(x, z));
                let slope = (height - left.unwrap_or(height)) + (height - above.unwrap_or(height));
                let light = (1.0 + slope * 0.06).clamp(0.45, 1.5);
                let t = (height - low) / span;
                let color = [70.0 + 110.0 * t, 95.0 + 75.0 * t, 70.0 + 90.0 * t];
                let at = (z * Self::WIDTH + x) * 4;
                for k in 0..3 {
                    out[at + k] = (color[k] * light).clamp(0.0, 255.0) as u8;
                }
                out[at + 3] = 255;
            }
        }
        out
    }
}
