//! Zwei Leute haben am selben Original rumgebaut, hier wird Eintrag für Eintrag eins draus.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{
    byml::{Byml, Node},
    msbt::Msbt,
    sarc::Sarc,
    tags::Tags,
};

/// Wo beide Seiten dasselbe anders geändert haben. Es gewinnt immer `theirs`.
pub type Conflicts = Vec<String>;

/// `base` ist das Original, fehlt es, gab es die Datei im Spiel nicht.
pub fn merge(
    name: &str,
    base: Option<&[u8]>,
    ours: &[u8],
    theirs: &[u8],
    conflicts: &mut Conflicts,
) -> Vec<u8> {
    if ours == theirs || base == Some(theirs) {
        return ours.to_vec();
    }
    if base == Some(ours) {
        return theirs.to_vec();
    }
    if let Some(merged) = base.and_then(|base| merge_known(name, base, ours, theirs, conflicts)) {
        return merged;
    }
    conflicts.push(format!("{name}: the whole file"));
    theirs.to_vec()
}

fn merge_known(
    name: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    conflicts: &mut Conflicts,
) -> Option<Vec<u8>> {
    if ours.starts_with(b"SARC") {
        let (base, mut ours, theirs) = (
            Sarc::parse(base).ok()?,
            Sarc::parse(ours).ok()?,
            Sarc::parse(theirs).ok()?,
        );
        merge_sarc(name, &base, &mut ours, &theirs, conflicts);
        return ours.write().ok();
    }
    if Byml::is_byml(ours) {
        let (base, mut ours, theirs) = (
            Byml::parse(base).ok()?,
            Byml::parse(ours).ok()?,
            Byml::parse(theirs).ok()?,
        );
        if Tags::is_tags(&ours) {
            let merged = merge_tags(
                &Tags::read(&base).ok()?,
                Tags::read(&ours).ok()?,
                &Tags::read(&theirs).ok()?,
            );
            return merged.write(&ours).write().ok();
        }
        merge_nodes(name, &base.root, &mut ours.root, &theirs.root, conflicts);
        return ours.write().ok();
    }
    if ours.starts_with(b"MsgStdBn") {
        let (base, mut ours, theirs) = (
            Msbt::parse(base).ok()?,
            Msbt::parse(ours).ok()?,
            Msbt::parse(theirs).ok()?,
        );
        merge_texts(name, &base, &mut ours, &theirs, conflicts)?;
        return ours.write().ok();
    }
    None
}

fn merge_sarc(name: &str, base: &Sarc, ours: &mut Sarc, theirs: &Sarc, conflicts: &mut Conflicts) {
    fn files(sarc: &Sarc) -> HashMap<&str, &[u8]> {
        let files = sarc.files.iter();
        files
            .map(|f| (f.name.as_str(), f.data.as_slice()))
            .collect()
    }
    let (old, new) = (files(base), files(theirs));
    for (file, data) in &new {
        let inner = format!("{name}//{file}");
        let original = old.get(file).copied();
        if original == Some(*data) {
            continue;
        }
        let merged = match ours.get(file) {
            Some(own) => merge(&inner, original, &own.data, data, conflicts),
            None => {
                if original.is_some() {
                    conflicts.push(format!("{inner}: deleted on one side"));
                }
                data.to_vec()
            }
        };
        ours.set(file, merged);
    }
    for (file, data) in &old {
        if !new.contains_key(file)
            && let Some(own) = ours.get(file)
        {
            if own.data == *data {
                ours.remove(file);
            } else {
                conflicts.push(format!("{name}//{file}: deleted on one side, kept"));
            }
        }
    }
}

fn merge_tags(base: &Tags, mut ours: Tags, theirs: &Tags) -> Tags {
    let none = BTreeSet::new();
    let paths: BTreeSet<_> = base.entries.keys().chain(theirs.entries.keys()).collect();
    for path in paths {
        let Some(new) = theirs.entries.get(path) else {
            ours.entries.remove(path);
            continue;
        };
        let old = base.entries.get(path);
        if old == Some(new) {
            continue;
        }
        let old = old.unwrap_or(&none);
        let own = ours.entries.entry(path.clone()).or_default();
        own.extend(new.difference(old).cloned());
        for tag in old.difference(new) {
            own.remove(tag);
        }
    }
    ours.names.extend(theirs.names.iter().cloned());
    ours
}

fn merge_texts(
    name: &str,
    base: &Msbt,
    ours: &mut Msbt,
    theirs: &Msbt,
    conflicts: &mut Conflicts,
) -> Option<()> {
    let old: HashMap<_, _> = base.messages.iter().map(|m| (&m.label, m)).collect();
    let new: HashMap<_, _> = theirs.messages.iter().map(|m| (&m.label, m)).collect();
    let mut changed = false;
    for message in &theirs.messages {
        let original = old.get(&message.label).copied();
        if original == Some(message) {
            continue;
        }
        let own = ours.messages.iter_mut().find(|m| m.label == message.label);
        match own {
            Some(own) => {
                if original != Some(own) && *own != *message {
                    conflicts.push(format!("{name}: {}", message.label));
                }
                changed |= own.attributes != message.attributes || own.style != message.style;
                own.clone_from(message);
            }
            None => {
                ours.messages.push(message.clone());
                changed = true;
            }
        }
    }
    let before = ours.messages.len();
    ours.messages
        .retain(|m| new.contains_key(&m.label) || old.get(&m.label).copied() != Some(m));
    if changed || before != ours.messages.len() {
        ours.rebuild().ok()?;
    }
    Some(())
}

/// Woran man einen Listeneintrag wiedererkennt
const KEYS: [&str; 5] = ["__RowId", "Hash", "Name", "Key", "ActorName"];

fn key_of(node: &Node, field: &str) -> Option<String> {
    Some(match node.get(field)? {
        Node::String(s) => s.clone(),
        Node::U32(v) => v.to_string(),
        Node::S32(v) => v.to_string(),
        Node::U64(v) => v.to_string(),
        Node::S64(v) => v.to_string(),
        _ => return None,
    })
}

fn keyed(items: &[Node], field: &str) -> Option<Vec<String>> {
    let keys: Option<Vec<String>> = items.iter().map(|n| key_of(n, field)).collect();
    let keys = keys?;
    let different: BTreeSet<&String> = keys.iter().collect();
    (different.len() == keys.len()).then_some(keys)
}

fn merge_nodes(path: &str, base: &Node, ours: &mut Node, theirs: &Node, conflicts: &mut Conflicts) {
    if base == theirs || *ours == *theirs {
        return;
    }
    if base == ours {
        ours.clone_from(theirs);
        return;
    }
    match (base, &mut *ours, theirs) {
        (Node::Map(old), Node::Map(own), Node::Map(new)) => {
            merge_maps(path, old, own, new, conflicts);
        }
        (Node::Hash32(old), Node::Hash32(own), Node::Hash32(new)) => {
            merge_maps(path, old, own, new, conflicts);
        }
        (Node::Hash64(old), Node::Hash64(own), Node::Hash64(new)) => {
            merge_maps(path, old, own, new, conflicts);
        }
        (Node::Array(old), Node::Array(own), Node::Array(new)) => {
            merge_lists(path, old, own, new, conflicts);
        }
        // größen in der spielstandliste wachsen auf beiden seiten, also zusammenzählen
        (Node::S32(old), Node::S32(own), Node::S32(new)) if path.contains("/MetaData/") => {
            *own += new - old;
        }
        _ => {
            conflicts.push(path.to_owned());
            ours.clone_from(theirs);
        }
    }
}

fn merge_maps<K: Clone + Ord + std::fmt::Display>(
    path: &str,
    base: &[(K, Node)],
    ours: &mut Vec<(K, Node)>,
    theirs: &[(K, Node)],
    conflicts: &mut Conflicts,
) {
    let old: BTreeMap<&K, &Node> = base.iter().map(|(k, v)| (k, v)).collect();
    let new: BTreeMap<&K, &Node> = theirs.iter().map(|(k, v)| (k, v)).collect();
    for (key, node) in theirs {
        let inner = format!("{path}/{key}");
        let own = ours.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v);
        match (old.get(key), own) {
            (Some(old), Some(own)) => merge_nodes(&inner, old, own, node, conflicts),
            (None, Some(own)) => {
                if own != node {
                    conflicts.push(inner);
                    own.clone_from(node);
                }
            }
            (Some(old), None) if *old == node => {}
            (_, None) => {
                let at = ours.partition_point(|(k, _)| k < key);
                ours.insert(at, (key.clone(), node.clone()));
            }
        }
    }
    ours.retain(|(k, v)| new.contains_key(k) || old.get(k).is_none_or(|o| *o != v));
}

fn merge_lists(
    path: &str,
    base: &[Node],
    ours: &mut Vec<Node>,
    theirs: &[Node],
    conflicts: &mut Conflicts,
) {
    let keys = KEYS.iter().find_map(|field| {
        let old = keyed(base, field)?;
        Some((old, keyed(ours, field)?, keyed(theirs, field)?))
    });
    if let Some((old, own, new)) = keys.filter(|(old, ..)| !old.is_empty()) {
        let sorted = old.is_sorted();
        let old: HashMap<&String, &Node> = old.iter().zip(base).collect();
        let kept: BTreeSet<&String> = new.iter().collect();
        let mut result: Vec<(String, Node)> = own.into_iter().zip(ours.drain(..)).collect();
        result.retain(|(k, v)| kept.contains(k) || old.get(k).is_none_or(|o| *o != v));
        let mut places: HashMap<String, usize> = result
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (k.clone(), i))
            .collect();
        for (key, node) in new.iter().zip(theirs) {
            let inner = format!("{path}/{key}");
            match (old.get(key), places.get(key)) {
                (Some(old), Some(i)) => {
                    merge_nodes(&inner, old, &mut result[*i].1, node, conflicts);
                }
                (None, Some(i)) if result[*i].1 != *node => {
                    conflicts.push(inner);
                    result[*i].1.clone_from(node);
                }
                (None, None) => {
                    places.insert(key.clone(), result.len());
                    result.push((key.clone(), node.clone()));
                }
                (Some(old), None) if *old != node => {
                    conflicts.push(format!("{inner}: deleted on one side"));
                    result.push((key.clone(), node.clone()));
                }
                _ => {}
            }
        }
        if sorted {
            result.sort_by(|a, b| a.0.cmp(&b.0));
        }
        ours.extend(result.into_iter().map(|(_, n)| n));
        return;
    }
    if base.len() == ours.len() && base.len() == theirs.len() {
        for (i, ((old, own), new)) in base.iter().zip(ours).zip(theirs).enumerate() {
            merge_nodes(&format!("{path}/{i}"), old, own, new, conflicts);
        }
        return;
    }
    // ohne erkennbare namen: was die andere seite dazugetan oder gelöscht hat, übernehmen
    let count = |items: &[Node], node: &Node| items.iter().filter(|n| *n == node).count();
    let mut seen: Vec<&Node> = Vec::new();
    for node in base.iter().chain(theirs) {
        if seen.contains(&node) {
            continue;
        }
        seen.push(node);
        let (before, after) = (count(base, node), count(theirs, node));
        for _ in after..before {
            if let Some(at) = ours.iter().position(|n| n == node) {
                ours.remove(at);
            }
        }
        for _ in before..after {
            ours.push(node.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn byml(text: &str) -> Vec<u8> {
        let empty = Byml {
            big: false,
            version: 7,
            root: Node::Map(Vec::new()),
        };
        empty.with_text(text).unwrap().write().unwrap()
    }

    fn both(base: &str, ours: &str, theirs: &str) -> (String, Conflicts) {
        let mut conflicts = Vec::new();
        let data = merge(
            "x",
            Some(&byml(base)),
            &byml(ours),
            &byml(theirs),
            &mut conflicts,
        );
        (Byml::parse(&data).unwrap().to_text(), conflicts)
    }

    #[test]
    fn changes_to_different_entries_both_survive() {
        let (text, conflicts) = both(
            "- {__RowId: A, Life: 1, Speed: 1}\n- {__RowId: C, Life: 3}\n- {__RowId: D, Life: 4}\n",
            "- {__RowId: A, Life: 9, Speed: 1}\n- {__RowId: C, Life: 3}\n- {__RowId: D, Life: 4}\n",
            "- {__RowId: A, Life: 1, Speed: 7}\n- {__RowId: B, Life: 2}\n- {__RowId: C, Life: 3}\n",
        );
        let expected =
            "- {Life: 9, Speed: 7, __RowId: A}\n- {Life: 2, __RowId: B}\n- {Life: 3, __RowId: C}\n";
        assert_eq!(
            Byml::parse(&byml(&text)).unwrap(),
            Byml::parse(&byml(expected)).unwrap()
        );
        assert!(conflicts.is_empty(), "{conflicts:?}");
    }

    #[test]
    fn same_value_changed_twice_is_reported() {
        let (text, conflicts) = both(
            "A: 1\nB: [1, 2]\n",
            "A: 2\nB: [1, 2, 3]\n",
            "A: 3\nB: [2]\n",
        );
        assert_eq!(conflicts, ["x/A"]);
        assert!(text.contains("A: 3") && text.contains("[2, 3]"), "{text}");
    }
}
