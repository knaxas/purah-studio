//! `.pmx` und `.pmd` aus MikuMikuDance. Z zeigt dort von einem weg, darum wird gespiegelt.
use super::{Bytes, HashMap, Path, Pictures, Weld, broken, fixed, joint};
use crate::{Error, Result, fail, figure::Figure, math::Vec3};

/// Eine Einheit ist ungefähr so viele Meter
const UNIT: f32 = 0.08;

struct Vertex {
    at: Vec3,
    normal: Vec3,
    map: [f32; 2],
    weights: Vec<(usize, f32)>,
}

struct Material {
    name: String,
    picture: String,
    color: [f32; 3],
    both_sides: bool,
    visible: bool,
    count: usize,
}

struct Bone {
    name: String,
    parent: Option<usize>,
    at: Vec3,
}

fn flip([x, y, z]: Vec3, unit: f32) -> Vec3 {
    [x * unit, y * unit, -z * unit]
}

pub fn pmx(data: &[u8], path: &Path) -> Result<Figure> {
    let mut r = Bytes::new(data, "PMX");
    if r.take(4)? != b"PMX " {
        return broken("PMX");
    }
    r.f32()?;
    let count = usize::from(r.u8()?);
    let globals = r.take(count)?.to_vec();
    let [encoding, extra, vertex, texture, _, bone, ..] = globals[..] else {
        return broken("PMX");
    };
    let text = |r: &mut Bytes<'_>| -> Result<String> {
        let len = r.count(1)?;
        let raw = r.take(len)?;
        Ok(if encoding == 0 {
            let words = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            String::from_utf16_lossy(&words.collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(raw).into_owned()
        })
    };
    // punkte zählen ohne vorzeichen, alles andere mit
    let link = |r: &mut Bytes<'_>, size: u8| -> Result<Option<usize>> {
        let value = match size {
            1 => i32::from(r.u8()? as i8),
            2 => i32::from(r.u16()? as i16),
            _ => r.i32()?,
        };
        Ok(usize::try_from(value).ok())
    };
    for _ in 0..4 {
        text(&mut r)?;
    }
    let mut vertices = Vec::new();
    for _ in 0..r.count(38)? {
        let at = r.floats()?;
        let normal = r.floats()?;
        let map = r.floats()?;
        r.take(usize::from(extra) * 16)?;
        let mut weights: Vec<(Option<usize>, f32)> = Vec::new();
        match r.u8()? {
            0 => weights.push((link(&mut r, bone)?, 1.0)),
            kind @ (1 | 3) => {
                let (a, b) = (link(&mut r, bone)?, link(&mut r, bone)?);
                let weight = r.f32()?;
                weights.extend([(a, weight), (b, 1.0 - weight)]);
                if kind == 3 {
                    r.take(36)?;
                }
            }
            2 | 4 => {
                let mut bones = [None; 4];
                for slot in &mut bones {
                    *slot = link(&mut r, bone)?;
                }
                for bone in bones {
                    weights.push((bone, r.f32()?));
                }
            }
            _ => return broken("PMX"),
        }
        r.f32()?;
        let weights = weights
            .into_iter()
            .filter_map(|(b, w)| Some((b?, w)))
            .filter(|w| w.1 > 0.0)
            .collect();
        vertices.push(Vertex {
            at,
            normal,
            map,
            weights,
        });
    }
    let mut corners = Vec::new();
    for _ in 0..r.count(usize::from(vertex))? {
        corners.push(match vertex {
            1 => usize::from(r.u8()?),
            2 => usize::from(r.u16()?),
            _ => r.u32()? as usize,
        });
    }
    let mut pictures = Vec::new();
    for _ in 0..r.count(4)? {
        pictures.push(text(&mut r)?);
    }
    let mut materials = Vec::new();
    for _ in 0..r.count(80)? {
        let name = text(&mut r)?;
        text(&mut r)?;
        let color: [f32; 4] = r.floats()?;
        r.take(28)?;
        let flags = r.u8()?;
        r.take(20)?;
        let picture = link(&mut r, texture)?;
        link(&mut r, texture)?;
        r.u8()?;
        match r.u8()? {
            0 => _ = link(&mut r, texture)?,
            _ => _ = r.u8()?,
        }
        text(&mut r)?;
        materials.push(Material {
            name,
            picture: picture
                .and_then(|p| pictures.get(p))
                .cloned()
                .unwrap_or_default(),
            color: [color[0], color[1], color[2]],
            both_sides: flags & 1 != 0,
            visible: color[3] > 0.01,
            count: r.u32()? as usize,
        });
    }
    let mut bones = Vec::new();
    for _ in 0..r.count(20)? {
        let name = text(&mut r)?;
        text(&mut r)?;
        let at = r.floats()?;
        let parent = link(&mut r, bone)?;
        r.i32()?;
        let flags = r.u16()?;
        match flags & 1 {
            0 => _ = r.take(12)?,
            _ => _ = link(&mut r, bone)?,
        }
        if flags & 0x300 != 0 {
            link(&mut r, bone)?;
            r.f32()?;
        }
        if flags & 0x400 != 0 {
            r.take(12)?;
        }
        if flags & 0x800 != 0 {
            r.take(24)?;
        }
        if flags & 0x2000 != 0 {
            r.i32()?;
        }
        if flags & 0x20 != 0 {
            link(&mut r, bone)?;
            r.take(8)?;
            for _ in 0..r.count(1)? {
                link(&mut r, bone)?;
                if r.u8()? != 0 {
                    r.take(24)?;
                }
            }
        }
        bones.push(Bone { name, parent, at });
    }
    build(&vertices, &corners, materials, &bones, path)
}

pub fn pmd(data: &[u8], path: &Path) -> Result<Figure> {
    let mut r = Bytes::new(data, "PMD");
    if r.take(3)? != b"Pmd" {
        return broken("PMD");
    }
    let text = |raw: &[u8]| encoding_rs::SHIFT_JIS.decode(fixed(raw)).0.into_owned();
    r.take(4 + 20 + 256)?;
    let mut vertices = Vec::new();
    for _ in 0..r.count(38)? {
        let (at, normal, map) = (r.floats()?, r.floats()?, r.floats()?);
        let bones = [usize::from(r.u16()?), usize::from(r.u16()?)];
        let weight = f32::from(r.u8()?) / 100.0;
        r.u8()?;
        let mut weights = vec![(bones[0], weight), (bones[1], 1.0 - weight)];
        weights.retain(|w| w.1 > 0.0);
        vertices.push(Vertex {
            at,
            normal,
            map,
            weights,
        });
    }
    let mut corners = Vec::new();
    for _ in 0..r.count(2)? {
        corners.push(usize::from(r.u16()?));
    }
    let mut materials = Vec::new();
    for i in 0..r.count(70)? {
        let color: [f32; 4] = r.floats()?;
        r.take(28 + 2)?;
        let count = r.u32()? as usize;
        let picture = text(r.take(20)?);
        materials.push(Material {
            name: format!("Material {i}"),
            // hinter dem stern steht nur noch ein bild für den glanz
            picture: picture.split('*').next().unwrap_or_default().to_owned(),
            color: [color[0], color[1], color[2]],
            both_sides: color[3] < 1.0,
            visible: color[3] > 0.01,
            count,
        });
    }
    let mut bones = Vec::new();
    for _ in 0..r.u16()? {
        let name = text(r.take(20)?);
        let parent = r.u16()?;
        r.take(5)?;
        bones.push(Bone {
            name,
            parent: (parent != 0xffff).then_some(parent.into()),
            at: r.floats()?,
        });
    }
    build(&vertices, &corners, materials, &bones, path)
}

fn build(
    vertices: &[Vertex],
    corners: &[usize],
    materials: Vec<Material>,
    bones: &[Bone],
    path: &Path,
) -> Result<Figure> {
    let damaged = || Error("This MikuMikuDance file is damaged".into());
    let mut figure = Figure::default();
    let names: HashMap<&str, usize> = bones
        .iter()
        .enumerate()
        .rev()
        .map(|(i, b)| (b.name.as_str(), i))
        .collect();
    for (i, bone) in bones.iter().enumerate() {
        // im kreis verkettet würde alles hängen bleiben
        let mut parent = bone.parent.filter(|&p| p < bones.len());
        let (mut at, mut steps) = (parent, 0);
        while let Some(next) = at {
            steps += 1;
            if next == i || steps > bones.len() {
                parent = None;
                break;
            }
            at = bones[next].parent.filter(|&p| p < bones.len());
        }
        figure
            .joints
            .push(joint(bone.name.clone(), parent, flip(bone.at, UNIT)));
    }
    // „足D“ und so sind doppelte beine, die nur für die animation da sind
    let real: Vec<usize> = bones
        .iter()
        .enumerate()
        .map(|(i, bone)| {
            let plain = bone.name.strip_suffix('D');
            let plain = plain.or(match bone.name.as_str() {
                "左足先EX" => Some("左足首"),
                "右足先EX" => Some("右足首"),
                _ => None,
            });
            plain.and_then(|n| names.get(n)).copied().unwrap_or(i)
        })
        .collect();
    let mut pictures = Pictures::default();
    let mut from = 0usize;
    for material in materials {
        let own = corners.get(from..from.saturating_add(material.count));
        let own = own.ok_or_else(damaged)?;
        from += material.count;
        if !material.visible {
            continue;
        }
        let mut weld = Weld::new(&material.name);
        for triangle in own.as_chunks::<3>().0 {
            // gespiegelt heißt auch andersrum
            for &i in triangle.iter().rev() {
                let v = vertices.get(i).ok_or_else(damaged)?;
                weld.corner(flip(v.at, UNIT), Some(flip(v.normal, 1.0)), v.map, || {
                    let list = v.weights.iter().filter(|w| w.0 < real.len());
                    list.map(|&(b, w)| (real[b], w)).collect()
                });
            }
        }
        let mut part = weld.done();
        part.both_sides = material.both_sides;
        part.picture = pictures.find(&mut figure, path, &material.picture, &material.name);
        part.color = match part.picture {
            Some(_) => [1.0; 3],
            None => material.color,
        };
        figure.parts.push(part);
    }
    if figure.parts.is_empty() {
        return fail("There is no 3D model in this file");
    }
    Ok(figure)
}
