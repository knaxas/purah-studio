//! Macht aus einem Modell etwas, das sich zeichnen und bewegen lässt
use std::collections::HashMap;

use crate::{
    Bone, Model,
    animation::Animation,
    material::{Entry, Sheet, Value},
    math::{self, Matrix, Vec3},
    render::{Levels, Mesh, Texture},
};

/// Haltung ohne Bewegung und welche Knochen woran ziehen
struct Skin {
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    weights: Vec<Vec<(usize, f32)>>,
}

#[derive(Default)]
pub struct Textures {
    known: HashMap<String, Option<usize>>,
    pub levels: Vec<Levels>,
    pub missing: Vec<String>,
}

impl Textures {
    fn index(
        &mut self,
        name: &str,
        load: &mut dyn FnMut(&str) -> Option<Texture>,
    ) -> Option<usize> {
        if let Some(index) = self.known.get(name) {
            return *index;
        }
        let index = load(name).map(|texture| {
            self.levels.push(Levels::new(texture));
            self.levels.len() - 1
        });
        if index.is_none() {
            self.missing.push(name.to_owned());
        }
        self.known.insert(name.to_owned(), index);
        index
    }
}

pub struct Body {
    pub meshes: Vec<Mesh>,
    skins: Vec<Skin>,
}

impl Body {
    pub fn new(
        model: &Model,
        sheets: &[Sheet],
        textures: &mut Textures,
        load: &mut dyn FnMut(&str) -> Option<Texture>,
    ) -> Self {
        Self::simple(model, sheets, textures, load, |_| 0)
    }

    /// `lod` sagt bei so vielen Stufen, welche genommen wird, 0 ist die feinste.
    pub fn simple(
        model: &Model,
        sheets: &[Sheet],
        textures: &mut Textures,
        load: &mut dyn FnMut(&str) -> Option<Texture>,
        lod: impl Fn(usize) -> usize,
    ) -> Self {
        let (mut meshes, mut skins) = (Vec::new(), Vec::new());
        for shape in &model.shapes {
            let points = model.placed(shape, "_p0", true).unwrap_or_default();
            let normals = model.placed(shape, "_n0", false).unwrap_or_default();
            let material = model.materials.get(shape.material);
            let color = material.and_then(|m| m.textures.iter().find(|t| t.0 == "_a0"));
            let texture = color.and_then(|(_, name)| textures.index(name, load));
            let map = model.attribute(shape, "_u0").unwrap_or_default();
            let on = |e: &Entry| {
                e.name == "gsys_alpha_test_enable" && e.value == Value::Text("true".into())
            };
            let sheet = sheets.get(shape.material);
            meshes.push(Mesh {
                points: points.clone(),
                normals: normals.clone(),
                map: map.iter().map(|v| [v[0], v[1]]).collect(),
                triangles: model
                    .triangles(shape, lod(shape.lods.len()))
                    .unwrap_or_default(),
                color: if texture.is_some() {
                    [1.0; 3]
                } else {
                    [0.7; 3]
                },
                colors: Vec::new(),
                texture,
                cutout: sheet.is_some_and(|sheet| sheet.entries.iter().any(on)),
            });
            let rigid = || vec![vec![(shape.bone, 1.0)]; shape.vertices];
            skins.push(Skin {
                points,
                normals,
                weights: model.weights(shape).unwrap_or_else(rigid),
            });
        }
        Self { meshes, skins }
    }

    /// Ein einzelnes Netz mit fertigen Gewichten
    pub fn single(mesh: Mesh, weights: Vec<Vec<(usize, f32)>>) -> Self {
        let skin = Skin {
            points: mesh.points.clone(),
            normals: mesh.normals.clone(),
            weights,
        };
        Self {
            meshes: vec![mesh],
            skins: vec![skin],
        }
    }

    /// Kleinste und größte Ecke in Ruhe
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in self.skins.iter().flat_map(|s| &s.points) {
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

    pub fn pose(&mut self, bones: &[Bone], animation: Option<(&Animation, f32)>) {
        let moved: Option<Vec<Matrix>> = animation.map(|(animation, frame)| {
            std::iter::zip(animation.world(bones, frame), bones)
                .map(|(m, bone)| math::multiply(&m, &math::invert(&bone.world)))
                .collect()
        });
        for (mesh, skin) in self.meshes.iter_mut().zip(&self.skins) {
            let Some(moved) = moved.as_ref().filter(|m| !m.is_empty()) else {
                mesh.points.clone_from(&skin.points);
                mesh.normals.clone_from(&skin.normals);
                continue;
            };
            for (i, weights) in skin.weights.iter().enumerate() {
                let mut m: Matrix = [[0.0; 4]; 3];
                for (bone, weight) in weights {
                    let Some(own) = moved.get(*bone) else {
                        continue;
                    };
                    for (a, b) in m.as_flattened_mut().iter_mut().zip(own.as_flattened()) {
                        *a += b * weight;
                    }
                }
                if let Some(point) = mesh.points.get_mut(i) {
                    *point = math::point(&m, skin.points[i]);
                }
                if let Some(normal) = mesh.normals.get_mut(i) {
                    *normal = math::normalize(math::direction(&m, skin.normals[i]));
                }
            }
        }
    }
}
