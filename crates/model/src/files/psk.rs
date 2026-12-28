//! `.psk` und `.pskx`, so kommen Modelle aus Unreal-Spielen raus. Lauter Listen mit einem Kopf davor.
use super::{Bytes, HashMap, Path, Pictures, Weld, broken, fixed, joint};
use crate::{
    Result, fail,
    figure::Figure,
    math::{self, IDENTITY, Matrix, Vec3},
};

/// Unreal rechnet in Zentimetern, und oben ist Z.
fn turn([x, y, z]: Vec3) -> Vec3 {
    [x * 0.01, z * 0.01, -y * 0.01]
}

struct Bone {
    name: String,
    parent: usize,
    rotation: [f32; 4],
    position: Vec3,
}

pub fn read(data: &[u8], path: &Path) -> Result<Figure> {
    let mut r = Bytes::new(data, "PSK");
    let mut points: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut wedges: Vec<(usize, [f32; 2], usize)> = Vec::new();
    let mut faces: Vec<([usize; 3], usize)> = Vec::new();
    let mut materials: Vec<String> = Vec::new();
    let mut bones: Vec<Bone> = Vec::new();
    let mut weights: HashMap<usize, Vec<(usize, f32)>> = HashMap::new();
    while r.rest() >= 32 {
        let name = String::from_utf8_lossy(fixed(r.take(20)?)).into_owned();
        r.u32()?;
        let (size, count) = (r.u32()? as usize, r.u32()? as usize);
        let Some(len) = size.checked_mul(count) else {
            return broken("PSK");
        };
        let raw = r.take(len)?;
        if len == 0 {
            continue;
        }
        for row in raw.chunks_exact(size) {
            let mut r = Bytes::new(row, "PSK");
            match name.as_str() {
                "PNTS0000" => points.push(r.floats()?),
                "VTXNORMS" => normals.push(r.floats()?),
                "VTXW0000" => {
                    // bei kleinen modellen sind die oberen zwei bytes nur müll
                    let point = r.u32()? as usize;
                    let map = r.floats()?;
                    wedges.push((point, map, usize::from(r.u8()?)));
                }
                "FACE0000" => {
                    let corners = [r.u16()?, r.u16()?, r.u16()?].map(usize::from);
                    faces.push((corners, usize::from(r.u8()?)));
                }
                "FACE3200" => {
                    let corners = [r.u32()?, r.u32()?, r.u32()?].map(|v| v as usize);
                    faces.push((corners, usize::from(r.u8()?)));
                }
                "MATT0000" => {
                    materials.push(String::from_utf8_lossy(fixed(r.take(64)?)).into_owned());
                }
                "REFSKELT" | "REFSKEL0" => {
                    let name = String::from_utf8_lossy(fixed(r.take(64)?));
                    let name = name.trim().to_owned();
                    r.take(8)?;
                    bones.push(Bone {
                        name,
                        parent: r.i32()?.max(0) as usize,
                        rotation: r.floats()?,
                        position: r.floats()?,
                    });
                }
                "RAWWEIGHTS" | "RAWW0000" => {
                    let weight = r.f32()?;
                    let (point, bone) = (r.i32()? as usize, r.i32()? as usize);
                    weights.entry(point).or_default().push((bone, weight));
                }
                _ => {}
            }
        }
    }
    if points.len() <= 0x10000 {
        wedges.iter_mut().for_each(|w| w.0 &= 0xffff);
    }
    if points.is_empty() || faces.is_empty() {
        return fail("There is no 3D model in this file");
    }
    let places = places(&bones, &points, &weights);
    let mut figure = Figure::default();
    for (i, (bone, at)) in bones.iter().zip(places).enumerate() {
        let parent = (i > 0 && bone.parent < i).then_some(bone.parent);
        figure
            .joints
            .push(joint(bone.name.clone(), parent, turn(at)));
    }
    let count = faces.iter().map(|f| f.1 + 1).max().unwrap_or(0);
    let mut pictures = Pictures::default();
    for slot in 0..count {
        let name = materials.get(slot).cloned().unwrap_or_default();
        let mut weld = Weld::new(&name);
        for (corners, _) in faces.iter().filter(|f| f.1 == slot) {
            for &corner in corners.iter().rev() {
                let Some(&(point, map, _)) = wedges.get(corner) else {
                    return broken("PSK");
                };
                let Some(&at) = points.get(point) else {
                    return broken("PSK");
                };
                let normal = normals.get(point).map(|n| math::normalize(turn(*n)));
                weld.corner(turn(at), normal, map, || {
                    let own = weights.get(&point).into_iter().flatten();
                    own.copied().filter(|w| w.0 < bones.len()).collect()
                });
            }
        }
        let mut part = weld.done();
        part.picture = pictures.find(&mut figure, path, "", &name);
        if part.picture.is_some() {
            part.color = [1.0; 3];
        }
        figure.parts.push(part);
    }
    if figure.pictures.is_empty() {
        figure.notes.push(
            "This format has no pictures inside. Put them next to the file, named like the \
             materials"
                .into(),
        );
    }
    Ok(figure)
}

/// Je nach Programm sind die Drehungen andersrum gespeichert. Richtig ist, wo die Knochen in
/// der Haut stecken, an der sie ziehen.
fn places(
    bones: &[Bone],
    points: &[Vec3],
    weights: &HashMap<usize, Vec<(usize, f32)>>,
) -> Vec<Vec3> {
    let mut sums = vec![([0.0f32; 3], 0.0f32); bones.len()];
    for (point, list) in weights {
        let Some(p) = points.get(*point) else {
            continue;
        };
        for &(bone, weight) in list {
            if let Some(sum) = sums.get_mut(bone) {
                (0..3).for_each(|k| sum.0[k] += p[k] * weight);
                sum.1 += weight;
            }
        }
    }
    let build = |flip_root: bool, flip: bool| -> Vec<Vec3> {
        let mut worlds: Vec<Matrix> = Vec::new();
        for (i, bone) in bones.iter().enumerate() {
            let [x, y, z, w] = bone.rotation;
            let turned = if i == 0 { flip_root } else { flip };
            let rotation = if turned {
                [-x, -y, -z, w]
            } else {
                [x, y, z, w]
            };
            let own = math::compose([1.0; 3], rotation, bone.position);
            let parent = (i > 0 && bone.parent < i).then(|| worlds[bone.parent]);
            worlds.push(math::multiply(&parent.unwrap_or(IDENTITY), &own));
        }
        worlds.iter().map(super::origin).collect()
    };
    let rate = |places: &[Vec3]| -> f32 {
        let pairs = places.iter().zip(&sums).filter(|(_, s)| s.1 > 0.0);
        pairs
            .map(|(p, s)| math::distance(*p, s.0.map(|v| v / s.1)))
            .sum()
    };
    [(false, true), (true, true), (false, false), (true, false)]
        .map(|(root, rest)| build(root, rest))
        .into_iter()
        .min_by(|a, b| rate(a).total_cmp(&rate(b)))
        .unwrap_or_default()
}
