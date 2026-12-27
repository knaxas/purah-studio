//! Die Tag-Tabelle `RSDB/Tag.Product`: welcher Actor welche Tags hat, als Bitfeld
use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Result,
    byml::{Byml, Node},
    invalid,
};

/// Ordner, Name und Endung, genau so steht es in der Datei
pub type TagPath = [String; 3];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tags {
    pub entries: BTreeMap<TagPath, BTreeSet<String>>,
    pub names: BTreeSet<String>,
}

fn texts(node: Option<&Node>) -> Option<Vec<String>> {
    let Node::Array(items) = node? else {
        return None;
    };
    items
        .iter()
        .map(|n| match n {
            Node::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

pub fn actor_path(actor: &str) -> TagPath {
    [
        "Work/Actor/".into(),
        actor.into(),
        ".engine__actor__ActorParam.gyml".into(),
    ]
}

impl Tags {
    pub fn is_tags(byml: &Byml) -> bool {
        ["BitTable", "PathList", "RankTable", "TagList"]
            .iter()
            .all(|n| byml.root.get(n).is_some())
    }

    pub fn read(byml: &Byml) -> Result<Self> {
        let parts = (
            texts(byml.root.get("PathList")),
            texts(byml.root.get("TagList")),
            byml.root.get("BitTable"),
        );
        let (Some(paths), Some(names), Some(Node::Binary(bits))) = parts else {
            return invalid("This is not a tag table");
        };
        let mut entries = BTreeMap::new();
        for (row, path) in paths.as_chunks::<3>().0.iter().enumerate() {
            let has = |tag: usize| {
                let bit = row * names.len() + tag;
                bits.get(bit / 8).is_some_and(|b| b >> (bit % 8) & 1 == 1)
            };
            let tags = (0..names.len()).filter(|t| has(*t));
            entries.insert(path.clone(), tags.map(|t| names[t].clone()).collect());
        }
        Ok(Self {
            entries,
            names: names.into_iter().collect(),
        })
    }

    pub fn write(&self, like: &Byml) -> Byml {
        let names: BTreeSet<&String> = self
            .names
            .iter()
            .chain(self.entries.values().flatten())
            .collect();
        let names: Vec<&String> = names.into_iter().collect();
        let count = self.entries.len() * names.len();
        let mut bits = vec![0u8; count.div_ceil(8)];
        let blocks = self.entries.len().div_ceil(32);
        let mut ranks = vec![0u32; blocks * names.len()];
        for (row, tags) in self.entries.values().enumerate() {
            for tag in tags {
                let Ok(tag) = names.binary_search(&tag) else {
                    continue;
                };
                let bit = row * names.len() + tag;
                bits[bit / 8] |= 1 << (bit % 8);
                for block in row / 32..blocks {
                    ranks[tag * blocks + block] += 1;
                }
            }
        }
        let list = |items: Vec<&String>| {
            Node::Array(items.into_iter().map(|s| Node::String(s.clone())).collect())
        };
        Byml {
            root: Node::Map(vec![
                ("BitTable".into(), Node::Binary(bits)),
                (
                    "PathList".into(),
                    list(self.entries.keys().flatten().collect()),
                ),
                (
                    "RankTable".into(),
                    Node::Binary(ranks.iter().flat_map(|r| r.to_le_bytes()).collect()),
                ),
                ("TagList".into(), list(names)),
            ]),
            ..*like
        }
    }
}
