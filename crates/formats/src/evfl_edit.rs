//! Ereignisse im Event-Ablauf kopieren, verbinden und löschen
use std::collections::BTreeSet;

use crate::{
    Error, Result, evfl,
    graph::{Done, Edit, Graph, GraphNode, Link, Place},
    invalid,
    moving::Moving,
    text::{Doc, Kind},
    tree::{TreeKind, document},
};

const EVENT: usize = 0x28;
const NONE: usize = 0xffff;

struct File {
    m: Moving,
    /// Kopf vom Ablauf, Start der Ereignisse und wie viele
    chart: usize,
    count: usize,
}

/// Baut das Verzeichnis der Namen neu, das ist so ein Baum über einzelne Bits.
fn directory(names: &[String]) -> Vec<[usize; 3]> {
    let bit = |name: &str, i: i64| -> usize {
        let bytes = name.as_bytes();
        let (byte, bit) = (i as usize / 8, i as usize % 8);
        match bytes.len().checked_sub(byte + 1) {
            Some(at) if i >= 0 => usize::from(bytes[at] >> bit & 1),
            _ => 0,
        }
    };
    let first_difference = |a: &str, b: &str| -> i64 {
        let len = a.len().max(b.len()) as i64 * 8;
        (0..len).find(|i| bit(a, *i) != bit(b, *i)).unwrap_or(len)
    };
    // die wurzel ist ein leerer name vor dem ersten bit
    let mut nodes: Vec<(i64, [usize; 2], String)> = vec![(-1, [0, 0], String::new())];
    let search = |nodes: &Vec<(i64, [usize; 2], String)>, name: &str, stop: Option<i64>| {
        let mut parent = 0;
        let mut node = nodes[0].1[0];
        while nodes[parent].0 < nodes[node].0 && stop.is_none_or(|s| nodes[node].0 < s) {
            parent = node;
            node = nodes[node].1[bit(name, nodes[node].0)];
        }
        (parent, node)
    };
    for name in names {
        let new = nodes.len();
        let (_, found) = search(&nodes, name, None);
        let difference = if nodes.len() == 1 {
            (0..name.len() as i64 * 8)
                .find(|i| bit(name, *i) == 1)
                .unwrap_or(0)
        } else {
            first_difference(&nodes[found].2, name)
        };
        let (parent, next) = search(&nodes, name, Some(difference));
        let side = bit(name, difference);
        let mut children = [next; 2];
        children[side] = new;
        nodes.push((difference, children, name.clone()));
        let side = if parent == 0 {
            0
        } else {
            bit(name, nodes[parent].0)
        };
        nodes[parent].1[side] = new;
    }
    let position = |bit: i64| {
        if bit < 0 {
            u32::MAX as usize
        } else {
            bit as usize
        }
    };
    nodes
        .iter()
        .map(|(bit, children, _)| [position(*bit), children[0], children[1]])
        .collect()
}

impl File {
    fn read(data: &[u8]) -> Result<Self> {
        evfl::read(data)?;
        let mut m = Moving::new(data.to_vec());
        if m.u16(0x20)? != 1 {
            return invalid("This file has no flowchart");
        }
        let table = m.u32(0x18)?;
        if m.u32(table + 8)? != 1 || m.u32(table + 0x10)? != 0 {
            return invalid("The address table has an unknown layout");
        }
        for i in 0..m.u32(table + 0x24)? {
            let entry = table + 0x28 + i * 8;
            let (at, mask) = (m.u32(entry)?, m.u32(entry + 4)?);
            for bit in (0..32).filter(|b| mask >> b & 1 == 1) {
                m.pointer(at + bit * 8, 64)?;
            }
        }
        let chart = m.u32(m.u32(0x28)?)?;
        let file = Self {
            count: m.u16(chart + 0x16)?,
            chart,
            m,
        };
        if file.write()? != data {
            return invalid("This file has an unusual layout, its events can not be changed");
        }
        Ok(file)
    }

    fn write(&self) -> Result<Vec<u8>> {
        let table = self.m.u32(0x18)?;
        let mut out = self.m.data[..table + 0x28].to_vec();
        let mut entries: Vec<(usize, u32)> = Vec::new();
        for at in self.m.pointers() {
            match entries.last_mut() {
                Some((first, mask)) if at - *first < 256 && (at - *first) % 8 == 0 => {
                    *mask |= 1 << ((at - *first) / 8);
                }
                _ => entries.push((at, 1)),
            }
        }
        let mut set =
            |at: usize, v: usize| out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        set(0x1c, table + 0x28 + entries.len() * 8);
        set(table + 4, table);
        set(table + 0x24, entries.len());
        for (at, mask) in entries {
            out.extend((at as u32).to_le_bytes());
            out.extend(mask.to_le_bytes());
        }
        Ok(out)
    }

    fn events(&self) -> Result<usize> {
        self.m.u32(self.chart + 0x30)
    }

    fn event(&self, i: usize) -> Result<usize> {
        if i >= self.count {
            return invalid(format!("Event {i} does not exist"));
        }
        Ok(self.events()? + i * EVENT)
    }

    /// Schiebt was vor die Adresstabelle, ihr Bereich wächst einfach mit.
    fn splice(&mut self, at: usize, len: usize, new: &[u8]) -> Result<()> {
        let table = self.m.u32(0x18)?;
        let end = table + 0x1c;
        let covered = self.m.u32(end)?;
        self.m.splice(at, len, new, true)?;
        let shift = |v: usize| v + new.len() - len;
        self.m.set_u32(0x18, shift(table));
        self.m.set_u32(shift(end), shift(covered));
        if self.chart >= at + len {
            self.chart = shift(self.chart);
        }
        Ok(())
    }

    /// Neuer Platz am Ende der Daten, auf 8 gerade
    fn append(&mut self, new: &[u8]) -> Result<usize> {
        let table = self.m.u32(0x18)?;
        let mut bytes = new.to_vec();
        bytes.resize(bytes.len().next_multiple_of(8), 0);
        let covered = table + 0x1c;
        self.splice(table, 0, &bytes)?;
        self.m.set_u32(covered + bytes.len(), table + bytes.len());
        Ok(table)
    }

    fn add_text(&mut self, text: &str) -> Result<usize> {
        let len = u16::try_from(text.len());
        let len = len.map_err(|_| Error::Invalid("The text is too long".into()))?;
        let mut bytes = len.to_le_bytes().to_vec();
        bytes.extend(text.as_bytes());
        bytes.push(0);
        self.append(&bytes)
    }

    fn string(&self, at: usize) -> Result<String> {
        let at = self.m.u32(at)?;
        let len = self.m.u16(at)?;
        let bytes = self.m.data.get(at + 2..at + 2 + len);
        let bytes = bytes.ok_or(Error::Truncated(at))?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn names(&self) -> Result<Vec<String>> {
        let events = self.events()?;
        (0..self.count)
            .map(|i| self.string(events + i * EVENT))
            .collect()
    }

    /// Alle Stellen, an denen die Nummer eines anderen Ereignisses steht
    fn places(&self, i: usize) -> Result<Vec<(Place, usize)>> {
        let at = self.event(i)?;
        let place = |group, index| Place {
            node: i,
            group,
            index,
            part: 0,
        };
        Ok(match self.m.u8(at + 8)? {
            0 | 3 | 4 => vec![(place(0, 0), at + 0xa)],
            1 => {
                let cases = self.m.u32(at + 0x18)?;
                let count = self.m.u16(at + 0xa)?;
                (0..count)
                    .map(|k| (place(1, k), cases + k * 8 + 4))
                    .collect()
            }
            2 => {
                let forks = self.m.u32(at + 0x10)?;
                let count = self.m.u16(at + 0xa)?;
                let mut all: Vec<_> = (0..count).map(|k| (place(2, k), forks + k * 2)).collect();
                all.push((place(0, 0), at + 0xc));
                all
            }
            _ => return invalid("Unknown event type"),
        })
    }

    fn starts(&self) -> Result<Vec<usize>> {
        let first = self.m.u32(self.chart + 0x40)?;
        let count = self.m.u16(self.chart + 0x18)?;
        Ok((0..count).map(|i| first + i * 0x20 + 0x1c).collect())
    }

    fn set_link(&mut self, place: Place, to: Option<usize>) -> Result<()> {
        if let Some(to) = to {
            self.event(to)?;
        }
        let places = self.places(place.node)?;
        let found = places.iter().find(|p| p.0 == place);
        let at = found
            .ok_or(Error::Invalid("This link does not exist".into()))?
            .1;
        self.m.set_u16(at, to.unwrap_or(NONE));
        Ok(())
    }

    fn copy(&mut self, i: usize) -> Result<usize> {
        let at = self.event(i)?;
        let kind = self.m.u8(at + 8)?;
        let mut entry = self.m.data[at..at + EVENT].to_vec();
        let new = self.count;
        let names = self.names()?;
        let name = (0..)
            .map(|k| format!("Event{}", new + k))
            .find(|n| !names.contains(n));
        let name = self.add_text(&name.expect("irgendeine Nummer ist frei"))?;
        entry[..4].copy_from_slice(&(name as u32).to_le_bytes());
        // listen gehören genau einem ereignis, sonst ändert man beide
        let own = match kind {
            1 => Some((0x18, self.m.u16(at + 0xa)? * 8)),
            2 => Some((0x10, self.m.u16(at + 0xa)? * 2)),
            _ => None,
        };
        if let Some((field, len)) = own {
            let from = self.m.u32(self.event(i)? + field)?;
            let list = self.m.data[from..from + len].to_vec();
            let place = self.append(&list)?;
            entry[field..field + 4].copy_from_slice(&(place as u32).to_le_bytes());
        }
        let end = self.events()? + new * EVENT;
        self.insert(end, &entry, &[0, 0x10, 0x18, 0x20], kind)?;
        self.count += 1;
        self.m.set_u16(self.chart + 0x16, self.count);
        Ok(new)
    }

    fn insert(&mut self, at: usize, entry: &[u8], fields: &[usize], kind: usize) -> Result<()> {
        self.splice(at, 0, entry)?;
        for field in fields {
            let is_pointer = match field {
                0 => true,
                0x10 => kind != 3,
                0x18 => matches!(kind, 1 | 4),
                _ => kind == 4,
            };
            if is_pointer {
                // die adresse im eintrag stimmt noch von vor dem einfügen
                let old = self.m.u32(at + field)?;
                self.m.pointer(at + field, 64)?;
                if old >= at {
                    self.m.set_u32(at + field, old + entry.len());
                }
            }
        }
        Ok(())
    }

    fn delete(&mut self, node: usize) -> Result<()> {
        let at = self.event(node)?;
        for start in self.starts()? {
            if self.m.u16(start)? == node {
                return invalid("An entry point starts here. Let it start somewhere else first");
            }
        }
        // wer hierher wollte, geht gleich zum nächsten weiter
        let next = match self.m.u8(at + 8)? {
            0 | 3 | 4 => self.m.u16(at + 0xa)?,
            2 => self.m.u16(at + 0xc)?,
            _ => NONE,
        };
        let next = if next == node { NONE } else { next };
        self.m.splice(at, EVENT, &[], false)?;
        let table = self.m.u32(0x18)?;
        self.m.set_u32(0x18, table - EVENT);
        let covered = table - EVENT + 0x1c;
        self.m.set_u32(covered, self.m.u32(covered)? - EVENT);
        if self.chart > at {
            self.chart -= EVENT;
        }
        self.count -= 1;
        self.m.set_u16(self.chart + 0x16, self.count);
        let mut places: BTreeSet<usize> = self.starts()?.into_iter().collect();
        for start in self.starts()? {
            // hier steht, welche anderen abläufe von diesem einstieg aus gebraucht werden
            let list = self.m.u32(start - 0x1c)?;
            places.extend((0..self.m.u16(start - 4)?).map(|k| list + k * 2));
        }
        for i in 0..self.count {
            places.extend(self.places(i)?.iter().map(|p| p.1));
        }
        for at in places {
            let old = match self.m.u16(at)? {
                v if v == node => next,
                v => v,
            };
            self.m.set_u16(
                at,
                if old > node && old != NONE {
                    old - 1
                } else {
                    old
                },
            );
        }
        Ok(())
    }

    fn set_list(&mut self, node: usize, list: &[u8], count: usize) -> Result<()> {
        let field = if self.m.u8(self.event(node)? + 8)? == 1 {
            0x18
        } else {
            0x10
        };
        let place = self.append(list)?;
        let at = self.event(node)?;
        self.m.pointer(at + field, 64)?;
        self.m.set_target(at + field, place);
        self.m.set_u16(at + 0xa, count);
        Ok(())
    }

    fn list(&self, node: usize) -> Result<Vec<Vec<u8>>> {
        let at = self.event(node)?;
        let (field, size) = match self.m.u8(at + 8)? {
            1 => (0x18, 8),
            2 => (0x10, 2),
            _ => return invalid("This event has only one next event"),
        };
        let first = self.m.u32(at + field)?;
        let end = first + self.m.u16(at + 0xa)? * size;
        let bytes = self.m.data.get(first..end).ok_or(Error::Truncated(first))?;
        Ok(bytes.chunks(size).map(<[u8]>::to_vec).collect())
    }

    fn add(&mut self, node: usize, case: &str, to: usize) -> Result<()> {
        self.event(to)?;
        if let Ok(mut list) = self.list(node) {
            let mut entry = Vec::new();
            if self.m.u8(self.event(node)? + 8)? == 1 {
                let value: u32 = case
                    .trim()
                    .parse()
                    .map_err(|_| Error::Invalid("A whole number is expected here".into()))?;
                let known = list.iter().any(|c| c[..4] == value.to_le_bytes());
                if known {
                    return invalid("There is already a case with this value");
                }
                entry.extend(value.to_le_bytes());
                entry.extend((to as u16).to_le_bytes());
                entry.resize(8, 0);
            } else {
                entry.extend((to as u16).to_le_bytes());
            }
            list.push(entry);
            return self.set_list(node, &list.concat(), list.len());
        }
        self.set_link(
            Place {
                node,
                group: 0,
                index: 0,
                part: 0,
            },
            Some(to),
        )
    }

    fn remove(&mut self, place: Place) -> Result<()> {
        if place.group == 0 {
            return self.set_link(place, None);
        }
        let mut list = self.list(place.node)?;
        if place.index >= list.len() || list.len() == 1 {
            return invalid("At least one case has to stay");
        }
        list.remove(place.index);
        self.set_list(place.node, &list.concat(), list.len())
    }

    fn add_start(&mut self, name: &str, to: usize) -> Result<()> {
        self.event(to)?;
        let labels = self.m.u32(self.chart + 0x38)?;
        let count = self.m.u16(self.chart + 0x18)?;
        let mut names = Vec::new();
        for i in 1..=count {
            names.push(self.string(labels + 8 + i * 16 + 8)?);
        }
        if name.is_empty() || names.iter().any(|n| n == name) {
            return invalid("Every entry point needs its own name");
        }
        if count == 0 {
            return invalid("A file without entry points can not get new ones");
        }
        names.push(name.to_owned());
        let text = self.add_text(name)?;
        let first = self.m.u32(self.chart + 0x40)?;
        let old = self.m.data[first..first + count * 0x20].to_vec();
        let mut entry = vec![0; 0x20];
        entry[0x1c..0x1e].copy_from_slice(&(to as u16).to_le_bytes());
        let old_pointers: Vec<usize> = self
            .m
            .pointers()
            .filter(|p| (first..first + old.len()).contains(p))
            .map(|p| p - first)
            .collect();
        let empty = self.m.u32(labels + 8 + 8)?;
        let places: Result<Vec<usize>> = (1..=count)
            .map(|i| self.m.u32(labels + 8 + i * 16 + 8))
            .collect();
        let mut places = places?;
        places.push(text);
        let starts = self.append(&[old, entry].concat())?;
        for p in old_pointers {
            self.m.pointer(starts + p, 64)?;
        }
        for field in [0, 8, 0x10] {
            self.m.pointer(starts + count * 0x20 + field, 64)?;
        }
        let mut bytes = b"DIC ".to_vec();
        bytes.extend((names.len() as u32).to_le_bytes());
        places.insert(0, empty);
        for (node, place) in directory(&names).iter().zip(&places) {
            bytes.extend((node[0] as u32).to_le_bytes());
            bytes.extend((node[1] as u16).to_le_bytes());
            bytes.extend((node[2] as u16).to_le_bytes());
            bytes.extend((*place as u64).to_le_bytes());
        }
        let labels = self.append(&bytes)?;
        for i in 0..places.len() {
            self.m.pointer(labels + 8 + i * 16 + 8, 64)?;
        }
        self.m.set_target(self.chart + 0x38, labels);
        self.m.set_target(self.chart + 0x40, starts);
        self.m.set_u16(self.chart + 0x18, count + 1);
        Ok(())
    }
}

fn scalar(doc: Option<&Doc>) -> Option<String> {
    match &doc?.kind {
        Kind::Scalar { text, .. } => Some(text.clone()),
        _ => None,
    }
}

pub fn graph(data: &[u8]) -> Result<Graph> {
    let file = File::read(data)?;
    let doc = document(TreeKind::Evfl, data)?;
    let chart = doc.get("Flowchart");
    let events = match chart.and_then(|c| c.get("Events")).map(|e| &e.kind) {
        Some(Kind::List(items)) => &items[..],
        _ => &[],
    };
    let mut graph = Graph::default();
    if let Some(Kind::Map(items)) = chart.and_then(|c| c.get("Entry points")).map(|e| &e.kind) {
        for ((name, _), at) in items.iter().zip(file.starts()?) {
            let node = Some(file.m.u16(at)?).filter(|n| *n < file.count);
            graph.starts.push((name.clone(), node));
        }
    }
    for i in 0..file.count {
        let event = events.get(i);
        let kind = file.m.u8(file.event(i)? + 8)?;
        let field = |name: &str| scalar(event.and_then(|e| e.get(name)));
        let (what, case) = [
            ("Action", Some("")),
            ("Query", Some("Value")),
            ("Parallel", Some("")),
            ("Join", Some("")),
            ("Other flowchart", Some("")),
        ][kind.min(4)];
        let mut node = GraphNode {
            kind: what.into(),
            case,
            ..GraphNode::default()
        };
        node.title = field("Action")
            .or_else(|| field("Query"))
            .or_else(|| {
                Some(format!(
                    "{}: {}",
                    field("Flowchart")?,
                    field("Entry point")?
                ))
            })
            .unwrap_or_else(|| what.into());
        if let Some(name) = field("Name") {
            node.details.push(name);
        }
        if let Some(Kind::Map(items)) = event.and_then(|e| e.get("Parameters")).map(|p| &p.kind) {
            for (name, value) in items {
                if let Some(value) = scalar(Some(value)) {
                    node.details.push(format!("{name}: {value}"));
                }
            }
        }
        for (place, at) in file.places(i)? {
            let to = Some(file.m.u16(at)?).filter(|n| *n < file.count);
            if to.is_none() && place.group == 0 {
                continue;
            }
            let name = match place.group {
                1 => format!("= {}", file.m.u32(at - 4)?),
                2 => (place.index + 1).to_string(),
                _ if kind == 2 => "then".into(),
                _ => String::new(),
            };
            graph.links.push(Link {
                from: i,
                to,
                name,
                data: None,
                place,
            });
        }
        graph.nodes.push(node);
    }
    Ok(graph)
}

pub fn apply(data: &[u8], edit: &Edit) -> Result<Done> {
    let mut file = File::read(data)?;
    let mut node = None;
    match edit {
        Edit::Copy(i) => node = Some(file.copy(*i)?),
        Edit::Delete(i) => file.delete(*i)?,
        Edit::Target(place, to) => file.set_link(*place, *to)?,
        Edit::Remove(place) => file.remove(*place)?,
        Edit::Add { node, case, to } => file.add(*node, case, *to)?,
        Edit::SetStart(i, to) => {
            file.event(*to)?;
            let starts = file.starts()?;
            let at = starts
                .get(*i)
                .ok_or(Error::Invalid("This entry point does not exist".into()))?;
            file.m.set_u16(*at, *to);
        }
        Edit::AddStart(name, to) => file.add_start(name, *to)?,
        Edit::Paste(..) => {
            return invalid("Events use the actors of their file, copy one of this file instead");
        }
        Edit::Connect(..) | Edit::RemoveStart(_) => return invalid("This does not work here"),
    }
    let data = file.write()?;
    File::read(&data)?;
    Ok(Done { data, node })
}
