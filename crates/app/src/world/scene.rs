//! Was in der 3D-Ansicht steht, was davon gerade zu sehen ist und was die Maus trifft
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::Context;
use media::texture::Textures;
use model::math::{self, Matrix, Vec3};
use project::{
    GamePath, Workspace,
    connect::Pose,
    map::{Id, Item},
    terrain::Field,
};

use super::{
    Drag,
    camera::{self, Camera, sees},
    gpu::{Draw, Frame, Geometry3, GroundDraw, PLACE, Tile3, Upload},
    load::{DEPTHS, Done, Geometry, Key, Loader, Tile, cube, is_hole},
};
use crate::map_view::{MapView, color, ground_name};

enum Body {
    Unknown,
    /// Hat im Spiel kein sichtbares Modell
    Missing,
    Ready(Arc<Geometry>),
}

/// Alles mit dem gleichen Actor-Namen
struct Kind {
    name: String,
    body: Body,
    /// Die grobe Ausgabe für die Ferne
    is_far: bool,
    /// Es gibt eine grobe Ausgabe davon.
    has_far: bool,
    color: [f32; 3],
    seen: u64,
    nearest: f32,
    /// Kleiner als so viele Pixel lohnt sich nicht.
    smallest: f32,
    places: [Vec<u8>; 3],
}

struct Thing {
    id: Id,
    kind: usize,
    pose: Pose,
    matrix: Matrix,
    size: f32,
    merged: Option<GamePath>,
    is_shown: bool,
}

struct Batch {
    stamps: [u64; 2],
    parent: Option<Id>,
    things: Vec<Thing>,
    middle: Vec3,
    reach: f32,
}

struct Ground {
    tile: Tile,
    seen: u64,
}

pub struct Look {
    pub drag: Option<Drag>,
    pub hover: Option<Id>,
    /// Neues Objekt an der Maus, das noch nicht gesetzt ist
    pub ghost: Option<(String, Vec3)>,
    pub markers: bool,
    pub water: bool,
}

/// Kantenlänge und die Bilder aller Bodenmaterialien hintereinander
type Layers = Option<(usize, Vec<u8>)>;

#[derive(Default)]
pub struct Scene {
    /// Wofür der Lader läuft: Spielordner, Gelände und wie oft das umgeformt wurde
    source: Option<(Arc<Workspace>, Option<&'static str>, u64)>,
    loader: Option<Loader>,
    field: Option<Arc<Field>>,
    kinds: Vec<Kind>,
    names: HashMap<String, usize>,
    batches: Vec<Batch>,
    filter: String,
    tiles: HashMap<usize, Option<Ground>>,
    uploads: Vec<Upload>,
    /// Fertig gelesene Teile, die kommen gesammelt in die Karte
    parts: Vec<Done>,
    known_parts: HashSet<Id>,
    last_parts: Option<Instant>,
    materials: Option<crate::jobs::Job<Layers>>,
    round: u64,
}

/// Der Würfel für unsichtbare Sachen
const CUBE: usize = usize::MAX;
/// Ab hier kommen die groben Modelle dran.
const FAR: f32 = 600.0;
const MARKERS: f32 = 250.0;
const PARTS: f32 = 350.0;
const SMALLEST: f32 = 3.0;

pub fn pose(item: &Item) -> Pose {
    Pose {
        position: item.position,
        rotation: math::from_euler(item.rotation),
        scale: item.scale,
    }
}

fn matrix(pose: &Pose) -> Matrix {
    math::compose(pose.scale, pose.rotation, pose.position)
}

fn is_plant(name: &str) -> bool {
    name.contains("_Plant_") || name.contains("Grass") || name.contains("_Weed")
}

/// Alle Bodenmaterialien verkleinert hintereinander
fn materials(workspace: &Workspace) -> Option<(usize, Vec<u8>)> {
    const SIDE: usize = 256;
    let data = workspace.read(&GamePath("TexToGo/MaterialAlb.txtg".into()));
    let textures = Textures::open(&data.ok()?).ok()?;
    let mut out = Vec::new();
    for layer in 0..256 {
        let mip = usize::from(textures.image(0, layer, 2).is_ok()) * 2;
        let Ok(mut image) = textures.image(0, layer, mip) else {
            break;
        };
        while image.width > SIDE {
            image = image.half();
        }
        if [image.width, image.height] != [SIDE; 2] {
            image = image.scaled(SIDE, SIDE);
        }
        out.extend(image.rgba);
    }
    (!out.is_empty()).then_some((SIDE, out))
}

impl Scene {
    pub fn trouble(&self) -> Option<String> {
        self.loader.as_ref()?.trouble()
    }

    pub fn is_loading(&self) -> bool {
        self.loader.as_ref().is_some_and(|l| !l.is_idle())
            || self.materials.is_some()
            || !self.parts.is_empty()
    }

    /// Zieht nach, was sich im Karteneditor geändert hat, und holt fertige Sachen ab.
    pub fn follow(&mut self, ctx: &Context, map: &mut MapView, workspace: &Arc<Workspace>) {
        let ground = ground_name(&map.folder);
        let same = self.source.as_ref().is_some_and(|(w, name, shaped)| {
            Arc::ptr_eq(w, workspace) && *name == ground && *shaped == map.shaped
        });
        if !same {
            if map.items.is_empty() {
                return;
            }
            let field = ground.and_then(|name| Field::read(workspace, name).ok());
            let own = workspace.clone();
            *self = Self {
                source: Some((workspace.clone(), ground, map.shaped)),
                field: field.map(Arc::new),
                uploads: vec![
                    Upload::Clear,
                    Upload::Model(CUBE, Geometry3::from(&mut cube())),
                ],
                materials: Some(crate::jobs::Job::start(ctx, move |_| materials(&own))),
                ..Self::default()
            };
            self.loader = Some(Loader::start(ctx, workspace, self.field.clone()));
            if ground == Some("MinusField") {
                self.kind(DEPTHS);
            }
        }
        if let Some(result) = self.materials.as_ref().and_then(crate::jobs::Job::poll) {
            self.materials = None;
            if let Ok(Some((side, rgba))) = result {
                self.uploads.push(Upload::Grounds(side, rgba));
            }
        }
        self.collect();
        let waited = self
            .last_parts
            .is_none_or(|t| t.elapsed() > Duration::from_millis(300));
        if !self.parts.is_empty() && waited && !map.is_busy() {
            for part in self.parts.drain(..) {
                if let Done::Parts(id, path, Some(byml)) = part {
                    map.map.insert_parts(id, path, byml);
                }
            }
            self.last_parts = Some(Instant::now());
            map.poll(ctx);
        }
        self.follow_items(map);
    }

    fn collect(&mut self) {
        let Some(loader) = &mut self.loader else {
            return;
        };
        // pro bild nur ein bisschen, sonst ruckelt es
        let mut weight = 0;
        while weight < 24 << 20 {
            let Some(done) = loader.take() else { break };
            match done {
                Done::Model(name, geometry, pictures) => {
                    let Some(&index) = self.names.get(&name) else {
                        continue;
                    };
                    for picture in pictures {
                        weight += picture.rgba.len();
                        self.uploads.push(Upload::Picture(picture));
                    }
                    self.kinds[index].body = match geometry {
                        Some(mut geometry) => {
                            weight += geometry.vertices.len() + geometry.triangles.len() * 4;
                            let upload = Geometry3::from(&mut geometry);
                            self.uploads.push(Upload::Model(index, upload));
                            Body::Ready(Arc::new(geometry))
                        }
                        None => Body::Missing,
                    };
                }
                Done::Tile(index, tile) => {
                    let ground = tile.map(|mut tile| {
                        weight += tile.vertices.len() + tile.paint.len();
                        let upload = Tile3::from(&mut tile);
                        self.uploads.push(Upload::Tile(index, upload));
                        Ground {
                            tile,
                            seen: self.round,
                        }
                    });
                    self.tiles.insert(index, ground);
                }
                Done::Parts(id, path, byml) => {
                    self.known_parts.insert(id);
                    self.parts.push(Done::Parts(id, path, byml));
                }
            }
        }
    }

    fn kind(&mut self, name: &str) -> usize {
        if let Some(&index) = self.names.get(name) {
            return index;
        }
        let index = self.kinds.len();
        let short = name.strip_suffix("_Far");
        let other = match short {
            Some(near) => self.names.get(near).copied(),
            None => self.names.get(&format!("{name}_Far")).copied(),
        };
        if let (Some(_), Some(near)) = (short, other) {
            self.kinds[near].has_far = true;
        }
        let shade = color(name);
        self.kinds.push(Kind {
            name: name.to_owned(),
            body: Body::Unknown,
            is_far: short.is_some(),
            has_far: short.is_none() && other.is_some(),
            color: [shade.r(), shade.g(), shade.b()].map(|c| f32::from(c) / 255.0),
            seen: 0,
            nearest: f32::MAX,
            smallest: if is_plant(name) {
                SMALLEST * 2.5
            } else {
                SMALLEST
            },
            places: Default::default(),
        });
        self.names.insert(name.to_owned(), index);
        index
    }

    pub fn follow_items(&mut self, map: &mut MapView) {
        if map.is_busy() {
            return;
        }
        map.catch_up();
        if self.filter != map.only {
            self.filter = map.only.clone();
            self.batches.clear();
        }
        self.batches.truncate(map.groups.len());
        let is_shown = map.filter();
        for (index, group) in map.groups.iter().enumerate() {
            let known = self.batches.get(index);
            if known.is_some_and(|b| b.stamps == group.stamps) {
                continue;
            }
            let items = &map.items[group.items.clone()];
            let mut things = Vec::with_capacity(items.len());
            let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
            for item in items {
                for k in 0..3 {
                    low[k] = low[k].min(item.position[k]);
                    high[k] = high[k].max(item.position[k]);
                }
                let pose = pose(item);
                things.push(Thing {
                    id: item.id,
                    kind: self.kind(&item.name),
                    matrix: matrix(&pose),
                    size: item.scale.iter().fold(0.0, |a: f32, b| a.max(b.abs())),
                    pose,
                    merged: item.merged.clone(),
                    is_shown: is_shown(item),
                });
            }
            let batch = Batch {
                stamps: group.stamps,
                parent: group.parent,
                things,
                middle: std::array::from_fn(|k| (low[k] + high[k]) / 2.0),
                reach: math::distance(low, high) / 2.0,
            };
            if index < self.batches.len() {
                self.batches[index] = batch;
            } else {
                self.batches.push(batch);
            }
        }
    }

    /// Mitte und Radius von allem, was schon da ist
    pub fn bounds(&self) -> Option<(Vec3, f32)> {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for thing in self.batches.iter().flat_map(|b| &b.things) {
            for k in 0..3 {
                low[k] = low[k].min(thing.pose.position[k]);
                high[k] = high[k].max(thing.pose.position[k]);
            }
        }
        let middle = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
        (low[0] <= high[0]).then(|| (middle, math::distance(low, high) / 2.0))
    }

    /// Guter Abstand, um die Auswahl anzuschauen
    pub fn size_at(&self, map: &MapView) -> f32 {
        let sizes = map.selected.iter().filter_map(|id| {
            let things = &self.batches.get(id.file)?.things;
            let thing = things.iter().find(|t| t.id == *id)?;
            match &self.kinds[thing.kind].body {
                Body::Ready(g) => Some(g.radius * thing.size * 3.0),
                _ => None,
            }
        });
        sizes.fold(15.0, f32::max)
    }

    /// Die feinste geladene Kachel an dieser Stelle
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        let field = self.field.as_ref()?;
        let mut index = 0;
        let mut best = None;
        loop {
            let tile = field.tiles.get(index)?;
            let at = [
                (x - tile.x) / tile.size + 0.5,
                (z - tile.z) / tile.size + 0.5,
            ];
            if at.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return best;
            }
            match self.tiles.get(&index) {
                Some(Some(ground)) => best = Some(ground.tile.height(at[0], at[1])),
                _ => return best,
            }
            best = best.filter(|h| !is_hole(*h));
            let quarter = usize::from(at[0] > 0.5) + usize::from(at[1] > 0.5) * 2;
            match field.children[index][quarter] {
                Some(child) => index = child,
                None => return best,
            }
        }
    }

    pub fn height_over_ground(&self, at: Vec3) -> Option<f32> {
        Some(at[1] - self.height(at[0], at[2])?)
    }

    /// Wo der Strahl von oben in den Boden geht
    pub fn hit_ground(&self, from: Vec3, way: Vec3) -> Option<f32> {
        let above = |far: f32| {
            let p = camera::add(from, way, far);
            Some(p[1] - self.height(p[0], p[2])?)
        };
        let mut last = 0.0f32;
        let mut was_above = above(0.0).is_some_and(|h| h > 0.0);
        while last < 12_000.0 {
            let next = last + (last * 0.01).max(0.5);
            let now = above(next);
            if was_above && now.is_some_and(|h| h <= 0.0) {
                let (mut a, mut b) = (last, next);
                for _ in 0..12 {
                    let half = (a + b) / 2.0;
                    if above(half).is_some_and(|h| h > 0.0) {
                        a = half;
                    } else {
                        b = half;
                    }
                }
                return Some(b);
            }
            was_above = now.is_some_and(|h| h > 0.0);
            last = next;
        }
        None
    }

    /// Mittelpunkt und Radius auf der Karte
    fn ball(kind: &Kind, thing: &Thing) -> (Vec3, f32) {
        match &kind.body {
            Body::Ready(g) if g.is_placed => (g.middle, g.radius),
            Body::Ready(g) => (math::point(&thing.matrix, g.middle), g.radius * thing.size),
            _ => (thing.pose.position, 1.0),
        }
    }

    /// Ob es aus dieser Entfernung überhaupt gezeichnet wird
    fn is_drawn(kind: &Kind, far: f32, radius: f32, focal: f32) -> bool {
        if kind.is_far && far < FAR || kind.has_far && far >= FAR {
            return false;
        }
        let pixels = radius * focal / far.max(0.1);
        pixels > kind.smallest
    }

    /// Entfernung vom nächsten Treffer, ohne Objekt ist es der Boden.
    pub fn pick(
        &self,
        map: &MapView,
        camera: &Camera,
        height: f32,
        way: Vec3,
        markers: bool,
        skip_selected: bool,
    ) -> Option<(f32, Option<Id>)> {
        let eye = camera.eye;
        let focal = Camera::focal(height);
        let mut best = self.hit_ground(eye, way).map(|far| (far, None));
        let passes = |middle: Vec3, radius: f32| {
            let to = math::sub(middle, eye);
            let along = math::dot(to, way);
            let side = math::dot(to, to) - along * along;
            along > -radius && side < radius * radius
        };
        if let Some(Body::Ready(depths)) = self.depths().map(|i| &self.kinds[i].body) {
            for (range, middle, radius) in &depths.pieces {
                if !passes(*middle, *radius) {
                    continue;
                }
                for corners in depths.triangles[range.clone()].as_chunks::<3>().0 {
                    let [a, b, c] = corners.map(|i| depths.points[i as usize]);
                    let front = math::cross(math::sub(b, a), math::sub(c, a));
                    if math::dot(front, way) < 0.0
                        && let Some(far) = camera::hit(eye, way, [a, b, c])
                        && best.is_none_or(|b| far < b.0)
                    {
                        best = Some((far, None));
                    }
                }
            }
        }
        for batch in &self.batches {
            if !passes(batch.middle, batch.reach + 300.0) {
                continue;
            }
            let whole = batch.parent.is_some_and(|p| map.selected.contains(&p));
            for thing in batch.things.iter().filter(|t| t.is_shown) {
                let kind = &self.kinds[thing.kind];
                let (middle, radius) = Self::ball(kind, thing);
                if !passes(middle, radius) {
                    continue;
                }
                if skip_selected && (whole || map.selected.contains(&thing.id)) {
                    continue;
                }
                let distance = math::distance(middle, eye);
                let mut nearer = |far: f32| {
                    if best.is_none_or(|b| far < b.0) {
                        best = Some((far, Some(thing.id)));
                    }
                };
                match &kind.body {
                    Body::Ready(g) if Self::is_drawn(kind, distance, radius, focal) => {
                        let (from, way) = if g.is_placed {
                            (eye, way)
                        } else {
                            let back = math::invert(&thing.matrix);
                            (math::point(&back, eye), math::direction(&back, way))
                        };
                        for part in &g.parts {
                            let list = &g.triangles[part.levels[1].clone()];
                            for corners in list.as_chunks::<3>().0 {
                                let corners = corners.map(|i| g.points[i as usize]);
                                if let Some(far) = camera::hit(from, way, corners) {
                                    nearer(far);
                                }
                            }
                        }
                    }
                    Body::Missing if markers && thing.merged.is_none() && distance < MARKERS => {
                        let to = math::sub(middle, eye);
                        let along = math::dot(to, way);
                        let side = (math::dot(to, to) - along * along).max(0.0).sqrt();
                        if side < Self::marker(distance) * 1.4 {
                            nearer(along.max(0.01));
                        }
                    }
                    _ => {}
                }
            }
        }
        best
    }

    fn depths(&self) -> Option<usize> {
        self.names.get(DEPTHS).copied()
    }

    fn marker(far: f32) -> f32 {
        (far * 0.006).clamp(0.08, 0.6)
    }

    pub fn frame(&mut self, map: &MapView, camera: &Camera, size: [f32; 2], look: &Look) -> Frame {
        self.round += 1;
        let aspect = size[0] / size[1];
        let sides = camera.sides(aspect);
        let focal = Camera::focal(size[1]);
        let eye = camera.eye;
        let ghost = look.ghost.as_ref().map(|(name, at)| (self.kind(name), *at));
        for kind in &mut self.kinds {
            kind.nearest = f32::MAX;
            kind.places.iter_mut().for_each(Vec::clear);
        }
        let mut wants: Vec<(f32, Key)> = Vec::new();
        let mut cubes = Vec::new();
        let mut near = 10.0f32;
        let moved = |pose: &Pose| look.drag.as_ref().map(|d| matrix(&d.apply(pose)));
        let any = !map.selected.is_empty();
        for batch in &self.batches {
            if !sees(&sides, math::sub(batch.middle, eye), batch.reach + 300.0) {
                continue;
            }
            let whole = batch.parent.is_some_and(|p| map.selected.contains(&p));
            for thing in batch.things.iter().filter(|t| t.is_shown) {
                let kind = &mut self.kinds[thing.kind];
                let (middle, radius) = Self::ball(kind, thing);
                let to = math::sub(middle, eye);
                let far = math::dot(to, to).sqrt();
                if let Some(path) = &thing.merged
                    && far < PARTS
                    && !self.known_parts.contains(&thing.id)
                {
                    wants.push((far / 30.0, Key::Parts(thing.id, path.clone())));
                }
                let chosen = whole || any && map.selected.contains(&thing.id);
                if !chosen && !sees(&sides, to, radius) {
                    continue;
                }
                match &kind.body {
                    Body::Unknown => kind.nearest = kind.nearest.min(far),
                    Body::Missing => {
                        if look.markers && thing.merged.is_none() && far < MARKERS {
                            let position = match moved(&thing.pose).filter(|_| chosen) {
                                Some(m) => [m[0][3], m[1][3], m[2][3]],
                                None => thing.pose.position,
                            };
                            let shape = Pose {
                                position,
                                rotation: [0.0, 0.0, 0.0, 1.0],
                                scale: [Self::marker(far); 3],
                            };
                            let [r, g, b] = kind.color;
                            let shade = if chosen { [1.0; 4] } else { [r, g, b, 0.85] };
                            put(&mut cubes, &matrix(&shape), eye, shade);
                            near = near.min(far - 1.0);
                        }
                    }
                    Body::Ready(geometry) => {
                        kind.seen = self.round;
                        if !Self::is_drawn(kind, far, radius, focal) {
                            continue;
                        }
                        near = near.min(far - radius);
                        let pixels = radius * focal / far.max(0.1);
                        let level = if pixels > 350.0 {
                            0
                        } else if pixels > 90.0 {
                            1
                        } else {
                            2
                        };
                        let shade = if chosen {
                            [1.0, 0.6, 0.1, 0.45]
                        } else if look.hover == Some(thing.id) {
                            [1.0, 1.0, 1.0, 0.18]
                        } else {
                            [0.0; 4]
                        };
                        let still = [
                            [1.0, 0.0, 0.0, 0.0],
                            [0.0, 1.0, 0.0, 0.0],
                            [0.0, 0.0, 1.0, 0.0],
                        ];
                        let place = match moved(&thing.pose).filter(|_| chosen) {
                            Some(m) if !geometry.is_placed => m,
                            _ if geometry.is_placed => still,
                            _ => thing.matrix,
                        };
                        put(&mut kind.places[level], &place, eye, shade);
                    }
                }
            }
        }
        if let Some((index, at)) = ghost {
            let shape = |scale: f32| {
                matrix(&Pose {
                    position: at,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [scale; 3],
                })
            };
            let shade = [0.4, 1.0, 0.5, 0.4];
            let kind = &mut self.kinds[index];
            match &kind.body {
                Body::Ready(_) => put(&mut kind.places[0], &shape(1.0), eye, shade),
                Body::Missing => put(&mut cubes, &shape(0.3), eye, shade),
                Body::Unknown => kind.nearest = 0.0,
            }
        }

        if let Some(index) = self.depths() {
            let kind = &mut self.kinds[index];
            match &kind.body {
                Body::Unknown => wants.push((0.1, Key::Model(DEPTHS.into()))),
                Body::Missing => {}
                Body::Ready(_) => {
                    kind.seen = self.round;
                    let shape = Pose {
                        position: [0.0; 3],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [1.0; 3],
                    };
                    put(&mut kind.places[0], &matrix(&shape), eye, [0.0; 4]);
                }
            }
        }

        let mut ground = Vec::new();
        self.ground(0, eye, &sides, &mut ground, &mut wants, &mut near);

        for kind in &self.kinds {
            // inseln und die groben modelle sieht man auch von ganz weit weg
            let name = &kind.name;
            let large = kind.is_far || name.starts_with("SkyIsland") || name.starts_with("Cave_");
            let reach = if large { 9000.0 } else { 1500.0 };
            if kind.nearest < reach {
                let weight = if large { 200.0 } else { 40.0 };
                wants.push((kind.nearest / weight, Key::Model(kind.name.clone())));
            }
        }
        wants.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(loader) = &mut self.loader {
            loader.want(wants.into_iter().map(|w| w.1).collect());
        }
        self.forget();

        let mut draws = Vec::new();
        let mut places = Vec::new();
        let mut add = |model: usize, level: usize, own: &[u8]| {
            if !own.is_empty() {
                draws.push(Draw {
                    model,
                    level,
                    first: places.len() / PLACE,
                    count: own.len() / PLACE,
                });
                places.extend_from_slice(own);
            }
        };
        for (index, kind) in self.kinds.iter().enumerate() {
            for (level, own) in kind.places.iter().enumerate() {
                add(index, level, own);
            }
        }
        add(CUBE, 0, &cubes);
        let deep = self.source.as_ref().and_then(|s| s.1);
        let (sky, haze) = match deep {
            Some("MinusField") => ([0.10, 0.11, 0.15], 3500.0),
            Some(_) => ([0.62, 0.76, 0.90], 9000.0),
            None => ([0.16, 0.18, 0.22], 4000.0),
        };
        // im shader zählt die ebene, nicht mehr die materialnummer
        let mut repeat = vec![0.1; 128];
        for ground in self.field.iter().flat_map(|f| f.grounds.iter().rev()) {
            if let Some(place) = repeat.get_mut(usize::from(ground.layer)) {
                *place = ground.repeat;
            }
        }
        Frame {
            view: camera.matrix(aspect, (near * 0.4).clamp(0.1, 4.0), 16_000.0),
            eye,
            sky,
            haze,
            draws,
            places,
            ground,
            repeat,
            water: look.water,
            uploads: std::mem::take(&mut self.uploads),
        }
    }

    /// Geht so tief in die feinen Kacheln, wie es sich für die Entfernung lohnt.
    fn ground(
        &mut self,
        index: usize,
        eye: Vec3,
        sides: &[Vec3; 4],
        out: &mut Vec<GroundDraw>,
        wants: &mut Vec<(f32, Key)>,
        near: &mut f32,
    ) {
        let Some(field) = self.field.clone() else {
            return;
        };
        let Some(tile) = field.tiles.get(index) else {
            return;
        };
        let round = self.round;
        let Some(Some(own)) = self.tiles.get_mut(&index) else {
            if !self.tiles.contains_key(&index) {
                wants.push((-1.0, Key::Tile(index)));
            }
            return;
        };
        own.seen = round;
        let (low, high) = (own.tile.low, own.tile.high);
        let mut quarters = [true; 4];
        for (i, child) in field.children[index].iter().enumerate() {
            let half = tile.size / 2.0;
            let middle = [
                tile.x + (i % 2) as f32 * half - half / 2.0,
                (low + high) / 2.0,
                tile.z + (i / 2) as f32 * half - half / 2.0,
            ];
            let to = math::sub(middle, eye);
            let tall = (high - low) / 2.0;
            let radius = (half * half / 2.0 + tall * tall).sqrt();
            if !sees(sides, to, radius) {
                quarters[i] = false;
                continue;
            }
            let beside = [half / 2.0, tall, half / 2.0];
            let gap: Vec3 = std::array::from_fn(|k| (to[k].abs() - beside[k]).max(0.0));
            let far = math::dot(gap, gap).sqrt();
            let Some(child) = child.filter(|_| far < half * 1.8) else {
                *near = near.min(far);
                continue;
            };
            match self.tiles.get(&child) {
                Some(Some(_)) => {
                    quarters[i] = false;
                    self.ground(child, eye, sides, out, wants, near);
                }
                Some(None) => {}
                None => wants.push((far / half - 0.5, Key::Tile(child))),
            }
        }
        if quarters.contains(&true) {
            let half = tile.size / 2.0;
            out.push(GroundDraw {
                tile: index,
                corner: [tile.x - half, tile.z - half, tile.size],
                quarters,
            });
        }
    }

    /// Wirft weg, was man schon lange nicht mehr gesehen hat, wenn es zu viel wird.
    fn forget(&mut self) {
        const TILES: usize = 700;
        const TRIANGLES: usize = 60_000_000;
        if !self.round.is_multiple_of(120) {
            return;
        }
        let old = self.round.saturating_sub(600);
        if self.tiles.len() > TILES {
            self.tiles.retain(|index, ground| {
                let keep = ground.as_ref().is_none_or(|g| g.seen >= old);
                if !keep {
                    self.uploads.push(Upload::DropTile(*index));
                }
                keep
            });
        }
        let count = |kind: &Kind| match &kind.body {
            Body::Ready(g) => g.triangles.len(),
            _ => 0,
        };
        if self.kinds.iter().map(count).sum::<usize>() > TRIANGLES {
            for (index, kind) in self.kinds.iter_mut().enumerate() {
                if matches!(kind.body, Body::Ready(_)) && kind.seen < old {
                    kind.body = Body::Unknown;
                    self.uploads.push(Upload::DropModel(index));
                }
            }
        }
    }
}

fn put(out: &mut Vec<u8>, place: &Matrix, eye: Vec3, shade: [f32; 4]) {
    for (row, eye) in place.iter().zip(eye) {
        let [x, y, z, moved] = *row;
        for v in [x, y, z, moved - eye] {
            out.extend(v.to_le_bytes());
        }
    }
    shade.iter().for_each(|v| out.extend(v.to_le_bytes()));
}
