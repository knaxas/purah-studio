//! Holt Modelle, Boden und Bauteile im Hintergrund, das Nächste zuerst
use std::{
    collections::HashSet,
    ops::Range,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use eframe::egui::{Context, ecolor::gamma_u8_from_linear_f32};
use formats::{
    byml::Byml,
    terrain::{BORDER, COARSE, SIDE},
};
use media::texture::Textures;
use model::{
    Model,
    cave::{self, Cave},
    material::{self, Value},
    math::{self, Vec3},
};
use project::{GamePath, Workspace, map::Id, terrain::Field};

use crate::map_view::model_path;

/// Kein Actor, sondern das große Netz vom Untergrund
pub const DEPTHS: &str = "#Depths";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Model(String),
    Tile(usize),
    Parts(Id, GamePath),
}

pub enum Done {
    Model(String, Option<Geometry>, Vec<Picture>),
    Tile(usize, Option<Tile>),
    Parts(Id, GamePath, Option<Byml>),
}

pub struct Picture {
    pub name: String,
    pub side: [usize; 2],
    pub rgba: Vec<u8>,
}

pub struct Part {
    /// Dreiecke für nah, mittel und fern
    pub levels: [Range<usize>; 3],
    pub texture: Option<String>,
    pub cutout: bool,
    pub color: [f32; 3],
    /// Nummer vom Bodenmaterial, das haben Felsen statt einer eigenen Textur.
    pub layer: Option<u8>,
    /// Netz vom Untergrund: ohne Texturstellen und nur von vorne zu sehen
    pub is_wall: bool,
}

pub struct Geometry {
    pub points: Vec<Vec3>,
    pub triangles: Vec<u32>,
    pub parts: Vec<Part>,
    /// Fertig für die Grafikkarte: Ort, Normale, Texturstelle
    pub vertices: Vec<u8>,
    pub middle: Vec3,
    pub radius: f32,
    /// Höhlen stehen schon an ihrem Platz auf der Karte.
    pub is_placed: bool,
    /// Große Netze in Stücken mit Mitte und Radius, damit die Maus nicht alles durchsuchen muss
    pub pieces: Vec<(Range<usize>, Vec3, f32)>,
}

pub const VERTEX: usize = 24;

impl Geometry {
    fn new(is_placed: bool) -> Self {
        Self {
            points: Vec::new(),
            triangles: Vec::new(),
            parts: Vec::new(),
            vertices: Vec::new(),
            middle: [0.0; 3],
            radius: 0.0,
            is_placed,
            pieces: Vec::new(),
        }
    }

    fn push(&mut self, points: &[Vec3], normals: &[Vec3], map: &[[f32; 4]]) {
        for (i, p) in points.iter().enumerate() {
            let normal = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let uv = map.get(i).copied().unwrap_or_default();
            self.vertices.extend(p.iter().flat_map(|v| v.to_le_bytes()));
            self.vertices.extend(small(normal));
            let uv = uv[..2].iter();
            self.vertices.extend(uv.flat_map(|v| v.to_le_bytes()));
        }
        self.points.extend(points);
    }

    fn finish(mut self) -> Option<Self> {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &self.points {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        self.middle = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
        self.radius = math::distance(low, high) / 2.0;
        (!self.triangles.is_empty() && self.radius.is_finite()).then_some(self)
    }
}

/// Ein Würfel für alles, was man im Spiel nicht sieht
pub fn cube() -> Geometry {
    let mut out = Geometry::new(false);
    for axis in 0..3 {
        for side in [-1.0f32, 1.0] {
            let start = out.points.len() as u32;
            let mut normal = [0.0; 3];
            normal[axis] = side;
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let points = corners.map(|(a, b)| {
                let mut p = [0.0; 3];
                p[axis] = side;
                p[(axis + 1) % 3] = a;
                p[(axis + 2) % 3] = b;
                p
            });
            out.push(&points, &[normal; 4], &[]);
            out.triangles.extend([0, 1, 2, 0, 2, 3].map(|i| start + i));
        }
    }
    out.parts.push(Part {
        levels: [0..36, 0..36, 0..36],
        texture: None,
        cutout: false,
        color: [1.0; 3],
        layer: None,
        is_wall: false,
    });
    out.radius = 3f32.sqrt();
    out
}

const LAYERS: [&str; 2] = ["p_texture_array_index0", "p_texture_array_index2"];

fn small(normal: Vec3) -> [u8; 4] {
    let [x, y, z] = normal.map(|v| (v.clamp(-1.0, 1.0) * 127.0) as i8 as u8);
    [x, y, z, 0]
}

/// So viele Felder hat eine Bodenkachel pro Seite.
pub const CELLS: usize = 128;
/// Punkte ohne die Schürzen am Rand
pub const POINTS: usize = (CELLS + 1) * (CELLS + 1);
pub const GROUND_VERTEX: usize = 12;

pub struct Tile {
    /// Ort in 256steln der Kachel, Höhe in Metern, Normale
    pub vertices: Vec<u8>,
    /// Zwei Bodenbilder, wie stark sie gemischt sind, und das letzte ist frei
    pub paint: Vec<u8>,
    pub water: Option<Water>,
    pub heights: Vec<f32>,
    pub low: f32,
    pub high: f32,
}

pub struct Water {
    pub vertices: Vec<u8>,
    pub triangles: Vec<u32>,
}

/// So tief liegt der Boden im Untergrund nur, wo eigentlich ein Loch sein soll.
pub fn is_hole(height: f32) -> bool {
    height < -1200.0
}

fn ground_vertex(out: &mut Vec<u8>, x: usize, z: usize, y: f32, normal: Vec3, gone: bool) {
    out.extend((x as u16).to_le_bytes());
    out.extend((z as u16).to_le_bytes());
    out.extend(y.to_le_bytes());
    let [a, b, c, _] = small(normal);
    out.extend([a, b, c, u8::from(gone) * 127]);
}

impl Tile {
    /// Höhe an einer Stelle der Kachel, von 0 bis 1
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let side = CELLS + 1;
        let split = |v: f32| {
            let v = v.clamp(0.0, 1.0) * CELLS as f32;
            let whole = (v as usize).min(CELLS - 1);
            (whole, v - whole as f32)
        };
        let ((x, a), (z, b)) = (split(x), split(z));
        let at = |x: usize, z: usize| self.heights[z * side + x];
        let top = at(x, z) * (1.0 - a) + at(x + 1, z) * a;
        let bottom = at(x, z + 1) * (1.0 - a) + at(x + 1, z + 1) * a;
        top * (1.0 - b) + bottom * b
    }

    fn load(workspace: &Workspace, field: &Field, index: usize) -> Option<Self> {
        let piece = field.piece(workspace, index).ok()?;
        let size = field.tiles[index].size;
        let value = |x: usize, z: usize| field.metres(piece.heights.values[z * SIDE + x]);
        let side = CELLS + 1;
        let step = size / 256.0;
        let mut out = Self {
            vertices: Vec::with_capacity((POINTS + side * 6) * GROUND_VERTEX),
            paint: Vec::new(),
            water: None,
            heights: Vec::with_capacity(POINTS),
            low: f32::MAX,
            high: f32::MIN,
        };
        let at = |i: usize| i * 2 + BORDER;
        let normal = |x: usize, z: usize| {
            let (x, z) = (at(x), at(z));
            let slope = [
                value(x - 1, z) - value(x + 1, z),
                step * 2.0,
                value(x, z - 1) - value(x, z + 1),
            ];
            math::normalize(slope)
        };
        // der rand vom loch gehört dazu, sonst hängen da fetzen runter
        let gone = |x: usize, z: usize| {
            let (x, z) = (at(x), at(z));
            (z - 1..=z + 1).any(|z| (x - 1..=x + 1).any(|x| is_hole(value(x, z))))
        };
        for z in 0..side {
            for x in 0..side {
                let y = value(at(x), at(z));
                out.low = out.low.min(y);
                out.high = out.high.max(y);
                out.heights.push(y);
                ground_vertex(&mut out.vertices, x * 2, z * 2, y, normal(x, z), gone(x, z));
            }
        }
        // hängt am Rand runter, damit zwischen groben und feinen Kacheln keine Löcher sind
        for turned in [false, true] {
            for line in [0, CELLS / 2, CELLS] {
                for i in 0..side {
                    let (x, z) = if turned { (line, i) } else { (i, line) };
                    let y = value(at(x), at(z)) - size * 0.03;
                    ground_vertex(&mut out.vertices, x * 2, z * 2, y, normal(x, z), gone(x, z));
                }
            }
        }
        // das oberste bit gehört nicht zur nummer
        let layer = |number: u8| {
            let ground = field.grounds.get(usize::from(number & 127));
            ground.map_or(0, |g| g.layer)
        };
        out.paint = match &piece.paint {
            Some(p) => (0..SIDE * SIDE)
                .flat_map(|i| [layer(p.first[i]), layer(p.second[i]), p.blend[i], 0])
                .collect(),
            None => vec![0; SIDE * SIDE * 4],
        };
        out.water = piece.water.as_ref().and_then(|water| {
            let side = COARSE - BORDER * 2 + 1;
            let cell = |x: usize, z: usize| water.cells[(z + BORDER) * COARSE + x + BORDER][0];
            let mut new = Water {
                vertices: Vec::new(),
                triangles: Vec::new(),
            };
            for z in 0..side {
                for x in 0..side {
                    let y = field.metres(cell(x, z));
                    ground_vertex(&mut new.vertices, x * 4, z * 4, y, [0.0, 1.0, 0.0], false);
                }
            }
            for z in 0..side - 1 {
                for x in 0..side - 1 {
                    let corners = [(x, z), (x + 1, z), (x, z + 1), (x + 1, z + 1)];
                    let wet = |(x, z): (usize, usize)| {
                        let ground = out.heights[z * 2 * (CELLS + 1) + x * 2];
                        cell(x, z) > 0 && field.metres(cell(x, z)) > ground - 1.0
                    };
                    if corners.iter().all(|(x, z)| cell(*x, *z) > 0) && corners.into_iter().any(wet)
                    {
                        let [a, b, c, d] = corners.map(|(x, z)| (z * side + x) as u32);
                        new.triangles.extend([a, c, b, b, c, d]);
                    }
                }
            }
            (!new.triangles.is_empty()).then_some(new)
        });
        Some(out)
    }
}

struct Shared {
    /// Hinten steht, was als nächstes dran ist.
    queue: Mutex<Vec<Key>>,
    wake: Condvar,
    stop: AtomicBool,
    pictures: Mutex<HashSet<String>>,
    /// Warum sich ein Modell nicht öffnen ließ
    trouble: Mutex<Option<String>>,
    /// So viele Bytes an Texturen gibt es schon.
    weight: AtomicUsize,
}

pub struct Loader {
    shared: Arc<Shared>,
    results: Receiver<Done>,
    /// Angefragt, aber noch nicht zurück
    pub open: HashSet<Key>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

impl Loader {
    pub fn start(ctx: &Context, workspace: &Arc<Workspace>, field: Option<Arc<Field>>) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            pictures: Mutex::default(),
            trouble: Mutex::default(),
            weight: AtomicUsize::new(0),
        });
        let (sender, results) = channel();
        let names = workspace.read(&GamePath(material::NAMES.into())).ok();
        let names = names.and_then(|n| material::Names::read(&n).ok());
        let names = Arc::new(names.unwrap_or_default());
        let count = thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 10));
        for _ in 0..count {
            let worker = Worker {
                shared: shared.clone(),
                sender: sender.clone(),
                ctx: ctx.clone(),
                workspace: workspace.clone(),
                field: field.clone(),
                names: names.clone(),
            };
            thread::spawn(move || worker.run());
        }
        Self {
            shared,
            results,
            open: HashSet::new(),
        }
    }

    /// Neue Wunschliste, das Wichtigste vorne. Was noch keiner angefangen hat, fliegt raus.
    pub fn want(&mut self, mut keys: Vec<Key>) {
        let mut queue = lock(&self.shared.queue);
        for key in queue.drain(..) {
            self.open.remove(&key);
        }
        keys.retain(|key| !self.open.contains(key));
        keys.reverse();
        self.open.extend(keys.iter().cloned());
        *queue = keys;
        drop(queue);
        self.shared.wake.notify_all();
    }

    pub fn trouble(&self) -> Option<String> {
        lock(&self.shared.trouble).clone()
    }

    pub fn is_idle(&self) -> bool {
        self.open.is_empty()
    }

    pub fn take(&mut self) -> Option<Done> {
        let done = self.results.try_recv().ok()?;
        let key = match &done {
            Done::Model(name, ..) => Key::Model(name.clone()),
            Done::Tile(index, _) => Key::Tile(*index),
            Done::Parts(id, path, _) => Key::Parts(*id, path.clone()),
        };
        self.open.remove(&key);
        Some(done)
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        lock(&self.shared.queue).clear();
        self.shared.wake.notify_all();
    }
}

struct Worker {
    shared: Arc<Shared>,
    sender: Sender<Done>,
    ctx: Context,
    workspace: Arc<Workspace>,
    field: Option<Arc<Field>>,
    names: Arc<material::Names>,
}

impl Worker {
    fn next(&self) -> Option<Key> {
        let mut queue = lock(&self.shared.queue);
        loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(key) = queue.pop() {
                return Some(key);
            }
            let woken = self.shared.wake.wait(queue);
            queue = woken.unwrap_or_else(|e| e.into_inner());
        }
    }

    fn run(&self) {
        while let Some(key) = self.next() {
            // ein kaputtes modell darf nicht den ganzen arbeiter mitnehmen
            let work = std::panic::AssertUnwindSafe(|| self.work(&key));
            let done = std::panic::catch_unwind(work).unwrap_or_else(|_| match key {
                Key::Model(name) => Done::Model(name, None, Vec::new()),
                Key::Tile(index) => Done::Tile(index, None),
                Key::Parts(id, path) => Done::Parts(id, path, None),
            });
            if self.sender.send(done).is_err() {
                return;
            }
            self.ctx.request_repaint();
        }
    }

    fn work(&self, key: &Key) -> Done {
        match key {
            Key::Model(name) => {
                let mut pictures = Vec::new();
                let geometry = if name == DEPTHS {
                    self.depths()
                } else {
                    self.cave(name).or_else(|| self.model(name, &mut pictures))
                };
                Done::Model(name.clone(), geometry, pictures)
            }
            Key::Tile(index) => {
                let field = self.field.as_ref();
                let tile = field.and_then(|f| Tile::load(&self.workspace, f, *index));
                Done::Tile(*index, tile)
            }
            Key::Parts(id, path) => {
                let byml = self.workspace.read_byml(path).ok();
                Done::Parts(*id, path.clone(), byml)
            }
        }
    }

    /// Wände, Felsen und Decke vom Untergrund, der Boden selbst steckt in den Kacheln.
    fn depths(&self) -> Option<Geometry> {
        // das spiel schiebt alles davon um so viel runter
        const LIFTED: f32 = 200.0;
        const ROCK: u8 = 93;
        let folder = "Cave/cave017/MinusField/Full";
        let meshes = project::cave::meshes(&self.workspace, folder).ok()?;
        let mut out = Geometry::new(true);
        for mut mesh in meshes {
            let (start, first) = (out.points.len() as u32, out.triangles.len());
            let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &mut mesh.points {
                p[1] -= LIFTED;
                for k in 0..3 {
                    low[k] = low[k].min(p[k]);
                    high[k] = high[k].max(p[k]);
                }
            }
            out.push(&mesh.points, &mesh.normals.unwrap_or_default(), &[]);
            out.triangles
                .extend(mesh.triangles.iter().map(|i| start + i));
            let middle = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
            let radius = math::distance(low, high) / 2.0;
            out.pieces
                .push((first..out.triangles.len(), middle, radius));
        }
        let all = 0..out.triangles.len();
        out.parts.push(Part {
            levels: [all.clone(), all.clone(), all],
            texture: None,
            cutout: false,
            color: [1.0; 3],
            layer: Some(ROCK),
            is_wall: true,
        });
        out.finish()
    }

    fn cave(&self, name: &str) -> Option<Geometry> {
        let table = GamePath(format!("Cave/cave017/{name}/C.crbin"));
        if !self.workspace.exists(&table) {
            return None;
        }
        let cave = Cave::parse(&self.workspace.read(&table).ok()?).ok()?;
        let load = |i: usize| {
            let chunk = project::cave::chunk(&cave, i);
            let path = GamePath(format!("Cave/cave017/{name}/{chunk}"));
            self.workspace.read(&path).map_err(model::Error)
        };
        let meshes = cave.meshes(load, None, false).ok()?;
        let mut out = Geometry::new(true);
        for mesh in cave::preview(&meshes) {
            let (start, first) = (out.points.len() as u32, out.triangles.len());
            out.push(&mesh.points, &mesh.normals, &[]);
            out.triangles
                .extend(mesh.triangles.iter().map(|i| start + i));
            let all = first..out.triangles.len();
            out.parts.push(Part {
                levels: [all.clone(), all.clone(), all],
                texture: None,
                cutout: false,
                color: mesh.color,
                layer: None,
                is_wall: false,
            });
        }
        out.finish()
    }

    fn model(&self, name: &str, pictures: &mut Vec<Picture>) -> Option<Geometry> {
        let path = model_path(&self.workspace, name)?;
        let data = self.workspace.read(&path).ok()?;
        let models = Model::open(&data)
            .map_err(|e| *lock(&self.shared.trouble) = Some(e.to_string()))
            .ok()?;
        let model = models.into_iter().next()?;
        let sheets = formats::mcpk::Package::parse(&data).ok();
        let sheets = sheets.and_then(|p| material::read(&p.body, &self.names).ok());
        let sheets = sheets.unwrap_or_default().into_iter().next();
        let sheets = sheets.unwrap_or_default();
        let mut out = Geometry::new(false);
        for shape in &model.shapes {
            let points = model.placed(shape, "_p0", true).unwrap_or_default();
            let normals = model.placed(shape, "_n0", false).unwrap_or_default();
            let map = model.attribute(shape, "_u0").unwrap_or_default();
            let start = out.points.len() as u32;
            let count = shape.lods.len();
            if count == 0 || points.is_empty() {
                continue;
            }
            out.push(&points, &normals, &map);
            let mut last = None;
            let levels = [0, count / 2, count - 1].map(|lod| {
                if let Some((old, range)) = &last
                    && *old == lod
                {
                    return Range::clone(range);
                }
                let first = out.triangles.len();
                let mut triangles = model.triangles(shape, lod).unwrap_or_default();
                if triangles.iter().any(|i| *i as usize >= points.len()) {
                    triangles.clear();
                }
                out.triangles.extend(triangles.iter().map(|i| start + i));
                let range = first..out.triangles.len();
                last = Some((lod, range.clone()));
                range
            });
            let material = model.materials.get(shape.material);
            let texture = material.and_then(|m| m.textures.iter().find(|t| t.0 == "_a0"));
            let texture = texture.map(|(_, name)| name.clone());
            if let Some(name) = &texture {
                pictures.extend(self.picture(name));
            }
            let sheet = sheets.get(shape.material);
            let cutout = sheet.is_some_and(|sheet| {
                sheet.entries.iter().any(|e| {
                    e.name == "gsys_alpha_test_enable" && e.value == Value::Text("true".into())
                })
            });
            let layer = |name: &str| {
                let entry = sheet?.entries.iter().find(|e| e.name == name)?;
                match &entry.value {
                    Value::Real(v) => v.first().map(|v| *v as u8),
                    _ => None,
                }
            };
            // bei gemischten felsen steht vorne oft nur das gras, das oben drauf wächst
            let is_rock = material.is_some_and(|m| m.name.contains("Rock"));
            let layer = match (layer(LAYERS[0]), layer(LAYERS[1])) {
                _ if texture.is_some() => None,
                (Some(0), Some(rock)) if is_rock => Some(rock),
                (first, _) => first,
            };
            let is_plain = texture.is_none() && layer.is_none();
            out.parts.push(Part {
                levels,
                texture,
                cutout,
                color: if is_plain { [0.6; 3] } else { [1.0; 3] },
                layer,
                is_wall: false,
            });
        }
        out.finish()
    }

    /// Jede Textur kommt nur einmal, auch wenn sie an hundert Modellen hängt.
    fn picture(&self, name: &str) -> Option<Picture> {
        if !lock(&self.shared.pictures).insert(name.to_owned()) {
            return None;
        }
        let path = GamePath(format!("TexToGo/{name}.txtg"));
        let data = self.workspace.read(&path).ok()?;
        // ein paar texturen sind linear gespeichert und wären sonst fast schwarz
        let is_linear = data
            .get(0x14..0x17)
            .is_some_and(|c| c.iter().all(|c| *c < 4));
        let textures = Textures::open(&data).ok()?;
        // je mehr schon da ist, desto kleiner, sonst platzt der speicher der grafikkarte
        let most = match self.shared.weight.load(Ordering::Relaxed) >> 20 {
            0..400 => 256,
            400..800 => 128,
            _ => 64,
        };
        // die kleinen stufen liegen schon fertig in der datei
        let size = |mip: usize| {
            let (w, h) = textures.list.first()?.size(mip);
            Some(w.max(h))
        };
        let mip = (0..4).find(|mip| size(*mip).is_some_and(|s| s <= most));
        let image = mip.and_then(|mip| textures.image(0, 0, mip).ok());
        let mut image = image.or_else(|| textures.image(0, 0, 0).ok())?;
        while image.width.max(image.height) > most {
            image = image.half();
        }
        if is_linear {
            for pixel in image.rgba.as_chunks_mut::<4>().0 {
                for v in &mut pixel[..3] {
                    *v = gamma_u8_from_linear_f32(f32::from(*v) / 255.0);
                }
            }
        }
        self.shared
            .weight
            .fetch_add(image.rgba.len(), Ordering::Relaxed);
        Some(Picture {
            name: name.to_owned(),
            side: [image.width, image.height],
            rgba: image.rgba,
        })
    }
}
