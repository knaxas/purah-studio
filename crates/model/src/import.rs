use std::collections::{BTreeSet, HashMap};

use formats::{bytes::Reader, mcpk, mcpk::Triangles};

use crate::{
    Attribute, Error, Model, Result, Shape, fail,
    math::{self, Vec3},
};

/// Ein Netz von außen, schon im Raum des ganzen Modells
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub name: String,
    pub points: Vec<Vec3>,
    pub normals: Option<Vec<Vec3>>,
    /// Hinten steht -1 oder 1
    pub tangents: Option<Vec<[f32; 4]>>,
    pub maps: Vec<Vec<[f32; 2]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    /// Knochenname und Gewicht
    pub weights: Option<Vec<Vec<(String, f32)>>>,
    pub triangles: Vec<u32>,
    /// Einfachere Dreiecke für die Ferne, nach der ersten Stufe. Leer heißt überall gleich.
    pub levels: Vec<Vec<u32>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub replaced: Vec<String>,
    pub unchanged: Vec<String>,
    pub notes: Vec<String>,
}

impl Model {
    /// Tauscht alle Formen aus, zu denen ein Netz mit gleichem Namen da ist, und packt neu.
    pub fn replace_meshes(&self, meshes: &[Mesh]) -> Result<(Vec<u8>, Report)> {
        let mut report = Report::default();
        let mut body = self.body.clone();
        let mut notes = BTreeSet::new();
        for mesh in meshes {
            if !self.shapes.iter().any(|shape| shape.name == mesh.name) {
                let known: Vec<_> = self.shapes.iter().map(|s| s.name.as_str()).collect();
                notes.insert(format!(
                    "“{}” was skipped, the model only has: {}",
                    mesh.name,
                    known.join(", ")
                ));
            }
        }
        let mut lists: Vec<Triangles> = Vec::new();
        let mut index_size = 0;
        let mut vertices = Vec::new();
        for shape in &self.shapes {
            let mesh = meshes.iter().find(|mesh| mesh.name == shape.name);
            let start = vertices.len();
            match mesh {
                None => {
                    report.unchanged.push(shape.name.clone());
                    for (i, lod) in shape.lods.iter().enumerate() {
                        let mut indices = self.triangles(shape, i)?;
                        indices
                            .iter_mut()
                            .for_each(|index| *index -= lod.first as u32);
                        set_u32(&mut body, lod.at + 0x20, index_size);
                        let list = Triangles {
                            indices,
                            wide: lod.wide,
                        };
                        index_size += list.size().next_multiple_of(8);
                        lists.push(list);
                    }
                    for &(from, stride) in &shape.buffers {
                        let data = self.geometry.get(from..from + stride * shape.vertices);
                        vertices.extend(data.ok_or_else(|| damaged(shape))?);
                        vertices.resize(vertices.len().next_multiple_of(8), 0);
                    }
                }
                Some(mesh) => {
                    report.replaced.push(shape.name.clone());
                    let buffers = self.encode(shape, mesh, &mut notes)?;
                    let wide = mesh.points.len() > 0xffff;
                    let mut list = Triangles {
                        indices: mesh.triangles.clone(),
                        wide,
                    };
                    for (level, lod) in shape.lods.iter().enumerate() {
                        let next = level.checked_sub(1).and_then(|l| mesh.levels.get(l));
                        if let Some(next) = next.filter(|n| **n != list.indices) {
                            let indices = next.clone();
                            let old = std::mem::replace(&mut list, Triangles { indices, wide });
                            index_size += old.size().next_multiple_of(8);
                            lists.push(old);
                        }
                        set_u32(&mut body, lod.at + 0x20, index_size);
                        set_u32(&mut body, lod.at + 0x28, if list.wide { 2 } else { 1 });
                        set_u32(&mut body, lod.at + 0x2c, list.indices.len());
                        set_u32(&mut body, lod.at + 0x30, 0);
                        let parts = pointer(&body, lod.at)?;
                        for part in 0..lod.parts.len() {
                            let count = if part == 0 { list.indices.len() } else { 0 };
                            set_u32(&mut body, parts + part * 8, 0);
                            set_u32(&mut body, parts + part * 8 + 4, count);
                        }
                    }
                    index_size += list.size().next_multiple_of(8);
                    lists.push(list);
                    let sizes = pointer(&body, shape.vertex_at + 0x30)?;
                    for (i, buffer) in buffers.iter().enumerate() {
                        set_u32(&mut body, sizes + i * 16, buffer.len());
                        vertices.extend(buffer);
                        vertices.resize(vertices.len().next_multiple_of(8), 0);
                    }
                    set_u32(&mut body, shape.vertex_at + 0x50, mesh.points.len());
                    self.bounds(&mut body, shape, mesh)?;
                }
            }
            // die ecken liegen hinter allen dreiecken, das kommt unten noch dazu
            set_u32(&mut body, shape.vertex_at + 0x48, start);
        }
        if report.replaced.is_empty() {
            let known: Vec<_> = self.shapes.iter().map(|s| s.name.as_str()).collect();
            return fail(format!(
                "No mesh fits. The meshes in the file must be named like in the model: {}",
                known.join(", ")
            ));
        }
        for shape in &self.shapes {
            let start = Reader::little(&body).offset(shape.vertex_at + 0x48)?;
            set_u32(&mut body, shape.vertex_at + 0x48, start + index_size);
        }
        report.notes = notes.into_iter().collect();
        Ok((mcpk::pack(&body, &lists, &vertices)?, report))
    }

    fn encode(
        &self,
        shape: &Shape,
        mesh: &Mesh,
        notes: &mut BTreeSet<String>,
    ) -> Result<Vec<Vec<u8>>> {
        let name = &shape.name;
        let count = mesh.points.len();
        let whole = |list: &Vec<u32>| !list.is_empty() && list.len().is_multiple_of(3);
        if !whole(&mesh.triangles) || !mesh.levels.iter().all(whole) {
            return fail(format!("“{name}” has no triangles"));
        }
        let mut all = mesh.triangles.iter().chain(mesh.levels.iter().flatten());
        if all.any(|&i| i as usize >= count) {
            return fail(format!("“{name}” points to vertices that do not exist"));
        }
        if count >= 1 << 21 {
            return fail(format!("“{name}” has too many vertices"));
        }
        let old_points = self.placed(shape, "_p0", true).unwrap_or_default();
        let near = nearest(&old_points, &mesh.points);
        let skin = self.skinning(shape, mesh, &near, notes)?;
        // starre formen liegen im raum ihres knochens
        let own = math::invert(&self.placement(shape));
        let back: Vec<_> = match &skin {
            Some(skin) if shape.influences == 1 => {
                let inverse: Vec<_> = self.bones.iter().map(|b| math::invert(&b.world)).collect();
                skin.iter()
                    .map(|list| inverse[self.skin[list[0].0]])
                    .collect()
            }
            _ => vec![own; count],
        };
        let points: Vec<Vec3> = std::iter::zip(&mesh.points, &back)
            .map(|(p, m)| math::point(m, *p))
            .collect();
        let normals = match &mesh.normals {
            Some(normals) => normals.clone(),
            None => {
                notes.insert(format!("“{name}”: normals were calculated"));
                smooth_normals(&mesh.points, &mesh.triangles)
            }
        };
        let tangents = match (&mesh.tangents, mesh.maps.first()) {
            (Some(tangents), _) => tangents.clone(),
            (None, Some(map)) => make_tangents(&mesh.points, &normals, map, &mesh.triangles),
            (None, None) => vec![[1.0, 0.0, 0.0, 1.0]; count],
        };

        let maps: Vec<&str> = maps_of(shape).map(|a| a.name.as_str()).collect();
        let mut buffers: Vec<Vec<u8>> = shape
            .buffers
            .iter()
            .map(|(_, stride)| vec![0; stride * count])
            .collect();
        for attribute in &shape.attributes {
            let old = self.values(shape, attribute)?;
            let values = |i: usize| -> [f32; 4] {
                let turned = |v: Vec3, last: f32| {
                    let [x, y, z] = math::normalize(math::direction(&back[i], v));
                    [x, y, z, last]
                };
                let fallback = || old.get(near[i]).copied().unwrap_or_default();
                match attribute.name.as_str() {
                    "_p0" => [points[i][0], points[i][1], points[i][2], 1.0],
                    "_n0" => turned(normals[i], fallback()[3]),
                    "_t0" => {
                        let [x, y, z, side] = tangents[i];
                        turned([x, y, z], side)
                    }
                    "_c0" if mesh.colors.is_some() => mesh.colors.as_ref().unwrap()[i],
                    "_i0" | "_i1" | "_w0" | "_w1" => {
                        let Some(skin) = &skin else {
                            return fallback();
                        };
                        let from = if attribute.name.ends_with('1') { 4 } else { 0 };
                        std::array::from_fn(|k| match skin[i].get(from + k) {
                            Some(&(bone, _)) if attribute.name.starts_with("_i") => bone as f32,
                            Some(&(_, weight)) => weight,
                            None => 0.0,
                        })
                    }
                    other => {
                        let map = maps.iter().position(|map| *map == other);
                        match map.and_then(|map| mesh.maps.get(map)) {
                            Some(map) => [map[i][0], map[i][1], 0.0, 0.0],
                            None => fallback(),
                        }
                    }
                }
            };
            let (_, stride) = shape.buffers[attribute.buffer];
            // manche liegen halb übereinander, weil der letzte teil eh nie gelesen wird
            let others = shape
                .attributes
                .iter()
                .filter(|a| a.buffer == attribute.buffer);
            let next = others.map(|a| a.offset).filter(|&o| o > attribute.offset);
            let room = next.min().unwrap_or(stride).min(stride) - attribute.offset;
            let size = attribute.format.size().min(room);
            let mut cut = false;
            for i in 0..count {
                let value = values(i);
                let used = &value[..attribute.format.count()];
                cut |= !used.iter().all(|&part| attribute.format.can_hold(part));
                let at = i * stride + attribute.offset;
                let mut whole = [0; 16];
                attribute.format.write(value, &mut whole)?;
                buffers[attribute.buffer][at..at + size].copy_from_slice(&whole[..size]);
            }
            if cut && !matches!(attribute.name.as_str(), "_n0" | "_t0") {
                notes.insert(format!(
                    "“{name}”: some values of {} are outside of what the original format can store \
                     and were cut off",
                    attribute.name
                ));
            }
        }
        for (i, map) in maps.iter().enumerate() {
            if mesh.maps.get(i).is_none() {
                notes.insert(format!(
                    "“{name}”: {map} was taken from the nearest old vertex"
                ));
            }
        }
        Ok(buffers)
    }

    /// Je Punkt die Nummer in der Knochenliste und das Gewicht, so wie es das Spiel haben will
    fn skinning(
        &self,
        shape: &Shape,
        mesh: &Mesh,
        near: &[usize],
        notes: &mut BTreeSet<String>,
    ) -> Result<Option<Vec<Weights>>> {
        if shape.influences == 0 {
            return Ok(None);
        }
        let smooth = shape.influences > 1;
        let slots: HashMap<&str, usize> = self
            .skin
            .iter()
            .enumerate()
            .rev()
            .map(|(slot, &bone)| (self.bones[bone].name.as_str(), slot))
            .collect();
        let old = self.raw_weights(shape);
        let mut unknown = BTreeSet::new();
        let list = (0..mesh.points.len()).map(|i| {
            let mut list: Vec<(usize, f32)> = Vec::new();
            for (bone, weight) in mesh.weights.iter().flat_map(|w| &w[i]) {
                match slots.get(bone.as_str()) {
                    Some(&slot) if *weight > 0.0 => list.push((slot, *weight)),
                    None if *weight > 0.0 => _ = unknown.insert(bone.clone()),
                    _ => {}
                }
            }
            list.sort_by(|a, b| b.1.total_cmp(&a.1));
            list.truncate(shape.influences);
            if list.is_empty() {
                list = old
                    .get(near[i])
                    .filter(|l| !l.is_empty())
                    .cloned()
                    .unwrap_or_else(|| vec![(0, 1.0)]);
            }
            if smooth {
                even_out(&mut list, shape);
            }
            list
        });
        let list = list.collect();
        if mesh.weights.is_none() {
            notes.insert(format!(
                "“{}”: bone weights were taken from the nearest old vertex",
                shape.name
            ));
        }
        if !unknown.is_empty() {
            let unknown: Vec<_> = unknown.into_iter().take(8).collect();
            notes.insert(format!(
                "“{}”: the model does not deform with these bones, they were ignored: {}",
                shape.name,
                unknown.join(", ")
            ));
        }
        Ok(Some(list))
    }

    fn raw_weights(&self, shape: &Shape) -> Vec<Weights> {
        let mut out = vec![Vec::new(); shape.vertices];
        for set in 0..2 {
            let Some(bones) = self.attribute(shape, &format!("_i{set}")) else {
                continue;
            };
            let weights = self.attribute(shape, &format!("_w{set}"));
            for (i, list) in out.iter_mut().enumerate() {
                for k in (0..4).take_while(|k| set * 4 + k < shape.influences) {
                    let weight = weights.as_ref().map_or(1.0, |w| w[i][k]);
                    if weight > 0.0 {
                        list.push((bones[i][k] as usize, weight));
                    }
                }
            }
        }
        out
    }

    fn bounds(&self, body: &mut [u8], shape: &Shape, mesh: &Mesh) -> Result<()> {
        let inverse = math::invert(&self.placement(shape));
        let points: Vec<Vec3> = mesh
            .points
            .iter()
            .map(|p| math::point(&inverse, *p))
            .collect();
        let boxes = pointer(body, shape.at + 0x38)?;
        let circles = pointer(body, shape.at + 0x40)?;
        let r = Reader::little(body);
        let read = |at: usize| r.u32(at).map(f32::from_bits);
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for p in &points {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        if shape.influences > 0 {
            // verbiegt sich beim laufen, da lieber den alten kasten mit reinnehmen
            for k in 0..3 {
                let (middle, half) = (read(boxes + k * 4)?, read(boxes + 12 + k * 4)?);
                low[k] = low[k].min(middle - half);
                high[k] = high[k].max(middle + half);
            }
        }
        let middle: Vec3 = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
        let half: Vec3 = std::array::from_fn(|k| (high[k] - low[k]) / 2.0);
        let radius = math::dot(half, half).sqrt();
        let count: usize = shape.lods.iter().map(|lod| lod.parts.len() + 1).sum();
        for i in 0..count {
            for k in 0..3 {
                set_u32(body, boxes + i * 24 + k * 4, middle[k].to_bits() as usize);
                set_u32(
                    body,
                    boxes + i * 24 + 12 + k * 4,
                    half[k].to_bits() as usize,
                );
            }
        }
        // kugel gibts nur eine, egal wie viele stufen. direkt dahinter steht schon die dreiecksanzahl
        for (k, value) in [middle[0], middle[1], middle[2], radius]
            .into_iter()
            .enumerate()
        {
            set_u32(body, circles + k * 4, value.to_bits() as usize);
        }
        Ok(())
    }
}

/// Nummer in der Knochenliste und Gewicht
type Weights = Vec<(usize, f32)>;

/// UV-Karten in der Reihenfolge, in der sie auch in glTF landen
pub(crate) fn maps_of(shape: &Shape) -> impl Iterator<Item = &Attribute> {
    let is_map = |a: &&Attribute| a.name.starts_with("_u") || a.name.starts_with("bake");
    shape.attributes.iter().filter(is_map)
}

/// Zusammen müssen die gerundeten Gewichte genau 1 sein, sonst zerrt es die Haut auseinander.
fn even_out(list: &mut [(usize, f32)], shape: &Shape) {
    let sum: f32 = list.iter().map(|w| w.1).sum();
    let exact = shape
        .attributes
        .iter()
        .find(|a| a.name == "_w0")
        .is_some_and(|a| a.format.can_hold(2.0));
    for (_, weight) in list.iter_mut() {
        *weight /= sum;
        if !exact {
            *weight = (*weight * 255.0).round() / 255.0;
        }
    }
    let rest: f32 = list.iter().skip(1).map(|w| w.1).sum();
    list[0].1 = 1.0 - rest;
}

/// Zu jedem neuen Punkt den nächsten alten suchen, über ein Gitter
fn nearest(old: &[Vec3], new: &[Vec3]) -> Vec<usize> {
    if old.is_empty() {
        return vec![0; new.len()];
    }
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in old {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let size = (0..3).map(|k| high[k] - low[k]).fold(1e-6, f32::max);
    let steps = (old.len() as f32).cbrt().ceil().clamp(1.0, 64.0);
    let cell = size / steps;
    let place = |p: &Vec3| -> [i32; 3] {
        std::array::from_fn(|k| (((p[k] - low[k]) / cell).floor()).clamp(-1.0, steps + 1.0) as i32)
    };
    let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    for (i, p) in old.iter().enumerate() {
        grid.entry(place(p)).or_default().push(i);
    }
    let find = |p: &Vec3| {
        let middle = place(p);
        // außerhalb vom gitter zählt der abstand zum rand nicht mit, also zur not alle ansehen
        let inside = (0..3).all(|k| p[k] >= low[k] && p[k] <= high[k]);
        let mut best = (f32::MAX, 0);
        let test = |i: usize, best: &mut (f32, usize)| {
            let way = math::sub(old[i], *p);
            let distance = math::dot(way, way);
            if distance < best.0 {
                *best = (distance, i);
            }
        };
        if !inside {
            (0..old.len()).for_each(|i| test(i, &mut best));
            return best.1;
        }
        for ring in 0..=steps as i32 + 2 {
            for x in -ring..=ring {
                for y in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(y.abs()).max(z.abs()) != ring {
                            continue;
                        }
                        let key = [middle[0] + x, middle[1] + y, middle[2] + z];
                        for &i in grid.get(&key).into_iter().flatten() {
                            test(i, &mut best);
                        }
                    }
                }
            }
            if best.0 <= (ring as f32 * cell).powi(2) {
                break;
            }
        }
        best.1
    };
    new.iter().map(find).collect()
}

pub(crate) fn smooth_normals(points: &[Vec3], triangles: &[u32]) -> Vec<Vec3> {
    let mut out = vec![[0.0; 3]; points.len()];
    for corner in triangles.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|k| points[corner[k] as usize]);
        let normal = math::cross(math::sub(b, a), math::sub(c, a));
        for &i in corner {
            for k in 0..3 {
                out[i as usize][k] += normal[k];
            }
        }
    }
    out.into_iter().map(math::normalize).collect()
}

fn make_tangents(
    points: &[Vec3],
    normals: &[Vec3],
    map: &[[f32; 2]],
    triangles: &[u32],
) -> Vec<[f32; 4]> {
    let mut sums = vec![([0.0f32; 3], [0.0f32; 3]); points.len()];
    for corner in triangles.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|k| corner[k] as usize);
        let (e1, e2) = (
            math::sub(points[b], points[a]),
            math::sub(points[c], points[a]),
        );
        let (u1, v1) = (map[b][0] - map[a][0], map[b][1] - map[a][1]);
        let (u2, v2) = (map[c][0] - map[a][0], map[c][1] - map[a][1]);
        let area = u1 * v2 - u2 * v1;
        if area.abs() < 1e-20 {
            continue;
        }
        for i in [a, b, c] {
            for k in 0..3 {
                sums[i].0[k] += (e1[k] * v2 - e2[k] * v1) / area;
                sums[i].1[k] += (e2[k] * u1 - e1[k] * u2) / area;
            }
        }
    }
    std::iter::zip(sums, normals)
        .map(|((t, b), &n)| {
            let along = math::dot(n, t);
            let mut flat = math::normalize(std::array::from_fn(|k| t[k] - n[k] * along));
            if math::dot(flat, flat) < 0.5 {
                let other = if n[0].abs() < 0.9 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                flat = math::normalize(math::cross(n, other));
            }
            // v läuft nach unten, darum andersrum als man denkt
            let side = if math::dot(math::cross(n, flat), b) < 0.0 {
                1.0
            } else {
                -1.0
            };
            [flat[0], flat[1], flat[2], side]
        })
        .collect()
}

fn damaged(shape: &Shape) -> Error {
    Error(format!("The mesh {} is damaged", shape.name))
}

fn pointer(body: &[u8], at: usize) -> Result<usize> {
    Ok(Reader::little(body).u64(at)? as usize)
}

fn set_u32(body: &mut [u8], at: usize, value: usize) {
    body[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculated_tangents_match_the_originals() {
        let Some(dumps) = std::env::var_os("PURAH_TEST_DUMPS") else {
            return;
        };
        if crate::unpack::program().is_none() {
            return;
        }
        let folder = std::path::Path::new(&dumps).join("Dump_1.2.1/romfs/Model");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|f| f.extension().is_some_and(|e| e == "mc"))
            .collect();
        files.sort();
        let (mut same, mut near, mut all) = (0, 0, 0);
        for path in files.iter().step_by(400) {
            for model in Model::open(&std::fs::read(path).unwrap()).unwrap() {
                for shape in &model.shapes {
                    let raw = model.attribute(shape, "_t0");
                    let parts = ["_p0", "_n0", "_t0"].map(|n| model.placed(shape, n, n == "_p0"));
                    let (Some(raw), [Some(p), Some(n), Some(t)]) = (raw, parts) else {
                        continue;
                    };
                    let Some(map) = maps_of(shape).next() else {
                        continue;
                    };
                    let map = model.values(shape, map).unwrap();
                    let map: Vec<[f32; 2]> = map.iter().map(|v| [v[0], v[1]]).collect();
                    let new = make_tangents(&p, &n, &map, &model.triangles(shape, 0).unwrap());
                    for i in 0..new.len() {
                        let [x, y, z, side] = new[i];
                        all += 1;
                        same += usize::from((side < 0.0) == (raw[i][3] < 0.0));
                        near += usize::from(math::dot([x, y, z], t[i]) > 0.8);
                    }
                }
            }
        }
        eprintln!("Tangenten: {all}, Seite gleich {same}, Richtung gleich {near}");
        assert!(same * 4 > all * 3 && near * 4 > all * 3);
    }
}
