//! Findet Arme, Beine und Kopf in fremden Skeletten. Jedes Programm nennt die Knochen anders.
use std::collections::{HashMap, HashSet};

use crate::{
    figure::Joint,
    math::{self, Vec3},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Role {
    Hips,
    Spine,
    Neck,
    Head,
    Shoulder,
    UpperArm,
    LowerArm,
    Hand,
    UpperLeg,
    LowerLeg,
    Foot,
    Toe,
}

const NEEDED: [Role; 6] = [
    Role::UpperArm,
    Role::LowerArm,
    Role::Hand,
    Role::UpperLeg,
    Role::LowerLeg,
    Role::Foot,
];

#[derive(Clone, Debug, Default)]
pub(crate) struct Limbs {
    known: HashMap<(Role, usize), usize>,
    /// Alles zwischen Hüfte und Hals, von unten nach oben
    spine: Vec<usize>,
}

/// Welcher Knochen auf welchen kommt, und wohin er dabei zeigen soll
#[derive(Debug)]
pub(crate) struct Pair {
    pub role: Role,
    pub from: usize,
    pub to: usize,
    pub next: Option<(usize, usize)>,
    pub above: Option<usize>,
}

/// `Left` und `Right` in allen Schreibweisen, die es so gibt. Links ist 0.
fn side(name: &str) -> (Option<usize>, String) {
    let mut words: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in name.chars() {
        let fresh = !c.is_alphanumeric()
            || c.is_uppercase() && last.is_lowercase()
            || c.is_ascii_digit() != last.is_ascii_digit();
        if fresh || words.is_empty() {
            words.push(String::new());
        }
        if c.is_alphanumeric() {
            words.last_mut().unwrap().extend(c.to_lowercase());
        }
        last = c;
    }
    words.retain(|w| !w.is_empty());
    let mut found = None;
    let mut rest = Vec::new();
    for word in words {
        let hit = match word.as_str() {
            "l" | "left" | "lft" => Some(0),
            "r" | "right" | "rgt" => Some(1),
            _ => None,
        };
        if hit.is_some() && found.is_none() {
            found = hit;
            continue;
        }
        let ends = [("left", 0), ("right", 1)];
        let part = ends.iter().find_map(|(end, side)| {
            let rest = word.strip_prefix(end).or_else(|| word.strip_suffix(end))?;
            Some((*side, rest.to_owned()))
        });
        match part {
            Some((side, word)) if found.is_none() => {
                found = Some(side);
                rest.push(word);
            }
            _ => rest.push(word),
        }
    }
    (found, rest.concat())
}

/// So heißen die Knochen bei MikuMikuDance.
fn japanese(name: &str) -> Option<(Role, usize, usize)> {
    let (side, word) = match name.chars().next()? {
        '左' => (0, &name[3..]),
        '右' => (1, &name[3..]),
        _ => {
            return match name {
                "下半身" => Some((Role::Hips, 0, 0)),
                "首" => Some((Role::Neck, 0, 0)),
                "頭" => Some((Role::Head, 0, 0)),
                _ => None,
            };
        }
    };
    let role = match word {
        "肩" => Role::Shoulder,
        "腕" => Role::UpperArm,
        "ひじ" => Role::LowerArm,
        "手首" => Role::Hand,
        "足" => Role::UpperLeg,
        "ひざ" => Role::LowerLeg,
        "足首" => Role::Foot,
        "つま先" => Role::Toe,
        _ => return None,
    };
    Some((role, side, 0))
}

fn role(name: &str) -> Option<(Role, usize, usize)> {
    if let Some(found) = japanese(name) {
        return Some(found);
    }
    let lower = name.to_lowercase();
    let without = [
        "twist",
        "ik",
        "pole",
        "roll",
        "nub",
        "socket",
        "attach",
        "helper",
        "corrective",
        "jiggle",
        "target",
        "ctrl",
        "thumb",
        "index",
        "middle",
        "ring",
        "pinky",
        "little",
        "finger",
        "metacarpal",
        "carpal",
        "eye",
        "hair",
        "skirt",
        "cape",
        "weapon",
        "end",
    ];
    // steht oft davor und sagt nichts, „bip“ und „ik“ kommen sich sonst in die quere
    let (side, rest) = side(name.rsplit([':', '|']).next().unwrap_or(name));
    let mut rest = rest.as_str();
    for front in [
        "mixamorig",
        "valvebiped",
        "bip01",
        "bip001",
        "jbip",
        "bip",
        "def",
        "skeleton",
    ] {
        rest = rest.strip_prefix(front).unwrap_or(rest);
    }
    rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if side.is_none() {
        rest = rest
            .strip_prefix('c')
            .filter(|r| CENTER.contains(r))
            .unwrap_or(rest);
    }
    let parts: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    if without.iter().any(|w| match w.len() {
        2 | 3 => parts.contains(w),
        _ => rest.contains(w),
    }) {
        return None;
    }
    let word = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    let word = word
        .trim_end_matches("jnt")
        .trim_end_matches("joint")
        .trim_end_matches("bone");
    let Some(side) = side else {
        let role = match word {
            "hips" | "hip" | "pelvis" | "waist" => Role::Hips,
            "neck" => Role::Neck,
            "head" => Role::Head,
            _ => return None,
        };
        return Some((role, 0, 0));
    };
    // die zahl sagt, wie sicher das ist, kleiner ist besser
    let first = |number: &str| rest.starts_with(&format!("arm{number}")) || rest == number;
    let found = match word {
        "upperarm" | "uparm" | "shldr" | "armupper" | "bicep" | "humerus" => (Role::UpperArm, 0),
        "forearm" | "lowerarm" | "loarm" | "elbow" | "armlower" | "lowarm" => (Role::LowerArm, 0),
        "arm" if first("2") => (Role::LowerArm, 1),
        "arm" => (Role::UpperArm, 1),
        "hand" | "wrist" => (Role::Hand, 0),
        "palm" => (Role::Hand, 1),
        "clavicle" | "collar" | "collarbone" | "shoulder" => (Role::Shoulder, 0),
        "thigh" | "upleg" | "upperleg" | "legupper" | "femur" => (Role::UpperLeg, 0),
        "calf" | "shin" | "lowerleg" | "loleg" | "leglower" | "lowleg" => (Role::LowerLeg, 0),
        "knee" => (Role::LowerLeg, 1),
        "hip" => (Role::UpperLeg, 2),
        "leg" if rest.starts_with("leg2") => (Role::LowerLeg, 1),
        "leg" if rest.starts_with("leg1") => (Role::UpperLeg, 1),
        "leg" => (Role::LowerLeg, 3),
        "foot" | "ankle" => (Role::Foot, 0),
        "toe" | "toes" | "toebase" | "ball" => (Role::Toe, 0),
        _ => return None,
    };
    Some((found.0, side, found.1))
}

const CENTER: [&str; 6] = ["hips", "hip", "pelvis", "neck", "head", "waist"];

fn chain(joints: &[Joint], from: usize) -> Vec<usize> {
    let mut out = vec![from];
    while let Some(parent) = joints[out[out.len() - 1]].parent {
        if out.len() > joints.len() {
            break;
        }
        out.push(parent);
    }
    out
}

fn shared(joints: &[Joint], a: usize, b: usize) -> Option<usize> {
    let other = chain(joints, b);
    chain(joints, a).into_iter().find(|j| other.contains(j))
}

/// `None` heißt, das ist kein Mensch oder man erkennt es nicht.
pub(crate) fn find(joints: &[Joint], used: Option<&HashSet<usize>>) -> Option<Limbs> {
    named(joints).or_else(|| shaped(joints, used?))
}

fn named(joints: &[Joint]) -> Option<Limbs> {
    let mut best: HashMap<(Role, usize), (usize, usize, usize)> = HashMap::new();
    for (i, joint) in joints.iter().enumerate() {
        let Some((role, side, rank)) = role(&joint.name) else {
            continue;
        };
        let new = (rank, chain(joints, i).len(), i);
        let slot = best.entry((role, side)).or_insert(new);
        *slot = (*slot).min(new);
    }
    let mut known: HashMap<_, _> = best.into_iter().map(|(k, v)| (k, v.2)).collect();
    for side in 0..2 {
        // manche nennen den oberarm schulter und das bein einfach nur bein
        let parent = |i: Option<&usize>| i.and_then(|&i| joints[i].parent);
        if !known.contains_key(&(Role::UpperArm, side)) {
            let above = parent(known.get(&(Role::LowerArm, side)));
            if above.is_some() && above == known.get(&(Role::Shoulder, side)).copied() {
                known.insert((Role::UpperArm, side), above?);
                known.remove(&(Role::Shoulder, side));
            }
        }
        for (upper, lower, end) in [
            (Role::UpperArm, Role::LowerArm, Role::Hand),
            (Role::UpperLeg, Role::LowerLeg, Role::Foot),
        ] {
            let has = |role| known.contains_key(&(role, side));
            if !has(lower) && has(upper) && has(end) {
                let middle = parent(known.get(&(end, side)))?;
                if Some(&middle) != known.get(&(upper, side)) {
                    known.insert((lower, side), middle);
                }
            } else if !has(upper) && has(lower) && has(end) {
                let above = parent(known.get(&(lower, side)))?;
                known.insert((upper, side), above);
            }
        }
    }
    finish(joints, known)
}

/// Keine brauchbaren Namen: was unten endet, sind Füße, was seitlich endet, sind Hände.
fn shaped(joints: &[Joint], used: &HashSet<usize>) -> Option<Limbs> {
    let mut wanted: HashSet<usize> = HashSet::new();
    for &i in used {
        wanted.extend(chain(joints, i));
    }
    let parents: HashSet<usize> = wanted.iter().filter_map(|&i| joints[i].parent).collect();
    let ends: Vec<usize> = wanted.difference(&parents).copied().collect();
    let at = |i: usize| joints[i].at;
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for &i in used {
        low = low.min(at(i)[1]);
        high = high.max(at(i)[1]);
    }
    let tall = high - low;
    if tall <= 0.0 {
        return None;
    }
    let middle = ends.iter().map(|&i| at(i)[0]).sum::<f32>() / ends.len().max(1) as f32;
    let pick = |ok: &dyn Fn(Vec3) -> bool, rate: &dyn Fn(Vec3) -> f32| {
        let fits = ends.iter().copied().filter(|&i| ok(at(i)));
        fits.max_by(|&a, &b| rate(at(a)).total_cmp(&rate(at(b))))
    };
    let mut known = HashMap::new();
    let mut feet = Vec::new();
    let mut hands = Vec::new();
    for sign in [1.0, -1.0] {
        let out = move |p: Vec3| (p[0] - middle) * sign;
        feet.push(pick(&|p| out(p) > 0.0 && p[1] < low + tall * 0.2, &|p| {
            -p[1]
        })?);
        hands.push(pick(&|p| out(p) > 0.0 && p[1] > low + tall * 0.3, &out)?);
    }
    let head = pick(&|p| (p[0] - middle).abs() < tall * 0.1, &|p| p[1])?;
    let root = shared(joints, feet[0], feet[1])?;
    let chest = shared(joints, hands[0], hands[1])?;
    let way = |end: usize, stop: usize| -> Vec<usize> {
        let mut way = chain(joints, end);
        let count = way.iter().position(|&i| i == stop).unwrap_or(way.len());
        way.truncate(count);
        way.reverse();
        way.dedup_by_key(|i| at(*i).map(f32::to_bits));
        way
    };
    for side in 0..2 {
        let leg = way(feet[side], root);
        let arm = way(hands[side], chest);
        if leg.len() < 3 || arm.len() < 3 {
            return None;
        }
        let foot = (2..leg.len()).find(|&k| at(leg[k])[1] < low + tall * 0.15)?;
        let first = foot - 2;
        known.insert((Role::UpperLeg, side), leg[first]);
        known.insert((Role::LowerLeg, side), leg[first + 1]);
        known.insert((Role::Foot, side), leg[foot]);
        if let Some(&toe) = leg.get(foot + 1) {
            known.insert((Role::Toe, side), toe);
        }
        // finger sind kurz, also ist die hand das ende vom letzten langen stück
        let length = |a: usize, b: usize| {
            let way = math::sub(at(a), at(b));
            math::dot(way, way).sqrt()
        };
        let longest = arm
            .windows(2)
            .map(|w| length(w[0], w[1]))
            .fold(0.0, f32::max);
        let long = |k: &usize| length(arm[k - 1], arm[*k]) > longest * 0.6;
        let hand = (2..arm.len()).rev().find(long)?;
        known.insert((Role::UpperArm, side), arm[hand - 2]);
        known.insert((Role::LowerArm, side), arm[hand - 1]);
        known.insert((Role::Hand, side), arm[hand]);
        if hand > 2 {
            known.insert((Role::Shoulder, side), arm[hand - 3]);
        }
    }
    known.insert((Role::Hips, 0), root);
    let mut top = way(head, chest);
    top.truncate(2);
    known.insert((Role::Head, 0), top.pop()?);
    if let Some(neck) = top.pop() {
        known.insert((Role::Neck, 0), neck);
    }
    finish(joints, known)
}

fn finish(joints: &[Joint], mut known: HashMap<(Role, usize), usize>) -> Option<Limbs> {
    let all = (0..2).all(|side| NEEDED.iter().all(|r| known.contains_key(&(*r, side))));
    let head = *known.get(&(Role::Head, 0))?;
    if !all {
        return None;
    }
    let legs = [0, 1].map(|side| known[&(Role::UpperLeg, side)]);
    let hips = shared(joints, legs[0], legs[1])?;
    known.insert((Role::Hips, 0), hips);
    let top = known.get(&(Role::Neck, 0)).copied().unwrap_or(head);
    let start = shared(joints, hips, top)?;
    let mut spine = chain(joints, top);
    let count = spine.iter().position(|&i| i == start)?;
    spine.truncate(count);
    spine.reverse();
    spine.retain(|&i| i != top);
    Some(Limbs { known, spine })
}

impl Limbs {
    pub fn get(&self, role: Role, side: usize) -> usize {
        self.known[&(role, side)]
    }

    fn maybe(&self, role: Role, side: usize) -> Option<usize> {
        self.known.get(&(role, side)).copied()
    }

    pub fn has(&self, role: Role) -> bool {
        self.maybe(role, 0).is_some()
    }

    /// Wie lang die Beine im Schnitt sind
    pub fn leg(&self, joints: &[Joint]) -> f32 {
        let at = |role, side| joints[self.get(role, side)].at;
        let one = |side| {
            let knee = at(Role::LowerLeg, side);
            math::distance(at(Role::UpperLeg, side), knee)
                + math::distance(knee, at(Role::Foot, side))
        };
        (one(0) + one(1)) / 2.0
    }

    /// Links, oben, vorne
    pub fn frame(&self, joints: &[Joint]) -> Option<[Vec3; 3]> {
        let at = |role, side| joints[self.get(role, side)].at;
        let legs = math::sub(at(Role::UpperLeg, 0), at(Role::UpperLeg, 1));
        let middle = |role| {
            let (a, b) = (at(role, 0), at(role, 1));
            std::array::from_fn(|k| (a[k] + b[k]) / 2.0)
        };
        let up = math::sub(at(Role::Head, 0), middle(Role::UpperLeg));
        let front = math::cross(legs, up);
        if math::dot(front, front) < 1e-12 {
            return None;
        }
        // der kopf hängt oft nach vorne, aufrecht ist eher das, was näher an einer achse liegt
        let up = straight(math::normalize(up));
        let front = math::normalize(math::cross(legs, up));
        Some([math::cross(up, front), up, front])
    }

    pub fn pairs(&self, other: &Self) -> Vec<Pair> {
        let mut out = Vec::new();
        let mut add = |role, side, next: &[Role], above: Option<Role>| {
            let (Some(from), Some(to)) = (self.maybe(role, side), other.maybe(role, side)) else {
                return;
            };
            let next = next.iter().find_map(|&next| {
                let side = if next == Role::Head { 0 } else { side };
                Some((self.maybe(next, side)?, other.maybe(next, side)?))
            });
            let above = above.and_then(|role| self.maybe(role, side));
            out.push(Pair {
                role,
                from,
                to,
                next,
                above,
            });
        };
        add(Role::Hips, 0, &[], None);
        add(Role::Neck, 0, &[Role::Head], None);
        add(Role::Head, 0, &[], None);
        for side in 0..2 {
            add(Role::Shoulder, side, &[Role::UpperArm], None);
            add(Role::UpperArm, side, &[Role::LowerArm], None);
            add(Role::LowerArm, side, &[Role::Hand], None);
            add(Role::Hand, side, &[], Some(Role::LowerArm));
            add(Role::UpperLeg, side, &[Role::LowerLeg], None);
            add(Role::LowerLeg, side, &[Role::Foot], None);
            add(Role::Foot, side, &[], None);
        }
        let (own, new) = (&self.spine, &other.spine);
        let count = own.len().min(new.len());
        let starts = |list: &[usize]| -> Vec<usize> {
            (0..count).map(|k| list[k * list.len() / count]).collect()
        };
        let (a, b) = (starts(own), starts(new));
        let end = [Role::Neck, Role::Head]
            .into_iter()
            .find_map(|r| Some((self.maybe(r, 0)?, other.maybe(r, 0)?)));
        for k in 0..count {
            let next = match a.get(k + 1) {
                Some(&next) => Some((next, b[k + 1])),
                None => end,
            };
            let (from, to) = (a[k], b[k]);
            out.push(Pair {
                role: Role::Spine,
                from,
                to,
                next,
                above: None,
            });
        }
        out
    }
}

fn straight(v: Vec3) -> Vec3 {
    let axis = (0..3).max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()));
    let axis = axis.unwrap_or(1);
    if v[axis].abs() < 0.8 {
        return v;
    }
    std::array::from_fn(|k| if k == axis { v[k].signum() } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_many_programs() {
        for (name, wanted) in [
            ("mixamorig:LeftArm", (Role::UpperArm, 0)),
            ("mixamorigRightForeArm", (Role::LowerArm, 1)),
            ("mixamorig:LeftUpLeg", (Role::UpperLeg, 0)),
            ("mixamorig:LeftLeg", (Role::LowerLeg, 0)),
            ("mixamorig:Hips", (Role::Hips, 0)),
            ("upperarm_l", (Role::UpperArm, 0)),
            ("lowerarm_r", (Role::LowerArm, 1)),
            ("thigh_l", (Role::UpperLeg, 0)),
            ("calf_r", (Role::LowerLeg, 1)),
            ("ball_l", (Role::Toe, 0)),
            ("clavicle_l", (Role::Shoulder, 0)),
            ("pelvis", (Role::Hips, 0)),
            ("neck_01", (Role::Neck, 0)),
            ("J_Bip_L_UpperArm", (Role::UpperArm, 0)),
            ("J_Bip_C_Head", (Role::Head, 0)),
            ("Bip001 R Forearm", (Role::LowerArm, 1)),
            ("ValveBiped.Bip01_L_Calf", (Role::LowerLeg, 0)),
            ("upper_arm.L", (Role::UpperArm, 0)),
            ("DEF-shin.R", (Role::LowerLeg, 1)),
            ("lShldr", (Role::UpperArm, 0)),
            ("rThigh", (Role::UpperLeg, 1)),
            ("Arm_1_L", (Role::UpperArm, 0)),
            ("Arm_2_R", (Role::LowerArm, 1)),
            ("Wrist_L", (Role::Hand, 0)),
            ("Leg_1_L", (Role::UpperLeg, 0)),
            ("Leg_2_R", (Role::LowerLeg, 1)),
            ("Ankle_L", (Role::Foot, 0)),
            ("左ひじ", (Role::LowerArm, 0)),
            ("右足", (Role::UpperLeg, 1)),
        ] {
            let found = role(name).map(|(role, side, _)| (role, side));
            assert_eq!(found, Some(wanted), "{name}");
        }
        for name in [
            "upperarm_twist_01_l",
            "mixamorig:LeftHandIndex1",
            "ik_foot_l",
            "Eyeball_L",
            "Finger_A_1_L",
            "Weapon_L",
            "spine_01",
            "左足ＩＫ",
        ] {
            assert_eq!(role(name), None, "{name}");
        }
    }
}
