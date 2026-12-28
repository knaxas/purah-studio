//! Bewegungen aus `.anim.bfres`: lesen, ausrechnen und durch neue ersetzen
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{
    Error, Result, fail,
    math::{self, Vec3},
    more_bones,
    shapes::{Bone, Source},
};

/// So viele Bilder laufen im Spiel pro Sekunde durch
pub const RATE: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Cubic,
    Linear,
    Step,
    Baked,
}

#[derive(Clone, Debug)]
struct Curve {
    target: u32,
    shape: Shape,
    wrap: [u16; 2],
    frames: Vec<f32>,
    keys: Vec<[f32; 4]>,
    start: f32,
    end: f32,
    delta: f32,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub bone: String,
    scale: Option<Vec3>,
    rotation: Option<[f32; 4]>,
    position: Option<Vec3>,
    curves: Vec<Curve>,
}

#[derive(Clone, Debug)]
pub struct Animation {
    pub name: String,
    pub frames: usize,
    pub looped: bool,
    pub euler: bool,
    pub tracks: Vec<Track>,
    at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub scale: Vec3,
    pub rotation: [f32; 4],
    pub position: Vec3,
}

impl Pose {
    pub fn of(bone: &Bone) -> Self {
        Self {
            scale: bone.scale,
            rotation: bone.rotation,
            position: bone.position,
        }
    }
}

/// Neue Bewegung für einen Knochen, ein Eintrag pro Bild
#[derive(Clone, Debug)]
pub struct Motion {
    pub bone: String,
    pub poses: Vec<Pose>,
}

pub fn read(data: &[u8]) -> Result<Vec<Animation>> {
    if !data.starts_with(b"FRES") {
        return fail("This is not an animation file");
    }
    let source = Source::new(data);
    let first = source.pointer(0x58)?;
    let count = source.names(source.pointer(0x60)?)?.len();
    (0..count)
        .map(|i| animation(&source, first + i * 0x50))
        .collect()
}

fn animation(source: &Source<'_>, at: usize) -> Result<Animation> {
    let r = &source.0;
    if r.slice(at, 4)? != b"FSKA" {
        return fail("This animation has an unknown structure");
    }
    let flags = r.u32(at + 4)?;
    let tracks = source.pointer(at + 0x28)?;
    let mut out = Animation {
        name: source.string(at + 8)?,
        frames: r.offset(at + 0x40)?,
        looped: flags & 4 != 0,
        euler: flags >> 12 & 7 == 1,
        tracks: Vec::new(),
        at,
    };
    for i in 0..source.index(at + 0x4c)? {
        out.tracks.push(track(source, tracks + i * 0x38)?);
    }
    Ok(out)
}

fn track(source: &Source<'_>, at: usize) -> Result<Track> {
    let r = &source.0;
    let curves = source.pointer(at + 8)?;
    let mut base = source.pointer(at + 0x10)?;
    let flags = r.u32(at + 0x28)?;
    let mut out = Track {
        bone: source.string(at)?,
        scale: None,
        rotation: None,
        position: None,
        curves: Vec::new(),
    };
    if flags & 8 != 0 {
        out.scale = Some(source.floats(base)?);
        base += 12;
    }
    if flags & 16 != 0 {
        out.rotation = Some(source.floats(base)?);
        base += 16;
    }
    if flags & 32 != 0 {
        out.position = Some(source.floats(base)?);
    }
    for i in 0..usize::from(r.u8(at + 0x2e)?) {
        out.curves.push(curve(source, curves + i * 0x30)?);
    }
    Ok(out)
}

fn curve(source: &Source<'_>, at: usize) -> Result<Curve> {
    let r = &source.0;
    let (frames, keys) = (source.pointer(at)?, source.pointer(at + 8)?);
    let flags = r.u16(at + 0x10)?;
    let count = source.index(at + 0x12)?;
    let (scale, offset) = (source.f32(at + 0x20)?, source.f32(at + 0x24)?);
    let (shape, width) = match flags >> 4 & 7 {
        0 => (Shape::Cubic, 4),
        1 => (Shape::Linear, 2),
        2 => (Shape::Baked, 1),
        4 => (Shape::Step, 1),
        other => return fail(format!("The curve type {other} is unknown")),
    };
    let mut out = Curve {
        target: r.u32(at + 0x14)?,
        shape,
        wrap: [flags >> 8 & 3, flags >> 12 & 3],
        frames: Vec::with_capacity(count),
        keys: Vec::with_capacity(count),
        start: source.f32(at + 0x18)?,
        end: source.f32(at + 0x1c)?,
        delta: source.f32(at + 0x28)?,
    };
    for i in 0..count {
        out.frames.push(match flags & 3 {
            _ if shape == Shape::Baked => out.start + i as f32,
            0 => source.f32(frames + i * 4)?,
            1 => f32::from(r.u16(frames + i * 2)? as i16) / 32.0,
            _ => r.u8(frames + i)?.into(),
        });
        let mut key = [0.0; 4];
        for (k, slot) in key.iter_mut().enumerate().take(width) {
            let index = i * width + k;
            let raw = match flags >> 2 & 3 {
                0 => source.f32(keys + index * 4)?,
                1 => f32::from(r.u16(keys + index * 2)? as i16),
                _ => f32::from(r.u8(keys + index)? as i8),
            };
            *slot = raw * scale + if k == 0 { offset } else { 0.0 };
        }
        out.keys.push(key);
    }
    Ok(out)
}

impl Curve {
    fn value(&self, frame: f32) -> f32 {
        let length = self.end - self.start;
        let mut frame = frame;
        let mut extra = 0.0;
        if length > 0.0 && (frame < self.start || frame > self.end) {
            let laps = ((frame - self.start) / length).floor();
            match self.wrap[usize::from(frame > self.end)] {
                1 => frame -= laps * length,
                2 => {
                    frame -= laps * length;
                    if laps as i64 % 2 != 0 {
                        frame = self.start + self.end - frame;
                    }
                }
                3 => {
                    frame -= laps * length;
                    extra = laps * self.delta;
                }
                _ => frame = frame.clamp(self.start, self.end),
            }
        }
        let next = self.frames.partition_point(|&f| f <= frame);
        let i = next.saturating_sub(1);
        let Some(key) = self.keys.get(i) else {
            return extra;
        };
        let t = match self.frames.get(i + 1) {
            Some(after) if *after > self.frames[i] => {
                ((frame - self.frames[i]) / (after - self.frames[i])).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        extra
            + match self.shape {
                Shape::Cubic => key[0] + t * (key[1] + t * (key[2] + t * key[3])),
                Shape::Linear => key[0] + t * key[1],
                Shape::Step => key[0],
                Shape::Baked => {
                    let after = self.keys.get(i + 1).unwrap_or(key);
                    key[0] + t * (after[0] - key[0])
                }
            }
    }
}

impl Track {
    /// `rest` ist die Haltung ohne Bewegung, falls hier was fehlt.
    pub fn pose(&self, frame: f32, euler: bool, rest: &Pose) -> Pose {
        let mut pose = *rest;
        if let Some(scale) = self.scale {
            pose.scale = scale;
        }
        if let Some(position) = self.position {
            pose.position = position;
        }
        let mut turn = self.rotation.unwrap_or(if euler {
            let [x, y, z] = math::to_euler(rest.rotation);
            [x, y, z, 1.0]
        } else {
            rest.rotation
        });
        for curve in &self.curves {
            let value = curve.value(frame);
            match curve.target {
                0x04 | 0x08 | 0x0c => pose.scale[curve.target as usize / 4 - 1] = value,
                0x10 | 0x14 | 0x18 => pose.position[curve.target as usize / 4 - 4] = value,
                0x20 | 0x24 | 0x28 | 0x2c => turn[curve.target as usize / 4 - 8] = value,
                _ => {}
            }
        }
        pose.rotation = if euler {
            math::from_euler([turn[0], turn[1], turn[2]])
        } else {
            let length = turn.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
            turn.map(|v| v / length)
        };
        pose
    }
}

impl Animation {
    /// Wo jeder Knochen in diesem Moment steht
    pub fn world(&self, bones: &[Bone], frame: f32) -> Vec<math::Matrix> {
        let mut out: Vec<math::Matrix> = Vec::with_capacity(bones.len());
        for bone in bones {
            let rest = Pose::of(bone);
            let track = self.tracks.iter().find(|t| t.bone == bone.name);
            let pose = track.map_or(rest, |t| t.pose(frame, self.euler, &rest));
            let own = math::compose(pose.scale, pose.rotation, pose.position);
            out.push(match bone.parent {
                Some(parent) => math::multiply(&out[parent], &own),
                None => own,
            });
        }
        out
    }
}

/// Hängt neue Daten hinten an eine BFRES. Neue Zeiger müssen in die Tabelle am Ende, sonst
/// biegt das Spiel sie beim Laden nicht um.
pub(crate) struct Extend {
    pub data: Vec<u8>,
    pub pointers: Vec<usize>,
}

impl Extend {
    pub fn align(&mut self) -> usize {
        self.data.resize(self.data.len().next_multiple_of(8), 0);
        self.data.len()
    }

    pub fn set_u32(&mut self, at: usize, value: u32) {
        self.data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub fn set_u16(&mut self, at: usize, value: usize) {
        self.data[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }

    pub fn point(&mut self, at: usize, to: usize) {
        self.data[at..at + 8].copy_from_slice(&(to as u64).to_le_bytes());
        self.pointers.push(at);
    }

    fn floats(&mut self, values: impl IntoIterator<Item = f32>) -> usize {
        let at = self.align();
        for value in values {
            self.data.extend(value.to_le_bytes());
        }
        at
    }

    pub fn finish(mut self) -> Result<Vec<u8>> {
        let source = Source::new(&self.data);
        let table = source.0.offset(0x18)?;
        if source.0.slice(table, 4)? != b"_RLT" {
            return fail("The pointer table of this file is missing");
        }
        let sections = source.0.offset(table + 8)?;
        let entries = table + 0x10 + sections * 0x18;
        let mut list = Vec::new();
        let mut heads = Vec::new();
        for i in 0..sections {
            let at = table + 0x10 + i * 0x18;
            let head = source.0.slice(at, 0x18)?.to_vec();
            let (first, count) = (source.0.offset(at + 0x10)?, source.0.offset(at + 0x14)?);
            let from = list.len();
            for k in first..first + count {
                list.push(source.0.array::<8>(entries + k * 8)?);
            }
            if i == 0 {
                self.pointers.sort_unstable();
                self.pointers.dedup();
                for &at in &self.pointers {
                    let known = list.iter().any(|entry| covers(entry, at));
                    if !known {
                        let mut entry = [0, 0, 0, 0, 1, 0, 1, 0];
                        entry[..4].copy_from_slice(&(at as u32).to_le_bytes());
                        list.push(entry);
                    }
                }
            }
            heads.push((head, from, list.len() - from));
        }
        let start = self.align();
        self.data.extend(b"_RLT");
        for word in [start, sections, 0] {
            self.data.extend((word as u32).to_le_bytes());
        }
        for (i, (mut head, from, count)) in heads.into_iter().enumerate() {
            if i == 0 {
                head[12..16].copy_from_slice(&(start as u32).to_le_bytes());
            }
            head[16..20].copy_from_slice(&(from as u32).to_le_bytes());
            head[20..24].copy_from_slice(&(count as u32).to_le_bytes());
            self.data.extend(head);
        }
        self.data.extend(list.as_flattened());
        self.set_u32(0x18, start as u32);
        let size = self.data.len() as u32;
        self.set_u32(0x1c, size);
        Ok(self.data)
    }
}

fn covers(entry: &[u8; 8], at: usize) -> bool {
    let first = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) as usize;
    let repeats = usize::from(u16::from_le_bytes([entry[4], entry[5]]));
    let (run, gap) = (usize::from(entry[6]), usize::from(entry[7]));
    let Some(way) = at.checked_sub(first).filter(|way| way % 8 == 0) else {
        return false;
    };
    let (row, column) = (
        (way / 8) / (run + gap).max(1),
        (way / 8) % (run + gap).max(1),
    );
    row < repeats && column < run
}

/// Alle Texte in der Datei, die auch jemand benutzt, und wo sie stehen. Davor steht immer die Länge.
pub fn names(data: &[u8]) -> Vec<(usize, String)> {
    let Some(pool) = memchr::memmem::find_iter(data, b"_STR").find(|at| at % 8 == 0) else {
        return Vec::new();
    };
    let words = data.as_chunks::<8>().0.iter();
    let used: HashSet<u64> = words.map(|w| u64::from_le_bytes(*w)).collect();
    let source = Source::new(data).0;
    let mut out = Vec::new();
    let mut at = pool + 20;
    while let Ok(len) = source.u16(at) {
        let len = usize::from(len);
        let Some(text) = source.slice(at + 2, len + 1).ok().filter(|t| t[len] == 0) else {
            break;
        };
        if used.contains(&(at as u64)) {
            out.push((at, String::from_utf8_lossy(&text[..len]).into_owned()));
        }
        at = (at + 3 + len).next_multiple_of(2);
    }
    out
}

/// Gibt Texturen, zwischen denen eine Animation wechselt, andere Namen.
pub fn rename(data: &[u8], new: &BTreeMap<String, String>) -> Result<Vec<u8>> {
    let mut out = Extend {
        data: data.to_vec(),
        pointers: Vec::new(),
    };
    let mut places = HashMap::new();
    for (at, name) in names(data) {
        if let Some(name) = new.get(&name) {
            let to = out.text(name);
            places.insert(at as u64, to);
        }
    }
    for (i, word) in data.as_chunks::<8>().0.iter().enumerate() {
        if let Some(to) = places.get(&u64::from_le_bytes(*word)) {
            out.point(i * 8, *to);
        }
    }
    out.finish()
}

/// Lässt Stützpunkte weg, die auf einer Geraden zwischen ihren Nachbarn liegen.
fn thin(values: &[f32], tolerance: f32) -> Vec<usize> {
    let mut keep = vec![0];
    let mut stack = vec![(0, values.len() - 1)];
    while let Some((from, to)) = stack.pop() {
        if to <= from {
            continue;
        }
        let step = (values[to] - values[from]) / (to - from) as f32;
        let worst = (from + 1..to)
            .map(|i| {
                (
                    i,
                    (values[i] - values[from] - step * (i - from) as f32).abs(),
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match worst {
            Some((i, distance)) if distance > tolerance => stack.extend([(from, i), (i, to)]),
            _ => keep.push(to),
        }
    }
    keep.sort_unstable();
    keep
}

/// Für eigene Knochen hat die Bewegung noch keinen Platz, der kommt hier dazu.
fn with_tracks(data: &[u8], animation: &Animation, bones: &[&str]) -> Result<Vec<u8>> {
    let source = Source::new(data);
    let (links, tracks) = (animation.at + 0x20, animation.at + 0x28);
    let count = animation.tracks.len();
    let old = source.0.slice(source.pointer(tracks)?, count * 0x38)?;
    let mut out = Extend {
        data: data.to_vec(),
        pointers: Vec::new(),
    };
    let texts: Vec<usize> = bones.iter().map(|bone| out.text(bone)).collect();
    let start = out.align();
    out.data.extend(old);
    out.data.resize(start + (count + bones.len()) * 0x38, 0);
    for i in 0..count {
        for k in [0, 8, 0x10, 0x18, 0x20] {
            let to = Source::new(old).pointer(i * 0x38 + k)?;
            if to != 0 {
                out.point(start + i * 0x38 + k, to);
            }
        }
    }
    for (i, text) in texts.into_iter().enumerate() {
        out.point(start + (count + i) * 0x38, text);
    }
    out.point(tracks, start);
    // welcher knochen das ist, trägt das spiel beim laden selbst ein
    let to = out.align();
    out.data.resize(to + (count + bones.len()) * 2, 0xff);
    out.point(links, to);
    out.set_u16(animation.at + 0x4c, count + bones.len());
    out.finish()
}

/// Schreibt eine Bewegung neu. Name und Schleife bleiben, Knochen kommen nur eigene dazu.
pub fn replace(data: &[u8], name: &str, motions: &[Motion]) -> Result<Vec<u8>> {
    let all = read(data)?;
    let animation = all
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| Error(format!("There is no animation “{name}”")))?;
    let frames = motions.iter().map(|m| m.poses.len()).max().unwrap_or(0);
    if frames == 0 {
        return fail(format!("The new animation “{name}” is empty"));
    }
    if frames > 0x7fff {
        return fail(format!("The new animation “{name}” is too long"));
    }
    if !animation
        .tracks
        .iter()
        .any(|t| motions.iter().any(|m| m.bone == t.bone))
    {
        return fail(format!("“{name}”: none of the bones fit"));
    }
    let known: HashSet<&str> = animation.tracks.iter().map(|t| t.bone.as_str()).collect();
    let missing = motions.iter().filter(|m| !m.poses.is_empty());
    let missing: Vec<&str> = missing
        .map(|m| m.bone.as_str())
        .filter(|b| more_bones::is_own(b) && !known.contains(b))
        .collect();
    if !missing.is_empty() {
        return replace(&with_tracks(data, animation, &missing)?, name, motions);
    }
    let tracks = Source::new(data).pointer(animation.at + 0x28)?;
    let mut out = Extend {
        data: data.to_vec(),
        pointers: Vec::new(),
    };
    let mut total = 0;
    for (i, track) in animation.tracks.iter().enumerate() {
        let at = tracks + i * 0x38;
        let Some(motion) = motions
            .iter()
            .find(|m| m.bone == track.bone && !m.poses.is_empty())
        else {
            out.set_u32(at + 0x30, total as u32);
            total += track.curves.len();
            continue;
        };
        let mut rows: Vec<Vec<f32>> = vec![Vec::new(); 10];
        let mut last = [0.0f32; 4];
        for (k, pose) in motion.poses.iter().enumerate() {
            let turn = if animation.euler {
                let mut turn = math::to_euler(pose.rotation);
                if k > 0 {
                    turn = near_euler(turn, last);
                }
                [turn[0], turn[1], turn[2], 1.0]
            } else {
                let same: f32 = std::iter::zip(pose.rotation, last)
                    .map(|(a, b)| a * b)
                    .sum();
                pose.rotation.map(|v| if same < 0.0 { -v } else { v })
            };
            last = turn;
            let row = pose.scale.into_iter().chain(turn).chain(pose.position);
            for (list, value) in rows.iter_mut().zip(row) {
                list.push(value);
            }
        }
        let base = out.floats(rows.iter().map(|list| list[0]));
        out.point(at + 0x10, base);
        let mut flags = Source::new(data).0.u32(at + 0x28)? & 0x0080_0000 | 0x38;
        let mut curves = Vec::new();
        let mut counts = [0usize; 3];
        // drehung hat vier plätze, bei winkeln ist der letzte immer 1
        let targets = [4, 8, 12, 0x20, 0x24, 0x28, 0x2c, 0x10, 0x14, 0x18];
        for (row, values) in rows.iter().enumerate() {
            let group = [0, 0, 0, 1, 1, 1, 1, 2, 2, 2][row];
            let tolerance = [1e-4, 5e-5, 1e-4][group];
            if values.iter().all(|v| (v - values[0]).abs() <= tolerance) {
                continue;
            }
            flags |= 1 << (6 + row);
            counts[group] += 1;
            let keep = thin(values, tolerance);
            let times = out.floats(keep.iter().map(|&k| k as f32));
            let keys = out.floats(keep.iter().enumerate().flat_map(|(n, &k)| {
                let next = keep
                    .get(n + 1)
                    .map_or(0.0, |&next| values[next] - values[k]);
                [values[k], next]
            }));
            curves.push((targets[row], times, keys, keep.len(), values));
        }
        let start = out.align();
        out.data.resize(start + curves.len() * 0x30, 0);
        for (n, (target, times, keys, count, values)) in curves.iter().enumerate() {
            let at = start + n * 0x30;
            out.point(at, *times);
            out.point(at + 8, *keys);
            let wrap = if animation.looped { 0x1100 } else { 0 };
            out.set_u16(at + 0x10, 0x10 | wrap);
            out.set_u16(at + 0x12, *count);
            out.set_u32(at + 0x14, *target);
            let end = (values.len() - 1) as f32;
            out.set_u32(at + 0x1c, end.to_bits());
            out.set_u32(at + 0x20, 1f32.to_bits());
            let delta = values[values.len() - 1] - values[0];
            out.set_u32(at + 0x28, delta.to_bits());
        }
        if curves.is_empty() {
            out.data[at + 8..at + 16].fill(0);
        } else {
            out.point(at + 8, start);
        }
        out.set_u32(at + 0x28, flags);
        out.data[at + 0x2c] = counts[0] as u8;
        out.data[at + 0x2d] = (counts[0] + counts[1]) as u8;
        out.data[at + 0x2e] = curves.len() as u8;
        out.data[at + 0x2f] = 7;
        out.set_u32(at + 0x30, total as u32);
        total += curves.len();
    }
    let length = frames - 1;
    let baked = total * (4 * (length + 1) + 28).next_multiple_of(8);
    out.set_u32(animation.at + 0x40, length as u32);
    out.set_u32(animation.at + 0x44, total as u32);
    out.set_u32(animation.at + 0x48, baked as u32);
    out.finish()
}

/// Winkel springen sonst bei 180 Grad einmal rum.
fn near_euler(turn: Vec3, last: [f32; 4]) -> Vec3 {
    use std::f32::consts::{PI, TAU};
    let close = |v: Vec3| -> Vec3 {
        std::array::from_fn(|k| v[k] + ((last[k] - v[k]) / TAU).round() * TAU)
    };
    let way = |v: Vec3| (0..3).map(|k| (v[k] - last[k]).abs()).sum::<f32>();
    let one = close(turn);
    let other = close([turn[0] + PI, PI - turn[1], turn[2] + PI]);
    if way(other) < way(one) { other } else { one }
}
