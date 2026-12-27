//! Knoten und Verbindungen, damit die Oberfläche nicht jedes Format einzeln kennen muss
use crate::{Result, ainb_edit, asb_edit, evfl_edit, invalid};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    pub node: usize,
    pub group: usize,
    pub index: usize,
    pub part: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub from: usize,
    pub to: Option<usize>,
    pub name: String,
    /// Werte statt Ablauf: Ausgang von `from` und Eingang von `to`
    pub data: Option<(usize, usize)>,
    pub place: Place,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphNode {
    pub title: String,
    pub kind: String,
    pub details: Vec<String>,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    /// Was bei neuen Verbindungen einzutragen ist, `None` heißt es gehen keine
    pub case: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<Link>,
    pub starts: Vec<(String, Option<usize>)>,
}

#[derive(Clone, Debug)]
pub enum Edit {
    Copy(usize),
    /// Knoten aus einer anderen Datei
    Paste(Vec<u8>, usize),
    Delete(usize),
    Target(Place, Option<usize>),
    Remove(Place),
    Add {
        node: usize,
        case: String,
        to: usize,
    },
    /// Knoten und Ausgang, Knoten und Eingang
    Connect((usize, usize), (usize, usize)),
    AddStart(String, usize),
    SetStart(usize, usize),
    RemoveStart(usize),
}

pub struct Done {
    pub data: Vec<u8>,
    /// Neu entstandener Knoten
    pub node: Option<usize>,
}

pub fn read(data: &[u8]) -> Option<Result<Graph>> {
    Some(match data.get(..4)? {
        b"AIB " => ainb_edit::graph(data),
        b"ASB " => asb_edit::graph(data),
        b"BFEV" => evfl_edit::graph(data),
        _ => return None,
    })
}

pub fn apply(data: &[u8], edit: &Edit) -> Result<Done> {
    match data.get(..4) {
        Some(b"AIB ") => ainb_edit::apply(data, edit),
        Some(b"ASB ") => asb_edit::apply(data, edit),
        Some(b"BFEV") => evfl_edit::apply(data, edit),
        _ => invalid("This file has no nodes"),
    }
}
