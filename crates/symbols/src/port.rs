//! Sucht Offsets in anderen Spielversionen wieder, abgeschaut von port_offsets.py.
use std::collections::BTreeMap;

use crate::{Function, Nso};

const MIN_MATCH: usize = 12;
const MAX_WINDOW: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Function,
    Inline,
    Data,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Safe,
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    pub offset: u32,
    pub confidence: Confidence,
}

pub struct Porter<'a> {
    pub from: &'a Nso,
    pub to: &'a Nso,
    /// Funktionen von der alten Version, nach Offset sortiert
    pub functions: &'a [Function],
}

fn is_adrp(w: u32) -> bool {
    w & 0x9f00_0000 == 0x9000_0000
}

fn is_add(w: u32) -> bool {
    w & 0xff80_0000 == 0x9100_0000
}

fn is_load_store(w: u32) -> bool {
    w & 0x3b00_0000 == 0x3900_0000
}

fn masks(words: &[u32], loose: bool) -> Vec<u32> {
    let mut pages = [0u8; 32];
    words
        .iter()
        .map(|w| {
            let base = pages[(w >> 5 & 0x1f) as usize] > 0;
            let mask = if w & 0x1f00_0000 == 0x1000_0000 {
                0x9f00_001f
            } else if w & 0x7c00_0000 == 0x1400_0000 {
                0xfc00_0000
            } else if w & 0xff00_0010 == 0x5400_0000
                || w & 0x7e00_0000 == 0x3400_0000
                || w & 0x3b00_0000 == 0x1800_0000
            {
                0xff00_001f
            } else if w & 0x7e00_0000 == 0x3600_0000 {
                0xfff8_001f
            } else if (is_add(*w) || is_load_store(*w)) && (base || loose)
                || loose && w & 0x1f80_0000 == 0x1100_0000
            {
                !(0xfff << 10)
            } else {
                u32::MAX
            };
            for left in &mut pages {
                *left = left.saturating_sub(1);
            }
            if is_adrp(*w) {
                pages[(w & 0x1f) as usize] = 8;
            }
            mask
        })
        .collect()
}

/// Der einzige Treffer und wie viele Befehle ab da gleich sind
fn find(text: &[u32], words: &[u32], masks: &[u32]) -> Option<(usize, usize)> {
    let same = |at: usize, n: usize| {
        text.get(at + n)
            .is_some_and(|t| t & masks[n] == words[n] & masks[n])
    };
    let mut hits: Vec<usize> = (0..text.len()).filter(|i| same(*i, 0)).collect();
    let mut n = 1;
    while n < words.len() && hits.len() > 1 {
        hits.retain(|i| same(*i, n));
        n += 1;
    }
    let [hit] = hits[..] else { return None };
    while n < words.len() && same(hit, n) {
        n += 1;
    }
    Some((hit, n))
}

fn call_target(w: u32, at: u32) -> Option<u32> {
    if w & 0xfc00_0000 != 0x9400_0000 {
        return None;
    }
    let distance = ((w & 0x03ff_ffff) << 6) as i32 >> 4;
    Some(at.wrapping_add(distance as u32))
}

fn target(nso: &Nso, adrp: u32, pair: u32) -> Option<u32> {
    let (a, b) = (nso.instruction(adrp)?, nso.instruction(pair)?);
    if !is_adrp(a) || (b >> 5 & 0x1f) != (a & 0x1f) {
        return None;
    }
    let raw = (a >> 5 & 0x7_ffff) << 2 | (a >> 29 & 3);
    let pages = (raw << 11) as i32 >> 11;
    let page = (adrp & !0xfff).wrapping_add((pages as u32) << 12);
    let low = b >> 10 & 0xfff;
    if is_add(b) {
        return Some(page.wrapping_add(low));
    }
    if is_load_store(b) {
        let wide = b & 0x0480_0000 == 0x0480_0000;
        let scale = if wide { 4 } else { b >> 30 & 3 };
        return Some(page.wrapping_add(low << scale));
    }
    None
}

impl Porter<'_> {
    pub fn port(&self, kind: Kind, offset: u32) -> Option<Port> {
        match kind {
            Kind::Function => self
                .window(offset, offset)
                .filter(|p| p.confidence == Confidence::Safe)
                .or_else(|| self.callers(offset))
                .or_else(|| self.window(offset, offset)),
            Kind::Inline => {
                let function = self.function(offset);
                let before = [64 * 4, 16 * 4, 0].map(|n| offset.saturating_sub(n));
                function
                    .into_iter()
                    .chain(before)
                    .find_map(|start| self.window(start, offset))
            }
            Kind::Data => self.data(offset),
        }
    }

    /// Rät, was es ist: alles außerhalb vom Code sind Daten, der Rest Funktionen.
    pub fn kind_of(&self, offset: u32) -> Kind {
        if self.from.instruction(offset).is_none() {
            Kind::Data
        } else if self.functions.is_empty() || self.function(offset) == Some(offset) {
            Kind::Function
        } else {
            Kind::Inline
        }
    }

    fn function(&self, offset: u32) -> Option<u32> {
        let after = self.functions.partition_point(|f| f.offset <= offset);
        let f = self.functions.get(after.checked_sub(1)?)?;
        (offset < f.offset + f.size.max(4)).then_some(f.offset)
    }

    fn window(&self, start: u32, anchor: u32) -> Option<Port> {
        let first = (start.checked_sub(self.from.text_start)? / 4) as usize;
        let need = ((anchor - start) / 4) as usize + 1;
        let end = (first + MAX_WINDOW.max(need + 8)).min(self.from.text.len());
        let words = self.from.text.get(first..end).filter(|w| !w.is_empty())?;
        [(false, Confidence::Safe), (true, Confidence::Unsure)]
            .into_iter()
            .find_map(|(loose, confidence)| {
                let (hit, n) = find(&self.to.text, words, &masks(words, loose))?;
                (n >= MIN_MATCH.max(need)).then(|| Port {
                    offset: self.to.text_start + hit as u32 * 4 + (anchor - start),
                    confidence,
                })
            })
    }

    /// Wurde an der Funktion selbst was geändert, verraten alle, die sie aufrufen, wo sie jetzt ist.
    fn callers(&self, offset: u32) -> Option<Port> {
        let calls = self.from.text.iter().enumerate().filter_map(|(i, w)| {
            let at = self.from.text_start + i as u32 * 4;
            (call_target(*w, at) == Some(offset)).then_some(at)
        });
        let mut votes: BTreeMap<u32, usize> = BTreeMap::new();
        for call in calls.take(24) {
            let port = self.port(Kind::Inline, call);
            let port = port.filter(|p| p.confidence == Confidence::Safe);
            if let Some(port) = port
                && let Some(target) = self
                    .to
                    .instruction(port.offset)
                    .and_then(|w| call_target(w, port.offset))
            {
                *votes.entry(target).or_default() += 1;
            }
        }
        let (target, count) = votes.iter().max_by_key(|(_, n)| **n)?;
        Some(Port {
            offset: *target,
            confidence: if votes.len() == 1 && *count >= 2 {
                Confidence::Safe
            } else {
                Confidence::Unsure
            },
        })
    }

    fn data(&self, offset: u32) -> Option<Port> {
        let mut votes: BTreeMap<u32, (usize, Confidence)> = BTreeMap::new();
        for (adrp, pair) in self.uses(offset).into_iter().take(12) {
            let start = match self.function(adrp) {
                Some(f) if adrp - f <= 200 * 4 => f,
                _ => adrp.saturating_sub(32 * 4),
            };
            let Some(port) = self.window(start, adrp) else {
                continue;
            };
            if let Some(value) = target(self.to, port.offset, port.offset + (pair - adrp)) {
                let vote = votes.entry(value).or_insert((0, port.confidence));
                vote.0 += 1;
                vote.1 = vote.1.min(port.confidence);
            }
        }
        let (value, (_, confidence)) = votes.iter().max_by_key(|(_, (n, _))| *n)?;
        Some(Port {
            offset: *value,
            // sind sich die stellen uneinig, muss ein mensch draufschauen
            confidence: if votes.len() > 1 {
                Confidence::Unsure
            } else {
                *confidence
            },
        })
    }

    fn uses(&self, offset: u32) -> Vec<(u32, u32)> {
        let text = &self.from.text;
        let mut out = Vec::new();
        for (i, w) in text.iter().enumerate().filter(|(_, w)| is_adrp(**w)) {
            let register = w & 0x1f;
            let pair = (i + 1..(i + 9).min(text.len())).find(|j| {
                let n = text[*j];
                (is_add(n) || is_load_store(n)) && n >> 5 & 0x1f == register
            });
            if let Some(j) = pair {
                let at = |i: usize| self.from.text_start + i as u32 * 4;
                if target(self.from, at(i), at(j)) == Some(offset) {
                    out.push((at(i), at(j)));
                }
            }
        }
        out
    }
}
