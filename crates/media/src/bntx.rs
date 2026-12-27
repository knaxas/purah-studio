//! Setzt Bildarchive (BNTX) neu zusammen, damit Bilder dazukommen oder verschwinden können.
use std::collections::BTreeMap;

use crate::{Error, Result, fail, set_u16, set_u32, slice, u16_at, u32_at, u64_at};

const NAME: usize = 0x60;
const TABLE: usize = 0x198;

fn damaged() -> Error {
    Error("The file is damaged".into())
}

/// Der Name an einer Stelle im Textblock, davor steht seine Länge.
fn name_at(data: &[u8], at: usize) -> Result<Vec<u8>> {
    let len = u16_at(data, at)?.into();
    Ok(slice(data, at + 2, len)?.to_vec())
}

fn bit(name: &[u8], at: u32) -> bool {
    let byte = name.len().checked_sub(1 + at as usize / 8);
    byte.is_some_and(|b| name[b] >> (at % 8) & 1 == 1)
}

fn first_difference(a: &[u8], b: &[u8]) -> Option<u32> {
    let bits = a.len().max(b.len()) as u32 * 8;
    (0..bits).find(|i| bit(a, *i) != bit(b, *i))
}

/// Suchbaum über alle Namen, je Knoten Bit und die beiden Nachfolger. Knoten 0 ist die Wurzel.
fn tree(names: &[Vec<u8>]) -> Result<Vec<(u32, [u16; 2])>> {
    let mut nodes = vec![(u32::MAX, [0u16; 2])];
    let key = |i: u16| match i {
        0 => &[][..],
        i => &names[usize::from(i) - 1],
    };
    for (i, name) in names.iter().enumerate() {
        // geht runter, bis es wieder nach oben zeigt oder das bit zu groß wird
        let walk = |nodes: &[(u32, [u16; 2])], until: u32| {
            let (mut parent, mut side) = (0u16, 0);
            loop {
                let (above, next) = nodes[usize::from(parent)];
                let child = next[side];
                let below = nodes[usize::from(child)].0;
                let up = child == 0 || parent != 0 && below <= above;
                if up || below >= until {
                    return (parent, side, child);
                }
                parent = child;
                side = usize::from(bit(name, below));
            }
        };
        let (_, _, near) = walk(&nodes, u32::MAX);
        let Some(at) = first_difference(name, key(near)) else {
            let name = String::from_utf8_lossy(name);
            return fail(format!("There already is a picture called “{name}”"));
        };
        let (parent, side, child) = walk(&nodes, at);
        let own = i as u16 + 1;
        let mut next = [own; 2];
        next[usize::from(!bit(name, at))] = child;
        nodes.push((at, next));
        nodes[usize::from(parent)].1[side] = own;
    }
    Ok(nodes)
}

/// Neues Archiv aus den Bildern `wanted`, jeweils alter Platz und Name.
pub(crate) fn arrange(old: &[u8], wanted: &[(usize, String)]) -> Result<Vec<u8>> {
    let unknown = || Error("This texture file has an unknown layout".into());
    let count = u32_at(old, 0x24)? as usize;
    let area = u64_at(old, 0x30)?;
    let names = usize::from(u16_at(old, 0x16)?);
    let fits = u64_at(old, 0x28)? == TABLE
        && u64_at(old, 0x40)? == 0x58
        && slice(old, area, 4)? == b"BRTD"
        && slice(old, names, 4)? == b"_STR";
    if !fits {
        return Err(unknown());
    }
    if wanted.is_empty() || wanted.len() > 4000 {
        return fail("The file needs 1 to 4000 pictures");
    }
    for (_, name) in wanted {
        if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
            return fail("The name of a picture needs 1 to 200 characters");
        }
    }
    let info = |i: usize| match i < count {
        true => u64_at(old, TABLE + i * 8),
        false => fail("This texture does not exist"),
    };

    let mut out = old[..TABLE].to_vec();
    set_u32(&mut out, 0x24, wanted.len() as u32);
    out.resize(TABLE + wanted.len() * 8, 0);

    // texte in alter reihenfolge, neue ans ende
    let mut order: BTreeMap<(usize, usize), Vec<u8>> = BTreeMap::new();
    let title = (u32_at(old, 0x10)? as usize).checked_sub(2);
    let title = title.ok_or_else(damaged)?;
    order.insert((title, 0), name_at(old, title)?);
    let mut spots = Vec::new();
    for (i, (source, name)) in wanted.iter().enumerate() {
        let at = u64_at(old, info(*source)? + NAME)?;
        let known = name_at(old, at)? == name.as_bytes() && !order.contains_key(&(at, 0));
        let spot = if known { (at, 0) } else { (usize::MAX, i) };
        order.insert(spot, name.clone().into_bytes());
        spots.push(spot);
    }
    let start = out.len();
    if start > 0xffff {
        return Err(unknown());
    }
    set_u16(&mut out, 0x16, start as u16);
    out.extend(b"_STR");
    out.extend([0; 12]);
    out.extend((order.len() as u32).to_le_bytes());
    let empty = out.len();
    out.extend([0; 4]);
    let mut places = BTreeMap::new();
    for (spot, name) in &order {
        places.insert(*spot, out.len());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(name);
        out.push(0);
        out.resize(out.len().next_multiple_of(2), 0);
    }
    out.resize(out.len().next_multiple_of(8), 0);
    set_u32(&mut out, 0x10, places[&(title, 0)] as u32 + 2);

    let mut links = vec![0x28, 0x38, 0x40];
    let keys: Vec<Vec<u8>> = wanted.iter().map(|w| w.1.clone().into_bytes()).collect();
    let dictionary = out.len();
    set_u32(&mut out, 0x38, dictionary as u32);
    out.extend(b"_DIC");
    out.extend((wanted.len() as u32).to_le_bytes());
    for (i, (at, next)) in tree(&keys)?.into_iter().enumerate() {
        out.extend(at.to_le_bytes());
        out.extend(next[0].to_le_bytes());
        out.extend(next[1].to_le_bytes());
        links.push(out.len());
        let name = if i == 0 { empty } else { places[&spots[i - 1]] };
        out.extend((name as u64).to_le_bytes());
    }

    let size = (out.len() - start) as u32;
    set_u32(&mut out, start + 4, size);
    set_u32(&mut out, start + 8, size);
    let mut stored = Vec::new();
    let mut last = 0;
    for (i, (source, _)) in wanted.iter().enumerate() {
        let from = info(*source)?;
        // hinten hängen die adressen der stufen, beim letzten bild danach noch leerer platz
        let levels = u64_at(old, from + 0x70)?.checked_sub(from);
        let mips = usize::from(u16_at(old, from + 0x16)?);
        let size = levels.ok_or_else(damaged)? + mips * 8;
        let block = slice(old, from, size)?;
        let at = out.len();
        last = at;
        set_u32(&mut out, TABLE + i * 8, at as u32);
        links.push(TABLE + i * 8);
        out.extend(block);
        if size < 0xa0 || u64_at(block, 0x78)? != 0 || u64_at(block, 0x68)? != 0x20 {
            return Err(unknown());
        }
        set_u32(&mut out, at + 4, size as u32);
        set_u32(&mut out, at + 8, size as u32);
        set_u32(&mut out, at + NAME, places[&spots[i]] as u32);
        links.extend([at + NAME, at + 0x68]);
        for field in [0x70, 0x80, 0x88] {
            let inside = u64_at(block, field)?.checked_sub(from);
            let inside = inside.filter(|p| *p < size).ok_or_else(unknown)?;
            set_u32(&mut out, at + field, (at + inside) as u32);
            links.push(at + field);
        }
        stored.push((at, from, mips));
    }
    let described = out.len();

    let begin = (out.len() + 16).next_multiple_of(0x1000) - 16;
    out.resize(begin, 0);
    set_u32(&mut out, last + 4, (begin - last) as u32);
    set_u32(&mut out, last + 8, (begin - last) as u32);
    set_u32(&mut out, 0x30, begin as u32);
    let mut far = vec![0x30];
    out.extend(slice(old, area, 16)?);
    for (at, from, mips) in stored {
        let (new, was) = (u64_at(&out, at + 0x70)?, u64_at(old, from + 0x70)?);
        let first = u64_at(old, was)?;
        let align = (u32_at(old, from + 0x54)? as usize).clamp(1, 1 << 16);
        out.resize(out.len().next_multiple_of(align), 0);
        let place = out.len();
        out.extend(slice(old, first, u32_at(old, from + 0x50)? as usize)?);
        for mip in 0..mips {
            let inside = u64_at(old, was + mip * 8)?.checked_sub(first);
            let to = place + inside.ok_or_else(damaged)?;
            set_u32(&mut out, new + mip * 8, to as u32);
            far.push(new + mip * 8);
        }
    }
    // die konsole muss wissen, wo überall adressen stehen
    let table = out.len().next_multiple_of(0x1000);
    out.resize(table, 0);
    set_u32(&mut out, 0x18, table as u32);
    let size = (table - begin) as u32;
    set_u32(&mut out, begin + 8, size);

    let (near, far) = (runs(links), runs(far));
    out.extend(b"_RLT");
    for v in [table, 2, 0] {
        out.extend((v as u32).to_le_bytes());
    }
    let (a, b) = (near.len(), far.len());
    for (from, size, first, count) in [(0, described, 0, a), (begin, size as usize, a, b)] {
        out.extend([0; 8]);
        for v in [from, size, first, count] {
            out.extend((v as u32).to_le_bytes());
        }
    }
    for (at, count) in near.into_iter().chain(far) {
        out.extend((at as u32).to_le_bytes());
        out.extend([1, 0, count, 0]);
    }
    let total = out.len() as u32;
    set_u32(&mut out, 0x1c, total);
    Ok(out)
}

/// Fasst Adressen zusammen, die direkt hintereinander stehen.
fn runs(mut all: Vec<usize>) -> Vec<(usize, u8)> {
    all.sort_unstable();
    let mut out: Vec<(usize, u8)> = Vec::new();
    for at in all {
        match out.last_mut() {
            Some((from, count)) if *from + usize::from(*count) * 8 == at && *count < 255 => {
                *count += 1;
            }
            _ => out.push((at, 1)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jeder Name muss über den Baum zu finden sein.
    #[test]
    fn every_name_is_found() {
        let names: Vec<Vec<u8>> = (0..300)
            .map(|i| format!("Icon{}_{:02}^s", i * 7919 % 1000, i % 10).into_bytes())
            .collect();
        let nodes = tree(&names).unwrap();
        for (i, name) in names.iter().enumerate() {
            let (mut above, mut at) = (0usize, usize::from(nodes[0].1[0]));
            while above == 0 || nodes[at].0 > nodes[above].0 {
                above = at;
                at = nodes[at].1[usize::from(bit(name, nodes[at].0))].into();
            }
            assert_eq!(at, i + 1);
        }
        let twice = [names[0].clone(), names[0].clone()];
        assert!(tree(&twice).is_err());
    }
}
