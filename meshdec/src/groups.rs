use crate::bits::{Bits, Frame};
use crate::tables::Streams;
use crate::zstd::Zstd;

const SIZES: [(u32, u32); 26] = [
    (1, 0),
    (1, 2),
    (1, 4),
    (1, 6),
    (2, 8),
    (2, 0xc),
    (3, 0x10),
    (3, 0x18),
    (4, 0x20),
    (5, 0x30),
    (6, 0x50),
    (7, 0x90),
    (8, 0x110),
    (9, 0x210),
    (10, 0x410),
    (11, 0x810),
    (12, 0x1010),
    (13, 0x2010),
    (14, 0x4010),
    (15, 0x8010),
    (16, 0x10010),
    (18, 0x20010),
    (20, 0x60010),
    (24, 0x160010),
    (28, 0x1160010),
    (0, 0x11160010),
];

fn size(bits: &mut Bits, code: u16) -> u32 {
    match code {
        0..16 => code.into(),
        _ => {
            let (width, base) = SIZES[usize::from(code) - 16];
            base + bits.read(width) + 16
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub plain: usize,
    pub copies: usize,
    pub back: usize,
}

#[derive(Default)]
struct Codes {
    plain: std::vec::IntoIter<u16>,
    copies: std::vec::IntoIter<u16>,
    backs: std::vec::IntoIter<u16>,
    bits: Bits,
}

fn bit_stream(values: Vec<u16>) -> Bits {
    let data: Vec<u8> = values.into_iter().map(|value| value as u8).collect();
    Bits::new(data.into(), 0, true)
}

#[derive(Default)]
pub struct Groups {
    mask: u32,
    separate: bool,
    left: usize,
    codes: Codes,
}

impl Groups {
    pub fn start(
        &mut self,
        frame: &mut Frame,
        streams: &mut Streams,
        zstd: &mut Zstd,
        attributes: usize,
    ) {
        self.mask = frame.bits[0].read(attributes as u32);
        self.separate = self.mask == 0 || frame.bits[0].read(1) == 1;
        if self.separate {
            return;
        }
        let used = self.mask.count_ones();
        self.left = frame.number() as usize;
        let bits = frame.number() as usize;
        let without = frame.bits[0].read(32 - used.leading_zeros()) as usize;
        self.codes = Codes::read(
            frame,
            streams,
            zstd,
            [
                self.left,
                self.left - used as usize,
                self.left - without,
                bits,
            ],
        );
    }

    pub fn next(
        &mut self,
        frame: &mut Frame,
        streams: &mut Streams,
        zstd: &mut Zstd,
        flags: u32,
        vertices: usize,
    ) -> (Vec<Group>, usize) {
        let old = self.mask;
        self.mask >>= 1;
        if old & 1 == 0 {
            let group = Group {
                plain: vertices,
                copies: 0,
                back: 0,
            };
            return (vec![group], vertices);
        }
        if self.separate {
            let count = frame.number() as usize;
            let bits = frame.number() as usize;
            let without = frame.bits[0].read(1) as usize;
            let sizes = [count, count - 1, count - without, bits];
            Codes::read(frame, streams, zstd, sizes).groups(count, flags, vertices)
        } else {
            let count = if old < 2 {
                self.left
            } else {
                frame.number() as usize
            };
            self.left -= count;
            self.codes.groups(count, flags, vertices)
        }
    }
}

impl Codes {
    fn read(frame: &mut Frame, streams: &mut Streams, zstd: &mut Zstd, sizes: [usize; 4]) -> Self {
        let plain = streams.values(frame, zstd, false, 1, sizes[0]).into_iter();
        let copies = streams.values(frame, zstd, false, 1, sizes[1]).into_iter();
        let backs = streams.values(frame, zstd, true, 1, sizes[2]).into_iter();
        let bits = bit_stream(streams.values(frame, zstd, false, 1, sizes[3]));
        Self {
            plain,
            copies,
            backs,
            bits,
        }
    }

    fn groups(&mut self, count: usize, flags: u32, vertices: usize) -> (Vec<Group>, usize) {
        let stride = (flags >> 24) as usize;
        let scale = flags >> 3 & 3;
        let least = match (((flags >> 8 & 0xff) + 7) >> 3) * (flags & 7) {
            0..3 => 3,
            3..6 => 2,
            _ => 1,
        };
        let mut groups: Vec<Group> = Vec::with_capacity(count);
        let (mut base, mut skipped) = (-1isize, 0isize);
        let (mut total, mut plain_total) = (0, 0);
        for i in 0..count {
            let last = i + 1 == count;
            let code = self.plain.next().unwrap();
            let plain = size(&mut self.bits, code) as usize;
            let copies = if last {
                vertices - total - plain
            } else {
                let code = self.copies.next().unwrap();
                (size(&mut self.bits, code) + least) as usize
            };
            let mut back = 0;
            if copies > 0 {
                let code = u32::from(self.backs.next().unwrap());
                if code > 2 {
                    let width = (code - 3) & 31;
                    let value = self.bits.read(width) as usize + (1 << width) - 1;
                    back = (((code - 3) >> 5) << scale) as usize + value * stride;
                    base += skipped + 1;
                    skipped = 0;
                } else {
                    let index = code as isize + isize::from(plain == 0);
                    back = usize::try_from(base - index)
                        .ok()
                        .and_then(|at| groups.get(at))
                        .map_or(0, |group| group.back);
                    if index != 0 {
                        base += skipped + 1;
                        skipped = 0;
                    } else {
                        skipped += 1;
                    }
                }
            }
            total += plain + copies;
            plain_total += plain;
            groups.push(Group {
                plain,
                copies,
                back,
            });
        }
        (groups, plain_total)
    }
}

pub struct Repeats {
    slots: Vec<u32>,
    last: u32,
    known: u32,
}

impl Repeats {
    pub fn new(vertices: u32) -> Self {
        let bits = (32 - (vertices - 1).leading_zeros()).min(16);
        Self {
            slots: vec![0; 1 << bits],
            last: 0,
            known: 0,
        }
    }

    pub fn table(
        &mut self,
        frame: &mut Frame,
        streams: &mut Streams,
        zstd: &mut Zstd,
        first: u32,
        count: usize,
    ) -> Vec<u32> {
        let mut table = vec![0u32; count];
        let used = frame.number() as usize;
        if used == 0 {
            return table;
        }
        let signs = frame.number() as usize;
        let bits = frame.number() as usize;
        let mut signs = streams.values(frame, zstd, false, 1, signs).into_iter();
        let steps = streams.values(frame, zstd, false, 1, used);
        let picks = streams.values(frame, zstd, false, 1, used);
        let mut bits = bit_stream(streams.values(frame, zstd, false, 1, bits));
        let mask = self.slots.len() as u32 - 1;
        let mut index = u32::MAX;
        for (step, pick) in steps.into_iter().zip(picks) {
            index = index.wrapping_add(size(&mut bits, step));
            let pick = size(&mut bits, pick);
            let delta = (pick & 1).wrapping_neg() ^ pick >> 1;
            let count = self.known as i32 + 1;
            let mut value = delta.wrapping_add(self.last) as i32;
            if value < 0 {
                value += count;
            }
            if value >= count {
                value -= count;
            }
            self.last = value as u32;
            let slot = &mut self.slots[(self.last & mask) as usize];
            let here = (index + first) * 8;
            if self.last == self.known {
                *slot = here.wrapping_neg() | u32::from(signs.next().unwrap());
                self.known += 1;
            } else {
                table[index as usize] = slot.wrapping_add(here);
                *slot = here.wrapping_neg();
            }
        }
        table
    }
}
