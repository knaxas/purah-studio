//! Boden verformen und anmalen, in allen Feinheitsstufen gleichzeitig, und die Kollision zieht mit
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    thread,
};

use formats::{
    havok,
    sarc::Sarc,
    terrain::{BORDER, COARSE, Heights, Material, Paint, SIDE, Scene, Tile, Water},
};

use crate::{GamePath, Workspace, map::Ground};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    /// Meter nach oben, mit Minus nach unten
    Raise(f32),
    /// Auf diese Höhe ziehen, `None` nimmt die Höhe in der Mitte
    Flatten(Option<f32>),
    Smooth,
    Paint(u8),
    /// Höhe der Wasseroberfläche
    Water(f32),
    /// 0 bis 255
    Grass(u8),
    Relief(Relief),
}

/// Quadratisches Höhenbild in Metern, Norden oben
#[derive(Clone, Debug, PartialEq)]
pub struct Relief {
    pub side: usize,
    pub heights: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct Brush {
    pub tool: Tool,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// 0 ist eine harte Kante, 1 läuft bis zur Mitte weich aus.
    pub soft: f32,
}

/// Was vorher im Mod lag, damit man es zurücknehmen kann
pub struct Change {
    pub files: Vec<String>,
    pub notes: Vec<String>,
    before: Vec<(String, Option<Vec<u8>>)>,
}

impl Change {
    pub fn undo(&self, workspace: &Workspace) -> Result<()> {
        for (path, data) in &self.before {
            workspace.put_back(path, data.as_deref())?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub height: f32,
    pub material: u8,
    pub water: Option<f32>,
}

fn text(e: formats::Error) -> String {
    e.to_string()
}

/// Macht alles auf mehreren Kernen, die Reihenfolge bleibt.
fn spread<T: Sync, R: Send>(list: &[T], work: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let next = Mutex::new(0..list.len());
    let done = Mutex::new(Vec::new());
    let workers = thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 8));
    thread::scope(|scope| {
        for _ in 0..workers.min(list.len()) {
            scope.spawn(|| {
                let take = || next.lock().ok().and_then(|mut n| n.next());
                while let Some(i) = take() {
                    let result = work(&list[i]);
                    if let Ok(mut done) = done.lock() {
                        done.push((i, result));
                    }
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_default();
    done.sort_by_key(|d| d.0);
    if done.len() < list.len() {
        return Err("Something crashed while changing the ground".into());
    }
    done.into_iter().map(|d| d.1).collect()
}

fn near(tile: &Tile, x: f32, z: f32, reach: f32) -> bool {
    let reach = reach + tile.size * (0.5 + BORDER as f32 / 64.0);
    (tile.x - x).abs() <= reach && (tile.z - z).abs() <= reach
}

fn archive(field: &str, tile: &Tile, ending: &str) -> Option<GamePath> {
    let name = tile.archive()?;
    Some(GamePath(format!(
        "TerrainArc/{field}/{name}.{ending}.ta.zs"
    )))
}

/// Alle Kacheln von einem Gebiet zum Ansehen, jede grobe zeigt auf ihre vier feineren.
pub struct Field {
    pub name: String,
    pub tiles: Vec<Tile>,
    /// Reihenfolge: Nordwest, Nordost, Südwest, Südost
    pub children: Vec<[Option<usize>; 4]>,
    pub grounds: Vec<Material>,
    pub bottom: f32,
    pub height: f32,
}

pub struct Piece {
    pub heights: Heights,
    pub paint: Option<Paint>,
    pub water: Option<Water>,
}

impl Field {
    pub fn read(workspace: &Workspace, name: &str) -> Result<Self> {
        let Terrain { scene, bottom, .. } = Terrain::open(workspace, name)?;
        let key = |x: f32, z: f32, size: f32| (x.round() as i32, z.round() as i32, size as i32);
        let tiles = scene.tiles.iter().enumerate();
        let known: HashMap<_, usize> = tiles.map(|(i, t)| (key(t.x, t.z, t.size), i)).collect();
        let children = scene.tiles.iter().map(|t| {
            let (step, half) = (t.size / 4.0, t.size / 2.0);
            let sides = [(-step, -step), (step, -step), (-step, step), (step, step)];
            sides.map(|(x, z)| known.get(&key(t.x + x, t.z + z, half)).copied())
        });
        Ok(Self {
            name: name.to_owned(),
            children: children.collect(),
            tiles: scene.tiles,
            grounds: scene.grounds,
            bottom,
            height: scene.height,
        })
    }

    pub fn metres(&self, value: u16) -> f32 {
        f32::from(value) * self.height / 65535.0 + self.bottom
    }

    pub fn piece(&self, workspace: &Workspace, index: usize) -> Result<Piece> {
        let tile = self.tiles.get(index).ok_or("There is no ground here")?;
        let read = |ending: &str| {
            let path = archive(&self.name, tile, ending).ok_or("Broken tile name")?;
            workspace.read(&GamePath(format!("{}//{}.{ending}", path.0, tile.name)))
        };
        let mut heights = Heights::read(&read("hght")?).map_err(text)?;
        flatten_spikes(&mut heights.values, SIDE);
        Ok(Piece {
            heights,
            paint: read("mate").ok().and_then(|d| Paint::read(&d).ok()),
            water: read("water.extm").ok().and_then(|d| Water::read(&d).ok()),
        })
    }
}

/// Am Meer sind manche Höhen knapp unter null gerutscht und stehen deshalb ganz oben. Echte
/// Gipfel erkennt man daran, dass es daneben nicht gleich senkrecht runter geht.
fn flatten_spikes(values: &mut [u16], side: usize) {
    const TOP: u16 = 56_000;
    let mut seen = vec![false; values.len()];
    for start in 0..values.len() {
        if seen[start] || values[start] < TOP {
            continue;
        }
        seen[start] = true;
        let mut spike = vec![start];
        let mut is_spike = false;
        let mut next = 0;
        while let Some(&at) = spike.get(next) {
            next += 1;
            let (x, z) = (at % side, at / side);
            let around = [
                (x > 0).then(|| at - 1),
                (x + 1 < side).then_some(at + 1),
                (z > 0).then(|| at - side),
                (at + side < values.len()).then_some(at + side),
            ];
            for near in around.into_iter().flatten() {
                if values[near] < TOP {
                    is_spike |= values[near] < TOP / 2;
                } else if !seen[near] {
                    seen[near] = true;
                    spike.push(near);
                }
            }
        }
        if is_spike {
            spike.into_iter().for_each(|at| values[at] = 0);
        }
    }
}

type Work<'a> = &'a (dyn Fn(&Tile, &[u8]) -> Result<Option<Vec<u8>>> + Sync);

pub struct Terrain<'a> {
    workspace: &'a Workspace,
    field: &'a str,
    scene: Scene,
    /// Im Untergrund ist null nicht der Meeresspiegel.
    bottom: f32,
    /// Um so viel höher zählt dort die Kollision, das Spiel schiebt sie erst beim Laden runter.
    lifted: f32,
    /// Die feinsten Kacheln, die gebraucht wurden
    fine: HashMap<String, Heights>,
}

impl<'a> Terrain<'a> {
    /// `field` ist `MainField` oder `MinusField`.
    pub fn open(workspace: &'a Workspace, field: &'a str) -> Result<Self> {
        let path = GamePath(format!("TerrainArc/{field}.tscb"));
        Ok(Self {
            workspace,
            field,
            scene: Scene::read(&workspace.read(&path)?).map_err(text)?,
            bottom: if field == "MinusField" { -1300.0 } else { 0.0 },
            lifted: if field == "MinusField" { 200.0 } else { 0.0 },
            fine: HashMap::new(),
        })
    }

    /// Tiefste Höhe und wie viele Meter es von da nach oben geht
    pub fn range(&self) -> (f32, f32) {
        (self.bottom, self.scene.height)
    }

    fn tile(&self, x: f32, z: f32) -> Option<&Tile> {
        let inside = |t: &&Tile| (t.x - x).abs() <= t.size / 2.0 && (t.z - z).abs() <= t.size / 2.0;
        let tiles = self.scene.tiles.iter().filter(inside);
        tiles.min_by(|a, b| a.size.total_cmp(&b.size))
    }

    fn load(&mut self, x: f32, z: f32, reach: f32) -> Result<()> {
        let list: Vec<&Tile> = self.scene.tiles.iter().collect();
        let wanted = list.iter().filter(|t| {
            let clear =
                |t: &Tile| (t.x - x).abs() <= reach + t.size && (t.z - z).abs() <= reach + t.size;
            clear(t) && !self.fine.contains_key(&t.name)
        });
        // nur kacheln, die irgendwo wirklich die feinsten sind
        let wanted: Vec<&Tile> = wanted
            .filter(|t| {
                let quarter = t.size / 4.0;
                let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
                corners.iter().any(|(a, b)| {
                    let own = self.tile(t.x + a * quarter, t.z + b * quarter);
                    own.is_some_and(|own| own.name == t.name)
                })
            })
            .copied()
            .collect();
        let new = spread(&wanted, |tile| {
            let path = archive(self.field, tile, "hght").ok_or("Broken tile name")?;
            let inner = GamePath(format!("{}//{}.hght", path.0, tile.name));
            let heights = Heights::read(&self.workspace.read(&inner)?).map_err(text)?;
            Ok((tile.name.clone(), heights))
        })?;
        self.fine.extend(new);
        Ok(())
    }

    /// Höhe in Metern, vorher muss `load` gelaufen sein.
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        let tile = self.tile(x, z)?;
        let heights = self.fine.get(&tile.name)?;
        let at = |p: f32, middle: f32| {
            let at = (p - middle + tile.size / 2.0) / tile.size * 256.0 + BORDER as f32;
            let whole = (at.floor() as usize).min(SIDE - 2);
            (whole, at - whole as f32)
        };
        let ((x, a), (z, b)) = (at(x, tile.x), at(z, tile.z));
        let value = |x: usize, z: usize| f32::from(heights.values[z * SIDE + x]);
        let top = value(x, z) * (1.0 - a) + value(x + 1, z) * a;
        let bottom = value(x, z + 1) * (1.0 - a) + value(x + 1, z + 1) * a;
        let value = top * (1.0 - b) + bottom * b;
        Some(value * self.scene.height / 65535.0 + self.bottom)
    }

    pub fn look(&mut self, x: f32, z: f32) -> Result<Spot> {
        self.load(x, z, 0.0)?;
        let height = self.height(x, z).ok_or("There is no ground here")?;
        let tile = self.tile(x, z).ok_or("There is no ground here")?;
        let index = |side: usize| {
            let cells = (side - 2 * BORDER) as f32;
            let at = |p: f32, middle: f32| {
                let at = (p - middle + tile.size / 2.0) / tile.size * cells;
                at.round() as usize + BORDER
            };
            at(z, tile.z) * side + at(x, tile.x)
        };
        let inner = |ending: &str| {
            let path = archive(self.field, tile, ending)?;
            let inner = GamePath(format!("{}//{}.{ending}", path.0, tile.name));
            self.workspace.read(&inner).ok()
        };
        let paint = inner("mate").ok_or("The ground has no material here")?;
        let paint = Paint::read(&paint).map_err(text)?;
        let i = index(SIDE);
        let water = inner("water.extm").and_then(|w| Water::read(&w).ok());
        let water = water.map(|w| f32::from(w.cells[index(COARSE)][0]));
        Ok(Spot {
            height,
            // das oberste bit gehört nicht zur nummer
            material: 127
                & if paint.blend[i] > 127 {
                    paint.second[i]
                } else {
                    paint.first[i]
                },
            water: water.map(|w| w * self.scene.height / 65535.0 + self.bottom),
        })
    }

    /// Höhenbild vom Quadrat rund um eine Stelle
    pub fn relief(&mut self, x: f32, z: f32, radius: f32, side: usize) -> Result<Relief> {
        let side = side.clamp(2, 4096);
        self.load(x, z, radius)?;
        let step = radius * 2.0 / (side - 1) as f32;
        let heights = (0..side * side).map(|i| {
            let (a, b) = ((i % side) as f32, (i / side) as f32);
            self.height(x - radius + a * step, z - radius + b * step)
                .unwrap_or(0.0)
        });
        Ok(Relief {
            side,
            heights: heights.collect(),
        })
    }

    pub fn apply(&mut self, brush: &Brush) -> Result<Change> {
        let valid = [brush.x, brush.z, brush.radius, brush.soft];
        if valid.iter().any(|v| !v.is_finite()) || !(0.5..=1000.0).contains(&brush.radius) {
            return Err("The radius has to be between 0.5 and 1000 meters".into());
        }
        let mut notes = Vec::new();
        let changed = match brush.tool {
            Tool::Paint(_) => {
                self.change_tiles(brush, "mate", &|tile, data| paint(tile, data, brush))?
            }
            Tool::Water(level) => {
                let level = ((level - self.bottom) / self.scene.height * 65535.0).round();
                let level = level.clamp(0.0, 65535.0) as u16;
                self.change_tiles(brush, "water.extm", &|tile, data| {
                    water(tile, data, brush, level)
                })?
            }
            Tool::Grass(height) => self.change_tiles(brush, "grass.extm", &|tile, data| {
                grass(tile, data, brush, height)
            })?,
            _ => self.shape(brush, &mut notes)?,
        };
        if changed.is_empty() {
            return Err(match brush.tool {
                Tool::Water(_) => "The game has no water data here, so none can be changed",
                Tool::Grass(_) => "The game has no grass data here, so none can be changed",
                _ => "Nothing would change here",
            }
            .into());
        }
        let mut before = Vec::new();
        for (path, data) in &changed {
            before.push((path.0.clone(), self.workspace.own(&path.0)));
            if let Err(e) = self.workspace.write(path, data.clone()) {
                before.pop();
                let change = Change {
                    files: Vec::new(),
                    notes: Vec::new(),
                    before,
                };
                // halb geändert wäre schlimmer als gar nicht
                change.undo(self.workspace)?;
                return Err(e);
            }
        }
        self.fine.clear();
        Ok(Change {
            files: changed.into_iter().map(|c| c.0.0).collect(),
            notes,
            before,
        })
    }

    fn change_tiles(
        &self,
        brush: &Brush,
        ending: &str,
        work: Work<'_>,
    ) -> Result<Vec<(GamePath, Vec<u8>)>> {
        let mut groups: BTreeMap<String, Vec<&Tile>> = BTreeMap::new();
        let tiles = self.scene.tiles.iter();
        for tile in tiles.filter(|t| near(t, brush.x, brush.z, brush.radius)) {
            if let Some(path) = archive(self.field, tile, ending) {
                groups.entry(path.0).or_default().push(tile);
            }
        }
        let groups: Vec<_> = groups.into_iter().collect();
        let done = spread(&groups, |(path, tiles)| {
            let path = GamePath(path.clone());
            // wasser und gras gibt es nicht überall
            if !self.workspace.exists(&path) {
                return Ok(None);
            }
            let mut sarc = Sarc::parse(&self.workspace.read(&path)?).map_err(text)?;
            let mut changed = false;
            for tile in tiles {
                let name = format!("{}.{ending}", tile.name);
                let Some(file) = sarc.get(&name) else {
                    continue;
                };
                if let Some(new) = work(tile, &file.data)? {
                    sarc.set(&name, new);
                    changed = true;
                }
            }
            if !changed {
                return Ok(None);
            }
            Ok(Some((path, sarc.write().map_err(text)?)))
        })?;
        Ok(done.into_iter().flatten().collect())
    }

    fn shape(
        &mut self,
        brush: &Brush,
        notes: &mut Vec<String>,
    ) -> Result<Vec<(GamePath, Vec<u8>)>> {
        self.load(brush.x, brush.z, brush.radius * 1.5)?;
        let middle = self.height(brush.x, brush.z);
        let middle = middle.ok_or("There is no ground here")?;
        let (low, span) = (self.bottom, self.scene.height);
        let this = &*self;
        // so viele meter geht es an einer stelle hoch oder runter
        let lift = |x: f32, z: f32| -> f32 {
            let weight = brush.weight(x, z);
            let Some(old) = (weight > 0.0).then(|| this.height(x, z)).flatten() else {
                return 0.0;
            };
            let goal = match &brush.tool {
                Tool::Raise(by) => old + by,
                Tool::Flatten(to) => to.unwrap_or(middle),
                Tool::Smooth => {
                    let step = brush.radius / 8.0;
                    let around = (0..25).filter_map(|i| {
                        let (a, b) = ((i % 5) as f32 - 2.0, (i / 5) as f32 - 2.0);
                        this.height(x + a * step, z + b * step)
                    });
                    let (sum, count) = around.fold((0.0, 0.0), |s, h| (s.0 + h, s.1 + 1.0));
                    if count > 0.0 { sum / count } else { old }
                }
                Tool::Relief(relief) => relief.at(brush, x, z),
                _ => old,
            };
            (old + (goal - old) * weight).clamp(low, low + span) - old
        };
        let mut changed = self.change_tiles(brush, "hght", &|tile, data| {
            let mut heights = Heights::read(data).map_err(text)?;
            let old = heights.values.clone();
            for (i, value) in heights.values.iter_mut().enumerate() {
                // die erste spalte liest das spiel nicht richtig, die bleibt
                if i % SIDE == 0 {
                    continue;
                }
                let [x, z] = tile.place(i % SIDE, i / SIDE);
                let by = lift(x, z) / span * 65535.0;
                *value = (f32::from(*value) + by).round().clamp(0.0, 65535.0) as u16;
            }
            Ok((heights.values != old).then(|| heights.write()))
        })?;
        if changed.is_empty() {
            return Ok(changed);
        }
        let mut squares = Vec::new();
        let cell = |v: f32| (v / 250.0).floor() as i32;
        for z in cell(brush.z - brush.radius)..=cell(brush.z + brush.radius) {
            for x in cell(brush.x - brush.radius)..=cell(brush.x + brush.radius) {
                squares.push((x, z));
            }
        }
        let grounds = spread(&squares, |(x, z)| {
            let Some(path) = square(this.field, *x, *z) else {
                return Ok(None);
            };
            if !this.workspace.exists(&path) {
                return Ok(None);
            }
            let (left, up) = (*x as f32 * 250.0, *z as f32 * 250.0);
            let is_ground = |mesh: &havok::Collision| {
                let step = (mesh.vertices.len() / 200).max(1);
                let (mut fits, mut count) = (0, 0);
                for v in mesh.vertices.iter().step_by(step) {
                    // nicht geladene stellen kann man nicht vergleichen
                    if let Some(height) = this.height(v[0] + left, v[2] + up) {
                        count += 1;
                        fits += usize::from((height + this.lifted - v[1]).abs() < 1.5);
                    }
                }
                // unten sind auch decken und säulen mit drin
                fits * 8 > count
            };
            let data = this.workspace.read(&path)?;
            let new = havok::bend(&data, is_ground, |[x, y, z]| {
                let (x, z) = (x + left, z + up);
                let by = lift(x, z);
                if by == 0.0 {
                    return y;
                }
                // was weit über dem boden hängt, bleibt da
                let ground = this.height(x, z).map_or(y, |h| h + this.lifted);
                let far = (y - ground).abs();
                let fade = (by.abs() * 2.0).max(20.0);
                y + by * (1.0 - (far - 8.0) / fade).clamp(0.0, 1.0)
            });
            let new = new.map_err(|e| format!("{path}: {e}"))?;
            Ok(new.map(|new| (path, new)))
        })?;
        let grounds: Vec<_> = grounds.into_iter().flatten().collect();
        if grounds.is_empty() {
            notes.push("No ground collision was found here, so only the look changed".into());
        }
        changed.extend(grounds);
        let layer = if self.field == "MinusField" { 'U' } else { 'G' };
        changed.extend(Ground::lifted(self.workspace, layer, brush.edges(), &lift));
        Ok(changed)
    }
}

/// Kollision liegt in Stücken von 250 Metern.
fn square(field: &str, x: i32, z: i32) -> Option<GamePath> {
    let (x, z) = (x + 20, z + 16);
    if !(0..40).contains(&x) || !(0..32).contains(&z) {
        return None;
    }
    Some(GamePath(format!(
        "Phive/StaticCompoundBody/{field}/{field}_{}-{}_X{}_Z{}.Nin_NX_NVN.bphsc.zs",
        char::from(b'A' + (x / 4) as u8),
        z / 4 + 1,
        x % 4,
        z % 4
    )))
}

impl Brush {
    /// Links, oben, rechts, unten
    fn edges(&self) -> [f32; 4] {
        let r = self.radius;
        [self.x - r, self.z - r, self.x + r, self.z + r]
    }

    fn weight(&self, x: f32, z: f32) -> f32 {
        let (x, z) = ((x - self.x).abs(), (z - self.z).abs());
        let far = match self.tool {
            Tool::Relief(_) => x.max(z),
            _ => x.hypot(z),
        } / self.radius;
        if far > 1.0 {
            return 0.0;
        }
        let soft = self.soft.clamp(0.0, 1.0);
        if soft == 0.0 {
            return 1.0;
        }
        let t = ((1.0 - far) / soft).min(1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

impl Relief {
    /// Als graues Bild, schwarz ist `low` und weiß ist `low + span`.
    pub fn to_gray(&self, (low, span): (f32, f32)) -> Vec<u16> {
        let heights = self.heights.iter();
        heights
            .map(|h| ((h - low) / span * 65535.0).round().clamp(0.0, 65535.0) as u16)
            .collect()
    }

    pub fn from_gray(side: usize, values: &[u16], (low, span): (f32, f32)) -> Result<Self> {
        if side < 2 || values.len() != side * side {
            return Err("The height picture has to be a square".into());
        }
        let heights = values.iter();
        let heights = heights.map(|v| f32::from(*v) / 65535.0 * span + low);
        Ok(Self {
            side,
            heights: heights.collect(),
        })
    }

    fn at(&self, brush: &Brush, x: f32, z: f32) -> f32 {
        let last = (self.side - 1) as f32;
        let at = |p: f32, middle: f32| {
            let at = (p - middle + brush.radius) / (brush.radius * 2.0) * last;
            let at = at.clamp(0.0, last);
            let whole = (at.floor() as usize).min(self.side - 2);
            (whole, at - whole as f32)
        };
        let ((x, a), (z, b)) = (at(x, brush.x), at(z, brush.z));
        let value = |x: usize, z: usize| self.heights[z * self.side + x];
        let top = value(x, z) * (1.0 - a) + value(x + 1, z) * a;
        let bottom = value(x, z + 1) * (1.0 - a) + value(x + 1, z + 1) * a;
        top * (1.0 - b) + bottom * b
    }
}

fn paint(tile: &Tile, data: &[u8], brush: &Brush) -> Result<Option<Vec<u8>>> {
    let Tool::Paint(material) = brush.tool else {
        return Ok(None);
    };
    let mut paint = Paint::read(data).map_err(text)?;
    let old = paint.clone();
    for i in 0..SIDE * SIDE {
        let [x, z] = tile.place(i % SIDE, i / SIDE);
        let weight = brush.weight(x, z);
        if weight <= 0.0 {
            continue;
        }
        if paint.blend[i] > 127 {
            paint.first[i] = paint.second[i];
        }
        paint.second[i] = material;
        paint.blend[i] = (weight * 255.0).round() as u8;
    }
    Ok((paint != old).then(|| paint.write()))
}

fn coarse_place(tile: &Tile, i: usize) -> [f32; 2] {
    let step = tile.size / (COARSE - 2 * BORDER) as f32;
    let at = |i: usize, middle: f32| middle - tile.size / 2.0 + (i as f32 - BORDER as f32) * step;
    [at(i % COARSE, tile.x), at(i / COARSE, tile.z)]
}

fn water(tile: &Tile, data: &[u8], brush: &Brush, level: u16) -> Result<Option<Vec<u8>>> {
    let mut water = Water::read(data).map_err(text)?;
    let old = water.clone();
    for (i, cell) in water.cells.iter_mut().enumerate() {
        let [x, z] = coarse_place(tile, i);
        if brush.weight(x, z) > 0.0 {
            cell[0] = level;
            for flow in &mut cell[1..3] {
                if *flow == 0 {
                    // 0x8000 heißt keine strömung
                    *flow = 0x8000;
                }
            }
        }
    }
    Ok((water != old).then(|| water.write()))
}

fn grass(tile: &Tile, data: &[u8], brush: &Brush, height: u8) -> Result<Option<Vec<u8>>> {
    if data.len() != COARSE * COARSE * 4 {
        return Err("This is not a grass tile".into());
    }
    let mut new = data.to_vec();
    for (i, cell) in new.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let [x, z] = coarse_place(tile, i);
        // vorne steht nur die farbe, erst ganz hinten wie hoch es wächst
        let old = f32::from(cell[3]);
        cell[3] = (old + (f32::from(height) - old) * brush.weight(x, z)).round() as u8;
    }
    Ok((new != data).then_some(new))
}

#[cfg(test)]
mod tests {
    use super::flatten_spikes;

    #[test]
    fn only_wrong_peaks_disappear() {
        let mut sea = [3, 9, 0, 5, 65_530, 65_520, 2, 1, 4];
        flatten_spikes(&mut sea, 3);
        assert_eq!(sea, [3, 9, 0, 5, 0, 0, 2, 1, 4]);
        let mountain = [
            60_000, 61_000, 60_500, 62_000, 65_000, 64_500, 61_000, 63_000, 60_000,
        ];
        let mut same = mountain;
        flatten_spikes(&mut same, 3);
        assert_eq!(same, mountain);
    }
}
