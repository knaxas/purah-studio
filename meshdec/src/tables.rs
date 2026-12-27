use crate::bits::{Bits, Frame};
use crate::zstd::Zstd;

#[derive(Default)]
enum Table {
    #[default]
    Empty,
    States {
        bits: u32,
        entries: Vec<(u32, u32, u16)>,
    },
    Codes {
        bits: u32,
        entries: Vec<(u32, u16)>,
    },
    Repeat(u16),
}

#[derive(Default)]
pub struct Streams {
    table: Table,
    states: [u64; 4],
    started: bool,
    window: Vec<u8>,
}

fn unzigzag(value: u32) -> u32 {
    (value & 1).wrapping_neg() ^ value >> 1
}

fn next_k(k: u32, raw: u32, weight: u32) -> u32 {
    (k * (16 - weight) + (0x8000 - raw.leading_zeros() * 0x400) * weight) >> 4
}

fn numbers(
    bits: &mut Bits,
    mut count: u32,
    k: u32,
    weight: u32,
    mut add: impl FnMut(u32) -> Option<u32>,
) {
    let mut k = k << 10;
    let mut extra = 0;
    while count != 0 {
        count -= 1;
        let old = k >> 10;
        let raw = bits.golomb(old).wrapping_add(extra);
        let limit = add(raw);
        if count == 0 {
            break;
        }
        extra = 0;
        let cap = limit.map_or(u32::MAX, |left| 0x8000 - 0x400 * left.leading_zeros());
        k = next_k(k, raw, weight).min(cap);
        if raw >> old != 0 {
            continue;
        }
        let width = 32 - count.leading_zeros();
        let zeros = bits.peek().leading_zeros();
        let run = if zeros >= width {
            bits.skip(width);
            count
        } else {
            bits.golomb(0)
        };
        count -= run;
        for _ in 0..run {
            let raw = bits.read(k >> 10);
            let limit = add(raw);
            let cap = limit.map_or(u32::MAX, |left| 0x8000 - 0x400 * left.leading_zeros());
            k = next_k(k, raw, weight).min(cap);
        }
        extra = 1 << (k >> 10);
    }
}

impl Table {
    fn read(bits: &mut Bits) -> Self {
        let symbols = if bits.read(1) == 1 {
            let low = bits.read(4);
            let more = bits.read(1);
            let mut count = (low | bits.read(3) << 4) + 0x11;
            if more == 1 {
                let more = bits.read(1);
                count += (bits.read(2) << 7) + 0x80;
                if more == 1 {
                    count += (bits.read(7) << 9) + 0x200;
                }
            }
            count
        } else {
            match bits.read(4) {
                0 => {
                    let mut value = 0;
                    loop {
                        let byte = bits.read(8);
                        value = value << 7 | byte & 0x7f;
                        if byte < 0x80 {
                            return Self::Repeat(value as u16);
                        }
                    }
                }
                count => count + 1,
            }
        };
        let codes = bits.read(1) == 1;
        let width = bits.read(4);
        assert!(width <= 12, "decoding table too big");
        if codes {
            Self::codes(bits, symbols, width)
        } else {
            Self::states(bits, symbols, width)
        }
    }

    fn states(bits: &mut Bits, symbols: u32, width: u32) -> Self {
        let mut values = Vec::with_capacity(symbols as usize);
        let mut next = 0u32;
        if symbols < 11 {
            let mut k = 0;
            for _ in 0..symbols {
                let raw = bits.golomb(k >> 10);
                next = next.wrapping_add(raw);
                values.push(next as u16);
                next = next.wrapping_add(1);
                k = next_k(k, raw, 4);
            }
        } else {
            numbers(bits, symbols, 0, 3, |raw| {
                next = next.wrapping_add(raw);
                values.push(next as u16);
                next = next.wrapping_add(1);
                None
            });
        }
        let size = 1u32 << width;
        let mut share = size / symbols;
        let mut left = size;
        let mut shares = Vec::with_capacity(symbols as usize);
        let weight = if symbols < 11 { 15 } else { 14 };
        numbers(bits, symbols - 1, width.max(3) - 2, weight, |raw| {
            share = share.wrapping_add(unzigzag(raw));
            left = left.wrapping_sub(share);
            shares.push(share);
            Some(left)
        });
        shares.push(left);
        let mut entries = Vec::with_capacity(size as usize);
        for (value, share) in values.into_iter().zip(shares) {
            assert!(
                entries.len() + share as usize <= size as usize,
                "broken table"
            );
            entries.extend((0..share).map(|i| (i, share, value)));
        }
        assert!(entries.len() == size as usize, "broken table");
        Self::States {
            bits: width,
            entries,
        }
    }

    fn codes(bits: &mut Bits, symbols: u32, width: u32) -> Self {
        assert!(width > 0, "broken table");
        let mut left = symbols;
        let mut counts = Vec::new();
        for i in 1..width {
            let most = (left - 1).min((1 << i) - 1);
            let count = bits.read(32 - most.leading_zeros());
            assert!(count <= left, "broken table");
            counts.push(count);
            left -= count;
        }
        counts.push(left);
        let mut entries = Vec::with_capacity(1 << width);
        let mut k = 0;
        for (i, count) in counts.into_iter().enumerate() {
            let length = i as u32 + 1;
            let mut next = 0u32;
            for _ in 0..count {
                let raw = bits.golomb(k >> 10);
                next = next.wrapping_add(raw);
                entries.extend(std::iter::repeat_n(
                    (length, next as u16),
                    1 << (width - length),
                ));
                next = next.wrapping_add(1);
                k = next_k(k, raw, 4);
            }
        }
        assert!(entries.len() == 1 << width, "broken table");
        Self::Codes {
            bits: width,
            entries,
        }
    }
}

impl Streams {
    fn fill(
        &mut self,
        frame: &mut Frame,
        out: &mut [u16],
        start: usize,
        step: usize,
        count: usize,
    ) {
        let slots = out[start..].iter_mut().step_by(step).take(count);
        match &self.table {
            Table::Empty => panic!("missing table"),
            Table::Repeat(value) => slots.for_each(|slot| *slot = *value),
            Table::Codes { bits, entries } => {
                for (i, slot) in slots.enumerate() {
                    let stream = &mut frame.bits[i % 3];
                    let (length, value) = entries[(stream.peek() >> (64 - bits)) as usize];
                    stream.skip(length);
                    *slot = value;
                }
            }
            Table::States { bits, entries } => {
                if !self.started {
                    self.started = true;
                    for state in &mut self.states {
                        let head = frame.byte();
                        let mut value = u64::from(head >> 4);
                        for &byte in frame.take(usize::from(head & 15)) {
                            value = value << 8 | u64::from(byte);
                        }
                        *state = value + 0x8000_0000;
                    }
                }
                let mask = (1u64 << bits) - 1;
                for (i, slot) in slots.enumerate() {
                    let state = &mut self.states[i % 4];
                    let (base, share, value) = entries[(*state & mask) as usize];
                    *slot = value;
                    *state = (*state >> bits)
                        .wrapping_mul(share.into())
                        .wrapping_add(base.into());
                    if *state >> 31 == 0 {
                        let word: [u8; 4] = frame.take(4).try_into().unwrap();
                        *state = *state << 32 | u64::from(u32::from_le_bytes(word));
                    }
                }
            }
        }
    }

    pub fn values(
        &mut self,
        frame: &mut Frame,
        zstd: &mut Zstd,
        wide: bool,
        tables: usize,
        count: usize,
    ) -> Vec<u16> {
        let total = tables * count;
        if total == 0 {
            return Vec::new();
        }
        let size = total << usize::from(wide);
        match frame.bits[0].read(2) {
            0 => {
                let mut out = vec![0; total];
                let chunk = if total < 0x4000 {
                    let parts = (total as u32 >> 4).max(1);
                    (32 - (parts - 1).leading_zeros()).max(4)
                } else {
                    10
                };
                self.interleaved(frame, &mut out, tables, count, chunk);
                out
            }
            1 => {
                let mut out = vec![0; total];
                let mut at = 0;
                while at < total {
                    let left = total - at;
                    let part = if left > 0x7ffff { 0x40000 } else { left };
                    self.table = Table::read(&mut frame.bits[0]);
                    self.fill(frame, &mut out, at, 1, part);
                    at += part;
                }
                out
            }
            2 => {
                zstd.forget_offsets();
                let start = self.window.len();
                unpack(zstd, frame, &mut self.window, size);
                let out = widen(&self.window[start..], wide);
                let old = self.window.len().saturating_sub(0x80000);
                if old > 0x40_0000 {
                    self.window.drain(..old);
                }
                out
            }
            _ => widen(frame.take(size), wide),
        }
    }

    fn interleaved(
        &mut self,
        frame: &mut Frame,
        out: &mut [u16],
        tables: usize,
        count: usize,
        chunk: u32,
    ) {
        let (mut index, mut at) = (0, 0);
        while index < tables {
            self.table = Table::read(&mut frame.bits[0]);
            let mut left = frame.bits[0].golomb(0) as usize + 1;
            while left > 0 {
                let open = (count - at).div_ceil(1 << chunk);
                let start = index + at * tables;
                let part = if open > left {
                    left << chunk
                } else {
                    count - at
                };
                if left >= open {
                    index += 1;
                    at = 0;
                } else {
                    at += part;
                }
                left -= part.div_ceil(1 << chunk);
                self.fill(frame, out, start, tables, part);
            }
        }
    }
}

fn widen(data: &[u8], wide: bool) -> Vec<u16> {
    if wide {
        data.as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect()
    } else {
        data.iter().map(|&byte| byte.into()).collect()
    }
}

pub fn unpack(zstd: &mut Zstd, frame: &mut Frame, out: &mut Vec<u8>, mut size: usize) {
    while size > 0 {
        let part = size.min(0x20000);
        let plain = frame.bits[0].read(1) == 1;
        let goal = out.len() + part;
        if plain {
            out.extend_from_slice(frame.take(part));
        } else {
            let packed = frame.number() as usize;
            zstd.block(frame.take(packed), out);
        }
        assert!(out.len() == goal, "wrong block size");
        size -= part;
    }
}
