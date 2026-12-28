//! Eigene Knochen für Haare und Umhänge, hinten ans Skelett vom Spiel gehängt
use crate::{
    Model, Result,
    animation::Extend,
    figure::{Joint, position},
    math::{self, Vec3},
    shapes::Source,
};

const OWN: &str = "Own_";
const SIZE: usize = 0x58;
/// In den Punkten ist die Nummer nur ein Byte groß
pub(crate) const MOST: usize = 255;

pub(crate) struct NewBone {
    pub name: String,
    /// Kann auch ein anderer neuer sein, dann muss der vorher kommen
    pub parent: usize,
    /// Platz im Modell, nicht relativ zum Elternteil
    pub at: Vec3,
}

pub(crate) fn is_own(name: &str) -> bool {
    name.starts_with(OWN)
}

/// Gleicher Knochen, gleicher Name, auch wenn die Bewegung aus einer anderen Datei kommt
pub(crate) fn own_name(name: &str) -> String {
    let mut out = OWN.to_owned();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if c.is_ascii() {
            out.push('_');
        } else {
            out.push_str(&format!("{:x}", u32::from(c)));
        }
    }
    out
}

/// Nur die Knochen vom Spiel. Die eigenen stehen immer dahinter.
pub(crate) fn joints(model: &Model) -> Vec<Joint> {
    let bones = model.bones.iter().take_while(|b| !is_own(&b.name));
    bones.map(Joint::from).collect()
}

impl Model {
    /// Zu manchen Bewegungen gehört eine zweite Datei nur mit Skelett, da müssen sie auch rein.
    pub fn with_own_bones_of(&self, other: &Self) -> Result<Option<Self>> {
        let mut new: Vec<NewBone> = Vec::new();
        let mut worlds = Vec::new();
        for bone in other.bones.iter().filter(|b| is_own(&b.name)) {
            let Some(parent) = bone.parent.map(|p| other.bones[p].name.as_str()) else {
                continue;
            };
            let old = self.bones.iter().position(|b| b.name == parent);
            let own = || new.iter().position(|b| b.name == parent);
            let Some(parent) = old.or_else(|| Some(self.bones.len() + own()?)) else {
                continue;
            };
            let above = match parent.checked_sub(self.bones.len()) {
                Some(i) => worlds[i],
                None => self.bones[parent].world,
            };
            let place = math::compose([1.0; 3], [0.0, 0.0, 0.0, 1.0], bone.position);
            let world = math::multiply(&above, &place);
            new.push(NewBone {
                name: bone.name.clone(),
                parent,
                at: position(&world),
            });
            worlds.push(world);
        }
        (!new.is_empty()).then(|| self.add_bones(&new)).transpose()
    }

    /// Danach müssen alle Netze neu rein, die Nummern der starren Knochen rutschen nach hinten.
    pub(crate) fn add_bones(&self, new: &[NewBone]) -> Result<Self> {
        let source = Source::new(&self.body);
        let r = &source.0;
        let at = source.pointer(source.pointer(0x28)? + 0x18)?;
        let old = source.pointer(at + 0x10)?;
        let inverse = source.pointer(at + 0x20)?;
        let count = self.bones.len();
        let [smooth, rigid] = [source.index(at + 0x3a)?, source.index(at + 0x3c)?];
        let bones = r.slice(old, count * SIZE)?.to_vec();
        let matrices = r.slice(inverse, smooth * 48)?.to_vec();
        let mut out = Extend {
            data: self.body.clone(),
            pointers: Vec::new(),
        };

        let texts: Vec<usize> = new.iter().map(|b| out.text(&b.name)).collect();
        let start = out.align();
        out.data.extend(&bones);
        out.data.resize(start + (count + new.len()) * SIZE, 0);
        for i in 0..count {
            for k in [0, 8, 0x10, 0x18] {
                let to = Source::new(&bones).pointer(i * SIZE + k)?;
                if to != 0 {
                    out.point(start + i * SIZE + k, to);
                }
            }
            let slot = start + i * SIZE + 0x26;
            let old = Source::new(&bones).index(i * SIZE + 0x26)?;
            if old != 0xffff {
                out.set_u16(slot, old + new.len());
            }
        }
        let mut worlds: Vec<_> = self.bones.iter().map(|b| b.world).collect();
        let mut back = matrices;
        for (i, (bone, text)) in new.iter().zip(texts).enumerate() {
            let at = start + (count + i) * SIZE;
            out.point(at, text);
            out.set_u16(at + 0x20, count + i);
            out.set_u16(at + 0x22, bone.parent);
            out.set_u16(at + 0x24, smooth + i);
            out.set_u16(at + 0x26, 0xffff);
            out.set_u16(at + 0x28, 0xffff);
            // sichtbar, drehung als winkel, größe ist 1
            out.set_u32(at + 0x2c, 0x0300_1001);
            let place = math::point(&math::invert(&worlds[bone.parent]), bone.at);
            let values = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            for (k, value) in values.into_iter().chain(place).enumerate() {
                out.set_u32(at + 0x30 + k * 4, f32::to_bits(value));
            }
            let own = math::compose([1.0; 3], [0.0, 0.0, 0.0, 1.0], place);
            let world = math::multiply(&worlds[bone.parent], &own);
            worlds.push(world);
            let row = math::invert(&world);
            back.extend(row.as_flattened().iter().flat_map(|v| v.to_le_bytes()));
        }
        out.point(at + 0x10, start);

        let to = out.align();
        out.data.extend(back);
        out.point(at + 0x20, to);

        let mut skin = self.skin.clone();
        skin.splice(smooth..smooth, count..count + new.len());
        let to = out.indices(&skin);
        out.point(at + 0x18, to);
        out.set_u16(at + 0x38, count + new.len());
        out.set_u16(at + 0x3a, smooth + new.len());
        out.set_u16(at + 0x3c, rigid);

        let names: Vec<(String, usize)> = (0..count + new.len())
            .map(|i| {
                let source = Source::new(&out.data);
                let at = start + i * SIZE;
                Ok((source.string(at)?, source.pointer(at)?))
            })
            .collect::<Result<_>>()?;
        let empty = source.pointer(source.pointer(at + 8)? + 16)?;
        let dictionary = out.dictionary(&names, empty);
        out.point(at + 8, dictionary);

        // jedes netz hat auch so eine liste. wird die länger, taucht der gegner im spiel nicht auf
        let mut all = Self::read(out.finish()?, self.geometry.clone())?;
        Ok(all.swap_remove(0))
    }
}

/// Bit von hinten gezählt, so sortiert das Spiel seine Namen
fn bit(name: &[u8], at: usize) -> usize {
    let byte = name.len().checked_sub(1 + at / 8).map_or(0, |i| name[i]);
    usize::from(byte >> (at % 8) & 1)
}

fn difference(a: &[u8], b: &[u8]) -> Option<usize> {
    (0..a.len().max(b.len()) * 8).find(|&i| bit(a, i) != bit(b, i))
}

/// Suchbaum über die Namen: Bit, an dem sich der Weg teilt, und die zwei Wege. Platz 0 ist die
/// Wurzel, die Namen fangen bei 1 an.
pub(crate) fn tree(names: &[&[u8]]) -> Vec<(u32, [usize; 2])> {
    let name = |i: usize| if i == 0 { &[][..] } else { names[i - 1] };
    let mut nodes: Vec<(i64, [usize; 2])> = vec![(-1, [0, 0])];
    let mut above = vec![0usize];
    let way = |data: &[u8], split: i64| usize::try_from(split).map_or(0, |at| bit(data, at));
    for new in 1..=names.len() {
        let data = name(new);
        let mut current = nodes[0].1[0];
        while current != 0 {
            let next = nodes[current].1[way(data, nodes[current].0)];
            if nodes[next].0 <= nodes[current].0 {
                break;
            }
            current = next;
        }
        let first = |other: &[u8]| difference(other, data).map(|at| at as i64);
        // gleicher name nochmal, den findet eh keiner
        let Some(mut split) = first(name(current)) else {
            nodes.push((0, [0, 0]));
            above.push(0);
            continue;
        };
        while split < nodes[above[current]].0 {
            current = above[current];
        }
        let own = way(data, split);
        let mut ways = [new; 2];
        if split < nodes[current].0 {
            let parent = above[current];
            ways[1 - own] = current;
            let side = way(data, nodes[parent].0);
            nodes[parent].1[side] = new;
            above.push(parent);
            above[current] = new;
        } else {
            let side = way(data, nodes[current].0);
            if split > nodes[current].0 {
                let same = way(name(current), split) == 1 - own;
                ways[1 - own] = if same { current } else { 0 };
            } else {
                let next = nodes[current].1[side];
                split = first(name(next)).unwrap_or(split);
                ways[1 - way(data, split)] = next;
            }
            nodes[current].1[side] = new;
            above.push(current);
        }
        nodes.push((split, ways));
    }
    nodes.into_iter().map(|(at, w)| (at as u32, w)).collect()
}

impl Extend {
    pub(crate) fn text(&mut self, text: &str) -> usize {
        let at = self.align();
        self.data.extend((text.len() as u16).to_le_bytes());
        self.data.extend(text.as_bytes());
        self.data.push(0);
        at
    }

    fn indices(&mut self, list: &[usize]) -> usize {
        let at = self.align();
        let words = list.iter().flat_map(|&v| (v as u16).to_le_bytes());
        self.data.extend(words);
        at
    }

    /// Namen und wo ihr Text steht
    fn dictionary(&mut self, names: &[(String, usize)], empty: usize) -> usize {
        let at = self.align();
        let list: Vec<&[u8]> = names.iter().map(|n| n.0.as_bytes()).collect();
        self.data.extend([0; 4]);
        self.data.extend((names.len() as u32).to_le_bytes());
        for (i, (split, ways)) in tree(&list).into_iter().enumerate() {
            let node = self.data.len();
            self.data.resize(node + 16, 0);
            self.set_u32(node, split);
            self.set_u16(node + 4, ways[0]);
            self.set_u16(node + 6, ways[1]);
            self.point(node + 8, i.checked_sub(1).map_or(empty, |i| names[i].1));
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_matches_the_originals() {
        let Some(dumps) = std::env::var_os("PURAH_TEST_DUMPS") else {
            return;
        };
        let folder = std::path::Path::new(&dumps).join("Dump_1.1.1/romfs/Model");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|f| f.extension().is_some_and(|e| e == "mc"))
            .collect();
        files.sort();
        let mut most = 0;
        for path in files.iter().step_by(60) {
            let data = std::fs::read(path).unwrap();
            let body = formats::mcpk::Package::parse(&data).unwrap().body;
            let source = Source::new(&body);
            let skeleton = source
                .pointer(source.pointer(0x28).unwrap() + 0x18)
                .unwrap();
            let at = source.pointer(skeleton + 8).unwrap();
            let names = source.names(at).unwrap();
            let list: Vec<&[u8]> = names.iter().map(|n| n.as_bytes()).collect();
            for (i, (split, ways)) in tree(&list).into_iter().enumerate() {
                let node = at + 8 + i * 16;
                let old = [4, 6].map(|k| source.index(node + k).unwrap());
                assert_eq!(
                    (source.0.u32(node).unwrap(), old),
                    (split, ways),
                    "{path:?} {i}"
                );
            }
            most = most.max(names.len());
        }
        assert!(most > 100);
    }
}
