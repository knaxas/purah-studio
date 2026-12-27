//! Knoten in der Animationssteuerung kopieren, verbinden und löschen
use crate::{
    Error, Result, asb,
    graph::{Done, Edit, Graph, GraphNode, Link, Place},
    invalid,
    moving::Moving,
    text::{Doc, Kind},
    tree::TreeKind,
};

const HEAD: usize = 0x6c;
const START: usize = 0x30;
const NODE: usize = 0x24;
const EVENT: usize = 10;
const SECTIONS: [usize; 16] = [
    0x20, 0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40, 0x48, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68,
];

struct File {
    m: Moving,
    starts: usize,
    count: usize,
}

struct List {
    /// Stelle der Tabelle
    at: usize,
    counts: [usize; 4],
}

impl List {
    fn total(&self) -> usize {
        self.counts.iter().sum()
    }

    fn entry(&self, group: usize, index: usize) -> usize {
        self.at + 8 + (self.counts[..group].iter().sum::<usize>() + index) * 4
    }
}

/// So viele Bytes hat eine Verbindung, das Ziel steht immer am Ende.
fn case_size(kind: usize, group: usize) -> usize {
    match (kind, group) {
        (1 | 6 | 17, 0) => 20,
        (2 | 8 | 14, 0) => 12,
        (16, 0) | (_, 1) => 8,
        _ => 4,
    }
}

impl File {
    fn read(data: &[u8]) -> Result<Self> {
        // prüft version und ob der textbereich am ende liegt
        asb::read(data)?;
        let mut m = Moving::new(data.to_vec());
        let (starts, count) = (m.u32(0xc)?, m.u32(0x10)?);
        for at in SECTIONS {
            if m.u32(at)? != 0 {
                m.pointer(at, 32)?;
            }
        }
        if m.u32(m.u32(0x28)?)? != 0 {
            return invalid("This file has unresolved names, its nodes can not be changed");
        }
        for i in 0..m.u32(0x14)? {
            let group = m.pointer(m.u32(0x30)? + i * 4, 32)?;
            let mut at = group + 8;
            for (field, size) in [(0, 24), (4, 28)] {
                for _ in 0..m.u32(group + field)? {
                    let values = m.pointer(at + 8, 32)?;
                    for k in 0..m.u32(values)? {
                        m.pointer(values + 4 + k * 4, 24)?;
                    }
                    at += size;
                }
            }
        }
        for i in 0..m.u32(0x1c)? {
            m.pointer(m.u32(0x38)? + i * 0x18 + 4, 32)?;
        }
        let changes = m.u32(0x54)?;
        for i in 0..m.u32(changes)? {
            m.pointer(changes + 16 + i * 12, 32)?;
        }
        for (field, count, first, size) in [
            (0x48, m.u32(0x4c)?, 0, 16),
            (0x64, m.u32(m.u32(0x64)?)?, 4, 4),
        ] {
            let at = m.u32(field)?;
            for i in 0..if at == 0 { 0 } else { count } {
                m.pointer(at + first + i * size, 32)?;
            }
        }
        let mut file = Self { m, starts, count };
        for i in 0..count {
            file.m.pointer(file.node(i) + 8, 32)?;
            if let Some(list) = file.list(i)? {
                for k in 0..list.total() {
                    file.m.pointer(list.at + 8 + k * 4, 32)?;
                }
            }
        }
        Ok(file)
    }

    fn node(&self, i: usize) -> usize {
        HEAD + self.starts * START + i * NODE
    }

    fn kind(&self, i: usize) -> Result<usize> {
        if i >= self.count {
            return invalid(format!("Node {i} does not exist"));
        }
        self.m.u16(self.node(i))
    }

    fn body(&self, i: usize) -> Result<usize> {
        self.m.u32(self.node(i) + 8)
    }

    fn list(&self, i: usize) -> Result<Option<List>> {
        let kind = self.kind(i)?;
        let Some((_, Some(links), _)) = asb::layout(kind as u16) else {
            return Ok(None);
        };
        let read = |at: usize| -> Result<List> {
            let mut counts = [0; 4];
            for (group, count) in counts.iter_mut().enumerate() {
                *count = self.m.u8(at + group * 2)?;
            }
            Ok(List { at, counts })
        };
        let list = read(self.body(i)? + links)?;
        let fits = |l: &List| -> Result<bool> {
            Ok(l.total() > 0 && self.m.u32(l.at + 8)? == l.at + 8 + l.total() * 4)
        };
        if kind == 20 && !fits(&list)? {
            return Ok(Some(read(list.at + 8)?));
        }
        Ok(Some(list))
    }

    fn body_len(&self, i: usize) -> Result<usize> {
        let body = self.body(i)?;
        if let Some(list) = self.list(i)? {
            let Some(last) = list.total().checked_sub(1) else {
                return Ok(list.at + 8 - body);
            };
            let group = (0..4).rev().find(|g| list.counts[*g] > 0).unwrap_or(0);
            let end = self.m.u32(list.at + 8 + last * 4)?;
            return Ok(end + case_size(self.kind(i)?, group) - body);
        }
        Ok(match self.kind(i)? {
            10 => 16,
            12 => 132,
            19 => 64,
            22 => 20,
            _ => return invalid("This node type is unknown"),
        })
    }

    fn cases(&self, i: usize) -> Result<[Vec<Vec<u8>>; 4]> {
        let mut out: [Vec<Vec<u8>>; 4] = Default::default();
        if let Some(list) = self.list(i)? {
            let kind = self.kind(i)?;
            for (group, cases) in out.iter_mut().enumerate() {
                for index in 0..list.counts[group] {
                    let at = self.m.u32(list.entry(group, index))?;
                    let size = case_size(kind, group);
                    let bytes = self.m.data.get(at..at + size);
                    cases.push(bytes.ok_or(Error::Truncated(at))?.to_vec());
                }
            }
        }
        Ok(out)
    }

    fn set_cases(&mut self, i: usize, cases: &[Vec<Vec<u8>>; 4]) -> Result<()> {
        let list = self
            .list(i)?
            .ok_or(Error::Invalid("This node has no links".into()))?;
        let (at, old) = (list.at, self.body(i)? + self.body_len(i)? - list.at);
        let mut new = Vec::new();
        let mut sum = 0;
        for group in cases {
            let count = u8::try_from(group.len()).ok().filter(|_| sum < 256);
            let count = count.ok_or(Error::Invalid("This node has too many links".into()))?;
            new.extend([count, sum as u8]);
            sum += group.len();
        }
        let mut place = at + 8 + sum * 4;
        for case in cases.iter().flatten() {
            new.extend((place as u32).to_le_bytes());
            place += case.len();
        }
        new.extend(cases.iter().flatten().flatten());
        self.m.splice(at, old, &new, false)?;
        for k in 0..sum {
            self.m.pointer(at + 8 + k * 4, 32)?;
        }
        Ok(())
    }

    fn set_count(&mut self, count: usize) {
        self.count = count;
        self.m.set_u32(0x10, count);
    }

    fn add_node(&mut self, head: &[u8], body: &[u8]) -> Result<usize> {
        let new = self.count;
        let last = (0..new).max_by_key(|i| self.body(*i).unwrap_or(0));
        let end = match last {
            Some(i) => self.body(i)? + self.body_len(i)?,
            None => self.node(0),
        };
        self.m.splice(end, 0, body, true)?;
        let at = self.node(new);
        self.m.splice(at, 0, head, true)?;
        self.set_count(new + 1);
        self.m.pointer(at + 8, 32)?;
        self.m.set_target(at + 8, end + NODE);
        // eigene kennung
        for (i, byte) in self.m.data[at + 0x14..at + 0x24].iter_mut().enumerate() {
            *byte ^= (new as u8).wrapping_mul(31).wrapping_add(i as u8 * 7) | 1;
        }
        Ok(new)
    }

    fn copy(&mut self, i: usize) -> Result<usize> {
        self.kind(i)?;
        let head = self.m.data[self.node(i)..][..NODE].to_vec();
        let (body, len) = (self.body(i)?, self.body_len(i)?);
        let cases = self.cases(i)?;
        let bytes = self.m.data[body..body + len].to_vec();
        self.add_copy(&head, bytes, i, &cases)
    }

    fn add_copy(
        &mut self,
        head: &[u8],
        mut body: Vec<u8>,
        like: usize,
        cases: &[Vec<Vec<u8>>; 4],
    ) -> Result<usize> {
        // erst ohne verbindungen, weil deren adressen noch auf das original zeigen
        let list = self
            .list(like)?
            .map(|l| Ok::<_, Error>(l.at - self.body(like)?));
        if let Some(list) = list.transpose()? {
            body.truncate(list);
            body.extend([0; 8]);
        }
        let has_list = asb::layout(self.kind(like)? as u16).is_some_and(|l| l.1.is_some());
        let new = self.add_node(head, &body)?;
        if has_list && cases.iter().any(|c| !c.is_empty()) {
            // die lange form erkennt man nur an der gefüllten liste
            let at = self.body(new)? + body.len() - 8;
            self.fill(at, cases)?;
        }
        Ok(new)
    }

    fn fill(&mut self, at: usize, cases: &[Vec<Vec<u8>>; 4]) -> Result<()> {
        let mut new = Vec::new();
        let mut sum = 0;
        for group in cases {
            new.extend([group.len() as u8, sum as u8]);
            sum += group.len();
        }
        let mut place = at + 8 + sum * 4;
        for case in cases.iter().flatten() {
            new.extend((place as u32).to_le_bytes());
            place += case.len();
        }
        new.extend(cases.iter().flatten().flatten());
        self.m.splice(at, 8, &new, false)?;
        for k in 0..sum {
            self.m.pointer(at + 8 + k * 4, 32)?;
        }
        Ok(())
    }

    fn text(&self, offset: usize) -> String {
        let at = self.m.u32(0x24).unwrap_or(0) + (offset & 0x3f_ffff);
        let bytes = self.m.data.get(at..).unwrap_or_default();
        let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn add_text(&mut self, text: &str) -> Result<usize> {
        if text.contains('\0') {
            return invalid("Null characters do not work here");
        }
        let pool = self.m.u32(0x24)?;
        let mut wanted = text.as_bytes().to_vec();
        wanted.push(0);
        let area = &self.m.data[pool..];
        let known = area
            .windows(wanted.len())
            .enumerate()
            .find(|(i, w)| *w == wanted && (*i == 0 || area[i - 1] == 0));
        Ok(match known {
            Some((i, _)) => i,
            None => {
                self.m.data.extend(&wanted);
                self.m.data.len() - wanted.len() - pool
            }
        })
    }

    fn paste(&mut self, other: &Self, i: usize) -> Result<usize> {
        let kind = other.kind(i)?;
        let texts: &[usize] = match kind {
            EVENT => return invalid("Events belong to their file, copy one of this file instead"),
            2 | 3 | 18 | 20 | 22 => &[1],
            11 => &[2],
            17 => &[1, 3],
            19 => &[5, 7],
            _ => &[],
        };
        let mut head = other.m.data[other.node(i)..][..NODE].to_vec();
        head[4..8].fill(0);
        head[12..20].fill(0);
        let (body, len) = (other.body(i)?, other.body_len(i)?);
        let mut body = other.m.data[body..body + len].to_vec();
        for word in texts {
            let at = word * 4;
            let old = u32::from_le_bytes(body[at..at + 4].try_into().expect("4 Bytes"));
            let new = self.add_text(&other.text(old as usize))? as u32;
            body[at..at + 4].copy_from_slice(&new.to_le_bytes());
        }
        if let Some(list) = other.list(i)? {
            body.truncate(list.at - other.body(i)?);
            body.extend([0; 8]);
        }
        self.add_node(&head, &body)
    }

    fn set_link(&mut self, place: Place, to: Option<usize>) -> Result<()> {
        if let Some(to) = to {
            self.kind(to)?;
        }
        let list = self.list(place.node)?;
        let list = list.filter(|l| place.group < 4 && place.index < l.counts[place.group]);
        let list = list.ok_or(Error::Invalid("This link does not exist".into()))?;
        let at = self.m.u32(list.entry(place.group, place.index))?;
        let size = case_size(self.kind(place.node)?, place.group);
        self.m
            .set_u32(at + size - 4, to.unwrap_or(u32::MAX as usize));
        Ok(())
    }

    fn remove(&mut self, place: Place) -> Result<()> {
        let mut cases = self.cases(place.node)?;
        let group = cases.get_mut(place.group);
        let group = group.filter(|g| place.index < g.len());
        let group = group.ok_or(Error::Invalid("This link does not exist".into()))?;
        group.remove(place.index);
        self.set_cases(place.node, &cases)
    }

    fn add(&mut self, node: usize, case: &str, to: usize) -> Result<()> {
        let kind = self.kind(node)?;
        let mut cases = self.cases(node)?;
        let target = (to as u32).to_le_bytes();
        let group = match self.kind(to)? {
            EVENT => 2,
            12 | 19 => 3,
            _ => 0,
        };
        if group > 0 {
            cases[group].push(target.to_vec());
            return self.set_cases(node, &cases);
        }
        let bad = |what: &str| Error::Invalid(format!("{what} is expected here"));
        let float = |text: &str| -> Result<[u8; 4]> {
            let value: f32 = text.trim().parse().map_err(|_| bad("A number"))?;
            Ok(value.to_le_bytes())
        };
        let mut new = Vec::new();
        match kind {
            1 | 6 => {
                let (from, to) = case.split_once("..").ok_or(bad("A range like 0..10"))?;
                new.extend([0; 4]);
                new.extend(float(from)?);
                new.extend([0; 4]);
                new.extend(float(to)?);
            }
            2 => {
                new.extend([0; 4]);
                new.extend((self.add_text(case.trim())? as u32).to_le_bytes());
            }
            8 => {
                let value: i32 = case.trim().parse().map_err(|_| bad("A whole number"))?;
                new.extend([0; 4]);
                new.extend(value.to_le_bytes());
            }
            14 => {
                new.extend([0; 4]);
                new.extend(float(case)?);
            }
            7 | 9 => {}
            _ => return invalid("This node type can not have more links"),
        }
        new.extend(target);
        let place = match kind {
            1 | 2 | 8 => cases[0].len().saturating_sub(1),
            _ => cases[0].len(),
        };
        cases[0].insert(place, new);
        self.set_cases(node, &cases)
    }

    fn delete(&mut self, node: usize) -> Result<()> {
        self.kind(node)?;
        for i in 0..self.starts {
            let at = HEAD + i * START;
            if self.m.u32(at + 0x2c)? == node {
                let name = self.text(self.m.u32(at)?);
                return invalid(format!(
                    "“{name}” starts here. Let it start somewhere else first"
                ));
            }
        }
        let mut found = Vec::new();
        for i in (0..self.count).filter(|i| *i != node) {
            for (group, list) in self.cases(i)?.iter().enumerate() {
                for (index, case) in list.iter().enumerate().rev() {
                    let at = case.len() - 4;
                    if case[at..] == (node as u32).to_le_bytes() {
                        found.push(Place {
                            node: i,
                            group,
                            index,
                            part: 0,
                        });
                    }
                }
            }
        }
        for place in found {
            if self.remove(place).is_err() {
                self.set_link(place, None)?;
            }
        }
        if self.list(node)?.is_some() {
            self.set_cases(node, &Default::default())?;
        }
        let (body, len) = (self.body(node)?, self.body_len(node)?);
        let at = self.node(node);
        // zuerst der verweis, sonst hängt der inhalt noch dran
        self.m.splice(at, NODE, &[], false)?;
        self.set_count(self.count - 1);
        self.m.splice(body - NODE, len, &[], false)?;
        let shift = |v: usize| {
            if v > node && v != u32::MAX as usize {
                v - 1
            } else {
                v
            }
        };
        for i in 0..self.starts {
            let at = HEAD + i * START + 0x2c;
            self.m.set_u32(at, shift(self.m.u32(at)?));
        }
        for i in 0..self.count {
            let kind = self.kind(i)?;
            let Some(list) = self.list(i)? else { continue };
            for group in 0..4 {
                for index in 0..list.counts[group] {
                    let size = case_size(kind, group);
                    let at = self.m.u32(list.entry(group, index))? + size - 4;
                    self.m.set_u32(at, shift(self.m.u32(at)?));
                }
            }
        }
        Ok(())
    }
}

fn scalar(doc: &Doc) -> Option<&str> {
    match &doc.kind {
        Kind::Scalar { text, .. } => Some(text),
        _ => None,
    }
}

pub fn graph(data: &[u8]) -> Result<Graph> {
    let file = File::read(data)?;
    // titel und fälle stehen schon im text, den liest einfach dieselbe funktion
    let doc = crate::tree::document(TreeKind::Asb, data)?;
    let shown = doc.get("Nodes");
    let mut graph = Graph::default();
    for i in 0..file.starts {
        let at = HEAD + i * START;
        let node = Some(file.m.u32(at + 0x2c)?).filter(|n| *n < file.count);
        graph.starts.push((file.text(file.m.u32(at)?), node));
    }
    for i in 0..file.count {
        let kind = file.kind(i)?;
        let mut node = GraphNode {
            kind: asb::layout(kind as u16).map_or("Unknown".into(), |l| l.0.into()),
            ..GraphNode::default()
        };
        node.title.clone_from(&node.kind);
        node.case = match kind {
            1 | 6 => Some("Range, like 0..10"),
            2 => Some("Text"),
            8 => Some("Number"),
            14 => Some("Weight"),
            7 | 9 => Some(""),
            3 | 11 | 13 | 16 | 18 => Some("Only for events and control"),
            _ => None,
        };
        let entry = shown.and_then(|s| match &s.kind {
            Kind::List(items) => items.get(i),
            _ => None,
        });
        for name in ["Animation", "Bone", "Bone 1", "Bone 2", "Message"] {
            if let Some(text) = entry.and_then(|e| e.get(name)).and_then(scalar) {
                node.details.push(format!("{name}: {text}"));
                if name == "Animation" {
                    node.title = text.to_owned();
                }
            }
        }
        let cases = file.cases(i)?;
        for (group, list) in cases.iter().enumerate() {
            for (index, case) in list.iter().enumerate() {
                let word = |k: usize| {
                    u32::from_le_bytes(case[k * 4..k * 4 + 4].try_into().expect("4 Bytes"))
                };
                let float = |k: usize| f32::from_bits(word(k));
                let to = word(case.len() / 4 - 1) as usize;
                let last = index + 1 == list.len();
                let name = match (group, kind, case.len()) {
                    (0, 1 | 2 | 8, _) if last => "otherwise".into(),
                    (1, ..) => "Extra".into(),
                    (2, ..) => "Event".into(),
                    (3, ..) => "Control".into(),
                    (_, 1 | 6 | 17, 20) => format!("{}..{}", float(1), float(3)),
                    (_, 2, 12) => file.text(word(1) as usize),
                    (_, 8, 12) => (word(1) as i32).to_string(),
                    (_, 14, 12) => float(1).to_string(),
                    (_, 21, _) => if index == 0 { "True" } else { "False" }.into(),
                    _ => (index + 1).to_string(),
                };
                graph.links.push(Link {
                    from: i,
                    to: (to < file.count).then_some(to),
                    name,
                    data: None,
                    place: Place {
                        node: i,
                        group,
                        index,
                        part: 0,
                    },
                });
            }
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
        Edit::Paste(other, i) => node = Some(file.paste(&File::read(other)?, *i)?),
        Edit::Delete(i) => file.delete(*i)?,
        Edit::Target(place, to) => file.set_link(*place, *to)?,
        Edit::Remove(place) => file.remove(*place)?,
        Edit::Add { node, case, to } => file.add(*node, case, *to)?,
        Edit::SetStart(i, to) if *i < file.starts => {
            file.kind(*to)?;
            file.m.set_u32(HEAD + i * START + 0x2c, *to);
        }
        Edit::AddStart(name, to) if file.starts > 0 => {
            file.kind(*to)?;
            // die übrigen angaben kommen vom letzten startpunkt
            let end = HEAD + file.starts * START;
            let mut entry = file.m.data[end - START..end].to_vec();
            let name = file.add_text(name)? as u32;
            entry[..4].copy_from_slice(&name.to_le_bytes());
            entry[0x2c..].copy_from_slice(&(*to as u32).to_le_bytes());
            for byte in &mut entry[0x1c..0x2c] {
                *byte = byte.wrapping_mul(31).wrapping_add(name as u8 | 1);
            }
            file.m.splice(end, 0, &entry, true)?;
            file.m.set_u32(0xc, file.starts + 1);
        }
        Edit::RemoveStart(i) if *i < file.starts && file.starts > 1 => {
            file.m.splice(HEAD + i * START, START, &[], false)?;
            file.m.set_u32(0xc, file.starts - 1);
        }
        _ => return invalid("This does not work here"),
    }
    File::read(&file.m.data)?;
    Ok(Done {
        data: file.m.data,
        node,
    })
}
