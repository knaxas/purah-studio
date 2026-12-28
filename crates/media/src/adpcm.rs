/// DSP-ADPCM: 14 Werte in 8 Byte, das erste sagt, wie geraten wird und wie groß die Schritte sind
pub const SAMPLES: usize = 14;

pub type Coefficients = [[i16; 2]; 8];

pub fn size(samples: usize) -> usize {
    samples.div_ceil(SAMPLES) * 8
}

fn predict(c: [i16; 2], h1: i32, h2: i32) -> i32 {
    i32::from(c[0]) * h1 + i32::from(c[1]) * h2
}

fn clamp(v: i32) -> i32 {
    v.clamp(-32768, 32767)
}

pub fn decode(data: &[u8], coefficients: &Coefficients, samples: usize) -> Vec<i16> {
    let mut out = Vec::with_capacity(samples);
    let (mut h1, mut h2) = (0, 0);
    for frame in data.as_chunks::<8>().0 {
        let c = coefficients[usize::from(frame[0] >> 4 & 7)];
        let shift = u32::from(frame[0] & 15);
        for i in 0..SAMPLES {
            if out.len() == samples {
                return out;
            }
            let byte = frame[1 + i / 2];
            let nibble = if i % 2 == 0 { byte >> 4 } else { byte & 15 };
            let nibble = i32::from((nibble << 4) as i8 >> 4);
            let base = predict(c, h1, h2) + 1024;
            let v = clamp((base + ((nibble << shift) << 11)) >> 11);
            (h2, h1) = (h1, v);
            out.push(v as i16);
        }
    }
    out
}

/// Acht Vorhersagen suchen, die zusammen gut zum ganzen Klang passen
pub fn coefficients(samples: &[i16]) -> Coefficients {
    struct Frame {
        r00: f64,
        r: [f64; 2],
        m: [f64; 3],
    }
    let frames: Vec<Frame> = samples
        .as_chunks::<SAMPLES>()
        .0
        .iter()
        .enumerate()
        .map(|(n, frame)| {
            let at = n * SAMPLES;
            let mut f = Frame {
                r00: 1.0,
                r: [0.0; 2],
                m: [0.0; 3],
            };
            for (i, x) in frame.iter().enumerate() {
                let before = |k: usize| {
                    (at + i)
                        .checked_sub(k)
                        .map_or(0.0, |p| f64::from(samples[p]))
                };
                let (x, a, b) = (f64::from(*x), before(1), before(2));
                f.r00 += x * x;
                f.r[0] += x * a;
                f.r[1] += x * b;
                f.m[0] += a * a;
                f.m[1] += a * b;
                f.m[2] += b * b;
            }
            // leise stellen sollen genauso zählen
            let scale = 1.0 / f.r00;
            f.r = f.r.map(|v| v * scale);
            f.m = f.m.map(|v| v * scale);
            f.r00 = 1.0;
            f
        })
        .collect();
    let mut sets = [
        [0.0, 0.0],
        [0.6, 0.0],
        [0.95, 0.0],
        [1.3, -0.4],
        [1.6, -0.7],
        [1.8, -0.85],
        [1.95, -0.96],
        [-0.5, -0.3],
    ];
    let error = |f: &Frame, [a, b]: [f64; 2]| {
        f.r00 - 2.0 * (a * f.r[0] + b * f.r[1])
            + a * a * f.m[0]
            + 2.0 * a * b * f.m[1]
            + b * b * f.m[2]
    };
    for _ in 0..12 {
        let mut sums = [[0.0f64; 5]; 8];
        for f in &frames {
            let best = (0..8).min_by(|x, y| error(f, sets[*x]).total_cmp(&error(f, sets[*y])));
            let sum = &mut sums[best.unwrap_or(0)];
            for (s, v) in sum.iter_mut().zip([f.r[0], f.r[1], f.m[0], f.m[1], f.m[2]]) {
                *s += v;
            }
        }
        for (set, [r0, r1, m0, m1, m2]) in sets.iter_mut().zip(sums) {
            let det = m0 * m2 - m1 * m1;
            if det > 1e-9 * m0 * m2 && det > 0.0 {
                let next = [(r0 * m2 - r1 * m1) / det, (r1 * m0 - r0 * m1) / det];
                *set = next.map(|v| v.clamp(-3.9, 3.9));
            }
        }
    }
    sets.map(|s| s.map(|v| (v * 2048.0).round() as i16))
}

pub fn encode(samples: &[i16], coefficients: &Coefficients) -> Vec<u8> {
    let mut out = Vec::with_capacity(size(samples.len()));
    let mut history = (0, 0);
    for frame in samples.chunks(SAMPLES) {
        let mut best = (i64::MAX, [0; 8], history);
        for (index, c) in coefficients.iter().enumerate() {
            // grobe schrittweite aus dem größten fehler, dann noch zwei drumrum probieren
            let (mut h1, mut h2) = history;
            let mut worst = 0;
            for x in frame {
                let x = i32::from(*x);
                worst = worst.max((x - ((predict(*c, h1, h2) + 1024) >> 11)).abs());
                (h2, h1) = (h1, x);
            }
            let start = (0..12).find(|s| worst <= 7 << s).unwrap_or(12);
            for shift in start.max(1) - 1..=(start + 1).min(12) {
                let (mut h1, mut h2) = history;
                let mut block = [0; 8];
                block[0] = (index as u8) << 4 | shift as u8;
                let mut error = 0i64;
                for (i, x) in frame.iter().enumerate() {
                    let base = predict(*c, h1, h2) + 1024;
                    let wanted = (i32::from(*x) << 11) - base + 1024;
                    let nibble = ((wanted + ((1 << shift) << 10)) >> (11 + shift)).clamp(-8, 7);
                    let v = clamp((base + ((nibble << shift) << 11)) >> 11);
                    error += i64::from(v - i32::from(*x)).pow(2);
                    (h2, h1) = (h1, v);
                    let half = (nibble & 15) as u8;
                    block[1 + i / 2] |= if i % 2 == 0 { half << 4 } else { half };
                }
                if error < best.0 {
                    best = (error, block, (h1, h2));
                }
            }
        }
        out.extend(best.1);
        history = best.2;
    }
    out
}
