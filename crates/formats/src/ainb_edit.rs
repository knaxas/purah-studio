//! AINB ganz auseinandernehmen und wieder zusammensetzen, damit Knoten dazukommen und wegkönnen
use std::collections::BTreeMap;

use crate::{
    Error, Result,
    ainb::{INPUT_SIZE, OUTPUT_SIZE, TYPES, VALUE_SIZE, node_type},
    bytes::Reader,
    graph::{Done, Edit, Graph, GraphNode, Link, Place, Port},
    invalid,
};

const HEAD: usize = 0x74;
const NODE: usize = 0x3c;
const TEXT_MASK: u32 = 0x3f_ffff;
const USED: u32 = 0x8000_0000;
const UNSET: u32 = 0x0080_0000;
const NONE: i16 = -1;

type Record = Vec<u8>;

fn word(record: &[u8], i: usize) -> u32 {
    let at = i * 4;
    u32::from_le_bytes(record[at..at + 4].try_into().expect("4 Bytes"))
}

fn set_word(record: &mut [u8], i: usize, v: u32) {
    record[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
}

fn half(record: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([record[at], record[at + 1]])
}

fn set_half(record: &mut [u8], at: usize, v: u16) {
    record[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

#[derive(Clone)]
struct Input {
    record: Record,
    /// Mehrere Quellen: wo sie in der Tabelle standen und was drinsteht
    many: Option<(usize, Vec<Record>)>,
}

#[derive(Clone)]
struct Node {
    head: Record,
    values: [Vec<Record>; 6],
    inputs: [Vec<Input>; 6],
    outputs: [Vec<Record>; 6],
    links: [Vec<Record>; 10],
    /// So viel mehr Quellen, als wirklich drinstehen, meldet das Original manchmal an
    reserved: usize,
    extras: Vec<u32>,
    /// Vorher auszurechnende Knoten, als Nummer unter allen mit dem Schalter
    before: (usize, Vec<u32>),
}

#[derive(Clone)]
struct Extra {
    head: Record,
    body: Record,
    values: [Vec<Record>; 6],
}

struct File {
    head: Record,
    commands: Vec<Record>,
    nodes: Vec<Node>,
    variables: Vec<u8>,
    extras: Vec<Extra>,
    transitions: Vec<Record>,
    expressions: Vec<u8>,
    modules: Vec<u8>,
    actions: Vec<u8>,
    replace: Vec<u8>,
    rest: Vec<u8>,
    pool: Vec<u8>,
}

/// Woher ein Eingang kommt, je nach Typ steht das woanders.
fn source_at(t: usize) -> usize {
    if t == 5 { 8 } else { 4 }
}

fn records(
    r: &Reader<'_>,
    base: usize,
    first: usize,
    count: usize,
    size: usize,
) -> Result<Vec<Record>> {
    if count > r.data.len() || first > r.data.len() {
        return Err(Error::Truncated(base));
    }
    (0..count)
        .map(|k| Ok(r.slice(base + (first + k) * size, size)?.to_vec()))
        .collect()
}

/// So lang ist eine Verbindung, je nach Art und Knotentyp.
fn link_size(kind: usize, node: u16) -> Option<usize> {
    Some(match (kind, node) {
        (0, 4 | 7 | 201 | 204) => 16,
        (0, _) => 8,
        (2, 1 | 5 | 6) => 16,
        (2, 4) => 40,
        (2, _) => 8,
        (3, _) => 8,
        (4 | 5, 0) => 8,
        (4 | 5, _) => 16,
        _ => return None,
    })
}

impl File {
    fn read(data: &[u8]) -> Result<Self> {
        let r = Reader::little(data);
        if r.u32(4)? != 0x407 {
            return invalid("This AINB version is unknown");
        }
        let at = |field: usize| r.offset(field);
        let between = |from: usize, to: usize| -> Result<Vec<u8>> {
            let len = to.checked_sub(from).ok_or(Error::Truncated(from))?;
            Ok(r.slice(from, len)?.to_vec())
        };
        let (commands, count) = (at(0xc)?, at(0x10)?);
        let nodes = HEAD + commands.saturating_mul(24);
        r.slice(nodes, count.saturating_mul(NODE))?;
        if at(at(0x28)?)? != 0 {
            return invalid("This file has unresolved names, its nodes can not be changed");
        }
        let (values, io) = (at(0x2c)?, at(0x34)?);
        let (multi, before) = (at(0x38)?, at(0x4c)?);
        let owned = |place: usize| -> Result<[Vec<Record>; 6]> {
            let mut out: [Vec<Record>; 6] = Default::default();
            for (t, list) in out.iter_mut().enumerate() {
                let (first, count) = (at(place + t * 8)?, at(place + t * 8 + 4)?);
                *list = records(&r, at(values + t * 4)?, first, count, VALUE_SIZE[t])?;
            }
            Ok(out)
        };

        let mut all = Vec::new();
        let mut transitions = 0;
        for i in 0..count {
            let place = nodes + i * NODE;
            let head = r.slice(place, NODE)?.to_vec();
            let body = r.offset(place + 0x14)?;
            let mut inputs: [Vec<Input>; 6] = Default::default();
            let mut outputs: [Vec<Record>; 6] = Default::default();
            for t in 0..6 {
                let place = body + 48 + t * 16;
                let (first, count) = (at(place)?, at(place + 4)?);
                for record in records(&r, at(io + t * 8)?, first, count, INPUT_SIZE[t])? {
                    let source = half(&record, source_at(t)) as i16;
                    let mut many = None;
                    if source <= -100 {
                        let first = usize::from((-100 - source) as u16);
                        let count = usize::from(half(&record, source_at(t) + 2));
                        many = Some((first, records(&r, multi, first, count, 8)?));
                    }
                    inputs[t].push(Input { record, many });
                }
                let (first, count) = (at(place + 8)?, at(place + 12)?);
                outputs[t] = records(&r, at(io + t * 8 + 4)?, first, count, OUTPUT_SIZE[t])?;
            }
            let mut links: [Vec<Record>; 10] = Default::default();
            let table = body + 144;
            let mut k = 0;
            let total: usize = (0..10)
                .map(|g| data.get(table + g * 2).map_or(0, |c| usize::from(*c)))
                .sum();
            for (group, list) in links.iter_mut().enumerate() {
                for _ in 0..r.u8(table + group * 2)? {
                    let place = at(table + 20 + k * 4)?;
                    k += 1;
                    let next = if k < total {
                        Some(at(table + 20 + k * 4)?)
                    } else {
                        None
                    };
                    // die letzte geht genau bis zum nächsten knoten oder abschnitt
                    let end = match next {
                        Some(next) => next,
                        None if i + 1 < count => at(place_of(nodes, i + 1))?,
                        None => at(0x40)?,
                    };
                    let size = end.checked_sub(place);
                    let size = size.filter(|s| (8..=64).contains(s));
                    let size = size.ok_or(Error::Invalid(format!("Node {i} has unknown links")))?;
                    list.push(r.slice(place, size)?.to_vec());
                }
            }
            transitions += links[3].len();
            let (first, count) = (r.offset(place + 0x20)?, usize::from(half(&head, 4)));
            let own = records(&r, at(0x40)?, first, count, 4)?;
            let (first, count) = (
                usize::from(half(&head, 0x24)),
                usize::from(half(&head, 0x26)),
            );
            let list = records(&r, before, first, count, 4)?;
            let sources = inputs.iter().flatten().filter_map(|i| i.many.as_ref());
            let sources: usize = sources.map(|m| m.1.len()).sum();
            all.push(Node {
                reserved: usize::from(half(&head, 0x1c)).saturating_sub(sources),
                head,
                values: owned(body)?,
                inputs,
                outputs,
                links,
                extras: own.iter().map(|e| word(e, 0)).collect(),
                before: (first, list.iter().map(|b| word(b, 0)).collect()),
            });
        }
        let mut attached = Vec::new();
        for i in 0..at(0x18)? {
            let head = r.slice(at(0x3c)? + i * 16, 16)?.to_vec();
            let body = word(&head, 1) as usize;
            attached.push(Extra {
                body: r.slice(body, 100)?.to_vec(),
                values: owned(body + 4)?,
                head,
            });
        }
        let mut moves = Vec::new();
        for i in 0..transitions {
            let place = at(at(0x30)? + i * 4)?;
            let size = if r.u32(place)? & 0xff == 0 { 8 } else { 4 };
            moves.push(r.slice(place, size)?.to_vec());
        }
        let expressions = at(0x44)?;
        let first = if count > 0 {
            at(place_of(nodes, 0))?
        } else {
            at(0x2c)?
        };
        let file = Self {
            head: r.slice(0, HEAD)?.to_vec(),
            commands: records(&r, HEAD, 0, commands, 24)?,
            nodes: all,
            variables: between(at(0x20)?, first)?,
            extras: attached,
            transitions: moves,
            expressions: if expressions == 0 {
                Vec::new()
            } else {
                between(expressions, at(0x5c)?)?
            },
            modules: between(at(0x5c)?, at(0x68)?)?,
            actions: between(at(0x68)?, at(0x48)?)?,
            replace: between(at(0x48)?, at(0x6c)?)?,
            rest: between(at(0x6c)?, at(0x24)?)?,
            pool: data[at(0x24)?..].to_vec(),
        };
        // wenn was nicht passt, lieber gar nichts anfassen
        if file.write()? != data {
            return invalid("This file has an unusual layout, its nodes can not be changed");
        }
        Ok(file)
    }

    fn write(&self) -> Result<Vec<u8>> {
        let mut out = self.head.clone();
        let mut fields: Vec<(usize, usize)> = Vec::new();
        for command in &self.commands {
            out.extend(command);
        }
        let nodes = out.len();
        out.resize(nodes + self.nodes.len() * NODE, 0);
        fields.push((0x20, out.len()));
        out.extend(&self.variables);

        let mut multi: Vec<(usize, &[Record])> = Vec::new();
        let mut before: Vec<(usize, &[u32])> = Vec::new();
        for node in &self.nodes {
            let inputs = node.inputs.iter().flatten();
            multi
                .extend(inputs.filter_map(|i| Some((i.many.as_ref()?.0, &i.many.as_ref()?.1[..]))));
            if !node.before.1.is_empty() {
                before.push((node.before.0, &node.before.1));
            }
        }
        multi.sort_by_key(|m| m.0);
        before.sort_by_key(|b| b.0);
        let place = |list: &mut dyn Iterator<Item = (usize, usize)>| -> BTreeMap<usize, usize> {
            let mut sum = 0;
            let mut places = BTreeMap::new();
            for (key, count) in list {
                places.insert(key, sum);
                sum += count;
            }
            places
        };
        let multi_at = place(&mut multi.iter().map(|m| (m.0, m.1.len())));
        let before_at = place(&mut before.iter().map(|b| (b.0, b.1.len())));

        let mut values: [Vec<&Record>; 6] = Default::default();
        let mut inputs: [Vec<Record>; 6] = Default::default();
        let mut outputs: [Vec<&Record>; 6] = Default::default();
        let mut attached: Vec<u32> = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let body = out.len();
            for (t, list) in node.values.iter().enumerate() {
                push_words(&mut out, &[values[t].len(), list.len()]);
                values[t].extend(list);
            }
            let mut many = 0;
            for t in 0..6 {
                let (own, results) = (&node.inputs[t], &node.outputs[t]);
                push_words(
                    &mut out,
                    &[inputs[t].len(), own.len(), outputs[t].len(), results.len()],
                );
                for input in own {
                    let mut record = input.record.clone();
                    if let Some((key, list)) = &input.many {
                        let first = -100 - multi_at[key] as i32;
                        set_half(&mut record, source_at(t), first as i16 as u16);
                        set_half(&mut record, source_at(t) + 2, list.len() as u16);
                        many += list.len();
                    }
                    inputs[t].push(record);
                }
                outputs[t].extend(results);
            }
            let mut sum = 0;
            for list in &node.links {
                let count = u8::try_from(list.len()).ok().filter(|_| sum < 256);
                let count = count.ok_or(Error::Invalid(format!("Node {i} has too many links")))?;
                out.extend([count, sum as u8]);
                sum += list.len();
            }
            let mut place = out.len() + sum * 4;
            for link in node.links.iter().flatten() {
                push_words(&mut out, &[place]);
                place += link.len();
            }
            out.extend(node.links.iter().flatten().flatten());

            let mut head = node.head.clone();
            set_half(&mut head, 2, i as u16);
            set_half(&mut head, 4, node.extras.len() as u16);
            set_word(&mut head, 5, body as u32);
            set_half(&mut head, 0x1c, (many + node.reserved) as u16);
            set_word(&mut head, 8, attached.len() as u32);
            let first = if node.before.1.is_empty() {
                0
            } else {
                before_at[&node.before.0]
            };
            set_half(&mut head, 0x24, first as u16);
            set_half(&mut head, 0x26, node.before.1.len() as u16);
            attached.extend(&node.extras);
            out[place_of(nodes, i) - 0x14..][..NODE].copy_from_slice(&head);
        }
        fields.push((0x40, out.len()));
        for extra in &attached {
            out.extend(extra.to_le_bytes());
        }
        fields.push((0x3c, out.len()));
        let bodies = out.len() + self.extras.len() * 16;
        for (i, extra) in self.extras.iter().enumerate() {
            let mut head = extra.head.clone();
            set_word(&mut head, 1, (bodies + i * 100) as u32);
            out.extend(head);
        }
        for extra in &self.extras {
            let end = out.len() + 100;
            let mut body = extra.body.clone();
            for (t, list) in extra.values.iter().enumerate() {
                set_word(&mut body, 1 + t * 2, values[t].len() as u32);
                set_word(&mut body, 2 + t * 2, list.len() as u32);
                set_word(&mut body, 14 + t * 2, end as u32);
                values[t].extend(list);
            }
            out.extend(body);
        }
        fields.push((0x2c, out.len()));
        let mut place = out.len() + 24;
        for list in &values {
            push_words(&mut out, &[place]);
            place += list.iter().map(|v| v.len()).sum::<usize>();
        }
        out.extend(values.iter().flatten().copied().flatten());
        fields.push((0x34, out.len()));
        let mut place = out.len() + 48;
        for t in 0..6 {
            push_words(&mut out, &[place, place + inputs[t].len() * INPUT_SIZE[t]]);
            place += inputs[t].len() * INPUT_SIZE[t] + outputs[t].len() * OUTPUT_SIZE[t];
        }
        for t in 0..6 {
            out.extend(inputs[t].iter().flatten());
            out.extend(outputs[t].iter().copied().flatten());
        }
        fields.push((0x38, out.len()));
        out.extend(multi.iter().flat_map(|m| m.1).flatten());
        fields.extend([(0x30, out.len()), (0x50, out.len())]);
        let mut place = out.len() + self.transitions.len() * 4;
        for transition in &self.transitions {
            push_words(&mut out, &[place]);
            place += transition.len();
        }
        out.extend(self.transitions.iter().flatten());
        fields.push((0x4c, out.len()));
        out.extend(
            before
                .iter()
                .flat_map(|b| b.1)
                .flat_map(|b| b.to_le_bytes()),
        );
        let has_expressions = !self.expressions.is_empty();
        fields.push((0x44, if has_expressions { out.len() } else { 0 }));
        out.extend(&self.expressions);
        for (field, part) in [
            (0x5c, &self.modules),
            (0x68, &self.actions),
            (0x48, &self.replace),
        ] {
            fields.push((field, out.len()));
            out.extend(part);
        }
        // hinter 0x6c kommt noch die leere namensliste
        fields.push((0x6c, out.len()));
        out.extend(&self.rest);
        fields.push((0x28, out.len() - 4));
        fields.push((0x24, out.len()));
        out.extend(&self.pool);
        for (field, at) in fields {
            set_word(&mut out, field / 4, at as u32);
        }
        set_word(&mut out, 3, self.commands.len() as u32);
        set_word(&mut out, 4, self.nodes.len() as u32);
        let flagged = self.nodes.iter().filter(|n| n.head[6] & 1 != 0).count();
        set_word(&mut out, 5, flagged as u32);
        set_word(&mut out, 6, self.extras.len() as u32);
        Ok(out)
    }

    fn text(&self, offset: u32) -> String {
        let at = (offset & TEXT_MASK) as usize;
        let bytes = self.pool.get(at..).unwrap_or_default();
        let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn add_text(&mut self, text: &str) -> Result<u32> {
        if text.contains('\0') {
            return invalid("Null characters do not work here");
        }
        let mut wanted = text.as_bytes().to_vec();
        wanted.push(0);
        let mut starts = std::iter::once(0).chain(
            self.pool
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == 0)
                .map(|(i, _)| i + 1),
        );
        let known = starts.find(|i| self.pool[*i..].starts_with(&wanted));
        let at = known.unwrap_or_else(|| {
            self.pool.extend(&wanted);
            self.pool.len() - wanted.len()
        });
        u32::try_from(at)
            .ok()
            .filter(|a| *a <= TEXT_MASK)
            .ok_or(Error::Invalid("Too many texts in this file".into()))
    }

    fn node(&self, i: usize) -> Result<&Node> {
        self.nodes
            .get(i)
            .ok_or(Error::Invalid(format!("Node {i} does not exist")))
    }

    /// Nummer unter den Knoten, die vorher ausgerechnet werden
    fn rank(&self, node: usize) -> Option<u32> {
        let flagged = |n: &Node| n.head[6] & 1 != 0;
        flagged(&self.nodes[node])
            .then(|| self.nodes[..node].iter().filter(|n| flagged(n)).count() as u32)
    }

    /// Eingang und Ausgang bekommen im Knoten noch eine eigene Notiz, wo genau hängt vom Typ ab.
    fn data_link(
        &self,
        t: usize,
        from: (usize, usize),
        to: (usize, usize),
    ) -> (usize, usize, Record) {
        let text = |record: &Record| word(record, 0) & TEXT_MASK;
        let (owner, group, target, name) = if t >= 4 {
            (
                from.0,
                0,
                to.0,
                text(&self.nodes[from.0].outputs[t][from.1]),
            )
        } else {
            let group = [5, 0, 0, 4][t];
            (
                to.0,
                group,
                from.0,
                text(&self.nodes[to.0].inputs[t][to.1].record),
            )
        };
        let size = link_size(group, half(&self.nodes[owner].head, 0)).unwrap_or(8);
        let mut record = vec![0; size];
        set_word(&mut record, 0, target as u32);
        set_word(&mut record, 1, name);
        (owner, group, record)
    }

    fn sources(&self, t: usize, input: &Input) -> Vec<(usize, usize)> {
        let list: Vec<(u16, u16)> = match &input.many {
            Some((_, list)) => list.iter().map(|r| (half(r, 0), half(r, 2))).collect(),
            None => vec![(
                half(&input.record, source_at(t)),
                half(&input.record, source_at(t) + 2),
            )],
        };
        let valid = |(node, _): &(u16, u16)| usize::from(*node) < self.nodes.len();
        let all = list.into_iter().filter(valid);
        all.map(|(n, o)| (usize::from(n), usize::from(o))).collect()
    }

    fn disconnect(&mut self, node: usize, t: usize, index: usize, part: usize) -> Result<()> {
        let missing = || Error::Invalid("This connection does not exist".into());
        let input = self.node(node)?.inputs[t].get(index).ok_or_else(missing)?;
        let from = *self.sources(t, input).get(part).ok_or_else(missing)?;
        let has_output = self.nodes[from.0].outputs[t].len() > from.1;
        if has_output {
            let (owner, group, record) = self.data_link(t, from, (node, index));
            let links = &mut self.nodes[owner].links[group];
            if let Some(i) = links.iter().position(|l| l[..8] == record[..8]) {
                links.remove(i);
            }
        }
        let input = &mut self.nodes[node].inputs[t][index];
        let mut empty = input.many.is_none();
        if let Some((_, list)) = &mut input.many {
            let known = (from.0 as u16, from.1 as u16);
            list.retain(|r| (half(r, 0), half(r, 2)) != known);
            empty = list.is_empty();
        }
        if empty {
            input.many = None;
            let at = source_at(t);
            set_half(&mut input.record, at, NONE as u16);
            set_half(&mut input.record, at + 2, 0);
            set_word(&mut input.record, at / 4 + 1, UNSET);
        }
        self.tidy(from.0, node);
        Ok(())
    }

    /// Schalter am Ausgang und die Liste „vorher ausrechnen“ wieder geradeziehen
    fn tidy(&mut self, from: usize, to: usize) {
        let uses = |file: &Self, node: usize| -> Vec<(usize, usize, usize)> {
            let mut out = Vec::new();
            for t in 0..6 {
                for input in &file.nodes[node].inputs[t] {
                    out.extend(file.sources(t, input).iter().map(|s| (t, s.0, s.1)));
                }
            }
            out
        };
        let all: Vec<_> = (0..self.nodes.len()).flat_map(|n| uses(self, n)).collect();
        for (t, list) in self.nodes[from].outputs.iter_mut().enumerate() {
            for (i, record) in list.iter_mut().enumerate() {
                let used = all.contains(&(t, from, i));
                let name = word(record, 0) & !USED;
                set_word(record, 0, name | if used { USED } else { 0 });
            }
        }
        if let Some(rank) = self.rank(from) {
            let used = uses(self, to).iter().any(|u| u.1 == from);
            let next = self.next_before();
            let before = &mut self.nodes[to].before;
            before.1.retain(|b| *b != rank || used);
            if used && !before.1.contains(&rank) {
                if before.1.is_empty() {
                    before.0 = next;
                }
                before.1.push(rank);
            }
        }
    }

    fn next_before(&self) -> usize {
        self.nodes.iter().map(|n| n.before.0 + 1).max().unwrap_or(0) + 0x1_0000
    }

    fn connect(&mut self, from: (usize, usize), to: (usize, usize)) -> Result<()> {
        let (mut output, mut input) = (None, None);
        let mut left = from.1;
        for (t, list) in self.node(from.0)?.outputs.iter().enumerate() {
            if left < list.len() {
                output = Some((t, left));
                break;
            }
            left -= list.len();
        }
        let mut left = to.1;
        for (t, list) in self.node(to.0)?.inputs.iter().enumerate() {
            if left < list.len() {
                input = Some((t, left));
                break;
            }
            left -= list.len();
        }
        let (Some((t, output)), Some((wanted, index))) = (output, input) else {
            return invalid("This input or output does not exist");
        };
        if t != wanted {
            return invalid(format!("{} does not fit into {}", TYPES[t], TYPES[wanted]));
        }
        if t == 5 {
            let given = self.text(word(&self.nodes[from.0].outputs[5][output], 1));
            let needed = self.text(word(&self.nodes[to.0].inputs[5][index].record, 1));
            let plain = |name: &str| name.trim_start_matches("const ").to_owned();
            if plain(&given) != plain(&needed) {
                return invalid(format!("{given} does not fit into {needed}"));
            }
        }
        if self.nodes[to.0].inputs[t][index].many.is_none() {
            let old = self.sources(t, &self.nodes[to.0].inputs[t][index]);
            for _ in old {
                self.disconnect(to.0, t, index, 0)?;
            }
        }
        let input = &mut self.nodes[to.0].inputs[t][index];
        if let Some((_, list)) = &mut input.many {
            let mut record = vec![0; 8];
            set_half(&mut record, 0, from.0 as u16);
            set_half(&mut record, 2, output as u16);
            list.push(record);
        } else {
            let at = source_at(t);
            set_half(&mut input.record, at, from.0 as u16);
            set_half(&mut input.record, at + 2, output as u16);
            set_word(&mut input.record, at / 4 + 1, 0);
        }
        let (owner, group, record) = self.data_link(t, (from.0, output), (to.0, index));
        self.nodes[owner].links[group].push(record);
        self.tidy(from.0, to.0);
        Ok(())
    }

    fn add_link(&mut self, node: usize, case: &str, to: usize) -> Result<()> {
        self.node(to)?;
        let kind = half(&self.node(node)?.head, 0);
        let siblings = &self.nodes[node].links[2];
        let last = siblings.last().cloned();
        let size = link_size(2, kind).unwrap_or(8);
        let mut record = last.unwrap_or_else(|| vec![0; size]);
        let case = case.trim();
        let number = |text: &str| -> Result<f32> {
            text.trim()
                .parse()
                .map_err(|_| Error::Invalid("A number is expected here".into()))
        };
        if record.len() >= 16 {
            record[8..].fill(0);
        }
        match kind {
            1 => {
                let value: i32 = case
                    .parse()
                    .map_err(|_| Error::Invalid("A whole number is expected here".into()))?;
                set_word(&mut record, 3, value as u32);
            }
            4 => {
                let (from, to) = case
                    .split_once("..")
                    .ok_or(Error::Invalid("Enter a range like 0..10".into()))?;
                set_word(&mut record, 3, number(from)?.to_bits());
                set_word(&mut record, 5, number(to)?.to_bits());
            }
            5 => {
                let text = self.add_text(case)?;
                set_word(&mut record, 3, text);
            }
            6 => set_word(&mut record, 3, number(case)?.to_bits()),
            _ => {}
        }
        let name = if kind == 1 {
            format!("= {case}")
        } else {
            case.to_owned()
        };
        let name = self.add_text(&name)?;
        set_word(&mut record, 0, to as u32);
        set_word(&mut record, 1, name);
        let siblings = &mut self.nodes[node].links[2];
        // bei den auswahlknoten ist das letzte immer „sonst“
        let place = if matches!(kind, 1 | 4 | 5) {
            siblings.len().saturating_sub(1)
        } else {
            siblings.len()
        };
        siblings.insert(place, record);
        Ok(())
    }

    /// Texte aus einer anderen Datei übernehmen
    fn adopt(&mut self, other: &Self, record: &mut Record, places: &[usize]) -> Result<()> {
        for i in places {
            let old = word(record, *i);
            let new = self.add_text(&other.text(old))?;
            set_word(record, *i, old & !TEXT_MASK | new);
        }
        Ok(())
    }

    fn insert(&mut self, mut node: Node, same_file: bool) -> usize {
        let new = self.nodes.len();
        // eigene kennung, sonst verwechselt das spiel die beiden
        for (i, byte) in node.head[0x2c..].iter_mut().enumerate() {
            *byte ^= (new as u8).wrapping_mul(31).wrapping_add(i as u8 * 7) | 1;
        }
        let first = 0x1_0000 + new * 0x100;
        for (i, input) in node.inputs.iter_mut().flatten().enumerate() {
            if let Some(many) = &mut input.many {
                many.0 = first + i;
            }
        }
        node.before.0 = first;
        for t in 0..6 {
            for output in &mut node.outputs[t] {
                let name = word(output, 0) & !USED;
                set_word(output, 0, name);
            }
            // was andere an wen liefern, steht bei zeigern im lieferanten, und der kennt nur das original
            if t >= 4 || !same_file {
                for input in &mut node.inputs[t] {
                    let at = source_at(t);
                    input.many = None;
                    if (half(&input.record, at) as i16) != NONE {
                        set_half(&mut input.record, at, NONE as u16);
                        set_half(&mut input.record, at + 2, 0);
                        set_word(&mut input.record, at / 4 + 1, UNSET);
                    }
                }
            }
        }
        let mut known = Vec::new();
        for (t, list) in node
            .inputs
            .iter()
            .enumerate()
            .filter(|(t, _)| [1, 2].contains(t))
        {
            for input in list {
                let name = word(&input.record, 0) & TEXT_MASK;
                known.extend(self.sources(t, input).iter().map(|s| (s.0 as u32, name)));
            }
        }
        node.links[0].retain(|l| known.contains(&(word(l, 0), word(l, 1) & TEXT_MASK)));
        node.links[3].clear();
        self.nodes.push(node);
        self.grow(1);
        let node = &self.nodes[new];
        let mut used: Vec<u32> = Vec::new();
        for (t, list) in node.inputs.iter().enumerate() {
            for input in list {
                for (from, _) in self.sources(t, input) {
                    if let Some(rank) = self.rank(from).filter(|r| !used.contains(r)) {
                        used.push(rank);
                    }
                }
            }
        }
        self.nodes[new].before.1 = used;
        new
    }

    /// In der Ersetzungstabelle steht, wie viele Knoten am Ende übrig sind.
    fn grow(&mut self, by: i16) {
        let count = half(&self.replace, 4) as i16;
        if count >= 0 {
            set_half(&mut self.replace, 4, (count + by) as u16);
        }
    }

    fn copy(&mut self, node: usize) -> Result<usize> {
        let node = self.node(node)?.clone();
        Ok(self.insert(node, true))
    }

    fn paste(&mut self, other: &Self, node: usize) -> Result<usize> {
        let mut node = other.node(node)?.clone();
        self.adopt(other, &mut node.head, &[2])?;
        for list in &mut node.links {
            list.clear();
        }
        let mut extras = Vec::new();
        for i in &node.extras {
            let mut extra = other
                .extras
                .get(*i as usize)
                .cloned()
                .ok_or(Error::Invalid("This node is damaged".into()))?;
            self.adopt(other, &mut extra.head, &[0])?;
            self.adopt_values(other, &mut extra.values)?;
            extras.push(self.extras.len() as u32);
            self.extras.push(extra);
        }
        node.extras = extras;
        self.adopt_values(other, &mut node.values)?;
        for t in 0..6 {
            for input in &mut node.inputs[t] {
                let places: &[usize] = match t {
                    3 => &[0, 3],
                    5 => &[0, 1],
                    _ => &[0],
                };
                self.adopt(other, &mut input.record, places)?;
                // variablen und formeln gibt es hier unter der nummer nicht
                set_word(&mut input.record, source_at(t) / 4 + 1, UNSET);
            }
            for output in &mut node.outputs[t] {
                self.adopt(other, output, if t == 5 { &[0, 1] } else { &[0] })?;
            }
        }
        set_word(&mut node.head, 6, 0);
        Ok(self.insert(node, false))
    }

    fn adopt_values(&mut self, other: &Self, values: &mut [Vec<Record>; 6]) -> Result<()> {
        for (t, list) in values.iter_mut().enumerate() {
            for value in list {
                let places: &[usize] = match t {
                    3 => &[0, 2],
                    5 => &[0, 1],
                    _ => &[0],
                };
                self.adopt(other, value, places)?;
                if t != 5 && word(value, 1) & USED != 0 {
                    set_word(value, 1, 0);
                }
            }
        }
        Ok(())
    }

    fn delete(&mut self, node: usize) -> Result<()> {
        self.node(node)?;
        if half(&self.replace, 2) > 0 {
            return invalid("This file replaces nodes while loading, so none can be deleted");
        }
        let starts = |c: &Record| usize::from(half(c, 20)) == node;
        if let Some(command) = self.commands.iter().find(|c| starts(c)) {
            let name = self.text(word(command, 0));
            return invalid(format!(
                "“{name}” starts here. Let it start somewhere else first"
            ));
        }
        for other in 0..self.nodes.len() {
            for t in 0..6 {
                for i in 0..self.nodes[other].inputs[t].len() {
                    loop {
                        let input = &self.nodes[other].inputs[t][i];
                        let sources = self.sources(t, input);
                        let part = sources.iter().position(|s| s.0 == node || other == node);
                        let Some(part) = part else { break };
                        self.disconnect(other, t, i, part)?;
                    }
                }
            }
        }
        let rank = self.rank(node);
        let actions = word(&self.actions, 0) as usize;
        let mut kept = Vec::new();
        for i in 0..actions {
            let entry = &self.actions[4 + i * 12..16 + i * 12];
            if word(entry, 0) as usize != node {
                kept.push(entry.to_vec());
            }
        }
        let tail = self.actions[4 + actions * 12..].to_vec();
        self.nodes.remove(node);
        let shift = |v: usize| if v > node { v - 1 } else { v };
        self.actions = (kept.len() as u32).to_le_bytes().to_vec();
        for mut entry in kept {
            let old = word(&entry, 0) as usize;
            set_word(&mut entry, 0, shift(old) as u32);
            self.actions.extend(entry);
        }
        self.actions.extend(tail);
        for command in &mut self.commands {
            for at in [20, 22] {
                let old = usize::from(half(command, at));
                if old != usize::from(u16::MAX) {
                    set_half(command, at, shift(old) as u16);
                }
            }
        }
        let count = self.nodes.len();
        for other in &mut self.nodes {
            for list in &mut other.links {
                list.retain(|l| word(l, 0) as usize != node);
                for link in list {
                    let old = word(link, 0) as usize;
                    if old <= count {
                        set_word(link, 0, shift(old) as u32);
                    }
                }
            }
            for (t, input) in other
                .inputs
                .iter_mut()
                .enumerate()
                .flat_map(|(t, l)| l.iter_mut().map(move |i| (t, i)))
            {
                let fix = |record: &mut Record, at: usize| {
                    let old = half(record, at);
                    if usize::from(old) <= count {
                        set_half(record, at, shift(old.into()) as u16);
                    }
                };
                match &mut input.many {
                    Some((_, list)) => list.iter_mut().for_each(|r| fix(r, 0)),
                    None => fix(&mut input.record, source_at(t)),
                }
            }
            if let Some(rank) = rank {
                other.before.1.retain(|b| *b != rank);
                for b in &mut other.before.1 {
                    *b -= u32::from(*b > rank);
                }
            }
        }
        // übergänge gehören der reihe nach zu den verbindungen
        let mut transitions = Vec::new();
        for link in self.nodes.iter_mut().flat_map(|n| &mut n.links[3]) {
            let old = word(link, 1) as usize;
            if let Some(transition) = self.transitions.get(old) {
                set_word(link, 1, transitions.len() as u32);
                transitions.push(transition.clone());
            }
        }
        self.transitions = transitions;
        self.grow(-1);
        Ok(())
    }

    fn graph(&self) -> Graph {
        let mut graph = Graph::default();
        for command in &self.commands {
            let node = usize::from(half(command, 20));
            let node = (node < self.nodes.len()).then_some(node);
            graph.starts.push((self.text(word(command, 0)), node));
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let kind = half(&node.head, 0);
            let mut shown = GraphNode {
                title: self.text(word(&node.head, 2)),
                kind: node_type(kind),
                ..GraphNode::default()
            };
            if shown.title.is_empty() {
                shown.title.clone_from(&shown.kind);
            }
            shown.case = match kind {
                1 => Some("Number"),
                4 => Some("Range, like 0..10"),
                5 => Some("Text"),
                6 => Some("Weight"),
                7 => Some("True or False"),
                0 | 2 | 3 | 500 => Some("Name"),
                _ => None,
            };
            for t in 0..6 {
                let port = |record: &Record| Port {
                    name: self.text(word(record, 0)),
                    kind: if t == 5 {
                        self.text(word(record, 1))
                    } else {
                        TYPES[t].into()
                    },
                };
                for value in &node.values[t] {
                    let name = self.text(word(value, 0));
                    let raw = word(value, 2);
                    let text = match t {
                        _ if word(value, 1) & USED != 0 => "from variable".into(),
                        0 => (raw as i32).to_string(),
                        1 => (raw != 0).to_string(),
                        2 => f32::from_bits(raw).to_string(),
                        3 => self.text(raw),
                        4 => [2, 3, 4]
                            .map(|k| f32::from_bits(word(value, k)).to_string())
                            .join(", "),
                        _ => continue,
                    };
                    shown.details.push(format!("{name}: {text}"));
                }
                for (k, input) in node.inputs[t].iter().enumerate() {
                    let number = shown.inputs.len();
                    shown.inputs.push(port(&input.record));
                    for (part, (from, output)) in self.sources(t, input).into_iter().enumerate() {
                        let before: usize =
                            self.nodes[from].outputs[..t].iter().map(Vec::len).sum();
                        graph.links.push(Link {
                            from,
                            to: Some(i),
                            name: shown.inputs[number].name.clone(),
                            data: Some((before + output, number)),
                            place: Place {
                                node: i,
                                group: 100 + t,
                                index: k,
                                part,
                            },
                        });
                    }
                }
                shown.outputs.extend(node.outputs[t].iter().map(port));
            }
            for group in [2, 3] {
                for (index, link) in node.links[group].iter().enumerate() {
                    let to = word(link, 0) as usize;
                    let name = if group == 2 {
                        self.text(word(link, 1))
                    } else {
                        "Transition".into()
                    };
                    graph.links.push(Link {
                        from: i,
                        to: (to < self.nodes.len()).then_some(to),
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
            graph.nodes.push(shown);
        }
        graph
    }
}

fn place_of(nodes: usize, i: usize) -> usize {
    nodes + i * NODE + 0x14
}

fn push_words(out: &mut Vec<u8>, words: &[usize]) {
    out.extend(words.iter().flat_map(|w| (*w as u32).to_le_bytes()));
}

pub fn graph(data: &[u8]) -> Result<Graph> {
    Ok(File::read(data)?.graph())
}

pub fn apply(data: &[u8], edit: &Edit) -> Result<Done> {
    let mut file = File::read(data)?;
    let mut node = None;
    let unknown = || Error::Invalid("This link does not exist".into());
    match edit {
        Edit::Copy(i) => node = Some(file.copy(*i)?),
        Edit::Paste(other, i) => node = Some(file.paste(&File::read(other)?, *i)?),
        Edit::Delete(i) => file.delete(*i)?,
        Edit::Target(place, to) if place.group < 10 => {
            let to = to.ok_or(Error::Invalid("Remove the link instead".into()))?;
            file.node(to)?;
            file.node(place.node)?;
            let links = &mut file.nodes[place.node].links[place.group];
            set_word(
                links.get_mut(place.index).ok_or_else(unknown)?,
                0,
                to as u32,
            );
        }
        Edit::Remove(place) if place.group == 2 => {
            file.node(place.node)?;
            let links = &mut file.nodes[place.node].links[2];
            if place.index >= links.len() {
                return Err(unknown());
            }
            links.remove(place.index);
        }
        Edit::Remove(place) if (100..106).contains(&place.group) => {
            file.disconnect(place.node, place.group - 100, place.index, place.part)?;
        }
        Edit::Add { node, case, to } => file.add_link(*node, case, *to)?,
        Edit::Connect(from, to) => file.connect(*from, *to)?,
        Edit::AddStart(name, to) => {
            file.node(*to)?;
            let mut record = vec![0; 24];
            let text = file.add_text(name)?;
            set_word(&mut record, 0, text);
            let count = file.commands.len() as u8 + 1;
            for (i, byte) in record[4..20].iter_mut().enumerate() {
                *byte = name
                    .bytes()
                    .fold(count ^ i as u8, |a, b| a.wrapping_mul(33) ^ b);
            }
            set_half(&mut record, 20, *to as u16);
            file.commands.push(record);
        }
        Edit::SetStart(i, to) => {
            file.node(*to)?;
            let command = file.commands.get_mut(*i).ok_or_else(unknown)?;
            set_half(command, 20, *to as u16);
        }
        Edit::RemoveStart(i) if *i < file.commands.len() => _ = file.commands.remove(*i),
        _ => return invalid("This does not work here"),
    }
    let data = file.write()?;
    File::read(&data)?;
    Ok(Done { data, node })
}
