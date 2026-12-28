//! Netze und Bewegungen aus egal welcher Datei, um sie in ein vorhandenes Modell zu tauschen
use std::{collections::HashMap, path::Path};

use crate::{
    Bone, Error, Mesh, Model, Result,
    animation::{Motion, Pose},
    clip::{self, Clip},
    figure, gltf,
    math::{self, Matrix},
};

/// Was man in den Dateidialog schreiben kann
pub const MOVES: [&str; 4] = ["glb", "gltf", "vrm", "fbx"];

fn is_gltf(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
    ending == "glb" || ending == "gltf"
}

/// Alle Teile mit demselben Namen werden ein Netz.
pub fn meshes(path: &Path) -> Result<Vec<Mesh>> {
    if is_gltf(path) {
        return Ok(gltf::read(path)?.meshes);
    }
    let figure = figure::load(path)?;
    let mut out: Vec<Mesh> = Vec::new();
    for mut part in figure.parts {
        if part.triangles.is_empty() {
            continue;
        }
        part.shade();
        let index = out.iter().position(|m| m.name == part.name);
        let index = index.unwrap_or_else(|| {
            out.push(Mesh {
                name: part.name.clone(),
                normals: Some(Vec::new()),
                maps: vec![Vec::new()],
                weights: Some(Vec::new()),
                ..Mesh::default()
            });
            out.len() - 1
        });
        let mesh = &mut out[index];
        let (first, count) = (mesh.points.len(), part.points.len());
        mesh.points.extend(&part.points);
        mesh.triangles
            .extend(part.triangles.iter().map(|i| i + first as u32));
        if let Some(all) = &mut mesh.normals {
            all.extend(part.normals.iter().flatten());
        }
        mesh.maps[0].extend(&part.map);
        mesh.maps[0].resize(first + count, [0.0; 2]);
        if let Some(all) = &mut mesh.weights {
            for i in 0..count {
                let own = part.weights.get(i).into_iter().flatten();
                let named =
                    own.filter_map(|(j, w)| Some((figure.joints.get(*j)?.name.clone(), *w)));
                all.push(named.collect());
            }
        }
    }
    for mesh in &mut out {
        // ohne knochen wie bei .obj behält das modell einfach seine
        let none = |all: &Vec<Vec<_>>| all.iter().any(Vec::is_empty);
        if mesh.weights.as_ref().is_some_and(none) {
            mesh.weights = None;
        }
    }
    if out.is_empty() {
        return Err(Error("There is no 3D model in this file".into()));
    }
    Ok(out)
}

/// `meshes`, aber mit den Namen aus dem Modell, wenn nur `Name.001` oder das einzige Netz anders heißt.
pub fn meshes_for(path: &Path, model: &Model) -> Result<Vec<Mesh>> {
    let mut all = meshes(path)?;
    let known = |name: &str| model.shapes.iter().any(|s| s.name == name);
    for i in 0..all.len() {
        let short = all[i]
            .name
            .rsplit_once('.')
            .map(|(name, _)| name.to_owned());
        if let Some(short) = short
            && !known(&all[i].name)
            && known(&short)
            && all.iter().all(|m| m.name != short)
        {
            all[i].name = short;
        }
    }
    if let ([mesh], [shape]) = (&mut all[..], &model.shapes[..]) {
        mesh.name.clone_from(&shape.name);
    }
    Ok(all)
}

/// Blender schreibt `Armature|Walk`.
fn short(name: &str) -> &str {
    name.rsplit('|').next().unwrap_or(name)
}

/// Name der Bewegung im Spiel und wie sie jetzt aussehen soll. Heißt nichts passend und in der
/// Datei ist nur eine, dann ersetzt sie `selected`.
pub fn motions_for(
    path: &Path,
    known: &[&str],
    selected: Option<&str>,
    model: Option<&Model>,
) -> Result<Vec<(String, Vec<Motion>)>> {
    let mut out = Vec::new();
    if is_gltf(path) {
        // hier passen die knochen genau, da muss nichts umgerechnet werden
        let scene = gltf::read(path)?;
        out.extend(
            scene
                .animations
                .into_iter()
                .filter(|(n, _)| known.contains(&n.as_str())),
        );
        if !out.is_empty() {
            return Ok(out);
        }
    }
    let clips = clip::read(path)?;
    let named = |clip: &Clip| {
        let name = short(&clip.name);
        known.iter().find(|n| **n == clip.name || **n == name)
    };
    let mut wanted: Vec<(&str, &Clip)> =
        clips.iter().filter_map(|c| Some((*named(c)?, c))).collect();
    if let (true, [clip], Some(name)) = (wanted.is_empty(), &clips[..], selected) {
        wanted.push((name, clip));
    }
    if wanted.is_empty() {
        let names: Vec<_> = clips.iter().map(|c| short(&c.name)).collect();
        return Err(Error(match names.is_empty() {
            true => "There is no animation in this file".into(),
            false => format!(
                "No animation has a name from this file. It contains: {}",
                names.join(", ")
            ),
        }));
    }
    let model = model.ok_or(Error(
        "The model of these animations was not found, so the bones cannot be matched".into(),
    ))?;
    for (name, clip) in wanted {
        out.push((name.to_owned(), clip.moves(model)?));
    }
    Ok(out)
}

impl Clip {
    /// Heißen die Knochen wie im Spiel, werden sie einzeln übernommen, sonst nach Armen und Beinen.
    pub fn moves(&self, model: &Model) -> Result<Vec<Motion>> {
        match self.by_name(model) {
            Some(motions) => Ok(motions),
            None => self.onto(model),
        }
    }

    fn by_name(&self, model: &Model) -> Option<Vec<Motion>> {
        let joints: HashMap<&str, usize> = self
            .joints
            .iter()
            .enumerate()
            .map(|(i, j)| (j.name.as_str(), i))
            .collect();
        let find = |b: &Bone| joints.get(b.name.as_str()).copied();
        let pairs: Vec<Option<usize>> = model.bones.iter().map(find).collect();
        if pairs.iter().flatten().count() * 2 < model.bones.len().max(1) {
            return None;
        }
        // blender dreht knochen beim export gern um, deshalb zählt nur der unterschied zur ruhe
        let calm: Vec<Option<Matrix>> = pairs
            .iter()
            .zip(&model.bones)
            .map(|(p, b)| {
                Some(math::multiply(
                    &math::invert(self.rest.get((*p)?)?),
                    &b.world,
                ))
            })
            .collect();
        let mut poses: Vec<Vec<Pose>> = vec![Vec::new(); model.bones.len()];
        for frame in &self.frames {
            let mut worlds: Vec<Matrix> = Vec::with_capacity(model.bones.len());
            for (i, bone) in model.bones.iter().enumerate() {
                let mut pose = Pose::of(bone);
                let parent = bone.parent.map(|p| worlds[p]);
                let own = pairs[i].zip(calm[i]);
                if let Some((from, calm)) = own {
                    let world = math::multiply(frame.get(from)?, &calm);
                    let local = match &parent {
                        Some(parent) => math::multiply(&math::invert(parent), &world),
                        None => world,
                    };
                    pose = parts(&local);
                }
                let local = math::compose(pose.scale, pose.rotation, pose.position);
                worlds.push(match &parent {
                    Some(parent) => math::multiply(parent, &local),
                    None => local,
                });
                poses[i].push(pose);
            }
        }
        // Knochen, die in der Datei fehlen, bewegen sich weiter wie vorher
        let list = model.bones.iter().zip(poses).zip(&pairs);
        Some(
            list.filter(|(_, pair)| pair.is_some())
                .map(|((bone, poses), _)| Motion {
                    bone: bone.name.clone(),
                    poses,
                })
                .collect(),
        )
    }
}

fn parts(m: &Matrix) -> Pose {
    let scale = std::array::from_fn(|c| {
        let side: math::Vec3 = std::array::from_fn(|r| m[r][c]);
        let size = math::dot(side, side).sqrt();
        // winzige rundungsfehler würden sonst für jedes bild gespeichert
        if (size - 1.0).abs() < 1e-3 { 1.0 } else { size }
    });
    Pose {
        scale,
        rotation: math::to_quaternion(&figure::unstretched(m)),
        position: figure::position(m),
    }
}
