//! `GameData/GameDataList`: alles, was sich das Spiel im Spielstand merkt
use std::collections::{HashMap, HashSet};

use crate::{
    Result,
    byml::{Byml, Node},
    invalid,
};

/// So rechnet das Spiel aus Namen wie `IsGet.Item_Fruit_A` die Nummern im Spielstand aus.
pub fn hash(name: &str) -> u32 {
    let data = name.as_bytes();
    let mix = |k: u32| {
        k.wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593)
    };
    let (words, rest) = data.as_chunks::<4>();
    let mut h = words.iter().fold(0u32, |h, w| {
        let h = (h ^ mix(u32::from_le_bytes(*w))).rotate_left(13);
        h.wrapping_mul(5).wrapping_add(0xe654_6b64)
    });
    if !rest.is_empty() {
        let mut last = [0; 4];
        last[..rest.len()].copy_from_slice(rest);
        h ^= mix(u32::from_le_bytes(last));
    }
    h ^= data.len() as u32;
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Namen, die in den Spielstandwerten eines Actors vorkommen
const KNOWN: [&str; 6] = [
    "IsGet",
    "IsGetAnyway",
    "PictureBookData",
    "EnemyBattleData",
    "DefeatedEnemyNum",
    "State",
];

fn number(node: &Node, name: &str) -> Option<u32> {
    match node.get(name)? {
        Node::U32(v) => Some(*v),
        Node::S32(v) => Some(*v as u32),
        _ => None,
    }
}

fn save_file(node: &Node) -> Option<usize> {
    match node.get("SaveFileIndex")? {
        Node::S32(v) => usize::try_from(*v).ok(),
        _ => None,
    }
}

struct Copy<'a> {
    byml: &'a Byml,
    /// Hash zu Art und Stelle in der Liste
    places: HashMap<u32, (&'a str, &'a Node)>,
    added: Vec<(String, Node)>,
    taken: HashSet<u32>,
}

impl Copy<'_> {
    /// Kopiert einen Wert samt Unterwerten. `old` und `new` sind die vollen Namen, wenn bekannt.
    fn value(&mut self, from: u32, to: u32, names: Option<(String, String)>) -> Result<()> {
        let Some((kind, node)) = self.places.get(&from).copied() else {
            return Ok(());
        };
        if !self.taken.insert(to) {
            return invalid("The save data of this actor already exists");
        }
        let mut node = node.clone();
        if let Some(own) = node.get_mut("Hash") {
            *own = Node::U32(to);
        }
        if kind == "Struct"
            && let Some(Node::Array(parts)) = node.get_mut("DefaultValue")
        {
            for part in parts {
                let (Some(key), Some(child)) = (number(part, "Hash"), number(part, "Value")) else {
                    continue;
                };
                let field = KNOWN.iter().find(|n| hash(n) == key);
                let names = names.as_ref().zip(field).map(|((old, new), field)| {
                    (format!("{old}.{field}"), format!("{new}.{field}"))
                });
                let names = names.filter(|(old, _)| hash(old) == child);
                let target = match &names {
                    Some((_, new)) => hash(new),
                    None => hash(&format!("{to:08x}.{key:08x}")),
                };
                if let Some(value) = part.get_mut("Value") {
                    *value = Node::U32(target);
                }
                self.value(child, target, names)?;
            }
        }
        self.added.push((kind.to_owned(), node));
        Ok(())
    }
}

/// Gibt einem neuen Actor alle Merker, die auch das Vorbild hat. Sagt, wie viele es sind.
pub fn copy_actor(byml: &mut Byml, from: &str, to: &str) -> Result<usize> {
    let Some(Node::Map(kinds)) = byml.root.get("Data") else {
        return invalid("This is not a game data list");
    };
    let mut places = HashMap::new();
    for (kind, list) in kinds {
        if let Node::Array(items) = list {
            let hashed = items.iter().filter_map(|n| Some((number(n, "Hash")?, n)));
            places.extend(hashed.map(|(hash, n)| (hash, (kind.as_str(), n))));
        }
    }
    let mut copy = Copy {
        byml,
        taken: places.keys().copied().collect(),
        places,
        added: Vec::new(),
    };
    let (old_key, new_key) = (hash(from), hash(to));
    let mut entries = Vec::new();
    if let Some(Node::Array(groups)) = copy.byml.root.get("Data").and_then(|d| d.get("Struct")) {
        for (i, group) in groups.iter().enumerate() {
            let (Some(own), Some(Node::Array(parts))) =
                (number(group, "Hash"), group.get("DefaultValue"))
            else {
                continue;
            };
            let part = parts.iter().find(|p| number(p, "Hash") == Some(old_key));
            let Some(child) = part.and_then(|p| number(p, "Value")) else {
                continue;
            };
            let names = KNOWN.iter().find(|n| hash(n) == own);
            let names = names.map(|n| (format!("{n}.{from}"), format!("{n}.{to}")));
            let names = names.filter(|(old, _)| hash(old) == child);
            let target = match &names {
                Some((_, new)) => hash(new),
                None => hash(&format!("{own:08x}.{to}")),
            };
            copy.value(child, target, names)?;
            entries.push((i, target));
        }
    }
    let added = std::mem::take(&mut copy.added);
    let count = added.len();
    let mut saved = [0i32; 16];
    let mut all = 0;
    let Some(data) = byml.root.get_mut("Data") else {
        return Ok(0);
    };
    if let Some(Node::Array(groups)) = data.get_mut("Struct") {
        for (i, target) in entries {
            if let Some(Node::Array(parts)) = groups[i].get_mut("DefaultValue") {
                parts.push(Node::Map(vec![
                    ("Hash".into(), Node::U32(new_key)),
                    ("Value".into(), Node::U32(target)),
                ]));
            }
        }
    }
    for (kind, node) in added {
        match kind.as_str() {
            "Struct" => {}
            "Bool" | "Int" | "UInt" | "Float" | "Enum" => {
                all += 8;
                if let Some(size) = save_file(&node).and_then(|i| saved.get_mut(i)) {
                    *size += 8;
                }
            }
            _ => return invalid(format!("Save data of the type {kind} cannot be copied")),
        }
        if let Some(Node::Array(items)) = data.get_mut(&kind) {
            items.push(node);
        }
    }
    let Some(meta) = byml.root.get_mut("MetaData") else {
        return invalid("The game data list has no sizes");
    };
    let grow = |node: Option<&mut Node>, by: i32| match node {
        Some(Node::S32(v)) => *v += by,
        Some(Node::U32(v)) => *v = v.wrapping_add_signed(by),
        _ => {}
    };
    grow(meta.get_mut("AllDataSaveOffset"), all);
    grow(meta.get_mut("AllDataSaveSize"), all);
    for name in ["SaveDataOffsetPos", "SaveDataSize"] {
        if let Some(Node::Array(sizes)) = meta.get_mut(name) {
            for (node, by) in sizes.iter_mut().zip(saved) {
                grow(Some(node), by);
            }
        }
    }
    Ok(count)
}

/// Objekte auf der Karte merkt sich das Spiel über ihre Nummer, zum Beispiel geöffnete Truhen.
/// `false`, wenn es beim Vorbild gar nichts zu merken gibt.
pub fn copy_object(byml: &mut Byml, from: u64, to: u64) -> Result<bool> {
    let Some(old) = objects(byml)?.iter().find(|item| object(item) == from) else {
        return Ok(false);
    };
    let mut new = old.clone();
    if let Some(hash) = new.get_mut("Hash") {
        *hash = Node::U64(to);
    }
    insert_object(byml, new)?;
    Ok(true)
}

/// Wie [`copy_object`], nur ohne Vorbild. 88 vergisst das Spiel beim Blutmond, 80 nie.
/// `false`, wenn es das Objekt schon gibt.
pub fn remember_object(byml: &mut Byml, hash: u64, reset: i32) -> Result<bool> {
    let entry = |name: &str, node| (name.to_owned(), node);
    let new = Node::Map(vec![
        entry("Hash", Node::U64(hash)),
        entry("ResetTypeValue", Node::S32(reset)),
        entry("SaveFileIndex", Node::S32(0)),
    ]);
    insert_object(byml, new)
}

fn objects(byml: &mut Byml) -> Result<&mut Vec<Node>> {
    let list = byml.root.get_mut("Data");
    match list.and_then(|d| d.get_mut("Bool64bitKey")) {
        Some(Node::Array(items)) => Ok(items),
        _ => invalid("This is not a game data list"),
    }
}

fn object(node: &Node) -> u64 {
    match node.get("Hash") {
        Some(Node::U64(v)) => *v,
        Some(Node::S64(v)) => *v as u64,
        _ => 0,
    }
}

fn insert_object(byml: &mut Byml, new: Node) -> Result<bool> {
    let items = objects(byml)?;
    let (hash, file) = (object(&new), save_file(&new));
    let at = items.partition_point(|item| object(item) < hash);
    if items.get(at).is_some_and(|item| object(item) == hash) {
        return Ok(false);
    }
    items.insert(at, new);
    // anders als bei den einfachen werten kommen hier 16 bytes dazu, und der anfang bleibt
    let grow = |node: Option<&mut Node>| match node {
        Some(Node::S32(v)) => *v += 16,
        Some(Node::U32(v)) => *v += 16,
        _ => {}
    };
    if let Some(meta) = byml.root.get_mut("MetaData") {
        grow(meta.get_mut("AllDataSaveSize"));
        if let (Some(file), Some(Node::Array(sizes))) = (file, meta.get_mut("SaveDataSize")) {
            grow(sizes.get_mut(file));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::hash;

    #[test]
    fn hashes_match_the_game() {
        assert_eq!(hash("IsGet.Item_Fruit_A"), 0xb06a_5a66);
        assert_eq!(hash("Weapon_Sword_070"), 0x0c7b_2e02);
    }
}
