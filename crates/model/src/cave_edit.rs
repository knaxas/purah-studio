//! Höhlen umbauen: geänderte Netze auf die Zellen verteilen und die Dateien neu packen
use std::collections::{BTreeMap, BTreeSet, HashMap};

use formats::mcpk;

use crate::{
    Result,
    cave::{Cave, Chunk, Node, POINT, Part, Raw, raw},
    fail,
    import::{Mesh, smooth_normals},
    math::{self, Vec3},
};

/// Größer als das macht das Spiel den Platz für eine Datei nie.
const ROOM: usize = 1 << 20;
const SMALL_ROOM: usize = 1 << 16;

/// Dreieck in Schritten der Zelle
type Face = [Raw; 3];

/// Eine geänderte Höhle
pub struct Changed {
    /// Das neue `C.crbin`
    pub table: Vec<u8>,
    /// Nummer und Inhalt der neuen `.chunk`-Dateien
    pub chunks: Vec<(usize, Vec<u8>)>,
    /// So viele Zellen sind anders, die groben nicht mitgezählt
    pub cells: usize,
}

/// Findet den nächsten Punkt, ohne alle durchzugehen
struct Near {
    cells: HashMap<Raw, Vec<u32>>,
    points: Vec<Raw>,
    step: i32,
}

impl Near {
    fn new(points: Vec<Raw>) -> Self {
        let step = 256;
        let mut cells: HashMap<Raw, Vec<u32>> = HashMap::new();
        for (i, p) in points.iter().enumerate() {
            let cell = p.map(|v| v.div_euclid(step));
            cells.entry(cell).or_default().push(i as u32);
        }
        Self {
            cells,
            points,
            step,
        }
    }

    fn find(&self, p: Raw) -> Option<(usize, i64)> {
        let middle = p.map(|v| v.div_euclid(self.step));
        let mut best: Option<(usize, i64)> = None;
        for ring in 0..=40i32 {
            // ein ring weiter kann nichts näheres mehr kommen
            let safe = i64::from((ring - 1).max(0) * self.step).pow(2);
            if best.is_some_and(|b| b.1 <= safe) {
                break;
            }
            for x in -ring..=ring {
                for y in -ring..=ring {
                    let edge = x.abs() == ring || y.abs() == ring;
                    let step = if edge || ring == 0 { 1 } else { ring * 2 };
                    let mut z = -ring;
                    while z <= ring {
                        let cell = [middle[0] + x, middle[1] + y, middle[2] + z];
                        for &i in self.cells.get(&cell).into_iter().flatten() {
                            let far = far(self.points[i as usize], p);
                            if best.is_none_or(|b| far < b.1) {
                                best = Some((i as usize, far));
                            }
                        }
                        z += step;
                    }
                }
            }
        }
        best
    }
}

fn far(a: Raw, b: Raw) -> i64 {
    (0..3).map(|k| i64::from(a[k] - b[k]).pow(2)).sum()
}

fn middle(face: &Face) -> Raw {
    std::array::from_fn(|k| (face[0][k] + face[1][k] + face[2][k]) / 3)
}

/// Egal, bei welcher Ecke das Dreieck anfängt
fn turned(face: Face) -> Face {
    let first = (0..3).min_by_key(|i| face[*i]).unwrap_or(0);
    [face[first], face[(first + 1) % 3], face[(first + 2) % 3]]
}

fn empty(face: &Face) -> bool {
    face[0] == face[1] || face[1] == face[2] || face[2] == face[0]
}

/// Richtung in zweimal 7 Bit: auf ein Achteck gelegt und die Rückseite nach außen geklappt
fn direction(n: Vec3) -> u32 {
    let sum = n.iter().map(|v| v.abs()).sum::<f32>().max(1e-9);
    let (x, y) = (n[0] / sum, n[1] / sum);
    let flip = |a: f32, b: f32| (1.0 - b.abs()) * if a < 0.0 { -1.0 } else { 1.0 };
    let (x, y) = if n[2] < 0.0 {
        (flip(x, y), flip(y, x))
    } else {
        (x, y)
    };
    let small = |v: f32| ((v + 1.0) * 63.5).round().clamp(0.0, 127.0) as u32;
    small(x) | small(y) << 7
}

/// Ein Punkt am neuen Platz, Material und Farbe kommen vom alten. `rough` ist derselbe Platz in
/// der Zelle darüber, dorthin rutscht er beim Weggehen.
fn moved(old: &[u32; 7], rough: Raw, place: Raw, normal: Vec3) -> [u32; 7] {
    let mut out = *old;
    for (at, place) in [(1, rough), (4, place)] {
        let [x, y, z] = place.map(|v| v as u32);
        out[at] = out[at] & 63 | x << 6 | y << 19;
        out[at + 1] = out[at + 1] & !0x1fff | z;
        out[at + 2] = out[at + 2] & !0x3fff | direction(normal);
    }
    out
}

/// Punkte und Dreiecke von einem Teil, noch ohne Platz in der Datei
struct Piece {
    points: Vec<[u32; 7]>,
    triangles: Vec<u32>,
}

/// Der Teil mit allen Dreiecken und die Stücke daraus, nach Art getrennt
struct Slot {
    whole: usize,
    kinds: Vec<usize>,
}

struct Edit<'a> {
    cave: &'a Cave,
    chunks: BTreeMap<usize, Chunk>,
    /// Neuer Inhalt pro Teil, dazu wie viele Dreiecke jede Art hat
    new: HashMap<usize, (Piece, Vec<usize>)>,
}

impl Edit<'_> {
    fn indices(&self, part: &Part) -> Result<&[u16]> {
        let words = self.chunks.get(&part.chunk).map(|c| &c.words);
        let end = part.first + part.triangles * 3;
        match words.and_then(|w| w.get(part.first..end)) {
            Some(list) => Ok(list),
            None => fail("A part of this cave is outside of its file"),
        }
    }

    fn faces(&self, part: &Part) -> Result<Vec<Face>> {
        let points = &self.chunks[&part.chunk].points;
        let corner = |i: &u16| points.get(usize::from(*i)).map(raw);
        let list = self.indices(part)?.as_chunks::<3>().0.iter();
        let faces = list.map(|t| {
            let [a, b, c] = t.each_ref().map(corner);
            Some([a?, b?, c?])
        });
        let faces: Option<Vec<Face>> = faces.collect();
        faces.map_or_else(|| fail("A part of this cave is outside of its file"), Ok)
    }

    fn slots(&self, node: usize) -> Result<Vec<Slot>> {
        let node = &self.cave.nodes[node];
        let mut slots: Vec<Slot> = node
            .parts
            .clone()
            .map(|whole| Slot {
                whole,
                kinds: Vec::new(),
            })
            .collect();
        for kind in node.kinds.clone() {
            let own = &self.cave.parts[kind];
            let slot = slots.iter_mut().find(|s| {
                let all = &self.cave.parts[s.whole];
                all.chunk == own.chunk
                    && own.first >= all.first
                    && own.first + own.triangles * 3 <= all.first + all.triangles * 3
            });
            match slot {
                Some(slot) => slot.kinds.push(kind),
                None => return fail("The parts of this cave have an unknown layout"),
            }
        }
        for slot in &mut slots {
            if slot.kinds.is_empty() {
                slot.kinds.push(slot.whole);
            }
            slot.kinds.sort_by_key(|k| self.cave.parts[*k].first);
        }
        Ok(slots)
    }

    /// Gibt einer Zelle neue Dreiecke. Jedes nimmt sein Aussehen vom nächsten alten.
    fn fill(&mut self, node: usize, slots: &[Slot], faces: &[Face]) -> Result<()> {
        let mut owners = Vec::new();
        let mut exact: HashMap<Face, (usize, usize)> = HashMap::new();
        let mut middles = Vec::new();
        for (s, slot) in slots.iter().enumerate() {
            for (k, kind) in slot.kinds.iter().enumerate() {
                for face in self.faces(&self.cave.parts[*kind])? {
                    exact.insert(turned(face), (s, k));
                    middles.push(middle(&face));
                    owners.push((s, k));
                }
            }
        }
        let near = Near::new(middles);
        let mut lists: Vec<Vec<Vec<Face>>> = slots
            .iter()
            .map(|s| vec![Vec::new(); s.kinds.len()])
            .collect();
        for face in faces.iter().filter(|f| !empty(f)) {
            let own = exact.get(&turned(*face)).copied();
            let own = own.or_else(|| Some(owners[near.find(middle(face))?.0]));
            let (s, k) = own.unwrap_or_default();
            lists[s][k].push(*face);
        }
        for (slot, lists) in slots.iter().zip(lists) {
            let piece = self.piece(node, slot, lists)?;
            self.new.insert(slot.whole, piece);
        }
        Ok(())
    }

    fn piece(
        &self,
        node: usize,
        slot: &Slot,
        lists: Vec<Vec<Face>>,
    ) -> Result<(Piece, Vec<usize>)> {
        let whole = &self.cave.parts[slot.whole];
        let old = &self.chunks[&whole.chunk].points;
        let used: BTreeSet<u16> = self.indices(whole)?.iter().copied().collect();
        let used: Vec<usize> = used.into_iter().map(usize::from).collect();
        let near = Near::new(used.iter().map(|i| raw(&old[*i])).collect());
        let known: BTreeSet<Face> = self.faces(whole)?.into_iter().map(turned).collect();
        // wo nur alte dreiecke hängen, bleibt der punkt ganz genau so
        let mut touched: BTreeSet<Raw> = BTreeSet::new();
        for face in lists
            .iter()
            .flatten()
            .filter(|f| !known.contains(&turned(**f)))
        {
            touched.extend(face);
        }
        let mut numbers: HashMap<Raw, u32> = HashMap::new();
        let mut places: Vec<Raw> = Vec::new();
        let mut triangles = Vec::new();
        let mut counts = Vec::new();
        for list in &lists {
            // ganz leere stücke mag das spiel vielleicht nicht, also eins ohne fläche
            let corner = places
                .first()
                .copied()
                .or(used.first().map(|i| raw(&old[*i])));
            let flat = [[corner.unwrap_or_default(); 3]];
            let list: &[Face] = if list.is_empty() { &flat } else { list };
            counts.push(list.len());
            for place in list.iter().flatten() {
                let next = places.len() as u32;
                let index = *numbers.entry(*place).or_insert(next);
                if index == next {
                    places.push(*place);
                }
                triangles.push(index);
            }
        }
        let own = &self.cave.nodes[node];
        let grid = self.cave.grid(own);
        let above = match own.level {
            0 => self.cave.grid(own),
            _ => self.cave.grid(&Node {
                place: own.place.map(|v| v / 2),
                level: own.level - 1,
                ..own.clone()
            }),
        };
        let world: Vec<Vec3> = places.iter().map(|p| grid.world(*p)).collect();
        let normals = smooth_normals(&world, &triangles);
        let points = places
            .iter()
            .zip(&world)
            .zip(normals)
            .map(|((place, p), normal)| {
                let from = near.find(*place);
                let from = from.map_or([0; 7], |(i, _)| old[used[i]]);
                match raw(&from) == *place && !touched.contains(place) {
                    true => from,
                    false => moved(&from, above.raw(*p).unwrap_or(*place), *place, normal),
                }
            });
        let points = points.collect();
        Ok((Piece { points, triangles }, counts))
    }
}

/// Weniger Dreiecke für die Ferne, der Rand bleibt möglichst stehen
fn simpler(points: &[Vec3], triangles: &[u32], wanted: usize) -> Vec<u32> {
    if triangles.len() / 3 <= wanted {
        return triangles.to_vec();
    }
    let run =
        |options| meshopt::simplify_decoder(triangles, points, wanted * 3, 0.2, options, None);
    let careful = run(meshopt::SimplifyOptions::LockBorder);
    if careful.len() <= wanted * 3 * 5 / 4 {
        return careful;
    }
    let bold = run(meshopt::SimplifyOptions::None);
    if bold.len() < careful.len() {
        bold
    } else {
        careful
    }
}

impl Cave {
    /// Baut die Höhle aus den Netzen von `meshes(.., None, true)` neu. Heißen sie noch wie beim
    /// Speichern, geht jedes an seinen alten Platz, sonst entscheidet, wo es liegt.
    pub fn replace(
        &self,
        table: &[u8],
        load: impl Fn(usize) -> Result<Vec<u8>> + Sync,
        meshes: &[Mesh],
    ) -> Result<Changed> {
        if self.is_depths() {
            return fail("The Depths cannot be replaced");
        }
        let mut chunks = BTreeMap::new();
        for i in 0..self.chunks {
            chunks.insert(i, Chunk::open(self.id, &load(i)?)?);
        }
        let mut edit = Edit {
            cave: self,
            chunks,
            new: HashMap::new(),
        };
        let leaves: Vec<usize> = (0..self.nodes.len())
            .filter(|i| self.nodes[*i].children.is_empty())
            .collect();
        let order: Vec<(usize, usize)> = leaves
            .iter()
            .flat_map(|n| self.nodes[*n].parts.clone().map(move |p| (*n, p)))
            .collect();
        let named = |mesh: &Mesh| {
            let name = mesh.name.split('.').next()?;
            let number: usize = name.strip_prefix("Cave_")?.parse().ok()?;
            order.get(number).copied()
        };
        let homes: Option<Vec<(usize, usize)>> = meshes.iter().map(named).collect();
        let mut wanted: BTreeMap<usize, Vec<Face>> = BTreeMap::new();
        for &leaf in &leaves {
            wanted.insert(leaf, Vec::new());
        }
        // ohne namen zeigt das alte dreieck an derselben stelle, wohin es gehört
        let rough = |p: Vec3| p.map(|v| (v * 40.0).round() as i32);
        let mut places: HashMap<Face, usize> = HashMap::new();
        if homes.is_none() {
            for &leaf in &leaves {
                let grid = self.grid(&self.nodes[leaf]);
                for part in &self.parts[self.nodes[leaf].parts.clone()] {
                    for face in edit.faces(part)? {
                        places.insert(turned(face.map(|p| rough(grid.world(p)))), leaf);
                    }
                }
            }
        }
        for (m, mesh) in meshes.iter().enumerate() {
            for corners in mesh.triangles.as_chunks::<3>().0 {
                let corners = corners.map(|i| mesh.points[i as usize]);
                let home = match &homes {
                    Some(homes) => Some(homes[m].0),
                    None => places.get(&turned(corners.map(rough))).copied(),
                };
                if !self.settle(&leaves, home, corners, 0, &mut wanted) {
                    let p = corners[0];
                    return fail(format!(
                        "The triangle at {:.0}, {:.0}, {:.0} is too far away from the cave",
                        p[0], p[1], p[2]
                    ));
                }
            }
        }
        let mut changed = BTreeSet::new();
        for (&leaf, faces) in &wanted {
            let mut old = Vec::new();
            for part in &self.parts[self.nodes[leaf].parts.clone()] {
                old.extend(edit.faces(part)?.into_iter().map(turned));
            }
            let mut new: Vec<Face> = faces.iter().map(|f| turned(*f)).collect();
            // was schon im original keine fläche hat, wirft blender gern weg
            old.retain(|f| !empty(f));
            new.retain(|f| !empty(f));
            old.sort_unstable();
            new.sort_unstable();
            if old != new {
                changed.insert(leaf);
            }
        }
        if changed.is_empty() {
            return fail("Nothing in this cave is different");
        }
        let mut boxes: HashMap<usize, (Vec3, Vec3)> = HashMap::new();
        for &leaf in &changed {
            let slots = edit.slots(leaf)?;
            edit.fill(leaf, &slots, &wanted[&leaf])?;
        }
        // jede gröbere stufe darüber zeigt dieselbe stelle, also auch neu
        let above: Vec<usize> = (0..self.nodes.len())
            .filter(|n| {
                !self.nodes[*n].children.is_empty() && !changed.is_disjoint(&self.below(*n))
            })
            .collect();
        for &node in changed.iter().chain(&above) {
            let mut numbers: HashMap<[u32; 3], u32> = HashMap::new();
            let (mut points, mut triangles) = (Vec::new(), Vec::new());
            for leaf in self.below(node) {
                let grid = self.grid(&self.nodes[leaf]);
                for place in wanted[&leaf].iter().filter(|f| !empty(f)).flatten() {
                    let p = grid.world(*place);
                    // benachbarte zellen haben denselben punkt mit rundungsfehler
                    let key = p.map(|v| (v * 64.0).round() as i32 as u32);
                    let next = points.len() as u32;
                    let index = *numbers.entry(key).or_insert(next);
                    if index == next {
                        points.push(p);
                    }
                    triangles.push(index);
                }
            }
            if !points.is_empty() {
                boxes.insert(node, corners(&points));
            }
            if changed.contains(&node) {
                continue;
            }
            let slots = edit.slots(node)?;
            let before: usize = slots.iter().map(|s| self.parts[s.whole].triangles).sum();
            let list = simpler(&points, &triangles, before.max(12));
            let grid = self.grid(&self.nodes[node]);
            let faces = list.as_chunks::<3>().0.iter().filter_map(|t| {
                let [a, b, c] = t.map(|i| grid.raw(points[i as usize]));
                Some([a?, b?, c?])
            });
            let faces: Vec<Face> = faces.collect();
            edit.fill(node, &slots, &faces)?;
        }
        let (table, chunks) = self.write(table, &edit, &boxes)?;
        Ok(Changed {
            table,
            chunks,
            cells: changed.len(),
        })
    }

    /// Alle feinsten Zellen unter dieser hier
    fn below(&self, node: usize) -> BTreeSet<usize> {
        let mut todo = vec![node];
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        while let Some(n) = todo.pop() {
            if !seen.insert(n) {
                continue;
            }
            match self.nodes[n].children.is_empty() {
                true => _ = out.insert(n),
                false => todo.extend(self.nodes[n].children.clone()),
            }
        }
        out
    }

    /// Sucht für ein Dreieck eine Zelle, in die es passt. Zu große werden halbiert.
    fn settle(
        &self,
        leaves: &[usize],
        home: Option<usize>,
        corners: [Vec3; 3],
        deep: usize,
        wanted: &mut BTreeMap<usize, Vec<Face>>,
    ) -> bool {
        let fits = |leaf: usize| -> Option<Face> {
            let grid = self.grid(&self.nodes[leaf]);
            let [a, b, c] = corners.map(|p| grid.raw(p));
            Some([a?, b?, c?])
        };
        let mut found = home.and_then(|leaf| Some((leaf, fits(leaf)?)));
        if found.is_none() {
            let p = std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f32>() / 3.0);
            let fitting = leaves.iter().filter_map(|&leaf| Some((leaf, fits(leaf)?)));
            found = fitting.min_by(|a, b| self.distance(a.0, p).total_cmp(&self.distance(b.0, p)));
        }
        if let Some((leaf, face)) = found {
            wanted.entry(leaf).or_default().push(face);
            return true;
        }
        if deep > 14 || corners.iter().flatten().any(|v| !v.is_finite()) {
            return false;
        }
        let long = |i: usize| math::distance(corners[i], corners[(i + 1) % 3]);
        let i = (0..3)
            .max_by(|a, b| long(*a).total_cmp(&long(*b)))
            .unwrap_or(0);
        let [a, b, c] = [corners[i], corners[(i + 1) % 3], corners[(i + 2) % 3]];
        let half = std::array::from_fn(|k| (a[k] + b[k]) / 2.0);
        self.settle(leaves, home, [a, half, c], deep + 1, wanted)
            && self.settle(leaves, home, [half, b, c], deep + 1, wanted)
    }

    /// Wie weit ein Punkt außerhalb der Zelle liegt, innen ist das 0
    fn distance(&self, leaf: usize, p: Vec3) -> f32 {
        let grid = self.grid(&self.nodes[leaf]);
        let far = |k: usize| {
            let low = grid.base[k];
            (low - p[k]).max(p[k] - low - grid.size).max(0.0)
        };
        let far: Vec3 = std::array::from_fn(far);
        math::dot(far, far)
    }

    #[allow(clippy::type_complexity)]
    fn write(
        &self,
        table: &[u8],
        edit: &Edit,
        boxes: &HashMap<usize, (Vec3, Vec3)>,
    ) -> Result<(Vec<u8>, Vec<(usize, Vec<u8>)>)> {
        let mut table = table.to_vec();
        let mut set = |at: usize, v: u32| table[at..at + 4].copy_from_slice(&v.to_le_bytes());
        for (node, (low, high)) in boxes {
            let at = self.tables.boxes + node * 24;
            for (k, v) in low.iter().chain(high).enumerate() {
                set(at + k * 4, v.to_bits());
            }
        }
        let touched: BTreeSet<usize> = edit.new.keys().map(|p| self.parts[*p].chunk).collect();
        let mut chunks = Vec::new();
        for number in touched {
            let old = &edit.chunks[&number].points;
            let mut points: Vec<[u32; 7]> = Vec::new();
            let mut words: Vec<u16> = Vec::new();
            let mut numbers: HashMap<u16, u32> = HashMap::new();
            // neuer anfang und neue länge, der anfang noch ohne die punkte davor
            let mut places: Vec<(usize, usize, usize)> = Vec::new();
            for node in 0..self.nodes.len() {
                for slot in edit.slots(node)? {
                    let whole = &self.parts[slot.whole];
                    if whole.chunk != number {
                        continue;
                    }
                    let start = words.len();
                    if let Some((piece, counts)) = edit.new.get(&slot.whole) {
                        let first = points.len() as u32;
                        points.extend(&piece.points);
                        words.extend(piece.triangles.iter().map(|i| (first + i) as u16));
                        let mut at = start;
                        for (kind, count) in slot.kinds.iter().zip(counts) {
                            places.push((*kind, at, *count));
                            at += count * 3;
                        }
                        places.push((slot.whole, start, counts.iter().sum()));
                    } else {
                        for index in edit.indices(whole)? {
                            let next = points.len() as u32;
                            let new = *numbers.entry(*index).or_insert(next);
                            if new == next {
                                points.push(old[usize::from(*index)]);
                            }
                            words.push(new as u16);
                        }
                        for kind in slot.kinds.iter().chain([&slot.whole]) {
                            let own = &self.parts[*kind];
                            places.push((*kind, start + own.first - whole.first, own.triangles));
                        }
                    }
                    if points.len() > 1 << 16 {
                        return fail("Too many points in one part of the cave, make it simpler");
                    }
                }
            }
            if !points.len().is_multiple_of(2) {
                points.push(points[0]);
            }
            let size = points.len() * POINT;
            let room = match size + words.len() * 2 {
                0..=SMALL_ROOM => SMALL_ROOM,
                n if n <= ROOM => ROOM,
                n => {
                    return fail(format!(
                        "This part of the cave got too detailed, make it {} % simpler",
                        (n - ROOM) * 100 / n + 1
                    ));
                }
            };
            let at = self.tables.rooms + number * 8;
            let before = u32::from_le_bytes(table[at..at + 4].try_into().expect("4 Bytes"));
            let room = room.max(before as usize);
            let mut set = |at: usize, v: u32| table[at..at + 4].copy_from_slice(&v.to_le_bytes());
            set(at, room as u32);
            for (part, first, count) in places {
                set(self.tables.parts + part * 12, (size / 2 + first) as u32);
                set(self.tables.parts + part * 12 + 4, count as u32);
            }
            let bytes: Vec<u8> = points
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let data = mcpk::pack_chunk(self.id, room, &bytes, &words)
                .map_err(|e| crate::Error(e.to_string()))?;
            chunks.push((number, data));
        }
        Ok((table, chunks))
    }
}

fn corners(points: &[Vec3]) -> (Vec3, Vec3) {
    let start = ([f32::MAX; 3], [f32::MIN; 3]);
    points.iter().fold(start, |(low, high), p| {
        (
            std::array::from_fn(|k| low[k].min(p[k])),
            std::array::from_fn(|k| high[k].max(p[k])),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_stay_close() {
        for n in [
            [0.0, 1.0, 0.0],
            [0.6, 0.0, -0.8],
            [-0.5, -0.7, 0.51],
            [0.3, -0.3, -0.9],
        ] {
            let n = math::normalize(n);
            let packed = direction(n);
            let [x, y] = [packed & 127, packed >> 7].map(|v| v as f32 / 63.5 - 1.0);
            let z = 1.0 - x.abs() - y.abs();
            let fold = (-z).max(0.0);
            let back = math::normalize([x - fold * x.signum(), y - fold * y.signum(), z]);
            assert!(math::dot(n, back) > 0.995, "{n:?} {back:?}");
        }
    }

    #[test]
    fn nearest_point_is_really_the_nearest() {
        let points: Vec<Raw> = (0..500)
            .map(|i| [i * 37 % 4000, i * 91 % 3000, i * 53 % 5000])
            .collect();
        let near = Near::new(points.clone());
        for p in [[0, 0, 0], [8000, 8000, 8000], [1234, 567, 3210]] {
            let best = points.iter().map(|o| far(*o, p)).min().unwrap();
            assert_eq!(near.find(p).unwrap().1, best);
        }
    }
}
