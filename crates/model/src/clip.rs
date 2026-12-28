//! Nimmt Bewegungen aus fremden Dateien und bringt sie einem Skelett aus dem Spiel bei
use std::{collections::HashMap, path::Path};

use ufbx::{CoordinateAxes, LoadOpts};

use crate::{
    Error, Model, Result,
    animation::{Motion, Pose},
    fail,
    figure::{Joint, between, position, unstretched},
    gltf,
    math::{self, Matrix, Vec3},
    more_bones,
    roles::{self, Role},
};

pub(crate) const RATE: f64 = 30.0;
/// Fünf Minuten
const LONGEST: usize = 9000;

/// Eine Bewegung, für jedes Bild steht da, wo jeder Knochen ist.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub name: String,
    pub joints: Vec<Joint>,
    pub rest: Vec<Matrix>,
    pub frames: Vec<Vec<Matrix>>,
}

/// Nur `.fbx`, `.glb`, `.gltf` und `.vrm` haben welche, alles andere gibt eine leere Liste.
pub fn read(path: &Path) -> Result<Vec<Clip>> {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    let mut all = match ending.to_lowercase().as_str() {
        "glb" | "gltf" | "vrm" => gltf::clips(path)?,
        "fbx" => fbx(path)?,
        _ => Vec::new(),
    };
    // blender und mixamo legen gern noch leere dazu
    let still = |clip: &Clip| clip.frames.iter().all(|f| *f == clip.frames[0]);
    all.retain(|clip| !clip.frames.is_empty() && !still(clip));
    Ok(all)
}

fn fbx(path: &Path) -> Result<Vec<Clip>> {
    let file = path
        .to_str()
        .ok_or(Error("This path is not valid".into()))?;
    let options = LoadOpts {
        target_axes: CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        ignore_geometry: true,
        ignore_embedded: true,
        ..LoadOpts::default()
    };
    let broken = |e: ufbx::Error| {
        Error(format!(
            "{} cannot be read: {}",
            path.display(),
            e.description
        ))
    };
    let scene = ufbx::load_file(file, options).map_err(broken)?;
    let worlds = |scene: &ufbx::Scene| -> Vec<Matrix> {
        let all = scene.nodes.iter().map(|n| {
            let m = &n.node_to_world;
            [
                [m.m00, m.m01, m.m02, m.m03],
                [m.m10, m.m11, m.m12, m.m13],
                [m.m20, m.m21, m.m22, m.m23],
            ]
            .map(|row| row.map(|v| v as f32))
        });
        all.collect()
    };
    let numbers: HashMap<u32, usize> = scene
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.element.element_id, i))
        .collect();
    let rest = worlds(&scene);
    let joints: Vec<Joint> = std::iter::zip(&scene.nodes, &rest)
        .map(|(node, m)| Joint {
            name: node.element.name.to_string(),
            parent: node
                .parent
                .as_ref()
                .and_then(|p| numbers.get(&p.element.element_id).copied()),
            at: position(m),
        })
        .collect();
    let mut out = Vec::new();
    for stack in &scene.anim_stacks {
        let count = ((stack.time_end - stack.time_begin) * RATE).round();
        if count < 1.0 {
            continue;
        }
        let mut frames = Vec::new();
        for i in 0..=(count as usize).min(LONGEST) {
            let time = stack.time_begin + i as f64 / RATE;
            let options = ufbx::EvaluateOpts::default();
            let now = ufbx::evaluate_scene(&scene, &stack.anim, time, options).map_err(broken)?;
            frames.push(worlds(&now));
        }
        out.push(Clip {
            name: stack.element.name.to_string(),
            joints: joints.clone(),
            rest: rest.clone(),
            frames,
        });
    }
    Ok(out)
}

fn turned(m: &Matrix) -> Matrix {
    math::invert(m).map(|r| [r[0], r[1], r[2], 0.0])
}

impl Clip {
    /// Für jeden Knochen von `model` eine Haltung pro Bild. Nach vorne laufen tut die Figur dabei
    /// nicht, das macht das Spiel selbst.
    pub fn onto(&self, model: &Model) -> Result<Vec<Motion>> {
        let bones = more_bones::joints(model);
        let source = roles::find(&self.joints, None);
        let (Some(source), Some(target)) = (source, roles::find(&bones, None)) else {
            return fail(format!(
                "“{}”: No arms and legs were recognized in this animation",
                self.name
            ));
        };
        let frames = (source.frame(&self.joints), target.frame(&bones));
        let (Some(from), Some(to)) = frames else {
            return fail("The skeleton of this animation is damaged");
        };
        let look: Matrix = std::array::from_fn(|r| {
            std::array::from_fn(|c| match c {
                3 => 0.0,
                _ => (0..3).map(|k| to[k][r] * from[k][c]).sum(),
            })
        });
        let size = target.leg(&bones) / source.leg(&self.joints).max(1e-6);
        // zuerst: wie muss sich jeder knochen drehen, damit beide gleich dastehen
        let mut fits: HashMap<usize, (usize, Matrix)> = HashMap::new();
        let mut known: HashMap<usize, Matrix> = HashMap::new();
        for pair in source.pairs(&target) {
            let mut turn = look;
            if let Some((next, aim)) = pair.next {
                let old = math::sub(self.joints[next].at, self.joints[pair.from].at);
                let old = math::normalize(math::direction(&look, old));
                let new = math::normalize(math::sub(bones[aim].at, bones[pair.to].at));
                if math::dot(old, old) > 0.5 && math::dot(new, new) > 0.5 {
                    turn = math::multiply(&between(old, new), &look);
                }
            } else if pair.role == Role::Hand
                && let Some(arm) = pair.above.and_then(|a| known.get(&a))
            {
                turn = *arm;
            }
            known.insert(pair.from, turn);
            let rest = unstretched(&model.bones[pair.to].world);
            fits.insert(pair.to, (pair.from, math::multiply(&turned(&turn), &rest)));
        }
        let extra = model.bones.iter().enumerate().skip(bones.len());
        let extra: HashMap<&str, usize> = extra.map(|(i, b)| (b.name.as_str(), i)).collect();
        for (i, joint) in self.joints.iter().enumerate() {
            let Some(&bone) = extra.get(more_bones::own_name(&joint.name).as_str()) else {
                continue;
            };
            let mut above = joint.parent;
            for _ in 0..self.joints.len() {
                above = match above {
                    Some(j) if !known.contains_key(&j) => self.joints[j].parent,
                    _ => break,
                };
            }
            if let Some(turn) = above.and_then(|j| known.get(&j)) {
                let rest = unstretched(&model.bones[bone].world);
                fits.insert(bone, (i, math::multiply(&turned(turn), &rest)));
            }
        }
        let hips = (source.get(Role::Hips, 0), target.get(Role::Hips, 0));
        let start = self.rest[hips.0];
        let ways: Vec<Vec3> = self
            .frames
            .iter()
            .map(|f| {
                let way = math::sub(position(&f[hips.0]), position(&start));
                math::direction(&look, way).map(|v| v * size)
            })
            .collect();
        let ways = in_place(ways, to[1]);
        let mut poses: Vec<Vec<Pose>> = vec![Vec::new(); model.bones.len()];
        let calm: Vec<Matrix> = self.rest.iter().map(|m| turned(&unstretched(m))).collect();
        for (frame, way) in self.frames.iter().zip(&ways) {
            let mut worlds: Vec<Matrix> = Vec::with_capacity(model.bones.len());
            for (i, bone) in model.bones.iter().enumerate() {
                let mut pose = Pose::of(bone);
                let parent = bone.parent.map(|p| worlds[p]);
                let own = fits.get(&i).and_then(|(from, rest)| {
                    let now = unstretched(frame.get(*from)?);
                    let moved = math::multiply(&now, &calm[*from]);
                    Some(math::multiply(&math::multiply(&look, &moved), rest))
                });
                if let Some(own) = own {
                    let local = match &parent {
                        Some(parent) => math::multiply(&turned(&unstretched(parent)), &own),
                        None => own,
                    };
                    pose.rotation = math::to_quaternion(&local);
                }
                if i == hips.1 {
                    let goal = position(&bone.world);
                    let goal = std::array::from_fn(|k| goal[k] + way[k]);
                    pose.position = match &parent {
                        Some(parent) => math::point(&math::invert(parent), goal),
                        None => goal,
                    };
                }
                let local = math::compose(pose.scale, pose.rotation, pose.position);
                worlds.push(match &parent {
                    Some(parent) => math::multiply(parent, &local),
                    None => local,
                });
                poses[i].push(pose);
            }
        }
        let list = model.bones.iter().zip(poses);
        Ok(list
            .map(|(bone, poses)| Motion {
                bone: bone.name.clone(),
                poses,
            })
            .collect())
    }
}

/// Zieht waagerecht ab, was die Figur vom Anfang bis zum Ende zurücklegt.
fn in_place(mut ways: Vec<Vec3>, up: Vec3) -> Vec<Vec3> {
    let (Some(&first), Some(&last)) = (ways.first(), ways.last()) else {
        return ways;
    };
    let flat = |v: Vec3| -> Vec3 {
        let high = math::dot(v, up);
        std::array::from_fn(|k| v[k] - up[k] * high)
    };
    let (start, whole) = (flat(first), flat(math::sub(last, first)));
    let count = (ways.len() - 1).max(1) as f32;
    for (i, way) in ways.iter_mut().enumerate() {
        for k in 0..3 {
            way[k] -= start[k] + whole[k] * i as f32 / count;
        }
    }
    ways
}
