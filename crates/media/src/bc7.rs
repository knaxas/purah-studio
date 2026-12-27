//! BC7, aber nur zwei der acht Modi: 6 für fast alles, 5 wenn die Deckkraft ihr eigenes Ding macht
const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

type Color = [f32; 4];

fn mix(a: [i32; 4], b: [i32; 4], weight: i32) -> [i32; 4] {
    std::array::from_fn(|c| (a[c] * (64 - weight) + b[c] * weight + 32) >> 6)
}

/// Sieben Bit pro Wert, das achte teilen sich alle vier.
fn pack(color: Color, bit: i32) -> [i32; 4] {
    color.map(|v| ((v - bit as f32) / 2.0).round().clamp(0.0, 127.0) as i32)
}

fn open(packed: [i32; 4], bit: i32) -> [i32; 4] {
    packed.map(|v| v << 1 | bit)
}

fn choose(pixels: &[[u8; 4]; 16], a: [i32; 4], b: [i32; 4]) -> (i32, [usize; 16]) {
    let steps = WEIGHTS.map(|w| mix(a, b, w));
    let mut total = 0;
    let picks = pixels.map(|p| {
        let error = |s: &[i32; 4]| -> i32 { (0..4).map(|c| (s[c] - i32::from(p[c])).pow(2)).sum() };
        let best = (0..16).min_by_key(|i| error(&steps[*i])).unwrap_or(0);
        total += error(&steps[best]);
        best
    });
    (total, picks)
}

/// Richtung, in der sich die Farben am meisten unterscheiden
fn line(points: &[Color; 16]) -> (Color, Color) {
    let middle: Color = std::array::from_fn(|c| points.iter().map(|p| p[c]).sum::<f32>() / 16.0);
    let mut spread = [[0.0f32; 4]; 4];
    for p in points {
        for (i, row) in spread.iter_mut().enumerate() {
            for (k, v) in row.iter_mut().enumerate() {
                *v += (p[i] - middle[i]) * (p[k] - middle[k]);
            }
        }
    }
    let mut axis = [1.0f32, 0.9, 1.1, 0.8];
    for _ in 0..8 {
        let next: Color =
            std::array::from_fn(|i| spread[i].iter().zip(&axis).map(|(a, b)| a * b).sum());
        let length = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length < 1e-6 {
            return (middle, middle);
        }
        axis = next.map(|v| v / length);
    }
    let place = |p: &Color| -> f32 { (0..4).map(|c| (p[c] - middle[c]) * axis[c]).sum() };
    let low = points.iter().map(place).fold(f32::MAX, f32::min);
    let high = points.iter().map(place).fold(f32::MIN, f32::max);
    let at = |t: f32| -> Color { std::array::from_fn(|c| middle[c] + axis[c] * t) };
    (at(low), at(high))
}

/// Beste Enden zu schon verteilten Stufen, klassische Ausgleichsrechnung
fn refine(points: &[Color; 16], picks: &[usize; 16]) -> Option<(Color, Color)> {
    let (mut aa, mut ab, mut bb) = (0.0f32, 0.0, 0.0);
    let (mut pa, mut pb) = ([0.0f32; 4], [0.0f32; 4]);
    for (p, i) in points.iter().zip(picks) {
        let b = WEIGHTS[*i] as f32 / 64.0;
        let a = 1.0 - b;
        aa += a * a;
        ab += a * b;
        bb += b * b;
        for c in 0..4 {
            pa[c] += p[c] * a;
            pb[c] += p[c] * b;
        }
    }
    let divisor = aa * bb - ab * ab;
    if divisor.abs() < 1e-4 {
        return None;
    }
    let first = std::array::from_fn(|c| (pa[c] * bb - pb[c] * ab) / divisor);
    let second = std::array::from_fn(|c| (pb[c] * aa - pa[c] * ab) / divisor);
    Some((first, second))
}

/// Vier Farbstufen und davon getrennt vier Stufen Deckkraft
fn separate(pixels: &[[u8; 4]; 16]) -> (i32, [u8; 16]) {
    const STEPS: [i32; 4] = [0, 21, 43, 64];
    let visible = pixels.iter().filter(|p| p[3] > 0);
    let some = visible.copied().next().unwrap_or(pixels[0]);
    // was unsichtbar ist, soll den verlauf nicht versauen
    let points = pixels.map(|p| {
        let [r, g, b, _] = if p[3] == 0 { some } else { p };
        [f32::from(r), f32::from(g), f32::from(b), 0.0]
    });
    let (first, second) = line(&points);
    let pack = |c: Color| c.map(|v| (v * 127.0 / 255.0).round().clamp(0.0, 127.0) as i32);
    let open = |c: [i32; 4]| c.map(|v| v << 1 | v >> 6);
    let (mut a, mut b) = (pack(first), pack(second));
    let alphas = pixels.map(|p| i32::from(p[3]));
    let mut low = alphas.iter().copied().min().unwrap_or(0);
    let mut high = alphas.iter().copied().max().unwrap_or(0);
    let mut total = 0;
    let colors = STEPS.map(|w| mix(open(a), open(b), w));
    let mut picks: [usize; 16] = std::array::from_fn(|i| {
        let error = |k: usize| -> i32 {
            let c = (0..3).map(|c| (colors[k][c] - points[i][c] as i32).pow(2));
            c.sum()
        };
        let best = (0..4).min_by_key(|k| error(*k)).unwrap_or(0);
        if alphas[i] > 0 {
            total += error(best);
        }
        best
    });
    let levels = STEPS.map(|w| (low * (64 - w) + high * w + 32) >> 6);
    let mut depths = alphas.map(|v| {
        let error = |k: usize| (levels[k] - v).pow(2);
        let best = (0..4).min_by_key(|k| error(*k)).unwrap_or(0);
        total += error(best);
        best
    });
    if picks[0] > 1 {
        (a, b) = (b, a);
        picks = picks.map(|p| 3 - p);
    }
    if depths[0] > 1 {
        (low, high) = (high, low);
        depths = depths.map(|p| 3 - p);
    }
    let mut out = Bits(1 << 5, 8);
    for c in 0..3 {
        out.put(a[c] as usize, 7);
        out.put(b[c] as usize, 7);
    }
    out.put(low as usize, 8);
    out.put(high as usize, 8);
    for list in [picks, depths] {
        for (i, pick) in list.into_iter().enumerate() {
            out.put(pick, if i == 0 { 1 } else { 2 });
        }
    }
    (total, out.0.to_le_bytes())
}

struct Bits(u128, u32);

impl Bits {
    fn put(&mut self, value: usize, bits: u32) {
        self.0 |= (value as u128) << self.1;
        self.1 += bits;
    }
}

pub fn block(pixels: &[[u8; 4]; 16]) -> [u8; 16] {
    let points = pixels.map(|p| p.map(f32::from));
    let mut ends = line(&points);
    let mut best = (i32::MAX, [0; 4], [0; 4], 0, 0, [0; 16]);
    for _ in 0..3 {
        for bits in 0..4 {
            let (one, two) = (bits & 1, bits >> 1);
            let (a, b) = (pack(ends.0, one), pack(ends.1, two));
            let (error, picks) = choose(pixels, open(a, one), open(b, two));
            if error < best.0 {
                best = (error, a, b, one, two, picks);
            }
        }
        match refine(&points, &best.5) {
            Some(next) => ends = next,
            None => break,
        }
    }
    let (error, mut a, mut b, mut one, mut two, mut picks) = best;
    if pixels.iter().any(|p| p[3] != pixels[0][3]) {
        let other = separate(pixels);
        if other.0 < error {
            return other.1;
        }
    }
    // vom ersten pixel fehlt das oberste bit, das muss also null sein
    if picks[0] > 7 {
        (a, b) = (b, a);
        (one, two) = (two, one);
        picks = picks.map(|p| 15 - p);
    }
    let mut out = Bits(1 << 6, 7);
    for c in 0..4 {
        out.put(a[c] as usize, 7);
        out.put(b[c] as usize, 7);
    }
    out.put(one as usize, 1);
    out.put(two as usize, 1);
    for (i, pick) in picks.into_iter().enumerate() {
        out.put(pick, if i == 0 { 3 } else { 4 });
    }
    out.0.to_le_bytes()
}
