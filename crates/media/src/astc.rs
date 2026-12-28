//! Kleiner ASTC-Kodierer: nur eine Partition, Farben direkt mit 8 Bit. Für Mods reicht das locker,
//! ist aber nicht so gut wie die großen Kodierer.

type Pixel = [f32; 4];
/// Welche Rasterpunkte einen Pixel wie stark beeinflussen
type Influence = Vec<[(usize, i32); 4]>;

/// Gewichte pro Block: Raster, Stufenzahl und die Kennung der Stufenzahl im Blockkopf
struct Mode {
    width: usize,
    height: usize,
    levels: usize,
    range: u16,
}

const fn mode(width: usize, height: usize, levels: usize, range: u16) -> Mode {
    Mode {
        width,
        height,
        levels,
        range,
    }
}

const OPAQUE: [Mode; 3] = [mode(4, 4, 8, 7), mode(5, 4, 8, 7), mode(6, 5, 4, 4)];
const ALPHA: [Mode; 2] = [mode(4, 4, 6, 6), mode(5, 4, 4, 4)];

/// Bitmuster und echter Wert (0 bis 64) je Stufe
fn weights(levels: usize) -> &'static [(u8, i32)] {
    match levels {
        4 => &[(0, 0), (1, 21), (2, 43), (3, 64)],
        // bit und dreierwert: muster = drei * 2 + bit
        6 => &[(0, 0), (2, 12), (4, 25), (5, 39), (3, 52), (1, 64)],
        _ => &[
            (0, 0),
            (1, 9),
            (2, 18),
            (3, 27),
            (4, 37),
            (5, 46),
            (6, 55),
            (7, 64),
        ],
    }
}

struct Bits {
    value: u128,
    at: u32,
}

impl Bits {
    fn push(&mut self, value: u32, count: u32) {
        self.value |= u128::from(value) << self.at;
        self.at += count;
    }
}

/// Fünf Dreierwerte stecken in 8 Bit, die Rückrichtung wird einfach durchprobiert.
fn pack_trits(wanted: [u8; 5]) -> u32 {
    (0..256u32)
        .find(|t| unpack_trits(*t) == wanted)
        .expect("jede Kombination hat ein Muster")
}

fn unpack_trits(t: u32) -> [u8; 5] {
    let bit = |v: u32, i: u32| v >> i & 1;
    let (c, t4, t3);
    if t >> 2 & 7 == 7 {
        c = (t >> 5 & 7) << 2 | t & 3;
        (t4, t3) = (2, 2);
    } else {
        c = t & 31;
        if t >> 5 & 3 == 3 {
            (t4, t3) = (2, bit(t, 7));
        } else {
            (t4, t3) = (bit(t, 7), t >> 5 & 3);
        }
    }
    let (t2, t1, t0);
    if c & 3 == 3 {
        t2 = 2;
        t1 = bit(c, 4);
        t0 = bit(c, 3) << 1 | (bit(c, 2) & (1 - bit(c, 3)));
    } else if c >> 2 & 3 == 3 {
        (t2, t1, t0) = (2, 2, c & 3);
    } else {
        t2 = bit(c, 4);
        t1 = c >> 2 & 3;
        t0 = bit(c, 1) << 1 | (bit(c, 0) & (1 - bit(c, 1)));
    }
    [t0, t1, t2, t3, t4].map(|v| v as u8)
}

fn write_weights(patterns: &[u8], levels: usize) -> u128 {
    let mut bits = Bits { value: 0, at: 0 };
    match levels {
        4 => patterns.iter().for_each(|p| bits.push(u32::from(*p), 2)),
        8 => patterns.iter().for_each(|p| bits.push(u32::from(*p), 3)),
        _ => {
            for group in patterns.chunks(5) {
                let mut trits = [0; 5];
                for (t, p) in trits.iter_mut().zip(group) {
                    *t = p >> 1;
                }
                let packed = pack_trits(trits);
                // nach jedem einzelbit folgt ein stück vom dreierblock
                for (p, (shift, count)) in
                    group.iter().zip([(0, 2), (2, 2), (4, 1), (5, 2), (7, 1)])
                {
                    bits.push(u32::from(p & 1), 1);
                    bits.push(packed >> shift & ((1 << count) - 1), count);
                }
            }
        }
    }
    bits.value
}

/// Wie viel jeder Pixel von seinen vier Rasterpunkten abkriegt, in Sechzehnteln
fn influence(mode: &Mode, width: usize, height: usize) -> Influence {
    let mut out = Vec::with_capacity(width * height);
    let scale = |i: usize, size: usize, grid: usize| {
        let step = (1024 + size / 2) / (size - 1);
        let v = (step * i * (grid - 1) + 32) >> 6;
        (v >> 4, (v & 15) as i32)
    };
    for t in 0..height {
        for s in 0..width {
            let (js, fs) = scale(s, width, mode.width);
            let (jt, ft) = scale(t, height, mode.height);
            let both = (fs * ft + 8) >> 4;
            let at = js + jt * mode.width;
            out.push([
                (at, 16 - fs - ft + both),
                (at + 1, fs - both),
                (at + mode.width, ft - both),
                (at + mode.width + 1, both),
            ]);
        }
    }
    out
}

fn dot(a: &Pixel, b: &Pixel) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Wohin sich die Farben im Block am meisten ziehen
fn endpoints(pixels: &[Pixel]) -> (Pixel, Pixel) {
    let count = pixels.len() as f32;
    let mut mean = [0.0; 4];
    for p in pixels {
        for (m, v) in mean.iter_mut().zip(p) {
            *m += v / count;
        }
    }
    let mut matrix = [[0.0f32; 4]; 4];
    for p in pixels {
        for i in 0..4 {
            for j in 0..4 {
                matrix[i][j] += (p[i] - mean[i]) * (p[j] - mean[j]);
            }
        }
    }
    let widest = (0..4).max_by(|a, b| matrix[*a][*a].total_cmp(&matrix[*b][*b]));
    let mut axis = matrix[widest.unwrap_or(0)];
    for _ in 0..8 {
        let next = matrix.map(|row| dot(&row, &axis));
        let length = dot(&next, &next).sqrt();
        if length < 1e-6 {
            break;
        }
        axis = next.map(|v| v / length);
    }
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for p in pixels {
        let v: f32 = (0..4).map(|i| (p[i] - mean[i]) * axis[i]).sum();
        low = low.min(v);
        high = high.max(v);
    }
    let point = |t: f32| std::array::from_fn(|i| (mean[i] + axis[i] * t).clamp(0.0, 255.0));
    (point(low), point(high))
}

fn try_mode(
    mode: &Mode,
    pixels: &[Pixel],
    ends: (Pixel, Pixel),
    alpha: bool,
    map: &[[(usize, i32); 4]],
) -> (f32, u128) {
    let table = weights(mode.levels);
    let count = mode.width * mode.height;
    let mut ends = ends;
    let mut best = (f32::MAX, 0);
    for round in 0..3 {
        let low = ends.0.map(|v| (v + 0.5) as u8);
        let high = ends.1.map(|v| (v + 0.5) as u8);
        let sum = |c: &[u8; 4]| c[..3].iter().map(|v| u32::from(*v)).sum::<u32>();
        // andersrum würde der dekodierer die farben anders deuten
        let (low, high) = if sum(&high) >= sum(&low) {
            (low, high)
        } else {
            (high, low)
        };
        let (a, b) = (low.map(f32::from), high.map(f32::from));
        let axis: Pixel = std::array::from_fn(|i| b[i] - a[i]);
        let length = dot(&axis, &axis).max(1e-6);
        let mut grid = vec![(0.0f32, 0.0f32); count];
        for (p, near) in pixels.iter().zip(map) {
            let t: f32 = (0..4).map(|i| (p[i] - a[i]) * axis[i]).sum::<f32>() / length;
            for (at, share) in near.iter().filter(|n| n.1 > 0) {
                grid[*at].0 += t * *share as f32;
                grid[*at].1 += *share as f32;
            }
        }
        let chosen: Vec<(u8, i32)> = grid
            .iter()
            .map(|(sum, total)| {
                let wanted = (sum / total.max(1.0) * 64.0).clamp(0.0, 64.0);
                *table
                    .iter()
                    .min_by(|x, y| {
                        let d = |v: i32| (v as f32 - wanted).abs();
                        d(x.1).total_cmp(&d(y.1))
                    })
                    .expect("Tabelle ist nicht leer")
            })
            .collect();
        let mut error = 0.0;
        // nebenbei die gleichungen für bessere endfarben sammeln
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut right_a, mut right_b) = ([0.0f32; 4], [0.0f32; 4]);
        for (p, near) in pixels.iter().zip(map) {
            let sum: i32 = near
                .iter()
                .filter(|n| n.1 > 0)
                .map(|(at, share)| chosen[*at].1 * share)
                .sum();
            let w = ((sum + 8) >> 4) as f32 / 64.0;
            aa += (1.0 - w) * (1.0 - w);
            ab += w * (1.0 - w);
            bb += w * w;
            for i in 0..4 {
                let d = a[i] + axis[i] * w - p[i];
                error += d * d;
                right_a[i] += (1.0 - w) * p[i];
                right_b[i] += w * p[i];
            }
        }
        if error < best.0 {
            let patterns: Vec<u8> = chosen.iter().map(|c| c.0).collect();
            best = (error, pack(mode, low, high, alpha, &patterns));
        }
        let det = aa * bb - ab * ab;
        if round == 2 || det.abs() < 1e-3 {
            break;
        }
        let solve = |v: f32| (v / det).clamp(0.0, 255.0);
        ends.0 = std::array::from_fn(|i| solve(right_a[i] * bb - right_b[i] * ab));
        ends.1 = std::array::from_fn(|i| solve(right_b[i] * aa - right_a[i] * ab));
    }
    best
}

fn pack(mode: &Mode, low: [u8; 4], high: [u8; 4], alpha: bool, patterns: &[u8]) -> u128 {
    let (a, b) = (mode.height as u32 - 2, mode.width as u32 - 4);
    let range = u32::from(mode.range);
    let mut bits = Bits { value: 0, at: 0 };
    // blockkopf: raster, stufen, eine partition, art der endfarben
    bits.push(range >> 1 | (range & 1) << 4 | a << 5 | b << 7, 11);
    bits.push(0, 2);
    bits.push(if alpha { 12 } else { 8 }, 4);
    for i in 0..if alpha { 4 } else { 3 } {
        bits.push(u32::from(low[i]), 8);
        bits.push(u32::from(high[i]), 8);
    }
    // gewichte stehen rückwärts vom ende her
    bits.value | write_weights(patterns, mode.levels).reverse_bits()
}

pub struct Encoder {
    modes: [Vec<(Mode, Influence)>; 2],
}

impl Encoder {
    pub fn new(width: usize, height: usize) -> Self {
        let fitting = |modes: Vec<Mode>| {
            modes
                .into_iter()
                .filter(|m| m.width <= width && m.height <= height)
                .map(|m| {
                    let map = influence(&m, width, height);
                    (m, map)
                })
                .collect()
        };
        Self {
            modes: [
                fitting(OPAQUE.into_iter().collect()),
                fitting(ALPHA.into_iter().collect()),
            ],
        }
    }

    pub fn block(&self, pixels: &[[u8; 4]]) -> [u8; 16] {
        let first = pixels[0];
        if pixels.iter().all(|p| *p == first) {
            // einfarbig hat ein eigenes, exaktes format
            let mut out = [0xff; 16];
            out[0] = 0xfc;
            out[1] = 0xfd;
            for (i, v) in first.iter().enumerate() {
                out[8 + i * 2] = *v;
                out[9 + i * 2] = *v;
            }
            return out;
        }
        let alpha = pixels.iter().any(|p| p[3] != 255);
        let pixels: Vec<Pixel> = pixels.iter().map(|p| p.map(f32::from)).collect();
        let ends = endpoints(&pixels);
        self.modes[usize::from(alpha)]
            .iter()
            .map(|(mode, map)| try_mode(mode, &pixels, ends, alpha, map))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or([0; 16], |best| best.1.to_le_bytes())
    }
}
