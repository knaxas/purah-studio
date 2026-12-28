//! `Phive/StaticCompoundBody/*.bphsc`: welche Objekte der Karte die Physik hier kennt. Fehlt ein
//! Gegner in der Liste, zappelt er nur auf der Stelle.
use std::ops::Range;

use crate::{
    Result,
    bytes::Reader,
    havok::is_phive,
    invalid,
    text::{Doc, Kind, parse_int},
    tree::{Fields, Node},
};

/// Erst die Stellen der Abschnitte, dahinter ihre Größen
const PLACES: usize = 0x10;
const SIZES: usize = 0x190;
const SECTIONS: usize = 95;
/// Zahl der Objekte
const COUNT: usize = 0x4320;
const ENTRY: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub hash: u64,
    /// Muss gleich dem `SRTHash` auf der Karte sein.
    pub srt: u32,
}

struct Layout {
    count: usize,
    first: usize,
    /// Hier geht es hinter den drei Tabellen weiter.
    end: usize,
}

fn layout(data: &[u8]) -> Result<Layout> {
    let r = Reader::little(data);
    if !is_phive(data) || r.u8(10)? != 2 {
        return invalid("This is not a static collision file");
    }
    let count = r.offset(COUNT)?;
    let place = |i: usize| r.offset(PLACES + i * 4);
    let (first, table, index, end) = (place(0)?, place(1)?, place(2)?, place(3)?);
    let fits = table.checked_sub(first) == Some(count * ENTRY)
        && index.checked_sub(table) == Some(count * 16)
        && end.checked_sub(index) == Some((count * 4).next_multiple_of(16));
    if !fits || end > data.len() {
        return invalid("The object list of this collision file looks different than expected");
    }
    Ok(Layout { count, first, end })
}

pub(crate) fn is_scene(data: &[u8]) -> bool {
    layout(data).is_ok()
}

/// Der Boden der Kachel ist hinten als ganze Kollisionsdatei eingepackt.
pub(crate) fn ground(data: &[u8]) -> Option<Range<usize>> {
    layout(data).ok()?;
    let r = Reader::little(data);
    let mut last = None;
    for i in 0..SECTIONS {
        let (at, size) = (
            r.offset(PLACES + i * 4).ok()?,
            r.offset(SIZES + i * 4).ok()?,
        );
        if size > 0 {
            last = Some((i, at..at.checked_add(size)?));
        }
    }
    let (_, range) = last?;
    (range.end == data.len() && is_phive(&data[range.clone()])).then_some(range)
}

pub(crate) fn with_ground(data: &[u8], range: Range<usize>, new: &[u8]) -> Result<Vec<u8>> {
    let r = Reader::little(data);
    let mut out = data[..range.start].to_vec();
    out.extend(new);
    out.resize(out.len().next_multiple_of(16), 0);
    let size = (out.len() - range.start) as u32;
    for i in 0..SECTIONS {
        let at = SIZES + i * 4;
        if r.offset(PLACES + i * 4)? == range.start && r.u32(at)? != 0 {
            out[at..at + 4].copy_from_slice(&size.to_le_bytes());
        }
    }
    Ok(out)
}

/// Körper, der zum Objekt gehört, falls es einen hat
fn body(entry: &[u8]) -> Result<Option<u32>> {
    let body = Reader::little(entry).u32(0)?;
    Ok((body != u32::MAX).then_some(body))
}

pub(crate) fn objects(data: &[u8]) -> Result<Node> {
    let layout = layout(data)?;
    let mut out = Vec::new();
    for (i, link) in read(data)?.into_iter().enumerate() {
        let mut one = Fields::default();
        one.add("Hash", Node::fixed(format!("{:#x}", link.hash)));
        one.add("SRTHash", Node::fixed(link.srt));
        if let Some(body) = body(&data[layout.first + i * ENTRY..])? {
            one.add("Body", Node::fixed(body));
        }
        out.push(one.done());
    }
    Ok(Node::List(out))
}

/// Schreibt die Liste aus dem Text zurück. Bei neuen Objekten reichen `Hash` und `SRTHash`.
pub(crate) fn with_objects(data: &[u8], doc: Option<&Doc>) -> Result<Vec<u8>> {
    let layout = layout(data)?;
    let old: Vec<&[u8]> = data[layout.first..layout.first + layout.count * ENTRY]
        .chunks(ENTRY)
        .collect();
    let mut entries = Vec::new();
    let mut known = std::collections::HashSet::new();
    let list = match doc.map(|doc| &doc.kind) {
        None => &[][..],
        Some(Kind::List(list)) => list,
        Some(_) => return invalid("Objects must be a list"),
    };
    for one in list {
        let Kind::Map(items) = &one.kind else {
            return one.error("An object needs Hash and SRTHash");
        };
        let (Some(hash), Some(srt)) = (one.get("Hash"), one.get("SRTHash")) else {
            return one.error("An object needs Hash and SRTHash");
        };
        let place = hash;
        let hash: u64 = parse_int(hash)?;
        if hash == 0 || !known.insert(hash) {
            return place.error("This object is already in the list");
        }
        let mut entry = match old.iter().find(|e| e[8..16] == hash.to_le_bytes()) {
            Some(entry) => entry.to_vec(),
            None => {
                let mut entry = vec![0xff; 8];
                entry.extend(hash.to_le_bytes());
                entry.resize(ENTRY, 0);
                entry
            }
        };
        let own = one.get("Body").map(parse_int::<u32>).transpose()?;
        if own != body(&entry)? || items.len() != 2 + usize::from(own.is_some()) {
            return one.error("Only Hash and SRTHash can change, Body belongs to the object");
        }
        entry[16..20].copy_from_slice(&parse_int::<u32>(srt)?.to_le_bytes());
        entries.extend(entry);
    }
    write(data, &layout, &entries)
}

pub fn read(data: &[u8]) -> Result<Vec<Link>> {
    let layout = layout(data)?;
    let r = Reader::little(data);
    let links = (0..layout.count).map(|i| {
        let at = layout.first + i * ENTRY;
        Ok(Link {
            hash: r.u64(at + 8)?,
            srt: r.u32(at + 16)?,
        })
    });
    links.collect()
}

/// Trägt Objekte mit ihrem `SRTHash` ein. `None` heißt, dass schon alles stimmt.
pub fn add(data: &[u8], new: &[(u64, u32)]) -> Result<Option<Vec<u8>>> {
    let layout = layout(data)?;
    let mut entries = data[layout.first..layout.first + layout.count * ENTRY].to_vec();
    let mut known: std::collections::HashMap<u64, usize> = read(data)?
        .iter()
        .enumerate()
        .map(|(i, link)| (link.hash, i))
        .collect();
    let before = entries.clone();
    for (hash, srt) in new.iter().filter(|n| n.0 != 0) {
        let next = known.len();
        let at = *known.entry(*hash).or_insert(next) * ENTRY;
        if at == entries.len() {
            entries.extend([0xff; 8]);
            entries.extend(hash.to_le_bytes());
            entries.extend([0; 16]);
        }
        entries[at + 16..at + 20].copy_from_slice(&srt.to_le_bytes());
    }
    if entries == before {
        return Ok(None);
    }
    write(data, &layout, &entries).map(Some)
}

/// Zum schnellen Finden: erst die Hashes, dann die Nummern dazu
pub(crate) fn tables(entries: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let slots = entries.len() / ENTRY * 2;
    let mut table = vec![(0u64, 0u16); slots];
    let (entries_list, _) = entries.as_chunks::<ENTRY>();
    for (i, entry) in entries_list.iter().enumerate() {
        let hash = Reader::little(entry).u64(8)?;
        let mut at = (hash % slots as u64) as usize;
        while table[at].0 != 0 {
            at = (at + 1) % slots;
        }
        table[at] = (hash, i as u16);
    }
    let hashes = table.iter().flat_map(|t| t.0.to_le_bytes()).collect();
    let mut numbers: Vec<u8> = table.iter().flat_map(|t| t.1.to_le_bytes()).collect();
    numbers.resize(numbers.len().next_multiple_of(16), 0);
    Ok((hashes, numbers))
}

fn write(data: &[u8], layout: &Layout, entries: &[u8]) -> Result<Vec<u8>> {
    let count = entries.len() / ENTRY;
    if count > usize::from(u16::MAX) {
        return invalid("There are too many objects in this part of the map");
    }
    let (table, index) = tables(entries)?;
    let mut out = data[..layout.first].to_vec();
    out.extend(entries);
    let second = out.len();
    out.extend(table);
    let third = out.len();
    out.extend(index);
    let end = out.len();
    out.extend(&data[layout.end..]);

    let mut put = |at: usize, value: usize| {
        out[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
    };
    let r = Reader::little(data);
    for i in 3..SECTIONS {
        let old = r.offset(PLACES + i * 4)?;
        if old != 0 {
            put(PLACES + i * 4, old - layout.end + end);
        }
    }
    put(PLACES + 4, second);
    put(PLACES + 8, third);
    let sizes = [second - layout.first, third - second, end - third];
    for (i, size) in sizes.into_iter().enumerate() {
        put(SIZES + i * 4, size);
    }
    put(COUNT, count);
    Ok(out)
}

/// Einfach nochmal schreiben, ohne was zu ändern. Da muss genau die gleiche Datei rauskommen.
#[doc(hidden)]
pub fn same_again(data: &[u8]) -> Result<Vec<u8>> {
    let layout = layout(data)?;
    write(
        data,
        &layout,
        &data[layout.first..layout.first + layout.count * ENTRY],
    )
}
