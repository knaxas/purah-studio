//! Fremde 3D-Modelle: einlesen und so hinbiegen, dass sie auf ein Skelett aus dem Spiel passen
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use ufbx::{CoordinateAxes, LoadOpts};

use crate::{
    Bone, Error, Mesh, Model, Result, fail, files, gltf,
    math::{self, Matrix, Vec3},
    more_bones::{self, NewBone},
    reduce, render,
    rig::{self, Rig},
    roles::{self, Limbs, Role},
};

/// Was besser ist, steht weiter vorne. In einem ZIP mit mehreren gewinnt das erste.
pub const ENDINGS: [&str; 20] = [
    "glb", "gltf", "vrm", "fbx", "dae", "usdz", "usdc", "usda", "usd", "pmx", "pmd", "psk", "pskx",
    "blend", "obj", "3mf", "3ds", "ply", "stl", "zip",
];

type Places = (HashMap<usize, (Matrix, usize)>, f32);

/// Alles darüber braucht zu viel Speicher zum Verkleinern
const MOST_POINTS: usize = 20_000_000;

#[derive(Clone, Debug, Default)]
pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    pub at: Vec3,
}

/// Alles mit einem Material. Punkte und Normalen liegen schon da, wo man sie sieht.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    pub points: Vec<Vec3>,
    pub normals: Option<Vec<Vec3>>,
    pub map: Vec<[f32; 2]>,
    pub triangles: Vec<u32>,
    /// Nummer in `joints` und Gewicht, leer wenn nichts dran zieht
    pub weights: Vec<Vec<(usize, f32)>>,
    /// Nummer in `pictures`
    pub picture: Option<usize>,
    /// So wie auf dem Bildschirm, nicht linear
    pub color: [f32; 3],
    pub both_sides: bool,
}

impl Part {
    /// Rechnet fehlende Normalen aus. Ab 45 Grad ist es eine Kante und bleibt scharf.
    pub(crate) fn shade(&mut self) {
        if self.normals.is_some() {
            return;
        }
        let faces = self.triangles.as_chunks::<3>().0;
        let flat: Vec<Vec3> = faces
            .iter()
            .map(|f| {
                let [a, b, c] = f.map(|i| self.points[i as usize]);
                math::cross(math::sub(b, a), math::sub(c, a))
            })
            .collect();
        let key = |i: u32| self.points[i as usize].map(|v| (v + 0.0).to_bits());
        let mut around: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
        for (i, face) in faces.iter().enumerate() {
            for &corner in face {
                around.entry(key(corner)).or_default().push(i);
            }
        }
        let mut known: HashMap<(u32, [u32; 3]), u32> = HashMap::new();
        let (mut new, mut normals) = (Self::default(), Vec::new());
        for (i, face) in faces.iter().enumerate() {
            let own = math::normalize(flat[i]);
            for &corner in face {
                let mut sum = [0.0; 3];
                for &other in &around[&key(corner)] {
                    if math::dot(own, math::normalize(flat[other])) > 0.7 || other == i {
                        (0..3).for_each(|k| sum[k] += flat[other][k]);
                    }
                }
                let normal = math::normalize(sum);
                let next = new.points.len() as u32;
                let rough = normal.map(|v| (v * 512.0).round() as i32 as u32);
                let index = *known.entry((corner, rough)).or_insert(next);
                new.triangles.push(index);
                if index == next {
                    let from = corner as usize;
                    new.points.push(self.points[from]);
                    normals.push(normal);
                    new.map
                        .push(self.map.get(from).copied().unwrap_or_default());
                    new.weights.extend(self.weights.get(from).cloned());
                }
            }
        }
        self.points = new.points;
        self.map = new.map;
        self.weights = new.weights;
        self.triangles = new.triangles;
        self.normals = Some(normals);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Figure {
    pub joints: Vec<Joint>,
    pub parts: Vec<Part>,
    /// Bilddateien, noch gepackt
    pub pictures: Vec<Vec<u8>>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Grad um jede Achse, nur für Modelle ohne passende Knochen
    pub turn: Vec3,
    pub size: f32,
    /// Arme und Beine bleiben so lang wie im Modell, dafür ändert sich das Skelett der Vorlage
    pub own_shape: bool,
    /// Vorne und hinten vertauschen, falls es falsch erkannt wurde
    pub flip: bool,
    /// Kein Skelett einbauen, zum Beispiel bei Autos
    pub stiff: bool,
    /// Um so viel hat jemand die Gelenke vom eingebauten Skelett verschoben
    pub moved: [Vec3; rig::COUNT],
}

impl Fit {
    /// Der Normalfall für Modelle von außen
    pub const OWN: Self = Self {
        turn: [0.0; 3],
        size: 1.0,
        own_shape: true,
        flip: false,
        stiff: false,
        moved: [[0.0; 3]; rig::COUNT],
    };
}

// clippy irrt sich, abgeleitet wäre die größe 0
#[allow(clippy::derivable_impls)]
impl Default for Fit {
    fn default() -> Self {
        Self {
            own_shape: false,
            ..Self::OWN
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fitted {
    /// In derselben Reihenfolge wie `parts`, Gewichte haben schon die Namen aus dem Spiel
    pub meshes: Vec<Mesh>,
    /// Arme und Beine wurden erkannt
    pub rigged: bool,
    /// Die Vorlage hat viel längere Arme
    pub long_arms: bool,
    pub notes: Vec<String>,
}

/// Liest nur ein, geprüft wird erst in `read`.
pub(crate) fn load(path: &Path) -> Result<Figure> {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    match ending.to_lowercase().as_str() {
        "glb" | "gltf" | "vrm" => gltf::figure(path),
        "fbx" | "obj" => other(path),
        known if ENDINGS.contains(&known) => files::read(path, known),
        _ => fail(format!(
            "“.{ending}” files do not work here. Use {}. Blender can convert almost everything",
            ENDINGS.map(|e| format!(".{e}")).join(", ")
        )),
    }
}

pub fn read(path: &Path) -> Result<Figure> {
    let mut figure = load(path)?;
    figure.parts.retain(|part| !part.triangles.is_empty());
    figure.parts.iter_mut().for_each(Part::shade);
    let count: usize = figure.parts.iter().map(|p| p.points.len()).sum();
    if count == 0 {
        return fail("There is no 3D model in this file");
    }
    if count > MOST_POINTS {
        return fail(format!(
            "The model has {count} vertices, at most {MOST_POINTS} work"
        ));
    }
    let all = figure.parts.iter().flat_map(|p| &p.points).flatten();
    if all.clone().any(|v| !v.is_finite()) {
        return fail("This model is damaged");
    }
    let before = figure.triangles();
    if before > reduce::TARGET * 6 / 5 {
        figure.reduce(reduce::TARGET);
        figure.notes.push(format!(
            "The model was very detailed. It now has {} triangles instead of {before}",
            figure.triangles()
        ));
    }
    Ok(figure)
}

fn other(path: &Path) -> Result<Figure> {
    let file = path
        .to_str()
        .ok_or(Error("This path is not valid".into()))?;
    let options = LoadOpts {
        target_axes: CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        generate_missing_normals: true,
        load_external_files: true,
        ignore_missing_external_files: true,
        ignore_animation: true,
        clean_skin_weights: true,
        ..LoadOpts::default()
    };
    let scene = ufbx::load_file(file, options).map_err(|e| {
        Error(format!(
            "{} cannot be read: {}",
            path.display(),
            e.description
        ))
    })?;
    let place = |m: &ufbx::Matrix| -> Matrix {
        [
            [m.m00, m.m01, m.m02, m.m03],
            [m.m10, m.m11, m.m12, m.m13],
            [m.m20, m.m21, m.m22, m.m23],
        ]
        .map(|row| row.map(|v| v as f32))
    };
    let mut figure = Figure::default();
    let numbers: HashMap<u32, usize> = scene
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.element.element_id, i))
        .collect();
    let number = |node: &ufbx::Node| numbers.get(&node.element.element_id).copied();
    for node in &scene.nodes {
        let m = place(&node.node_to_world);
        figure.joints.push(Joint {
            name: node.element.name.to_string(),
            parent: node.parent.as_ref().and_then(|p| number(p)),
            at: [m[0][3], m[1][3], m[2][3]],
        });
    }
    let mut pictures: HashMap<u32, Option<usize>> = HashMap::new();
    for node in &scene.nodes {
        let Some(mesh) = &node.mesh else { continue };
        if !node.visible {
            continue;
        }
        let own = place(&node.geometry_to_world);
        let skin = mesh.skin_deformers.iter().next();
        let bones: Vec<(Option<usize>, Matrix)> = skin
            .iter()
            .flat_map(|s| s.clusters.iter())
            .map(|c| {
                let bone = c.bone_node.as_ref().and_then(|b| number(b));
                (bone, place(&c.geometry_to_world))
            })
            .collect();
        let mut corners = vec![0u32; mesh.max_face_triangles * 3];
        for (slot, piece) in mesh.material_parts.iter().enumerate() {
            let material = node.materials.get(slot);
            let material = material.or_else(|| mesh.materials.get(slot));
            let mut part = Part {
                name: node.element.name.to_string(),
                normals: Some(Vec::new()),
                color: [0.8; 3],
                ..Part::default()
            };
            if let Some(material) = material {
                let maps = [&material.pbr.base_color, &material.fbx.diffuse_color];
                let picture = maps.iter().find_map(|m| m.texture.as_ref());
                part.picture = picture.and_then(|t| {
                    let id = t.element.element_id;
                    *pictures.entry(id).or_insert_with(|| {
                        let data = match t.content.is_empty() {
                            false => Some(t.content.to_vec()),
                            true => beside(path, &t.filename),
                        };
                        data.map(|data| {
                            figure.pictures.push(data);
                            figure.pictures.len() - 1
                        })
                    })
                });
                let name = material.element.name.to_string();
                if part.picture.is_none() {
                    if let Some(data) = guess(path, &name) {
                        figure.pictures.push(data);
                        part.picture = Some(figure.pictures.len() - 1);
                    } else if picture.is_some() {
                        figure.notes.push(format!(
                            "The picture for “{name}” was not found. Put it next to the file"
                        ));
                    }
                }
                if part.picture.is_some() {
                    // da steht oft ein grau drin, das bei bildern keiner meint
                    part.color = [1.0; 3];
                } else if let Some(map) = maps.iter().find(|m| m.has_value) {
                    let v = map.value_vec4;
                    part.color = [v.x, v.y, v.z].map(|v| to_screen(v as f32));
                }
                part.both_sides = material.features.double_sided.enabled;
            }
            // gleiche ecken nur einmal, sonst sind es dreimal so viele punkte
            let mut known: HashMap<[u32; 3], u32> = HashMap::new();
            for &face in &piece.face_indices {
                let face = mesh.faces[face as usize];
                let count = ufbx::triangulate_face(&mut corners, mesh, face) as usize * 3;
                for &corner in &corners[..count] {
                    let corner = corner as usize;
                    let point = mesh.vertex_indices[corner];
                    let normal = mesh.vertex_normal[corner];
                    let map = match mesh.vertex_uv.exists {
                        true => mesh.vertex_uv[corner],
                        false => ufbx::Vec2::default(),
                    };
                    let key = [
                        point,
                        mesh.vertex_normal.indices[corner],
                        match mesh.vertex_uv.exists {
                            true => mesh.vertex_uv.indices[corner],
                            false => 0,
                        },
                    ];
                    let next = part.points.len() as u32;
                    let index = *known.entry(key).or_insert(next);
                    part.triangles.push(index);
                    if index != next {
                        continue;
                    }
                    let mut m = own;
                    let mut weights = Vec::new();
                    if let Some(skin) = skin {
                        let v = skin.vertices[point as usize];
                        let from = v.weight_begin as usize;
                        let list = (from..from + v.num_weights as usize).map(|i| skin.weights[i]);
                        let list: Vec<_> = list
                            .filter(|w| w.weight > 0.0)
                            .map(|w| (w.cluster_index as usize, w.weight as f32))
                            .collect();
                        if let Some(mixed) = mix(&list, |i| bones[i].1) {
                            m = mixed;
                        }
                        weights.extend(list.iter().filter_map(|&(i, w)| Some((bones[i].0?, w))));
                    } else if let Some(parent) = number(node) {
                        weights.push((parent, 1.0));
                    }
                    let p = mesh.vertices[point as usize];
                    let p = [p.x, p.y, p.z].map(|v| v as f32);
                    part.points.push(math::point(&m, p));
                    let n = [normal.x, normal.y, normal.z].map(|v| v as f32);
                    let normals = part.normals.get_or_insert_default();
                    normals.push(math::normalize(math::direction(&upright(&m), n)));
                    part.map.push([map.x as f32, 1.0 - map.y as f32]);
                    part.weights.push(weights);
                }
            }
            figure.parts.push(part);
        }
    }
    Ok(figure)
}

/// Normalen brauchen die transponierte Inverse, sonst kippen sie beim Strecken.
pub(crate) fn upright(m: &Matrix) -> Matrix {
    let flat = math::invert(m);
    std::array::from_fn(|r| std::array::from_fn(|c| if c < 3 { flat[c][r] } else { 0.0 }))
}

pub(crate) fn mix(list: &[(usize, f32)], of: impl Fn(usize) -> Matrix) -> Option<Matrix> {
    let sum: f32 = list.iter().map(|w| w.1).sum();
    if sum <= 0.0 {
        return None;
    }
    let mut out: Matrix = [[0.0; 4]; 3];
    for &(i, weight) in list {
        let m = of(i);
        for (a, b) in out.as_flattened_mut().iter_mut().zip(m.as_flattened()) {
            *a += b * weight / sum;
        }
    }
    Some(out)
}

pub(crate) fn to_screen(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn folders(file: &Path) -> Vec<PathBuf> {
    let Some(own) = file.parent() else {
        return Vec::new();
    };
    let near = [Some(own), own.parent()];
    let near = near.into_iter().flatten();
    let inside = near.flat_map(|f| ["textures", "Textures", "texture", "tex"].map(|n| f.join(n)));
    std::iter::once(own.to_owned()).chain(inside).collect()
}

/// In der Datei steht oft noch der Pfad von dem, der das Modell gebaut hat
pub(crate) fn beside(file: &Path, picture: &str) -> Option<Vec<u8>> {
    let name = picture
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())?;
    let mut all = folders(file).into_iter().map(|f| f.join(name));
    all.find_map(|p| std::fs::read(p).ok())
}

/// Viele FBX kennen ihre Bilder gar nicht, die liegen nur mit ähnlichem Namen daneben.
pub(crate) fn guess(file: &Path, material: &str) -> Option<Vec<u8>> {
    let plain = |t: &str| t.to_lowercase().replace([' ', '-', '.'], "_");
    let wanted = plain(material);
    let wanted = wanted.trim_start_matches("m_").trim_start_matches("mi_");
    if wanted.len() < 3 {
        return None;
    }
    let mut hits = Vec::new();
    for folder in folders(file) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let ending = path.extension().unwrap_or_default().to_string_lossy();
            let ending = ending.to_lowercase();
            if !["png", "jpg", "jpeg", "tga", "bmp", "webp"].contains(&ending.as_str()) {
                continue;
            }
            let name = plain(&path.file_stem().unwrap_or_default().to_string_lossy());
            let Some(rest) = name
                .split_once(wanted)
                .map(|(_, rest)| rest.trim_matches('_'))
            else {
                continue;
            };
            let colors = [
                "",
                "d",
                "diff",
                "diffuse",
                "base_color",
                "basecolor",
                "albedo",
                "alb",
            ];
            if let Some(rank) = colors.iter().position(|c| *c == rest) {
                hits.push((rank, path));
            }
        }
    }
    hits.sort();
    std::fs::read(&hits.first()?.1).ok()
}

/// Beide haben Arme und Beine, aber dem anderen fehlen Knochen, die das Spiel hier erwartet.
pub fn other_bones(own: &Model, other: &Model) -> bool {
    let person = |m: &Model| {
        let joints: Vec<Joint> = m.bones.iter().map(Joint::from).collect();
        roles::find(&joints, None).is_some()
    };
    let missing = |bone: &Bone| !other.bones.iter().any(|b| b.name == bone.name);
    own.bones.iter().any(missing) && person(own) && person(other)
}

impl Figure {
    /// Ein Modell aus dem Spiel, damit es ein anderes Skelett bekommen kann. `picture` liefert
    /// eine Bilddatei zu einer Textur.
    pub fn of(model: &Model, mut picture: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Self> {
        let mut figure = Self::default();
        figure.joints.extend(model.bones.iter().map(Joint::from));
        let mut known: HashMap<String, Option<usize>> = HashMap::new();
        for shape in &model.shapes {
            let missing = || Error(format!("The mesh {} is damaged", shape.name));
            let material = model.materials.get(shape.material);
            let color = material.and_then(|m| m.textures.iter().find(|t| t.0 == "_a0"));
            let picture = color.and_then(|(_, name)| {
                *known.entry(name.clone()).or_insert_with(|| {
                    picture(name).map(|data| {
                        figure.pictures.push(data);
                        figure.pictures.len() - 1
                    })
                })
            });
            let points = model.placed(shape, "_p0", true).ok_or_else(missing)?;
            let rigid = || vec![vec![(shape.bone, 1.0)]; points.len()];
            let map = model.attribute(shape, "_u0").unwrap_or_default();
            figure.parts.push(Part {
                name: shape.name.clone(),
                normals: model.placed(shape, "_n0", false),
                map: map.iter().map(|v| [v[0], v[1]]).collect(),
                triangles: model.triangles(shape, 0)?,
                weights: model.weights(shape).unwrap_or_else(rigid),
                color: [if picture.is_some() { 1.0 } else { 0.7 }; 3],
                picture,
                both_sides: false,
                points,
            });
        }
        Ok(figure)
    }

    /// Alles in einem Netz ohne Bilder
    pub fn plain(&self) -> render::Mesh {
        let mut out = render::Mesh {
            color: [1.0; 3],
            ..render::Mesh::default()
        };
        for part in &self.parts {
            let first = out.points.len() as u32;
            out.points.extend(&part.points);
            match &part.normals {
                Some(normals) => out.normals.extend(normals),
                None => out.normals.resize(out.points.len(), [0.0, 1.0, 0.0]),
            }
            let color = if part.picture.is_some() {
                [0.75; 3]
            } else {
                part.color
            };
            out.colors.resize(out.points.len(), color);
            out.triangles
                .extend(part.triangles.iter().map(|i| i + first));
        }
        out
    }

    /// Baut ein Skelett ein, wenn die Vorlage eins braucht und hier keins da ist. Klappt das
    /// nicht, steht der Grund in `notes`.
    pub fn with_bones(&self, model: &Model, fit: &Fit) -> Option<(Self, Option<Rig>)> {
        let bones = more_bones::joints(model);
        roles::find(&bones, None)?;
        if fit.stiff || self.limbs(&bones).is_some() {
            return None;
        }
        match rig::find(self, fit) {
            Ok(rig) => Some((self.with_rig(&rig), Some(rig))),
            Err(reason) => {
                let mut own = self.clone();
                own.notes.push(reason);
                Some((own, None))
            }
        }
    }

    pub fn fit(&self, model: &Model, fit: &Fit) -> Result<Fitted> {
        let old: Vec<Vec3> = model
            .shapes
            .iter()
            .filter_map(|shape| model.placed(shape, "_p0", true))
            .flatten()
            .collect();
        if old.is_empty() {
            return fail("The template has no mesh");
        }
        let bones = more_bones::joints(model);
        let target = roles::find(&bones, None);
        let used: HashSet<usize> = self
            .parts
            .iter()
            .flat_map(|p| p.weights.iter().flatten())
            .map(|w| w.0)
            .collect();
        let source = roles::find(&self.joints, Some(&used));
        let mut out = match (&source, &target) {
            (Some(source), Some(target)) => self.pose(source, target, &bones, model, fit)?,
            _ => self.place(&old, fit, target.is_some()),
        };
        out.notes.splice(0..0, self.notes.iter().cloned());
        Ok(out)
    }

    /// Die Vorlage mit den Knochenlängen dieser Figur. Bewegungen drehen fast nur, also passen
    /// sie weiter. `None` heißt, Arme und Beine wurden nicht erkannt.
    pub fn stretch_bones(&self, model: &Model) -> Result<Option<Model>> {
        let bones = more_bones::joints(model);
        let Some((source, target)) = self.limbs(&bones) else {
            return Ok(None);
        };
        let size = target.leg(&bones) / source.leg(&self.joints).max(1e-6);
        let mut lengths: Vec<([usize; 2], [usize; 2])> = Vec::new();
        for pair in source.pairs(&target) {
            if let Some((next, aim)) = pair.next {
                lengths.push(([pair.from, next], [pair.to, aim]));
            }
        }
        let mut model = model.clone();
        for ([a, b], [from, to]) in lengths {
            let own = math::distance(self.joints[a].at, self.joints[b].at) * size;
            let old = math::distance(bones[from].at, bones[to].at);
            if own < 1e-4 || old < 1e-4 {
                continue;
            }
            let mut chain = Vec::new();
            let mut at = Some(to);
            while let Some(bone) = at.filter(|&bone| bone != from) {
                chain.push(bone);
                at = bones[bone].parent;
            }
            if at.is_some() {
                for bone in chain {
                    let position = &mut model.bones[bone].position;
                    *position = position.map(|v| v * (own / old).clamp(0.3, 3.0));
                }
            }
        }
        model.update_bones();
        // schultern und hüfte sitzen bei monstern ganz woanders, länger machen reicht da nicht
        let (from, to) = (source.frame(&self.joints), target.frame(&bones));
        if let (Some(from), Some(to)) = (from, to) {
            let neck = if source.has(Role::Neck) && target.has(Role::Neck) {
                Role::Neck
            } else {
                Role::Head
            };
            for (role, near) in [(Role::UpperArm, neck), (Role::UpperLeg, Role::Hips)] {
                for side in 0..2 {
                    let own = |role, side| self.joints[source.get(role, side)].at;
                    let way = math::sub(own(role, side), own(near, 0));
                    let way = from.map(|axis| math::dot(axis, way) * size);
                    let start = position(&model.bones[target.get(near, 0)].world);
                    let goal: Vec3 = std::array::from_fn(|k| {
                        start[k] + (0..3).map(|a| to[a][k] * way[a]).sum::<f32>()
                    });
                    let bone = target.get(role, side);
                    if let Some(parent) = model.bones[bone].parent {
                        let back = math::invert(&model.bones[parent].world);
                        model.bones[bone].position = math::point(&back, goal);
                    }
                }
            }
        }
        model.write_bones()?;
        Ok(Some(model))
    }

    fn limbs(&self, bones: &[Joint]) -> Option<(Limbs, Limbs)> {
        let used: HashSet<usize> = self
            .parts
            .iter()
            .flat_map(|p| p.weights.iter().flatten())
            .map(|w| w.0)
            .collect();
        Some((
            roles::find(&self.joints, Some(&used))?,
            roles::find(bones, None)?,
        ))
    }

    fn all(&self) -> impl Iterator<Item = &Vec3> {
        self.parts.iter().flat_map(|p| &p.points)
    }

    fn moved(&self, of: impl Fn(&Part, usize) -> Matrix) -> Vec<Mesh> {
        let parts = self.parts.iter().map(|part| {
            let all: Vec<Matrix> = (0..part.points.len()).map(|i| of(part, i)).collect();
            let normals = part.normals.as_ref().map(|normals| {
                std::iter::zip(normals, &all)
                    .map(|(n, m)| math::normalize(math::direction(&upright(m), *n)))
                    .collect()
            });
            Mesh {
                name: part.name.clone(),
                points: std::iter::zip(&part.points, &all)
                    .map(|(p, m)| math::point(m, *p))
                    .collect(),
                normals,
                maps: vec![part.map.clone()],
                triangles: part.triangles.clone(),
                ..Mesh::default()
            }
        });
        parts.collect()
    }

    /// Ohne Knochen: gleich groß machen und an dieselbe Stelle setzen
    fn place(&self, old: &[Vec3], fit: &Fit, person: bool) -> Fitted {
        let mut turn = fit.turn;
        let (low, high) = bounds(old.iter().copied());
        let wanted = math::sub(high, low);
        let turned = |turn: Vec3| {
            math::compose(
                [1.0; 3],
                math::from_euler(turn.map(f32::to_radians)),
                [0.0; 3],
            )
        };
        let longest = |v: Vec3| (0..3).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap_or(0);
        let mut m = turned(turn);
        if !person {
            // schwerter liegen im spiel längs auf einer achse, von selbst passt das fast nie
            let (a, b) = bounds(self.all().copied());
            let (from, to) = (longest(math::sub(b, a)), longest(wanted));
            if from != to {
                turn = [0.0; 3];
                turn[3 - from - to] = 90.0;
                m = math::multiply(&m, &turned(turn));
            }
        }
        let (a, b) = bounds(self.all().map(|p| math::point(&m, *p)));
        let own = math::sub(b, a);
        let axis = if person { 1 } else { longest(wanted) };
        let scale = wanted[axis] / own[axis].max(1e-6) * fit.size;
        let middle = |low: Vec3, high: Vec3| -> Vec3 {
            std::array::from_fn(|k| {
                if person && k == 1 {
                    low[k]
                } else {
                    (low[k] + high[k]) / 2.0
                }
            })
        };
        let (from, to) = (middle(a, b), middle(low, high));
        for (k, row) in m.iter_mut().enumerate() {
            *row = row.map(|v| v * scale);
            row[3] = to[k] - from[k] * scale;
        }
        Fitted {
            meshes: self.moved(|_, _| m),
            rigged: false,
            long_arms: false,
            notes: Vec::new(),
        }
    }

    /// Die Vorlage mit Knochen für Haare, Umhang und Finger dieser Figur. Bewegen tun sie sich
    /// nur in eigenen Bewegungen.
    pub fn extra_bones(&self, model: &Model, fit: &Fit) -> Result<(Model, Option<String>)> {
        let bones = more_bones::joints(model);
        let Some((source, target)) = self.limbs(&bones) else {
            return Ok((model.clone(), None));
        };
        let places = self.places(&source, &target, &bones, model, fit)?.0;
        let mut wanted: HashMap<usize, (usize, usize)> = HashMap::new();
        let weights = self.parts.iter().flat_map(|p| p.weights.iter().flatten());
        let used: HashSet<usize> = weights.filter(|w| w.1 > 0.0).map(|w| w.0).collect();
        for joint in used {
            let mut chain = Vec::new();
            let mut at = Some(joint);
            while let Some(j) = at.filter(|j| !places.contains_key(j)) {
                chain.push(j);
                at = self.joints[j]
                    .parent
                    .filter(|_| chain.len() < self.joints.len());
            }
            if let Some(end) = at {
                let deep = chain.len();
                for (k, j) in chain.into_iter().enumerate() {
                    wanted.insert(j, (deep - k, end));
                }
            }
        }
        // eltern zuerst
        let mut order: Vec<(usize, usize, usize)> = wanted
            .into_iter()
            .map(|(j, (d, end))| (d, j, end))
            .collect();
        order.sort_unstable();
        let mut known: HashMap<String, usize> = HashMap::new();
        for (i, bone) in model.bones.iter().enumerate().skip(bones.len()) {
            known.insert(bone.name.clone(), i);
        }
        let mut new: Vec<NewBone> = Vec::new();
        let mut numbers: HashMap<usize, usize> = HashMap::new();
        let room = more_bones::MOST.saturating_sub(model.skin.len());
        let mut left = 0;
        for (_, joint, end) in order {
            let name = more_bones::own_name(&self.joints[joint].name);
            if known.contains_key(&name) {
                continue;
            }
            if new.len() >= room {
                left += 1;
                continue;
            }
            let (place, bone) = places[&end];
            let parent = self.joints[joint].parent;
            let number = model.bones.len() + new.len();
            new.push(NewBone {
                name: name.clone(),
                parent: parent
                    .and_then(|p| numbers.get(&p).copied())
                    .unwrap_or(bone),
                at: math::point(&place, self.joints[joint].at),
            });
            known.insert(name, number);
            numbers.insert(joint, number);
        }
        let note = (left > 0).then(|| {
            format!("{left} of your extra bones did not fit in the skeleton, they stay stiff")
        });
        if new.is_empty() {
            return Ok((model.clone(), note));
        }
        Ok((model.add_bones(&new)?, note))
    }

    /// Wohin jeder erkannte Knochen kommt und wie weit die Arme gezogen werden
    fn places(
        &self,
        source: &Limbs,
        target: &Limbs,
        bones: &[Joint],
        model: &Model,
        fit: &Fit,
    ) -> Result<Places> {
        let (from, to) = (source.frame(&self.joints), target.frame(bones));
        let (Some(from), Some(to)) = (from, to) else {
            return fail("The skeleton of this model is damaged");
        };
        // erst drehen, damit beide in dieselbe richtung schauen
        let look: Matrix = std::array::from_fn(|r| {
            std::array::from_fn(|c| match c {
                3 => 0.0,
                _ => (0..3).map(|k| to[k][r] * from[k][c]).sum(),
            })
        });
        let up = to[1];
        let tall = |limbs: &Limbs, joints: &[Joint], up: Vec3| -> f32 {
            let feet = [0, 1].map(|side| math::dot(joints[limbs.get(Role::Foot, side)].at, up));
            math::dot(joints[limbs.get(Role::Head, 0)].at, up) - feet.iter().sum::<f32>() / 2.0
        };
        let own_up = from[1];
        let (high, wanted) = (tall(source, &self.joints, own_up), tall(target, bones, up));
        if high <= 0.0 || wanted <= 0.0 {
            return fail("The skeleton of this model is damaged");
        }
        let size = if fit.own_shape {
            target.leg(bones) / source.leg(&self.joints).max(1e-6)
        } else {
            wanted / high
        };
        let ground = self
            .all()
            .map(|p| math::dot(*p, own_up))
            .fold(f32::MAX, f32::min);
        let floor = bounds(
            model
                .shapes
                .iter()
                .filter_map(|s| model.placed(s, "_p0", true))
                .flatten(),
        )
        .0[1];

        let pairs = source.pairs(target);
        let mut places: HashMap<usize, (Matrix, usize)> = HashMap::new();
        let mut stretched = 0.0f32;
        for pair in &pairs {
            let (a, b) = (self.joints[pair.from].at, bones[pair.to].at);
            let mut turn = look.map(|r| r.map(|v| v * size));
            if let Some((next, aim)) = pair.next {
                let old = math::direction(&turn, math::sub(self.joints[next].at, a));
                let new = math::sub(bones[aim].at, b);
                let (l, w) = (math::dot(old, old).sqrt(), math::dot(new, new).sqrt());
                if l > 1e-5 && w > 1e-5 {
                    let along = old.map(|v| v / l);
                    let more = w / l;
                    if matches!(pair.role, Role::UpperArm | Role::LowerArm) {
                        stretched = stretched.max(more);
                    }
                    let pull = pull(along, more, fit.size);
                    let turned = between(along, new.map(|v| v / w));
                    turn = math::multiply(&turned, &math::multiply(&pull, &turn));
                }
            } else if pair.role == Role::Hand
                && let Some((arm, _)) = pair.above.and_then(|a| places.get(&a))
            {
                // die hand dreht sich mit dem unterarm mit, wird aber nicht mit gestreckt
                turn = unstretched(arm).map(|r| r.map(|v| v * size * fit.size));
            } else if pair.role == Role::Foot {
                // sonst schwebt er oder steckt im boden
                let own = (math::dot(a, own_up) - ground) * size;
                let want = math::dot(b, up) - floor;
                if own > 1e-4 && want > 1e-4 {
                    let more = (want / own).clamp(0.4, 2.5);
                    turn = math::multiply(&pull(up, more, fit.size), &turn);
                }
            } else {
                turn = turn.map(|r| r.map(|v| v * fit.size));
            }
            let moved = math::sub(b, math::direction(&turn, a));
            let place = std::array::from_fn(|k| [turn[k][0], turn[k][1], turn[k][2], moved[k]]);
            places.insert(pair.from, (place, pair.to));
        }
        Ok((places, stretched))
    }

    /// Jeder Knochen bekommt seinen Platz im neuen Skelett, die Haut wandert mit.
    fn pose(
        &self,
        source: &Limbs,
        target: &Limbs,
        bones: &[Joint],
        model: &Model,
        fit: &Fit,
    ) -> Result<Fitted> {
        let (places, stretched) = self.places(source, target, bones, model, fit)?;
        let hips = source.get(Role::Hips, 0);
        let hips = *places
            .get(&hips)
            .ok_or(Error("The hips are missing".into()))?;
        let extra = model.bones.iter().enumerate().skip(bones.len());
        let extra: HashMap<&str, usize> = extra.map(|(i, b)| (b.name.as_str(), i)).collect();
        // haare, umhänge und finger hängen einfach am nächsten knochen, den es gibt
        let all: Vec<(Matrix, usize)> = (0..self.joints.len())
            .map(|i| {
                let own = extra.get(more_bones::own_name(&self.joints[i].name).as_str());
                let mut at = Some(i);
                for _ in 0..self.joints.len() {
                    match at {
                        Some(j) if places.contains_key(&j) => {
                            let (place, bone) = places[&j];
                            let own = own.filter(|_| i != j);
                            return (place, own.copied().unwrap_or(bone));
                        }
                        Some(j) => at = self.joints[j].parent,
                        None => break,
                    }
                }
                hips
            })
            .collect();
        let mut meshes = self.moved(|part, i| {
            let list = part.weights.get(i).map_or(&[][..], Vec::as_slice);
            mix(list, |b| all[b].0).unwrap_or(hips.0)
        });
        let slots: HashSet<usize> = model.skin.iter().copied().collect();
        let usable = |mut bone: usize| {
            while !slots.contains(&bone) {
                match model.bones[bone].parent {
                    Some(parent) => bone = parent,
                    None => return target.get(Role::Hips, 0),
                }
            }
            bone
        };
        for (mesh, part) in meshes.iter_mut().zip(&self.parts) {
            let list = (0..part.points.len()).map(|i| {
                let mut sums: Vec<(usize, f32)> = Vec::new();
                for &(bone, weight) in part.weights.get(i).into_iter().flatten() {
                    let bone = usable(all[bone].1);
                    match sums.iter_mut().find(|s| s.0 == bone) {
                        Some(sum) => sum.1 += weight,
                        None => sums.push((bone, weight)),
                    }
                }
                if sums.is_empty() {
                    sums.push((usable(hips.1), 1.0));
                }
                let named = sums.iter().map(|&(b, w)| (model.bones[b].name.clone(), w));
                named.collect()
            });
            mesh.weights = Some(list.collect());
        }
        Ok(Fitted {
            meshes,
            rigged: true,
            long_arms: stretched > 1.35,
            notes: Vec::new(),
        })
    }
}

pub(crate) fn position(m: &Matrix) -> Vec3 {
    [m[0][3], m[1][3], m[2][3]]
}

impl From<&Bone> for Joint {
    fn from(bone: &Bone) -> Self {
        Self {
            name: bone.name.clone(),
            parent: bone.parent,
            at: position(&bone.world),
        }
    }
}

fn bounds(points: impl Iterator<Item = Vec3>) -> (Vec3, Vec3) {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    (low, high)
}

/// Streckt entlang `d`, quer dazu zählt `thick`.
fn pull(d: Vec3, more: f32, thick: f32) -> Matrix {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| match c {
            3 => 0.0,
            _ => (more - thick) * d[r] * d[c] + if r == c { thick } else { 0.0 },
        })
    })
}

/// Dreht auf dem kürzesten Weg von einer Richtung in die andere
pub(crate) fn between(a: Vec3, b: Vec3) -> Matrix {
    let axis = math::cross(a, b);
    let same = math::dot(a, b);
    if same < -0.9999 {
        let side = if a[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let n = math::normalize(math::cross(a, side));
        return std::array::from_fn(|r| {
            std::array::from_fn(|c| match c {
                3 => 0.0,
                _ => 2.0 * n[r] * n[c] - if r == c { 1.0 } else { 0.0 },
            })
        });
    }
    let [x, y, z] = axis;
    let k = 1.0 / (1.0 + same);
    [
        [same + k * x * x, k * x * y - z, k * x * z + y, 0.0],
        [k * x * y + z, same + k * y * y, k * y * z - x, 0.0],
        [k * x * z - y, k * y * z + x, same + k * z * z, 0.0],
    ]
}

/// Nur die Drehung aus einer Matrix, die auch streckt
pub(crate) fn unstretched(m: &Matrix) -> Matrix {
    let mut out = m.map(|r| [r[0], r[1], r[2], 0.0]);
    for _ in 0..12 {
        let other = upright(&out);
        for (a, b) in out.as_flattened_mut().iter_mut().zip(other.as_flattened()) {
            *a = (*a + b) / 2.0;
        }
    }
    out
}
