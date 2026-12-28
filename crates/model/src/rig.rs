//! Baut einer Figur ohne Knochen selbst ein Skelett ein. Sie muss dafür in T-Pose stehen.
use std::collections::HashMap;

use crate::{
    figure::{Figure, Fit, Joint},
    math::{self, Matrix, Vec3},
};

pub const COUNT: usize = 21;

/// Name und woran es hängt. Links ist da, wo die Figur selbst links hat.
pub const JOINTS: [(&str, Option<usize>); COUNT] = [
    ("Hips", None),
    ("Spine", Some(0)),
    ("Chest", Some(1)),
    ("Neck", Some(2)),
    ("Head", Some(3)),
    ("LeftShoulder", Some(2)),
    ("LeftUpperArm", Some(5)),
    ("LeftLowerArm", Some(6)),
    ("LeftHand", Some(7)),
    ("RightShoulder", Some(2)),
    ("RightUpperArm", Some(9)),
    ("RightLowerArm", Some(10)),
    ("RightHand", Some(11)),
    ("LeftUpperLeg", Some(0)),
    ("LeftLowerLeg", Some(13)),
    ("LeftFoot", Some(14)),
    ("LeftToes", Some(15)),
    ("RightUpperLeg", Some(0)),
    ("RightLowerLeg", Some(17)),
    ("RightFoot", Some(18)),
    ("RightToes", Some(19)),
];

const ARMS: [usize; 2] = [6, 10];
const LEGS: [usize; 2] = [13, 17];

/// Das Gegenstück auf der anderen Seite
pub fn mirrored(joint: usize) -> usize {
    match joint {
        5..=8 | 13..=16 => joint + 4,
        9..=12 | 17..=20 => joint - 4,
        _ => joint,
    }
}

#[derive(Clone, Debug)]
pub struct Rig {
    /// Dreht die Figur aufrecht mit dem Gesicht nach vorne und macht sie genau 1 groß.
    pub place: Matrix,
    pub joints: [Vec3; COUNT],
}

/// Gleichmäßig auf der Oberfläche verteilt, sonst zählen feine Stellen viel zu viel.
fn samples(figure: &Figure) -> Vec<Vec3> {
    const WANTED: f32 = 60_000.0;
    let mut all = Vec::new();
    for part in &figure.parts {
        for f in part.triangles.as_chunks::<3>().0 {
            let [a, b, c] = f.map(|i| part.points[i as usize]);
            let normal = math::cross(math::sub(b, a), math::sub(c, a));
            all.push(([a, b, c], math::dot(normal, normal).sqrt()));
        }
    }
    let total: f32 = all.iter().map(|t| t.1).sum();
    let mut out = Vec::new();
    let (mut rest, mut seed) = (0.0, 1u32);
    for ([a, b, c], area) in all {
        rest += area / total.max(1e-20) * WANTED;
        while rest >= 1.0 {
            rest -= 1.0;
            let mut random = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 16_777_216.0
            };
            let (mut u, mut v) = (random(), random());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            out.push(std::array::from_fn(|k| {
                a[k] + (b[k] - a[k]) * u + (c[k] - a[k]) * v
            }));
        }
    }
    out
}

/// Grenzen ohne die paar Ausreißer ganz außen
fn range(values: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    let mut all: Vec<f32> = values.collect();
    if all.len() < 8 {
        return None;
    }
    all.sort_unstable_by(f32::total_cmp);
    let cut = all.len() / 200;
    Some((all[cut], all[all.len() - 1 - cut]))
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (mut sum, mut count) = (0.0, 0.0f32);
    for v in values {
        sum += v;
        count += 1.0;
    }
    (count >= 4.0).then_some(sum / count)
}

/// Wie gut die Punkte zu ihrem Spiegelbild passen, 1 ist perfekt
fn symmetry(points: &[Vec3], axis: usize, low: Vec3, high: Vec3) -> f32 {
    const STEPS: f32 = 24.0;
    let size = (0..3).map(|k| high[k] - low[k]).fold(1e-9, f32::max);
    let middle = (low[axis] + high[axis]) / 2.0;
    let cell = |p: Vec3| -> [i32; 3] {
        std::array::from_fn(|k| ((p[k] - low[k]) / size * STEPS).floor() as i32)
    };
    let mut known: HashMap<[i32; 3], bool> = HashMap::new();
    for p in points {
        known.insert(cell(*p), true);
    }
    let hits = points.iter().filter(|p| {
        let mut other = **p;
        other[axis] = middle * 2.0 - other[axis];
        known.contains_key(&cell(other))
    });
    hits.count() as f32 / points.len().max(1) as f32
}

/// Zwei getrennte Beine an diesem Ende? Dann ist da unten.
fn split(points: &[Vec3], up: usize, side: usize, low: Vec3, high: Vec3, top: bool) -> f32 {
    let tall = high[up] - low[up];
    let middle = (low[side] + high[side]) / 2.0;
    let mut hits = 0;
    for step in 1..=10 {
        let at = step as f32 * 0.03;
        let at = if top {
            high[up] - tall * at
        } else {
            low[up] + tall * at
        };
        let slice = || points.iter().filter(|p| (p[up] - at).abs() < tall * 0.015);
        let near = slice()
            .filter(|p| (p[side] - middle).abs() < tall * 0.012)
            .count();
        let left = slice().filter(|p| p[side] < middle).count();
        let right = slice().count() - left;
        hits += usize::from(near * 40 < left + right && left > 8 && right > 8);
    }
    hits as f32 / 10.0
}

const NOT_UPRIGHT: &str = "No arms and legs were recognized. The model needs to stand upright in \
                           a T-pose, with both arms stretched out to the sides and a small gap \
                           between the legs";

/// Aufrecht hinstellen, Gesicht nach +Z
fn upright(points: &[Vec3], flip: bool, fixed: bool) -> Result<Matrix, String> {
    let bounds = |k: usize| range(points.iter().map(|p| p[k])).unwrap_or_default();
    let all = [bounds(0), bounds(1), bounds(2)];
    let (low, high) = (all.map(|b| b.0), all.map(|b| b.1));
    let size = math::sub(high, low);
    let mut best: Option<(f32, usize, usize, bool)> = None;
    for up in (0..3).filter(|&up| up == 1 || !fixed) {
        for side in (0..3).filter(|&s| s != up) {
            let depth = 3 - up - side;
            // von der seite ist jeder mensch dünner als von vorne
            if size[depth] > size[side] || size[side] < size[up] * 0.25 {
                continue;
            }
            let even = symmetry(points, side, low, high);
            for top in [false, true].into_iter().filter(|top| !top || !fixed) {
                let legs = split(points, up, side, low, high, top);
                let other = split(points, up, side, low, high, !top);
                let normal = if up == 1 && !top { 0.6 } else { 0.0 };
                let rate = even + legs - other + normal;
                if best.is_none_or(|b| rate > b.0) {
                    best = Some((rate, up, side, top));
                }
            }
        }
    }
    let (_, up, side, top) = best.ok_or(NOT_UPRIGHT)?;
    let depth = 3 - up - side;
    let tall = size[up];
    if tall <= 0.0 {
        return Err(NOT_UPRIGHT.into());
    }
    // zehen zeigen nach vorne: unten steht der fuß weiter raus als am knöchel
    let height = |p: &Vec3| match top {
        true => (high[up] - p[up]) / tall,
        false => (p[up] - low[up]) / tall,
    };
    let part = |from: f32, to: f32| {
        let own = points
            .iter()
            .filter(move |p| (from..to).contains(&height(p)));
        range(own.map(|p| p[depth]))
    };
    let foot = part(-0.1, 0.035);
    let ankle = part(0.06, 0.12);
    let mut front = match (foot, ankle) {
        (Some(foot), Some(ankle)) => (foot.0 + foot.1) - (ankle.0 + ankle.1) >= 0.0,
        _ => true,
    };
    front ^= flip;
    let mut m = [[0.0; 4]; 3];
    m[1][up] = if top { -1.0 } else { 1.0 };
    m[2][depth] = if front { 1.0 } else { -1.0 };
    let (y, z) = (m[1], m[2]);
    let x = math::cross([y[0], y[1], y[2]], [z[0], z[1], z[2]]);
    m[0][..3].copy_from_slice(&x);
    for row in &mut m {
        *row = row.map(|v| v / tall);
    }
    let middle: Vec3 = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
    let moved = math::point(&m, middle);
    m[0][3] = -moved[0];
    m[1][3] = 0.5 - moved[1];
    m[2][3] = -moved[2];
    Ok(m)
}

/// `Err` sagt, woran es liegt.
pub fn find(figure: &Figure, fit: &Fit) -> Result<Rig, String> {
    let turn = math::from_euler(fit.turn.map(f32::to_radians));
    let turn = math::compose([1.0; 3], turn, [0.0; 3]);
    let raw = samples(figure);
    let raw: Vec<Vec3> = raw.iter().map(|p| math::point(&turn, *p)).collect();
    if raw.len() < 1000 {
        return Err(NOT_UPRIGHT.into());
    }
    // wer selbst dreht, weiß es besser
    let place = upright(&raw, fit.flip, fit.turn != [0.0; 3])?;
    let points: Vec<Vec3> = raw.iter().map(|p| math::point(&place, *p)).collect();
    let mut joints = [[0.0f32; 3]; COUNT];
    let middle_z = |from: f32, to: f32, half: f32| {
        let own = points.iter();
        let own = own.filter(|p| (from..to).contains(&p[1]) && p[0].abs() < half);
        range(own.map(|p| p[2])).map(|(a, b)| (a + b) / 2.0)
    };

    // beine: von unten hoch, bis es in der mitte genauso dick ist wie an den beinen. nur auf
    // die lücke schauen reicht nicht, oberschenkel berühren sich oft
    let depth = |y: f32, from: f32, to: f32| {
        let own = points.iter().filter(|p| (p[1] - y).abs() < 0.012);
        let own = own.filter(|p| (from..to).contains(&p[0].abs()));
        range(own.map(|p| p[2])).map_or(0.0, |z| z.1 - z.0)
    };
    let mut crotch = 0.0;
    let mut open = 0;
    for step in 4..60 {
        let y = step as f32 * 0.01;
        let legs = depth(y, 0.03, 0.07).max(depth(y, 0.07, 0.12));
        if depth(y, 0.0, 0.012) < legs * 0.72 {
            crotch = y;
            open += 1;
        } else if y - crotch > 0.04 && open > 5 {
            break;
        }
    }
    if open < 8 {
        // ein kleid oder umhang, dann eben so wie bei den meisten menschen
        crotch = 0.45;
    }
    let crotch = crotch.clamp(0.25, 0.55);

    // arme: von der hand nach innen, bis es plötzlich viel dicker wird
    let mut reach = [0.0; 2];
    let mut pits = [0.0; 2];
    let mut thickness = 0.0f32;
    let mut lines: [Vec<(f32, Vec3, f32)>; 2] = [Vec::new(), Vec::new()];
    for (side, sign) in [1.0f32, -1.0].into_iter().enumerate() {
        let out = |p: &Vec3| p[0] * sign;
        let upper = || points.iter().filter(|p| p[1] > crotch * 0.9);
        let Some((_, tip)) = range(upper().map(out).filter(|x| *x > 0.0)) else {
            return Err(NOT_UPRIGHT.into());
        };
        reach[side] = tip;
        let steps = 40;
        for step in 0..steps {
            let x = tip * (1.0 - (step as f32 + 0.5) / steps as f32);
            let half = tip / steps as f32;
            let slice = || upper().filter(|p| (out(p) - x).abs() < half);
            let (y, z) = (range(slice().map(|p| p[1])), range(slice().map(|p| p[2])));
            if let (Some(y), Some(z)) = (y, z) {
                let at = [x * sign, (y.0 + y.1) / 2.0, (z.0 + z.1) / 2.0];
                lines[side].push((x, at, y.1 - y.0));
            }
        }
        if lines[side].len() < steps / 2 {
            return Err(NOT_UPRIGHT.into());
        }
        // eine hand ist schmaler als der arm lang ist, also zählt nur die äußere hälfte
        let mut thick: Vec<f32> = lines[side][2..steps * 2 / 5].iter().map(|l| l.2).collect();
        thick.sort_unstable_by(f32::total_cmp);
        let normal = thick[thick.len() / 2].max(0.02);
        thickness = thickness.max(normal);
        let pit = lines[side].iter().skip(4).find(|l| l.2 > normal * 2.2);
        pits[side] = pit.map_or(tip * 0.3, |l| l.0);
    }
    let reach = (reach[0] + reach[1]) / 2.0;
    // breiter als hoch heißt, sie liegt und die beine wurden für arme gehalten
    if reach > 0.95 {
        return Err(NOT_UPRIGHT.into());
    }
    if thickness > (reach - (pits[0] + pits[1]) / 2.0) * 0.5 {
        return Err(NOT_UPRIGHT.into());
    }
    let pit = ((pits[0] + pits[1]) / 2.0).clamp(reach * 0.12, reach * 0.55);
    if reach < 0.27 || reach - pit < 0.15 {
        return Err(
            "The arms hang down or are too close to the body. The model needs a T-pose, \
                    with both arms stretched out to the sides"
                .into(),
        );
    }
    let along = |side: usize, x: f32| -> Vec3 {
        let line = &lines[side];
        let near = line
            .iter()
            .min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
        let mut at = near.map_or([0.0; 3], |l| l.1);
        at[0] = if side == 0 { x } else { -x };
        at
    };
    for (side, &first) in ARMS.iter().enumerate() {
        let outer = along(side, pit + (reach - pit) * 0.15);
        let mut shoulder = outer;
        shoulder[0] = (pit * 0.92).max(0.04) * if side == 0 { 1.0 } else { -1.0 };
        // bei schrägen armen liegt die schulter höher als der arm
        let far = along(side, pit + (reach - pit) * 0.6);
        let slope = (outer[1] - far[1]) / (far[0] - outer[0]).abs().max(1e-3);
        shoulder[1] += slope.clamp(0.0, 1.5) * (outer[0] - shoulder[0]).abs();
        let long = reach - pit;
        joints[first] = shoulder;
        joints[first + 1] = along(side, pit + long * 0.40);
        joints[first + 2] = along(side, pit + long * 0.76);
        if joints[first + 2][1] < shoulder[1] - (reach - pit) * 1.6 {
            return Err(
                "The arms hang down. The model needs a T-pose, with both arms stretched \
                        out to the sides"
                    .into(),
            );
        }
    }
    let shoulder = (joints[6][1] + joints[10][1]) / 2.0;
    if shoulder < crotch + 0.1 {
        return Err(NOT_UPRIGHT.into());
    }

    for (side, &first) in LEGS.iter().enumerate() {
        let sign = if side == 0 { 1.0 } else { -1.0 };
        let center = |y: f32| -> Vec3 {
            let slice = || {
                let own = points.iter();
                own.filter(|p| (p[1] - y).abs() < 0.015 && p[0] * sign > 0.0 && p[0].abs() < pit)
            };
            let x = mean(slice().map(|p| p[0])).unwrap_or(0.06 * sign);
            let z = range(slice().map(|p| p[2])).map_or(0.0, |z| (z.0 + z.1) / 2.0);
            [x, y, z]
        };
        let hip = crotch + 0.045;
        let ankle = 0.05;
        let mut top = center((crotch - 0.03).max(0.15));
        top[1] = hip;
        joints[first] = top;
        joints[first + 1] = center(ankle + (hip - ankle) * 0.49);
        joints[first + 2] = center(ankle + 0.02);
        joints[first + 2][1] = ankle;
        let foot = points.iter().filter(|p| p[1] < 0.04 && p[0] * sign > 0.0);
        let front = range(foot.map(|p| p[2])).map_or(0.08, |z| z.1);
        let from = joints[first + 2];
        joints[first + 3] = [
            from[0],
            0.015,
            from[2] + ((front - from[2]) * 0.6).max(0.02),
        ];
    }

    // hals: die schmalste stelle über den schultern
    let mut neck = (shoulder + 0.03, f32::MAX);
    for step in 0..40 {
        let y = shoulder + 0.02 + step as f32 * 0.005;
        if y > 0.93 {
            break;
        }
        let slice = points.iter().filter(|p| (p[1] - y).abs() < 0.006);
        if let Some((a, b)) = range(slice.map(|p| p[0]))
            && b - a < neck.1 * 0.97
        {
            neck = (y, b - a);
        }
    }
    let neck = neck.0;
    let head = neck + (1.0 - neck) * 0.25;
    let hips = crotch + 0.07;
    let body = |y: f32| [0.0, y, middle_z(y - 0.02, y + 0.02, pit).unwrap_or(0.0)];
    let chest = hips + (neck - hips) * 0.6;
    joints[0] = body(hips);
    joints[1] = body(hips + (neck - hips) * 0.28);
    joints[2] = body(chest);
    joints[3] = body(neck);
    joints[4] = [0.0, head, joints[3][2]];
    for (side, first) in [5, 9].into_iter().enumerate() {
        let arm = joints[ARMS[side]];
        joints[first] = [arm[0] * 0.35, arm[1], (arm[2] + joints[2][2]) / 2.0];
    }
    for (joint, moved) in joints.iter_mut().zip(fit.moved) {
        for k in 0..3 {
            joint[k] += moved[k];
        }
    }
    let place = math::multiply(&place, &turn);
    Ok(Rig { place, joints })
}

/// Abstand zu einer Strecke
fn away(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let line = math::sub(b, a);
    let t = math::dot(math::sub(p, a), line) / math::dot(line, line).max(1e-9);
    let t = t.clamp(0.0, 1.0);
    math::distance(p, std::array::from_fn(|k| a[k] + line[k] * t))
}

impl Rig {
    /// Wohin jeder Knochen reicht
    fn ends(&self) -> [Vec3; COUNT] {
        let j = &self.joints;
        std::array::from_fn(|i| match i {
            // kopf und hand haben kein gelenk mehr hinter sich
            4 => [j[4][0], j[4][1].max(0.98), j[4][2]],
            8 | 12 => std::array::from_fn(|k| j[i][k] + (j[i][k] - j[i - 1][k]) * 0.5),
            16 | 20 => [j[i][0], j[i][1], j[i][2] + 0.03],
            2 => j[3],
            0 => j[1],
            _ => j[i + 1],
        })
    }

    /// Welche Knochen an einem Punkt überhaupt ziehen dürfen
    fn allowed(&self, p: Vec3, bone: usize) -> bool {
        let side = |first: usize| if first % 8 == 5 { 1.0 } else { -1.0 };
        let arm = |first: usize| self.joints[first][0].abs();
        let hips = self.joints[13][1].midpoint(self.joints[17][1]);
        match bone {
            6..=8 | 10..=12 => {
                let first = if bone < 9 { 6 } else { 10 };
                p[0] * side(first - 1) > arm(first) * 0.8 && p[1] > hips - 0.12
                    || away(p, self.joints[first + 1], self.ends()[first + 2]) < 0.06
            }
            5 | 9 => p[0] * side(bone) > 0.0 && p[1] > self.joints[2][1],
            13..=20 => p[0] * side(if bone < 17 { 13 } else { 9 }) > -0.004 && p[1] < hips + 0.05,
            _ => {
                let out = p[0].abs() - arm(6).max(arm(10));
                (out < 0.03 || p[1] > self.joints[3][1]) && p[1] > hips - 0.09
            }
        }
    }

    fn pull(&self, p: Vec3) -> Vec<(usize, f32)> {
        let ends = self.ends();
        let rate = |i: usize| (i, away(p, self.joints[i], ends[i]));
        let mut all: Vec<(usize, f32)> = (0..COUNT)
            .filter(|&i| self.allowed(p, i))
            .map(rate)
            .collect();
        if all.is_empty() {
            all.extend((0..COUNT).map(rate));
        }
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        all.truncate(4);
        let near = all[0].1;
        for (_, way) in &mut all {
            *way = (-(*way - near) / 0.014).exp();
        }
        all.retain(|w| w.1 > 0.02);
        let sum: f32 = all.iter().map(|w| w.1).sum();
        all.iter_mut().for_each(|w| w.1 /= sum);
        all
    }
}

impl Figure {
    /// Dieselbe Figur, aufrecht und mit Knochen
    pub fn with_rig(&self, rig: &Rig) -> Self {
        let mut out = self.clone();
        out.joints = JOINTS
            .iter()
            .zip(rig.joints)
            .map(|(&(name, parent), at)| Joint {
                name: name.into(),
                parent,
                at,
            })
            .collect();
        // an nähten liegen punkte doppelt, die müssen genau gleich mitgehen
        let mut numbers: HashMap<[i32; 3], usize> = HashMap::new();
        let mut weights: Vec<[f32; COUNT]> = Vec::new();
        let mut slots: Vec<Vec<usize>> = Vec::new();
        let mut near: Vec<Vec<usize>> = Vec::new();
        for part in &mut out.parts {
            for p in &mut part.points {
                *p = math::point(&rig.place, *p);
            }
            for n in part.normals.iter_mut().flatten() {
                *n = math::normalize(math::direction(&rig.place, *n));
            }
            let own = part.points.iter().map(|p| {
                let key = p.map(|v| (v * 20_000.0).round() as i32);
                *numbers.entry(key).or_insert_with(|| {
                    let mut row = [0.0; COUNT];
                    for (bone, weight) in rig.pull(*p) {
                        row[bone] = weight;
                    }
                    weights.push(row);
                    near.push(Vec::new());
                    weights.len() - 1
                })
            });
            let own: Vec<usize> = own.collect();
            for f in part.triangles.as_chunks::<3>().0 {
                let f = f.map(|i| own[i as usize]);
                for k in 0..3 {
                    near[f[k]].push(f[(k + 1) % 3]);
                    near[f[k]].push(f[(k + 2) % 3]);
                }
            }
            slots.push(own);
        }
        // ein paar mal mit den nachbarn mischen, dann knickt es an den gelenken weicher
        for _ in 0..4 {
            let new = weights.iter().zip(&near).map(|(own, near)| {
                if near.is_empty() {
                    return *own;
                }
                std::array::from_fn(|b| {
                    let others: f32 = near.iter().map(|&n| weights[n][b]).sum();
                    own[b] * 0.5 + others / near.len() as f32 * 0.5
                })
            });
            weights = new.collect();
        }
        for (part, slots) in out.parts.iter_mut().zip(slots) {
            part.weights = slots
                .into_iter()
                .map(|slot| {
                    let row = weights[slot].iter().copied().enumerate();
                    let mut row: Vec<(usize, f32)> = row.filter(|w| w.1 > 0.01).collect();
                    row.sort_by(|a, b| b.1.total_cmp(&a.1));
                    row.truncate(4);
                    let sum: f32 = row.iter().map(|w| w.1).sum();
                    row.iter_mut().for_each(|w| w.1 /= sum.max(1e-6));
                    row
                })
                .collect();
        }
        out
    }
}
