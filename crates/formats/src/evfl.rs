use std::rc::Rc;

use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

const TRUE: u32 = 0x8000_0001;

struct File<'a> {
    r: Reader<'a>,
}

impl File<'_> {
    fn ptr(&self, at: usize) -> Result<usize> {
        usize::try_from(self.r.u64(at)?).map_err(|_| Error::Truncated(at))
    }

    fn string(&self, at: usize) -> Result<String> {
        let len = usize::from(self.r.u16(at)?);
        let bytes = self.r.slice(at + 2, len)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| Error::Invalid(format!("Invalid text at byte {at:#x}")))
    }

    fn string_at(&self, at: usize) -> Result<String> {
        self.string(self.ptr(at)?)
    }

    fn names(&self, at: usize) -> Result<Vec<String>> {
        if at == 0 {
            return Ok(Vec::new());
        }
        if self.r.slice(at, 4)? != b"DIC " {
            return invalid(format!("The name directory is missing at byte {at:#x}"));
        }
        let count = self.r.offset(at + 4)?;
        self.r.slice(at, count.saturating_mul(16))?;
        (1..=count)
            .map(|i| self.string_at(at + 8 + i * 16 + 8))
            .collect()
    }

    fn parameters(&self, at: usize, depth: usize) -> Result<Node> {
        if at == 0 {
            return Ok(Node::Map(Vec::new()));
        }
        if depth > 16 {
            return invalid("The parameters are nested too deeply");
        }
        let kind = self.r.u8(at)?;
        let count = usize::from(self.r.u16(at + 2)?);
        let values = at + 16;
        let each = |size: usize, read: &dyn Fn(usize) -> Result<Node>| -> Result<Node> {
            let nodes: Result<Vec<Node>> = (0..count).map(|i| read(values + i * size)).collect();
            let mut nodes = nodes?;
            Ok(if nodes.len() == 1 && kind < 7 {
                nodes.remove(0)
            } else {
                Node::List(nodes)
            })
        };
        let word = |at: usize| self.r.u32(at);
        match kind {
            0 | 5 | 6 | 10 | 11 => each(8, &|at| Ok(Node::text(at, self.string_at(at)?))),
            1 => {
                let mut out = Fields::default();
                for (i, name) in self.names(self.ptr(at + 8)?)?.into_iter().enumerate() {
                    out.add(name, self.parameters(self.ptr(values + i * 8)?, depth + 1)?);
                }
                Ok(out.done())
            }
            2 | 7 => each(4, &|at| Ok(Node::s32(at, word(at)?))),
            3 | 8 => each(4, &|at| Ok(Node::bool(at, word(at)?, TRUE))),
            4 | 9 => each(4, &|at| Ok(Node::f32(at, word(at)?))),
            12 => {
                let mut out = Fields::default();
                out.add("Actor", Node::text(values, self.string_at(values)?));
                out.add("Extra", Node::text(values + 8, self.string_at(values + 8)?));
                Ok(out.done())
            }
            kind => invalid(format!("Unknown parameter type {kind}")),
        }
    }

    fn actors(&self, at: usize, count: usize) -> Result<(Node, Vec<Actor>)> {
        let mut nodes = Vec::new();
        let mut actors = Vec::new();
        for i in 0..count {
            let at = at + i * 0x38;
            let list = |at: usize, count: usize| -> Result<Vec<String>> {
                let start = self.ptr(at)?;
                (0..count).map(|k| self.string_at(start + k * 8)).collect()
            };
            let name = self.string_at(at)?;
            let second = self.string_at(at + 8)?;
            let actions = list(at + 0x18, usize::from(self.r.u16(at + 0x30)?))?;
            let queries = list(at + 0x20, usize::from(self.r.u16(at + 0x32)?))?;
            let mut out = Fields::default();
            out.add("Name", Node::name(&name));
            if !second.is_empty() {
                out.add("Extra", Node::name(second));
            }
            out.add(
                "Actions",
                Node::List(actions.iter().map(Node::name).collect()),
            );
            out.add(
                "Queries",
                Node::List(queries.iter().map(Node::name).collect()),
            );
            out.add("Parameters", self.parameters(self.ptr(at + 0x28)?, 0)?);
            nodes.push(out.done());
            actors.push(Actor {
                name,
                actions,
                queries,
            });
        }
        Ok((Node::List(nodes), actors))
    }

    fn flowchart(&self, at: usize) -> Result<Node> {
        if self.r.slice(at, 4)? != b"EVFL" {
            return invalid("The flowchart has an unknown layout");
        }
        let count = |i: usize| self.r.u16(at + 0x10 + i * 2).map(usize::from);
        let (actors, events, entries) = (count(0)?, count(3)?, count(4)?);
        let mut out = Fields::default();
        out.add("Name", Node::name(self.string_at(at + 0x20)?));
        let (nodes, actors) = self.actors(self.ptr(at + 0x28)?, actors)?;
        let start = self.ptr(at + 0x30)?;
        let names: Result<Vec<String>> = (0..events)
            .map(|i| self.string_at(start + i * 0x28))
            .collect();
        let names = Rc::new(names?);

        let mut starts = Fields::default();
        let labels = self.names(self.ptr(at + 0x38)?)?;
        let first = self.ptr(at + 0x40)?;
        for (i, label) in labels.into_iter().enumerate().take(entries) {
            let at = first + i * 0x20 + 0x1c;
            starts.add(label, Node::link(at, self.r.u16(at)?, &names));
        }
        out.add("Entry points", starts.done());
        out.add("Actors", nodes);
        let mut list = Vec::new();
        for i in 0..events {
            list.push(self.event(start + i * 0x28, &names, &actors)?);
        }
        out.add("Events", Node::List(list));
        Ok(out.done())
    }

    fn event(&self, at: usize, names: &Rc<Vec<String>>, actors: &[Actor]) -> Result<Node> {
        let r = &self.r;
        let link = |at: usize| Ok::<_, Error>(Node::link(at, r.u16(at)?, names));
        let actor = |list: fn(&Actor) -> &Vec<String>| -> Result<Node> {
            let actor = actors.get(usize::from(r.u16(at + 0xc)?));
            let what = usize::from(r.u16(at + 0xe)?);
            let text = actor.and_then(|a| Some(format!("{}.{}", a.name, list(a).get(what)?)));
            Ok(Node::name(text.unwrap_or_else(|| "?".into())))
        };
        let mut out = Fields::default();
        out.add("Name", Node::name(self.string_at(at)?));
        match r.u8(at + 8)? {
            0 => {
                out.add("Action", actor(|a| &a.actions)?);
                out.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
                out.add("Next", link(at + 0xa)?);
            }
            1 => {
                out.add("Query", actor(|a| &a.queries)?);
                out.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
                let cases = self.ptr(at + 0x18)?;
                let mut list = Vec::new();
                for i in 0..usize::from(r.u16(at + 0xa)?) {
                    let at = cases + i * 8;
                    let mut case = Fields::default();
                    case.add("Value", Node::u32(at, r.u32(at)?));
                    case.add("Next", link(at + 4)?);
                    list.push(case.done());
                }
                out.add("Cases", Node::List(list));
            }
            2 => {
                let forks = self.ptr(at + 0x10)?;
                let count = usize::from(r.u16(at + 0xa)?);
                let list: Result<Vec<Node>> = (0..count).map(|i| link(forks + i * 2)).collect();
                out.add("Parallel", Node::List(list?));
                out.add("Then", link(at + 0xc)?);
            }
            3 => out.add("Next", link(at + 0xa)?),
            4 => {
                let flow = self.string_at(at + 0x18)?;
                out.add("Flowchart", Node::text(at + 0x18, flow));
                out.add(
                    "Entry point",
                    Node::text(at + 0x20, self.string_at(at + 0x20)?),
                );
                out.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
                out.add("Next", link(at + 0xa)?);
            }
            kind => return invalid(format!("Unknown event type {kind}")),
        }
        Ok(out.done())
    }

    fn timeline(&self, at: usize) -> Result<Node> {
        if self.r.slice(at, 4)? != b"TLIN" {
            return invalid("The timeline has an unknown layout");
        }
        let r = &self.r;
        let count = |i: usize| r.u16(at + 0x14 + i * 2).map(usize::from);
        let mut out = Fields::default();
        out.add("Name", Node::name(self.string_at(at + 0x20)?));
        out.add("Duration", Node::f32(at + 0x10, r.u32(at + 0x10)?));
        let (nodes, actors) = self.actors(self.ptr(at + 0x28)?, count(0)?)?;
        out.add("Actors", nodes);
        let action = |at: usize| -> Result<Node> {
            let actor = actors.get(usize::from(r.u16(at)?));
            let what = usize::from(r.u16(at + 2)?);
            let text = actor.and_then(|a| Some(format!("{}.{}", a.name, a.actions.get(what)?)));
            Ok(Node::name(text.unwrap_or_else(|| "?".into())))
        };
        let mut clips = Vec::new();
        for i in 0..count(2)? {
            let at = self.ptr(at + 0x30)? + i * 0x18;
            let mut clip = Fields::default();
            clip.add("Action", action(at + 8)?);
            clip.add("Start", Node::f32(at, r.u32(at)?));
            clip.add("Duration", Node::f32(at + 4, r.u32(at + 4)?));
            clip.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
            clips.push(clip.done());
        }
        out.add("Clips", Node::List(clips));
        let mut shots = Vec::new();
        for i in 0..count(3)? {
            let at = self.ptr(at + 0x38)? + i * 0x18;
            let mut shot = Fields::default();
            shot.add("Action", action(at + 4)?);
            shot.add("Time", Node::f32(at, r.u32(at)?));
            shot.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
            shots.push(shot.done());
        }
        out.add("One-shots", Node::List(shots));
        let mut cuts = Vec::new();
        for i in 0..count(5)? {
            let at = self.ptr(at + 0x50)? + i * 0x18;
            let mut cut = Fields::default();
            cut.add("Name", Node::name(self.string_at(at + 8)?));
            cut.add("Start", Node::f32(at, r.u32(at)?));
            cut.add("Parameters", self.parameters(self.ptr(at + 0x10)?, 0)?);
            cuts.push(cut.done());
        }
        out.add("Cuts", Node::List(cuts));
        Ok(out.done())
    }
}

struct Actor {
    name: String,
    actions: Vec<String>,
    queries: Vec<String>,
}

pub fn read(data: &[u8]) -> Result<Node> {
    let file = File {
        r: Reader::little(data),
    };
    let version = file.r.u32(8)?;
    if version != 0x300 {
        return invalid(format!("BFEVFL version {version:#x} is unknown"));
    }
    let mut out = Fields::default();
    for i in 0..usize::from(file.r.u16(0x20)?) {
        let at = file.ptr(file.ptr(0x28)? + i * 8)?;
        out.add("Flowchart", file.flowchart(at)?);
    }
    for i in 0..usize::from(file.r.u16(0x22)?) {
        let at = file.ptr(file.ptr(0x38)? + i * 8)?;
        out.add("Timeline", file.timeline(at)?);
    }
    Ok(out.done())
}

/// Der neue Text kommt vor die Relokationstabelle ganz hinten, so bleiben alle anderen Adressen gleich.
pub fn add_text(data: &mut Vec<u8>, at: usize, text: &str) -> Result<()> {
    let r = Reader::little(data);
    let table = r.offset(0x18)?;
    let tail = data.get(table..).ok_or(Error::Truncated(table))?.to_vec();
    let sections = Reader::little(&tail);
    if !tail.starts_with(b"RELT") || sections.u32(8)? != 1 || sections.u64(0x10)? != 0 {
        return invalid("The address table has an unknown layout");
    }
    let len = u16::try_from(text.len());
    let len = len.map_err(|_| Error::Invalid("The text is too long".into()))?;
    data.truncate(table);
    let place = data.len().next_multiple_of(2);
    data.resize(place, 0);
    data.extend(len.to_le_bytes());
    data.extend(text.as_bytes());
    data.push(0);
    let end = data.len() as u32;
    let new = data.len().next_multiple_of(8);
    data.resize(new, 0);
    data.extend(tail);
    let size = data.len() as u32;
    let mut set = |at: usize, v: u32| data[at..at + 4].copy_from_slice(&v.to_le_bytes());
    set(0x18, new as u32);
    set(0x1c, size);
    set(new + 4, new as u32);
    // größe des abschnitts, den die tabelle abdeckt
    set(new + 0x1c, end);
    data[at..at + 8].copy_from_slice(&(place as u64).to_le_bytes());
    Ok(())
}
