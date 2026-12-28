//! Macht Netze einfacher, ohne dass Nähte aufgehen oder Texturen verrutschen
use std::collections::HashMap;

use meshopt::{SimplifyOptions, SimplifyVertex, simplify_with_attributes_and_locks_decoder};

use crate::{
    Mesh,
    figure::{Figure, Part},
    math::Vec3,
};

/// So viele Dreiecke dürfen es für eine Figur werden
pub const TARGET: usize = 45_000;

/// Flache Kopie von allem, was beim Vereinfachen zählt
struct Skin {
    points: Vec<Vec3>,
    /// Normale und Texturplatz
    extra: Vec<f32>,
    locks: Vec<SimplifyVertex>,
}

fn simplify(skin: &Skin, triangles: &[u32], wanted: usize, error: f32) -> Vec<u32> {
    let run = |options| {
        simplify_with_attributes_and_locks_decoder(
            triangles,
            &skin.points,
            &skin.extra,
            &[0.5, 0.5, 0.5, 1.0, 1.0],
            20,
            &skin.locks,
            wanted * 3,
            error,
            options,
            None,
        )
    };
    let careful = run(SimplifyOptions::Prune);
    if careful.len() <= wanted * 3 * 5 / 4 {
        return careful;
    }
    // zu viele nähte, dann darf er auch die anfassen, nur zwischen den teilen nicht
    let bold = run(SimplifyOptions::Prune | SimplifyOptions::Permissive);
    if bold.len() < careful.len() {
        bold
    } else {
        careful
    }
}

fn key(p: Vec3) -> [u32; 3] {
    p.map(|v| (v + 0.0).to_bits())
}

/// Nur noch die Punkte, die jemand benutzt. Zurück kommt, wo jeder neue vorher war.
fn compact(triangles: &mut [u32]) -> Vec<usize> {
    let mut known: HashMap<u32, u32> = HashMap::new();
    let mut from = Vec::new();
    for corner in triangles {
        let next = from.len() as u32;
        let index = *known.entry(*corner).or_insert(next);
        if index == next {
            from.push(*corner as usize);
        }
        *corner = index;
    }
    from
}

impl Figure {
    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.triangles.len() / 3).sum()
    }

    /// Bringt alles zusammen auf etwa so viele Dreiecke.
    pub fn reduce(&mut self, wanted: usize) {
        if self.triangles() <= wanted {
            return;
        }
        let mut skin = Skin {
            points: Vec::new(),
            extra: Vec::new(),
            locks: Vec::new(),
        };
        let mut triangles = Vec::new();
        let mut owners = Vec::new();
        let mut shared: HashMap<[u32; 3], usize> = HashMap::new();
        for (i, part) in self.parts.iter().enumerate() {
            let first = skin.points.len() as u32;
            triangles.extend(part.triangles.iter().map(|t| t + first));
            for (k, &p) in part.points.iter().enumerate() {
                let n = part.normals.as_ref().and_then(|n| n.get(k)).copied();
                let map = part.map.get(k).copied().unwrap_or_default();
                skin.points.push(p);
                skin.extra.extend(n.unwrap_or_default());
                skin.extra
                    .extend(map.map(|v| if v.is_finite() { v } else { 0.0 }));
                owners.push(i);
                let owner = shared.entry(key(p)).or_insert(i);
                if *owner != i {
                    *owner = usize::MAX;
                }
            }
        }
        skin.locks.extend(
            skin.points
                .iter()
                .map(|p| match shared[&key(*p)] == usize::MAX {
                    true => SimplifyVertex::Protect,
                    false => SimplifyVertex::None,
                }),
        );
        let new = simplify(&skin, &triangles, wanted, 0.05);
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); self.parts.len()];
        let mut starts = vec![0u32; self.parts.len()];
        for i in 1..self.parts.len() {
            starts[i] = starts[i - 1] + self.parts[i - 1].points.len() as u32;
        }
        for corners in new.as_chunks::<3>().0 {
            let own = corners.map(|c| owners[c as usize]);
            // grenzt an ein anderes teil, das wäre dann ein dreieck mit zwei materialien
            if own[0] == own[1] && own[1] == own[2] {
                lists[own[0]].extend(corners.map(|c| c - starts[own[0]]));
            }
        }
        for (part, triangles) in self.parts.iter_mut().zip(lists) {
            part.keep(triangles);
        }
        self.parts.retain(|p| !p.triangles.is_empty());
    }
}

impl Part {
    fn keep(&mut self, mut triangles: Vec<u32>) {
        let from = compact(&mut triangles);
        self.points = from.iter().map(|&i| self.points[i]).collect();
        if let Some(normals) = &mut self.normals {
            *normals = from.iter().map(|&i| normals[i]).collect();
        }
        if !self.map.is_empty() {
            self.map = from.iter().map(|&i| self.map[i]).collect();
        }
        if !self.weights.is_empty() {
            self.weights = from
                .iter()
                .map(|&i| std::mem::take(&mut self.weights[i]))
                .collect();
        }
        self.triangles = triangles;
    }
}

impl Mesh {
    /// Einfachere Stufen für die Ferne, jede hat nur noch halb so viele Dreiecke. Die Punkte
    /// bleiben dieselben.
    pub fn add_levels(&mut self, count: usize) {
        let mut skin = Skin {
            points: self.points.clone(),
            extra: Vec::new(),
            locks: vec![SimplifyVertex::None; self.points.len()],
        };
        for i in 0..self.points.len() {
            let n = self.normals.as_ref().map(|n| n[i]).unwrap_or_default();
            let map = self.maps.first().map(|m| m[i]).unwrap_or_default();
            skin.extra.extend(n);
            skin.extra.extend(map);
        }
        self.levels.clear();
        let mut last = self.triangles.clone();
        for step in 1..count {
            let wanted = (self.triangles.len() / 3) >> step;
            if wanted >= 300 {
                let error = 0.02 * step as f32;
                let next = simplify(&skin, &last, wanted, error);
                if !next.is_empty() && next.len() < last.len() {
                    last = next;
                }
            }
            self.levels.push(last.clone());
        }
    }
}
