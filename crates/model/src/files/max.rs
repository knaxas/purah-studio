//! `.3ds` aus dem uralten 3D Studio: ein Baum aus Blöcken
use super::{Bytes, HashMap, Path, Pictures, Weld, Z_UP, broken, fixed, turn_point};
use crate::{
    Result,
    figure::Figure,
    math::{self, Vec3},
};

#[derive(Default)]
struct Object {
    name: String,
    points: Vec<Vec3>,
    maps: Vec<[f32; 2]>,
    faces: Vec<[usize; 3]>,
    /// Bitweise, wer mit wem glatt verbunden ist
    smooth: Vec<u32>,
    materials: Vec<(String, Vec<usize>)>,
}

#[derive(Default)]
struct Material {
    name: String,
    color: [f32; 3],
    picture: String,
    both_sides: bool,
}

#[derive(Default)]
struct Scene {
    objects: Vec<Object>,
    materials: Vec<Material>,
}

fn word(r: &mut Bytes<'_>) -> Result<String> {
    let rest = &r.data[r.at..];
    let raw = fixed(rest);
    r.take((raw.len() + 1).min(rest.len()))?;
    Ok(String::from_utf8_lossy(raw).into_owned())
}

fn walk(r: &mut Bytes<'_>, scene: &mut Scene, inside: u16) -> Result<()> {
    while r.rest() >= 6 {
        let (kind, size) = (r.u16()?, r.u32()? as usize);
        if size < 6 {
            return broken("3DS");
        }
        // die letzte größe stimmt in alten dateien nicht immer
        let raw = r.take((size - 6).min(r.rest()))?;
        let mut own = Bytes::new(raw, "3DS");
        let object = scene.objects.last_mut();
        match (kind, object) {
            (0x4d4d | 0x3d3d | 0x4100, _) => walk(&mut own, scene, kind)?,
            (0x4000, _) => {
                let name = word(&mut own)?;
                scene.objects.push(Object {
                    name,
                    ..Object::default()
                });
                walk(&mut own, scene, kind)?;
            }
            (0x4110, Some(object)) => {
                for _ in 0..own.u16()? {
                    object.points.push(own.floats()?);
                }
            }
            (0x4140, Some(object)) => {
                for _ in 0..own.u16()? {
                    let [u, v] = own.floats()?;
                    object.maps.push([u, 1.0 - v]);
                }
            }
            (0x4120, Some(object)) => {
                for _ in 0..own.u16()? {
                    let corners = [own.u16()?, own.u16()?, own.u16()?].map(usize::from);
                    object.faces.push(corners);
                    own.u16()?;
                }
                walk(&mut own, scene, kind)?;
            }
            (0x4130, Some(object)) => {
                let name = word(&mut own)?;
                let mut faces = Vec::new();
                for _ in 0..own.u16()? {
                    faces.push(usize::from(own.u16()?));
                }
                object.materials.push((name, faces));
            }
            (0x4150, Some(object)) => {
                while own.rest() >= 4 {
                    object.smooth.push(own.u32()?);
                }
            }
            (0xafff, _) => {
                scene.materials.push(Material {
                    color: [0.8; 3],
                    ..Material::default()
                });
                walk(&mut own, scene, kind)?;
            }
            (0xa000, _) => {
                if let Some(material) = scene.materials.last_mut() {
                    material.name = word(&mut own)?;
                }
            }
            (0xa081, _) => {
                if let Some(material) = scene.materials.last_mut() {
                    material.both_sides = true;
                }
            }
            (0xa020 | 0xa200, _) => walk(&mut own, scene, kind)?,
            (0xa300, _) if inside == 0xa200 => {
                if let Some(material) = scene.materials.last_mut() {
                    material.picture = word(&mut own)?;
                }
            }
            (0x0010 | 0x0011, _) if inside == 0xa020 => {
                let color = match kind {
                    0x0010 => own.floats()?,
                    _ => own.array::<3>()?.map(|v| f32::from(v) / 255.0),
                };
                if let Some(material) = scene.materials.last_mut() {
                    material.color = color;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn read(data: &[u8], path: &Path) -> Result<Figure> {
    if !data.starts_with(&[0x4d, 0x4d]) {
        return broken("3DS");
    }
    let mut scene = Scene::default();
    walk(&mut Bytes::new(data, "3DS"), &mut scene, 0)?;
    let mut figure = Figure::default();
    let mut pictures = Pictures::default();
    for object in &scene.objects {
        if object
            .faces
            .iter()
            .flatten()
            .any(|&i| i >= object.points.len())
        {
            return broken("3DS");
        }
        let points: Vec<Vec3> = object
            .points
            .iter()
            .map(|p| turn_point(&Z_UP, *p))
            .collect();
        let normals = smooth(object, &points);
        let mut used = vec![false; object.faces.len()];
        let mut lists: Vec<(&str, Vec<usize>)> = Vec::new();
        for (name, faces) in &object.materials {
            let mut own = faces.clone();
            own.retain(|&f| used.get_mut(f).is_some_and(|u| !std::mem::replace(u, true)));
            lists.push((name, own));
        }
        lists.push(("", (0..used.len()).filter(|&f| !used[f]).collect()));
        for (name, faces) in lists {
            let mut weld = Weld::new(&object.name);
            for face in faces {
                for (k, &i) in object.faces[face].iter().enumerate() {
                    let map = object.maps.get(i).copied().unwrap_or_default();
                    weld.corner(points[i], Some(normals[face][k]), map, Vec::new);
                }
            }
            let mut part = weld.done();
            if let Some(material) = scene.materials.iter().find(|m| m.name == name) {
                part.color = material.color;
                part.both_sides = material.both_sides;
                part.picture = pictures.find(&mut figure, path, &material.picture, name);
                if part.picture.is_some() {
                    part.color = [1.0; 3];
                }
            }
            figure.parts.push(part);
        }
    }
    Ok(figure)
}

/// Normalen gibt es in dem Format nicht, nur Gruppen, die zusammen rund sein sollen.
fn smooth(object: &Object, points: &[Vec3]) -> Vec<[Vec3; 3]> {
    let flat: Vec<Vec3> = object
        .faces
        .iter()
        .map(|f| {
            let [a, b, c] = f.map(|i| points[i]);
            math::cross(math::sub(b, a), math::sub(c, a))
        })
        .collect();
    let mut around: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, face) in object.faces.iter().enumerate() {
        for &corner in face {
            around.entry(corner).or_default().push(i);
        }
    }
    let group = |face: usize| object.smooth.get(face).copied().unwrap_or(0);
    let faces = object.faces.iter().enumerate();
    faces
        .map(|(i, face)| {
            face.map(|corner| {
                let mut sum = flat[i];
                for &other in &around[&corner] {
                    if other != i && group(other) & group(i) != 0 {
                        (0..3).for_each(|k| sum[k] += flat[other][k]);
                    }
                }
                math::normalize(sum)
            })
        })
        .collect()
}
