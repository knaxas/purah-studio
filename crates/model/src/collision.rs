//! Kollisionsnetze rein und raus. Jedes Material ist ein eigenes Netz mit dem Namen `Material_0`.
use std::collections::HashMap;

use formats::havok::{Collision, Material};

use crate::{
    Result, fail, gltf,
    import::Mesh,
    math::{self, Vec3},
    render,
};

const NAME: &str = "Material_";

pub fn export(collision: &Collision) -> Vec<u8> {
    gltf::simple(&split(collision))
}

/// Nur die Punkte, die ein Material auch wirklich benutzt
fn split(collision: &Collision) -> Vec<Mesh> {
    let mut out: Vec<(u16, Mesh, HashMap<u32, u32>)> = Vec::new();
    for (triangle, tag) in collision.triangles.iter().zip(&collision.surface) {
        let place = out.iter().position(|m| m.0 == *tag).unwrap_or_else(|| {
            let name = format!("{NAME}{tag}");
            let mesh = Mesh {
                name,
                ..Mesh::default()
            };
            out.push((*tag, mesh, HashMap::new()));
            out.len() - 1
        });
        let (_, mesh, known) = &mut out[place];
        for v in triangle {
            let index = *known.entry(*v).or_insert_with(|| {
                mesh.points.push(collision.vertices[*v as usize]);
                mesh.points.len() as u32 - 1
            });
            mesh.triangles.push(index);
        }
    }
    out.sort_by_key(|m| m.0);
    out.into_iter().map(|m| m.1).collect()
}

/// Netze ohne passenden Namen bekommen das erste Material.
pub fn import(meshes: &[Mesh], materials: &[Material]) -> Result<Collision> {
    let mut out = Collision {
        materials: materials.to_vec(),
        ..Collision::default()
    };
    for mesh in meshes {
        // blender hängt bei doppelten namen gern „.001“ dran
        let number = mesh.name.strip_prefix(NAME);
        let number = number.map(|n| n.split('.').next().unwrap_or(n));
        let tag: u16 = number.and_then(|n| n.parse().ok()).unwrap_or(0);
        if usize::from(tag) >= materials.len() {
            return fail(format!(
                "“{}”: the collision only has {} materials",
                mesh.name,
                materials.len()
            ));
        }
        let first = out.vertices.len() as u32;
        out.vertices.extend(&mesh.points);
        for t in mesh.triangles.as_chunks::<3>().0 {
            out.triangles.push(t.map(|v| first + v));
            out.surface.push(tag);
        }
    }
    if out.triangles.is_empty() {
        return fail("This glTF file contains no meshes");
    }
    Ok(out)
}

const COLORS: [[f32; 3]; 6] = [
    [0.55, 0.75, 0.6],
    [0.8, 0.62, 0.4],
    [0.5, 0.62, 0.85],
    [0.8, 0.5, 0.6],
    [0.75, 0.75, 0.45],
    [0.6, 0.5, 0.8],
];

pub fn preview(collisions: &[Collision]) -> Vec<render::Mesh> {
    let meshes = collisions.iter().flat_map(split);
    meshes
        .map(|mesh| {
            let tag: usize = mesh.name[NAME.len()..].parse().unwrap_or(0);
            // jedes dreieck für sich, damit man die kanten sieht
            let corners = mesh.triangles.as_chunks::<3>().0.iter();
            let corners = corners.map(|t| t.map(|v| mesh.points[v as usize]));
            let points: Vec<Vec3> = corners.flatten().collect();
            let normals = points.as_chunks::<3>().0.iter().flat_map(|[a, b, c]| {
                let side = math::cross(math::sub(*b, *a), math::sub(*c, *a));
                [math::normalize(side); 3]
            });
            render::Mesh {
                normals: normals.collect(),
                triangles: (0..points.len() as u32).collect(),
                points,
                color: COLORS[tag % COLORS.len()],
                ..render::Mesh::default()
            }
        })
        .collect()
}

pub fn bounds(meshes: &[render::Mesh]) -> (Vec3, Vec3) {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in meshes.iter().flat_map(|m| &m.points) {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    if low[0] > high[0] {
        return ([-1.0; 3], [1.0; 3]);
    }
    (low, high)
}
