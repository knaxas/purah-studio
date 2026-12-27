use crate::bits::Frame;
use crate::zstd::Zstd;

const AUX: [u8; 16] = [
    0x00, 0x76, 0x87, 0x56, 0x67, 0x78, 0xa9, 0x86, 0x65, 0x89, 0x68, 0x98, 0x01, 0x69, 0, 0,
];

struct Window {
    data: Vec<u8>,
    pos: usize,
    offset: usize,
    capacity: usize,
}

impl Window {
    fn new(capacity: usize) -> Self {
        Self {
            data: Vec::new(),
            pos: 0,
            offset: 0,
            capacity,
        }
    }

    fn unpack(&mut self, frame: &mut Frame, zstd: &mut Zstd, blocks: usize) -> usize {
        if self.offset + blocks * 0x20000 > self.capacity {
            self.offset = 0;
            self.pos = self.data.len();
        }
        zstd.forget_offsets();
        for _ in 0..blocks {
            let size = frame.number() as usize;
            let plain = frame.bits[0].read(1) == 1;
            let before = self.data.len();
            if plain {
                self.data.extend_from_slice(frame.take(size));
            } else {
                zstd.block(frame.take(size), &mut self.data);
            }
            self.offset += self.data.len() - before;
        }
        self.data.len() - self.pos
    }

    #[inline]
    fn byte(&mut self) -> u8 {
        self.pos += 1;
        self.data[self.pos - 1]
    }

    #[inline]
    fn short_delta(&mut self, last: u32) -> u32 {
        let mut value = 0;
        for shift in [0, 7, 14] {
            let byte = u32::from(self.byte());
            let mask = if shift == 14 { 0xff } else { 0x7f };
            value |= (byte & mask) << shift;
            if byte < 0x80 {
                break;
            }
        }
        last.wrapping_add((value & 1).wrapping_neg() ^ value >> 1)
    }

    fn delta(&mut self, last: u32) -> u32 {
        let mut value = 0u32;
        loop {
            let byte = self.byte();
            value = value << 7 | u32::from(byte & 0x7f);
            if byte < 0x80 {
                return last.wrapping_add((value & 1).wrapping_neg() ^ value >> 1);
            }
        }
    }
}

pub struct Links<'a> {
    pub table: &'a mut [u64],
    pub start: u32,
}

impl Links<'_> {
    fn slot(&mut self, base: u32, vertex: u32) -> Option<&mut u64> {
        let at = (base + vertex).checked_sub(self.start)?;
        self.table.get_mut(at as usize)
    }

    fn edge(&mut self, base: u32, corners: [u32; 3], opposite: Option<u32>) {
        let [a, b, c] = corners;
        let max = a.max(b).max(c);
        let Some(slot) = self.slot(base, max) else {
            return;
        };
        if *slot & 0x3f_ffff != 0 {
            return;
        }
        let (low, high) = if max == c {
            (a, b)
        } else if max == a && (opposite.is_some() || a > b) {
            (b, c)
        } else {
            (c, a)
        };
        let far = opposite
            .filter(|_| max == c)
            .map_or(0, |other| max.saturating_sub(other));
        *slot = u64::from(far) | u64::from(max - low) << 22 | u64::from(max - high) << 43;
    }
}

pub struct Indices {
    main: Window,
    side: Window,
    ready: i64,
    next_vertex: u32,
    size: u32,
    kind: u8,
    blocks: u32,
    count: u32,
    base: u32,
    left: u32,
    streams: u32,
    offset: usize,
    align: usize,
}

impl Indices {
    pub fn new(align: usize) -> Self {
        Self {
            main: Window::new(0x60000),
            side: Window::new(0x20000),
            ready: 0,
            next_vertex: 0,
            size: 0,
            kind: 0,
            blocks: 0,
            count: 0,
            base: 0,
            left: 0,
            streams: 0,
            offset: 0,
            align: align.max(1),
        }
    }

    fn format(&mut self, frame: &mut Frame) {
        let head = frame.byte();
        self.kind = head >> 4;
        self.size = match head & 15 {
            1 => 2,
            2 => 4,
            other => panic!("unknown index format {other}"),
        };
        assert!(self.kind < 4, "unknown index encoding");
        self.blocks = frame.number();
    }

    fn part(&mut self, frame: &mut Frame) {
        self.count = frame.number();
        self.base = frame.number();
        self.left = self.count >> u32::from(self.kind == 1);
    }

    pub fn header(&mut self, frame: &mut Frame) -> bool {
        let streams = frame.number();
        if streams == 0 {
            return false;
        }
        self.format(frame);
        self.part(frame);
        self.streams = streams;
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn unpack(
        &mut self,
        frame: &mut Frame,
        zstd: &mut Zstd,
        out: &mut [u8],
        vertices: u32,
        mut table: Option<&mut [u64]>,
        copied: u32,
        count: u32,
    ) {
        if self.streams == 0 {
            return;
        }
        if copied == 0 {
            self.next_vertex = 0;
        }
        let last = vertices <= copied + count;
        loop {
            let per_item = if self.kind < 2 { 3 } else { 1 };
            let amount = if last {
                self.left
            } else {
                frame.number() * per_item
            };
            let next = self.base.max(self.next_vertex);
            if amount == 0 {
                self.next_vertex = next;
            } else {
                let mut values = Vec::with_capacity(amount as usize);
                let links = table.as_deref_mut().map(|table| Links {
                    table,
                    start: copied,
                });
                self.fetch(frame, zstd, (amount / per_item).into());
                let start = next - self.base;
                let end = match self.kind {
                    0 | 1 => self.triangles(&mut values, amount, start, links),
                    2 => self.strip(&mut values, amount, start, links),
                    _ => self.points(&mut values, amount, start),
                };
                self.next_vertex = self.base + end;
                for value in values {
                    let size = self.size as usize;
                    out[self.offset..self.offset + size]
                        .copy_from_slice(&value.to_le_bytes()[..size]);
                    self.offset += size;
                }
            }
            self.left -= amount;
            if self.left > 0 {
                return;
            }
            if self.kind == 1 {
                self.neighbours(out);
            }
            if self.blocks > 1 {
                self.blocks -= 1;
            } else {
                self.blocks = 0;
                self.streams -= 1;
                self.offset = self.offset.next_multiple_of(self.align);
                if self.streams == 0 {
                    return;
                }
                self.format(frame);
            }
            self.part(frame);
        }
    }

    fn fetch(&mut self, frame: &mut Frame, zstd: &mut Zstd, wanted: i64) {
        let missing = wanted - self.ready;
        if missing > 0 {
            let blocks = (missing as usize).div_ceil(0x20000);
            self.ready = self.main.unpack(frame, zstd, blocks) as i64;
        }
        self.ready -= wanted;
        let blocks = frame.bits[0].zeroes() as usize;
        if blocks > 0 {
            self.side.unpack(frame, zstd, blocks);
        }
    }

    fn triangles(
        &mut self,
        out: &mut Vec<u32>,
        count: u32,
        start: u32,
        mut links: Option<Links>,
    ) -> u32 {
        let mut edges = [[0u32; 3]; 16];
        let mut seen = [0u32; 16];
        let (mut edge_at, mut seen_at) = (0usize, 0usize);
        let (mut next, mut last) = (start, start);
        let remember = |value: u32, keep: bool, seen: &mut [u32; 16], at: &mut usize| {
            seen[*at] = value;
            *at = (*at + usize::from(keep)) & 15;
        };
        for _ in 0..count / 3 {
            let code = self.main.byte();
            let new_edges: [[u32; 3]; 3];
            let corners;
            let mut opposite = None;
            let mut first_edge = 0;
            if code < 0xf0 {
                let [a, b, other] = edges[edge_at.wrapping_sub(1 + usize::from(code >> 4)) & 15];
                let low = usize::from(code & 15);
                let c = match low {
                    15 => {
                        last = self.side.short_delta(last);
                        last
                    }
                    0 => {
                        next += 1;
                        next - 1
                    }
                    _ => seen[seen_at.wrapping_sub(1 + low) & 15],
                };
                remember(c, low == 0 || low == 15, &mut seen, &mut seen_at);
                opposite = Some(other);
                first_edge = 1;
                corners = [a, b, c];
                new_edges = [[0; 3], [c, b, a], [a, c, b]];
            } else {
                let before = seen_at;
                let old = |back: u8| seen[before.wrapping_sub(back.into()) & 15];
                let (a, b, c, keep_b, keep_c);
                if code < 0xfe {
                    let aux = AUX[usize::from(code & 15)];
                    let (high, low) = (aux >> 4, aux & 15);
                    a = next;
                    next += 1;
                    keep_b = high == 0;
                    b = if keep_b { next } else { old(high) };
                    next += u32::from(keep_b);
                    keep_c = low == 0;
                    c = if keep_c { next } else { old(low) };
                    next += u32::from(keep_c);
                } else {
                    let aux = self.side.byte();
                    if aux == 0 {
                        next = 0;
                        last = 0;
                    }
                    let (high, low) = (aux >> 4, aux & 15);
                    let fresh = code == 0xfe;
                    let mut corner = [next, 0, 0];
                    next += u32::from(fresh);
                    for (slot, back) in [(1, high), (2, low)] {
                        corner[slot] = if back == 0 {
                            next += 1;
                            next - 1
                        } else {
                            old(back)
                        };
                    }
                    for (slot, explicit) in [!fresh, high == 15, low == 15].into_iter().enumerate()
                    {
                        if explicit {
                            last = self.side.short_delta(last);
                            corner[slot] = last;
                        }
                    }
                    [a, b, c] = corner;
                    keep_b = high == 0 || high == 15;
                    keep_c = low == 0 || low == 15;
                }
                remember(a, true, &mut seen, &mut seen_at);
                remember(b, keep_b, &mut seen, &mut seen_at);
                remember(c, keep_c, &mut seen, &mut seen_at);
                corners = [a, b, c];
                new_edges = [[b, a, c], [c, b, a], [a, c, b]];
            }
            out.extend(corners);
            for edge in &new_edges[first_edge..] {
                edges[edge_at] = *edge;
                edge_at = (edge_at + 1) & 15;
            }
            if let Some(links) = &mut links {
                links.edge(self.base, corners, opposite);
            }
        }
        next
    }

    fn vertex(&mut self, seen: &mut [u32; 64], at: &mut usize, next: &mut u32) -> u32 {
        let code = self.main.byte();
        let value = match code {
            0 => {
                *next += 1;
                *next - 1
            }
            1..=0x40 => return seen[at.wrapping_sub(code.into()) & 63],
            _ => self.side.delta(*next),
        };
        seen[*at] = value;
        *at = (*at + 1) & 63;
        value
    }

    fn points(&mut self, out: &mut Vec<u32>, count: u32, start: u32) -> u32 {
        let (mut seen, mut at, mut next) = ([0; 64], 0, start);
        for _ in 0..count {
            out.push(self.vertex(&mut seen, &mut at, &mut next));
        }
        next
    }

    fn strip(
        &mut self,
        out: &mut Vec<u32>,
        count: u32,
        start: u32,
        mut links: Option<Links>,
    ) -> u32 {
        let (mut seen, mut at, mut next) = ([0; 64], 0, start);
        for i in 0..count as usize {
            let value = self.vertex(&mut seen, &mut at, &mut next);
            out.push(value);
            if i == 2 && out[..3] == [0, 1, 2] {
                next = 3;
            }
            let Some(links) = links.as_mut().filter(|_| i >= 2) else {
                continue;
            };
            let base = self.base;
            if i == 2 {
                let [a, b, c] = [out[0], out[1], out[2]];
                if a != b && b != c && a != c {
                    links.edge(base, [a, b, c], None);
                }
                continue;
            }
            let flip = (i - 3) & 1;
            let v0 = out[i - 1 - flip];
            let v1 = out[i - 1 - (flip ^ 1)];
            let v2 = out[i - 3];
            let mut low = [value & 15, v0 & 15, v1 & 15, v2 & 15];
            low.sort_unstable();
            if low.windows(2).any(|pair| pair[0] == pair[1]) {
                continue;
            }
            let start = links.start.saturating_sub(base);
            if v0.max(v1).max(v2) < value && v0.min(v1).min(v2) >= start {
                if let Some(slot) = links.slot(base, value) {
                    *slot = u64::from(value - v2)
                        | u64::from(value - v0) << 22
                        | u64::from(value - v1) << 43;
                }
            } else if v0.min(v1).min(value) >= start {
                links.edge(base, [v0, v1, value], None);
            }
        }
        next
    }

    fn neighbours(&mut self, out: &mut [u8]) {
        let size = self.size as usize;
        let half = (self.count / 2) as usize;
        let from = self.offset - half * size;
        self.offset += half * size;
        let plain: Vec<u32> = out[from..from + half * size]
            .chunks_exact(size)
            .map(|bytes| bytes.iter().rev().fold(0, |v, &b| v << 8 | u32::from(b)))
            .collect();
        let mut full = vec![0u32; half * 2];
        let mut open: std::collections::HashMap<u32, Vec<(usize, u32)>> = Default::default();
        for i in (0..half / 3).rev() {
            let [a, b, c] = [plain[i * 3], plain[i * 3 + 1], plain[i * 3 + 2]];
            let at = i * 6;
            full[at..at + 6].copy_from_slice(&[a, c, b, a, c, b]);
            for (from, to, across, slot) in [(b, c, a, 3), (c, a, b, 5), (a, b, c, 1)] {
                let list = open.entry(to).or_default();
                if let Some(found) = list.iter().position(|(_, other)| *other == from) {
                    let (other, _) = list.swap_remove(found);
                    full[at + slot] = full[other];
                    full[other] = across;
                } else {
                    open.entry(from).or_default().push((at + slot, to));
                }
            }
        }
        for (slot, value) in out[from..].chunks_exact_mut(size).zip(full) {
            slot.copy_from_slice(&value.to_le_bytes()[..size]);
        }
    }
}
