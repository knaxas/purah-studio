struct Back<'a> {
    data: &'a [u8],
    pos: isize,
}

impl<'a> Back<'a> {
    fn new(data: &'a [u8]) -> Self {
        let last = *data.last().expect("empty zstd stream");
        assert!(last != 0, "broken zstd stream");
        Self {
            data,
            pos: data.len() as isize * 8 - 1 - last.leading_zeros() as isize,
        }
    }

    #[inline]
    fn read(&mut self, count: u32) -> u32 {
        self.pos -= count as isize;
        self.at(self.pos, count)
    }

    #[inline]
    fn at(&self, pos: isize, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let byte = pos >> 3;
        let mut raw = [0u8; 8];
        if byte >= 0
            && let Some(part) = self.data.get(byte as usize..byte as usize + 8)
        {
            raw.copy_from_slice(part);
        } else {
            for (i, slot) in raw.iter_mut().enumerate() {
                let at = byte + i as isize;
                if at >= 0 {
                    *slot = self.data.get(at as usize).copied().unwrap_or(0);
                }
            }
        }
        (u64::from_le_bytes(raw) >> (pos & 7) & ((1u64 << count) - 1)) as u32
    }
}

#[derive(Clone, Copy, Default)]
struct Entry {
    symbol: u8,
    bits: u8,
    base: u16,
}

#[derive(Clone, Default)]
struct Fse {
    log: u32,
    entries: Vec<Entry>,
}

impl Fse {
    fn new(log: u32, counts: &[i16]) -> Self {
        let size = 1usize << log;
        let mut entries = vec![Entry::default(); size];
        let mut high = size;
        let mut next: Vec<u32> = counts.iter().map(|&count| count.max(1) as u32).collect();
        for (symbol, &count) in counts.iter().enumerate() {
            if count == -1 {
                high -= 1;
                entries[high].symbol = symbol as u8;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut pos = 0;
        for (symbol, &count) in counts.iter().enumerate() {
            for _ in 0..count.max(0) {
                entries[pos].symbol = symbol as u8;
                loop {
                    pos = (pos + step) & (size - 1);
                    if pos < high {
                        break;
                    }
                }
            }
        }
        assert!(pos == 0, "broken zstd table");
        for entry in &mut entries {
            let state = next[usize::from(entry.symbol)];
            next[usize::from(entry.symbol)] += 1;
            entry.bits = (log - state.ilog2()) as u8;
            entry.base = ((state << entry.bits) - size as u32) as u16;
        }
        Self { log, entries }
    }

    fn single(symbol: u8) -> Self {
        Self {
            log: 0,
            entries: vec![Entry {
                symbol,
                bits: 0,
                base: 0,
            }],
        }
    }

    fn read(data: &[u8], max_log: u32) -> (Self, usize) {
        let bits = Back { data, pos: 0 };
        let mut pos = 0isize;
        let mut take = |count: u32| {
            pos += count as isize;
            bits.at(pos - count as isize, count)
        };
        let log = take(4) + 5;
        assert!(log <= max_log, "broken zstd table");
        let mut left = (1i32 << log) + 1;
        let mut counts = Vec::new();
        while left > 1 {
            let width = 32 - (left as u32).leading_zeros();
            let low = (1u32 << width) - 1 - left as u32;
            let small = take(width - 1);
            let value = if small < low {
                small
            } else {
                let full = small | take(1) << (width - 1);
                if full >= 1 << (width - 1) {
                    full - low
                } else {
                    full
                }
            };
            let count = value as i32 - 1;
            left -= count.abs();
            counts.push(count as i16);
            if count == 0 {
                loop {
                    let more = take(2);
                    counts.extend((0..more).map(|_| 0));
                    if more < 3 {
                        break;
                    }
                }
            }
            assert!(counts.len() <= 256, "broken zstd table");
        }
        (Self::new(log, &counts), (pos as usize).div_ceil(8))
    }
}

#[derive(Clone, Default)]
struct Huffman {
    log: u32,
    entries: Vec<(u8, u8)>,
}

impl Huffman {
    fn read(data: &[u8]) -> (Self, usize) {
        let head = usize::from(data[0]);
        let mut weights = Vec::new();
        let used;
        if head >= 128 {
            let count = head - 127;
            used = 1 + count.div_ceil(2);
            for i in 0..count {
                let byte = data[1 + i / 2];
                weights.push(if i % 2 == 0 { byte >> 4 } else { byte & 15 });
            }
        } else {
            used = 1 + head;
            let (table, size) = Fse::read(&data[1..used], 6);
            let mut bits = Back::new(&data[1 + size..used]);
            let mut states = [bits.read(table.log), bits.read(table.log)];
            let mut turn = 0;
            loop {
                let entry = table.entries[states[turn] as usize];
                weights.push(entry.symbol);
                if bits.pos < isize::from(entry.bits) {
                    weights.push(table.entries[states[turn ^ 1] as usize].symbol);
                    break;
                }
                states[turn] = u32::from(entry.base) + bits.read(entry.bits.into());
                turn ^= 1;
                assert!(weights.len() < 255, "broken zstd weights");
            }
        }
        let sum: u32 = weights.iter().map(|&w| (1u32 << w) >> 1).sum();
        let log = sum.ilog2() + 1;
        let rest = (1 << log) - sum;
        assert!(rest.is_power_of_two() && log <= 12, "broken zstd weights");
        weights.push(rest.ilog2() as u8 + 1);
        let mut entries = Vec::with_capacity(1 << log);
        for weight in 1..=log as u8 {
            for (symbol, _) in weights.iter().enumerate().filter(|(_, w)| **w == weight) {
                let entry = (symbol as u8, log as u8 + 1 - weight);
                entries.extend(std::iter::repeat_n(entry, 1 << (weight - 1)));
            }
        }
        (Self { log, entries }, used)
    }

    fn stream(&self, data: &[u8], count: usize, out: &mut Vec<u8>) {
        let mut bits = Back::new(data);
        for _ in 0..count {
            let index = bits.at(bits.pos - self.log as isize, self.log);
            let (symbol, used) = self.entries[index as usize];
            bits.pos -= isize::from(used);
            out.push(symbol);
        }
        assert!(bits.pos == 0, "broken zstd literals");
    }
}

#[rustfmt::skip]
const LENGTHS: [(u32, u32); 36] = [
    (0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 0),
    (12, 0), (13, 0), (14, 0), (15, 0), (16, 1), (18, 1), (20, 1), (22, 1), (24, 2), (28, 2), (32, 3),
    (40, 3), (48, 4), (64, 6), (128, 7), (256, 8), (512, 9), (1024, 10), (2048, 11), (4096, 12),
    (8192, 13), (16384, 14), (32768, 15), (65536, 16),
];

#[rustfmt::skip]
const MATCHES: [(u32, u32); 53] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 0), (12, 0), (13, 0), (14, 0),
    (15, 0), (16, 0), (17, 0), (18, 0), (19, 0), (20, 0), (21, 0), (22, 0), (23, 0), (24, 0), (25, 0),
    (26, 0), (27, 0), (28, 0), (29, 0), (30, 0), (31, 0), (32, 0), (33, 0), (34, 0), (35, 1), (37, 1),
    (39, 1), (41, 1), (43, 2), (47, 2), (51, 3), (59, 3), (67, 4), (83, 4), (99, 5), (131, 7), (259, 8),
    (515, 9), (1027, 10), (2051, 11), (4099, 12), (8195, 13), (16387, 14), (32771, 15), (65539, 16),
];

#[rustfmt::skip]
const LENGTH_COUNTS: [i16; 36] = [
    4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1,
];

#[rustfmt::skip]
const MATCH_COUNTS: [i16; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
];

#[rustfmt::skip]
const OFFSET_COUNTS: [i16; 29] = [
    1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1,
];

pub struct Zstd {
    recent: [u32; 3],
    huffman: Huffman,
    tables: [Fse; 3],
}

impl Default for Zstd {
    fn default() -> Self {
        Self {
            recent: [1, 4, 8],
            huffman: Huffman::default(),
            tables: Default::default(),
        }
    }
}

impl Zstd {
    pub fn forget_offsets(&mut self) {
        self.recent = [1, 4, 8];
    }

    pub fn block(&mut self, src: &[u8], out: &mut Vec<u8>) {
        let (literals, used) = self.literals(src);
        let mut src = &src[used..];
        let first = usize::from(src[0]);
        let count = match first {
            0..128 => first,
            128..255 => (first - 128) << 8 | usize::from(src[1]),
            _ => usize::from(src[1]) + (usize::from(src[2]) << 8) + 0x7f00,
        };
        src = &src[1 + usize::from(first >= 128) + usize::from(first == 255)..];
        if count == 0 {
            out.extend_from_slice(&literals);
            return;
        }
        let modes = src[0];
        src = &src[1..];
        let basic: [(&[i16], u32, u32); 3] = [
            (&LENGTH_COUNTS, 6, 9),
            (&OFFSET_COUNTS, 5, 8),
            (&MATCH_COUNTS, 6, 9),
        ];
        for (i, (counts, log, max_log)) in basic.into_iter().enumerate() {
            match modes >> (6 - i * 2) & 3 {
                0 => self.tables[i] = Fse::new(log, counts),
                1 => {
                    self.tables[i] = Fse::single(src[0]);
                    src = &src[1..];
                }
                2 => {
                    let (table, used) = Fse::read(src, max_log);
                    self.tables[i] = table;
                    src = &src[used..];
                }
                _ => assert!(!self.tables[i].entries.is_empty(), "missing zstd table"),
            }
        }
        let [lengths, offsets, matches] = &self.tables;
        let mut bits = Back::new(src);
        let mut length_state = bits.read(lengths.log) as usize;
        let mut offset_state = bits.read(offsets.log) as usize;
        let mut match_state = bits.read(matches.log) as usize;
        let mut from = 0;
        for i in 0..count {
            let length = lengths.entries[length_state];
            let offset = offsets.entries[offset_state];
            let matched = matches.entries[match_state];
            let code = u32::from(offset.symbol);
            let value = (1u32 << code) + bits.read(code);
            let (base, extra) = MATCHES[usize::from(matched.symbol)];
            let match_len = (base + bits.read(extra)) as usize;
            let (base, extra) = LENGTHS[usize::from(length.symbol)];
            let literal_len = (base + bits.read(extra)) as usize;
            let recent = &mut self.recent;
            let distance = if value > 3 {
                *recent = [value - 3, recent[0], recent[1]];
                value - 3
            } else {
                let index = value as usize - usize::from(literal_len != 0);
                match index {
                    0 => {}
                    1 => recent.swap(0, 1),
                    2 => *recent = [recent[2], recent[0], recent[1]],
                    _ => *recent = [recent[0] - 1, recent[0], recent[1]],
                }
                recent[0]
            } as usize;
            if i + 1 < count {
                length_state = usize::from(length.base) + bits.read(length.bits.into()) as usize;
                match_state = usize::from(matched.base) + bits.read(matched.bits.into()) as usize;
                offset_state = usize::from(offset.base) + bits.read(offset.bits.into()) as usize;
            }
            out.extend_from_slice(&literals[from..from + literal_len]);
            from += literal_len;
            assert!(distance > 0 && distance <= out.len(), "zstd offset too far");
            let start = out.len() - distance;
            if distance >= match_len {
                out.extend_from_within(start..start + match_len);
            } else {
                for k in 0..match_len {
                    out.push(out[start + k]);
                }
            }
        }
        assert!(bits.pos == 0, "broken zstd sequences");
        out.extend_from_slice(&literals[from..]);
    }

    fn literals(&mut self, src: &[u8]) -> (Vec<u8>, usize) {
        let kind = src[0] & 3;
        let format = src[0] >> 2 & 3;
        let raw = |count: usize| {
            src[..count]
                .iter()
                .rev()
                .fold(0usize, |value, &byte| value << 8 | usize::from(byte))
        };
        if kind < 2 {
            let (size, head) = match format {
                0 | 2 => (raw(1) >> 3, 1),
                1 => (raw(2) >> 4, 2),
                _ => (raw(3) >> 4, 3),
            };
            return if kind == 0 {
                (src[head..head + size].to_vec(), head + size)
            } else {
                (vec![src[head]; size], head + 1)
            };
        }
        let (width, head) = match format {
            0 | 1 => (10, 3),
            2 => (14, 4),
            _ => (18, 5),
        };
        let value = raw(head) >> 4;
        let size = value & ((1 << width) - 1);
        let packed = value >> width & ((1 << width) - 1);
        let mut data = &src[head..head + packed];
        if kind == 2 {
            let (table, used) = Huffman::read(data);
            self.huffman = table;
            data = &data[used..];
        }
        assert!(self.huffman.log > 0, "missing zstd table");
        let mut out = Vec::with_capacity(size);
        if format == 0 {
            self.huffman.stream(data, size, &mut out);
        } else {
            let part = size.div_ceil(4);
            let mut at = 6;
            for i in 0..4 {
                let (end, count) = if i < 3 {
                    let len = u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]);
                    (at + usize::from(len), part)
                } else {
                    (data.len(), size - part * 3)
                };
                self.huffman.stream(&data[at..end], count, &mut out);
                at = end;
            }
        }
        (out, head + packed)
    }
}
