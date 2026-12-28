//! `.vsts` aus `VolumeStats`: die Welt als grobes Würfelgitter. Jeder Block ist ein Baum, bei dem
//! jeder Knoten bis zu acht Kinder hat. Zu jedem Würfel gehören 10 Bit, die unteren sechs sind die
//! Seiten, an denen eine Fläche ist. Was der Rest heißt, weiß keiner so genau.
use crate::{Result, bytes::Reader, invalid, tree::Node, world::map};

const HEAD: usize = 8;
const INFO: usize = 72;
const CUBE: usize = 10;
const GROUP: usize = 6;
const DETAIL: usize = 20;

struct Block {
    /// Knoten pro Stufe
    levels: Vec<usize>,
    cubes: usize,
    places: usize,
    walls: usize,
    details: (usize, usize),
}

/// Die Bits sind auf ganze vier Bytes aufgefüllt.
fn padded(count: usize, bits: usize) -> usize {
    (count * bits).div_ceil(32) * 4
}

fn block(r: Reader<'_>, at: &mut usize, wide: bool) -> Result<Block> {
    let end = *at + 4 + r.offset(*at)?;
    *at += 4;
    let mut levels = Vec::new();
    // nach ein paar würfeln bleibt manchmal ein platz frei, deshalb zählt beides einzeln
    let (mut cubes, mut places) = (0, 0);
    while *at < end {
        let count = r.offset(*at)?;
        if levels.last().is_some() && count != places {
            return invalid("The tree of this volume is damaged");
        }
        let nodes = r.slice(*at + 4, count.saturating_mul(4))?;
        (cubes, places) = (0, 0);
        for node in nodes.as_chunks::<4>().0 {
            let node = u32::from_le_bytes(*node);
            let (first, children) = ((node >> 8) as usize, (node & 0xff).count_ones() as usize);
            if first < places {
                return invalid("The tree of this volume is damaged");
            }
            cubes += children;
            places = first + children;
        }
        levels.push(count);
        *at += 4 + count * 4;
    }
    let mut part = |expected: usize| -> Result<usize> {
        let start = *at + 4;
        let size = r.offset(*at)?;
        // manchmal ist hinten noch platz übrig
        if size < expected {
            return invalid("The size of this volume is wrong");
        }
        r.slice(start, size)?;
        *at = start + size;
        Ok(start)
    };
    let walls = part(padded(places, CUBE))?;
    let mut details = (0, 0);
    if wide {
        part(padded(levels.last().copied().unwrap_or(0), GROUP))?;
        let count = r.offset(*at)?;
        r.slice(*at + 4, count.saturating_mul(DETAIL))?;
        details = (*at + 4, count);
        *at += 4 + count * DETAIL;
    }
    if *at < end {
        return invalid("The tree of this volume is damaged");
    }
    Ok(Block {
        levels,
        cubes,
        places,
        walls,
        details,
    })
}

fn blocks(r: Reader<'_>, len: usize) -> Result<Vec<Block>> {
    // die oberwelt hat zwei listen mehr als alles andere
    let wide = match r.u32(4)? {
        0x0a00_0080 => true,
        0x0a00_010c => false,
        _ => return invalid("This kind of volume is unknown"),
    };
    let mut at = HEAD;
    let mut out = Vec::new();
    while at < len {
        out.push(block(r, &mut at, wide)?);
    }
    Ok(out)
}

pub(crate) fn detect(data: &[u8]) -> bool {
    data.starts_with(b"VSTS")
        && (data.len() == INFO || blocks(Reader::little(data), data.len()).is_ok())
}

pub(crate) fn read(r: Reader<'_>, len: usize) -> Result<Node> {
    if len == INFO {
        let list = |at: usize| {
            let all = (0..3).map(|i| Ok(Node::s32(at + i * 4, r.u32(at + i * 4)?)));
            Ok(Node::List(all.collect::<Result<_>>()?))
        };
        return Ok(map(vec![
            ("Size", list(8)?),
            ("Start", list(24)?),
            ("Files", list(40)?),
            ("Values", list(56)?),
            ("Block", Node::u32(68, r.u32(68)?)),
        ]));
    }
    let mut out = Vec::new();
    for (number, block) in blocks(r, len)?.into_iter().enumerate() {
        if block.cubes == 0 {
            continue;
        }
        let bits = r.slice(block.walls, padded(block.places, CUBE))?;
        let mut sides = [0usize; 6];
        for cube in 0..block.places {
            for (side, count) in sides.iter_mut().enumerate() {
                let bit = cube * CUBE + side;
                *count += usize::from(bits[bit / 8] >> (bit % 8) & 1);
            }
        }
        let numbers = |all: &[usize]| Node::List(all.iter().map(Node::fixed).collect());
        let mut one = vec![
            ("Block", Node::fixed(number)),
            ("Levels", numbers(&block.levels)),
            ("Cubes", Node::fixed(block.cubes)),
            ("Sides", numbers(&sides)),
        ];
        let (start, count) = block.details;
        if count > 0 {
            let cell = |i: usize| {
                let at = start + i * DETAIL;
                Ok(Node::hex(at, r.slice(at, DETAIL)?))
            };
            let cells = (0..count).map(cell).collect::<Result<_>>()?;
            one.push(("Cells", Node::List(cells)));
        }
        out.push(map(one));
    }
    Ok(map(vec![("Blocks", Node::List(out))]))
}
