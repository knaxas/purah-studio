use crate::bits::Frame;
use crate::groups::Group;
use crate::tables::Streams;
use crate::zstd::Zstd;

pub struct Vertices {
    pub data: Vec<u8>,
    pub end: usize,
    pub flags: Vec<u32>,
    pub offsets: Vec<usize>,
    pub links: Vec<u64>,
    pub repeats: Vec<u32>,
    pub first: usize,
    pub current: usize,
}

impl Vertices {
    pub fn new(size: usize) -> Self {
        Self {
            data: vec![0; size + 32],
            end: 0,
            flags: Vec::new(),
            offsets: Vec::new(),
            links: Vec::new(),
            repeats: Vec::new(),
            first: 0,
            current: 0,
        }
    }

    fn place(&self, attribute: usize) -> Place {
        let flags = self.flags[attribute];
        let stride = (flags >> 24) as usize;
        Place {
            start: self.offsets[attribute] + self.first * stride,
            stride,
            shift: (flags >> 16 & 0xff) as usize,
            width: (flags >> 8 & 0xff) as usize,
            count: (flags & 7) as usize,
        }
    }
}

#[derive(Clone, Copy)]
struct Place {
    start: usize,
    stride: usize,
    shift: usize,
    width: usize,
    count: usize,
}

type Value = [u32; 4];

impl Place {
    fn mask(&self) -> u32 {
        u32::MAX >> (32 - self.width)
    }

    #[inline]
    fn get(&self, data: &[u8], at: usize) -> Value {
        let mut value = [0; 4];
        for (i, slot) in value.iter_mut().take(self.count).enumerate() {
            let bit = self.shift + i * self.width;
            let from = at + bit / 8;
            let raw = u64::from_le_bytes(data[from..from + 8].try_into().unwrap());
            *slot = (raw >> (bit % 8)) as u32 & self.mask();
        }
        value
    }

    #[inline]
    fn set(&self, data: &mut [u8], at: usize, value: Value) {
        for (i, part) in value.into_iter().take(self.count).enumerate() {
            let bit = self.shift + i * self.width;
            let slot = &mut data[at + bit / 8..][..8];
            let raw = u64::from_le_bytes((&*slot).try_into().unwrap());
            let mask = u64::from(self.mask()) << (bit % 8);
            let part = u64::from(part) << (bit % 8) & mask;
            slot.copy_from_slice(&(raw & !mask | part).to_le_bytes());
        }
    }

    fn signed(&self, value: u32) -> i32 {
        (value << (32 - self.width)) as i32 >> (32 - self.width)
    }
}

struct Source {
    values: std::vec::IntoIter<u16>,
    bytes: usize,
}

impl Source {
    #[inline]
    fn one(&mut self) -> u32 {
        match self.bytes {
            0 => self.values.next().expect("stream too short").into(),
            bytes => (0..bytes).fold(0, |value, i| {
                value | u32::from(self.values.next().expect("stream too short")) << (i * 8)
            }),
        }
    }

    #[inline]
    fn some(&mut self, count: usize) -> Value {
        let mut value = [0; 4];
        value[..count].fill_with(|| self.one());
        value
    }
}

fn zip(a: Value, b: Value, f: impl Fn(u32, u32) -> u32) -> Value {
    std::array::from_fn(|i| f(a[i], b[i]))
}

fn flip(value: Value, signs: u32, exact: bool) -> Value {
    std::array::from_fn(|i| {
        let sign = signs >> i & 1;
        (value[i] ^ sign.wrapping_neg()).wrapping_add(if exact { sign } else { 0 })
    })
}

fn flip_float(value: Value, signs: u32, width: usize) -> Value {
    std::array::from_fn(|i| value[i] ^ (signs >> i & 1) << (width - 1))
}

fn mirror(place: &Place, value: Value, signs: u32, centered: bool) -> Value {
    let size = if centered {
        1 << place.width
    } else {
        place.mask() as i32 >> 1
    };
    let middle = 1i32 << (place.width - 1);
    let mut out = [0i32; 2];
    for (i, slot) in out.iter_mut().enumerate() {
        let part = if centered {
            ((value[i] as i32 - middle) * 2) | 1
        } else {
            place.signed(value[i])
        };
        *slot = if signs >> i & 1 == 1 { -part } else { part };
    }
    if signs >> 2 & 1 == 1 {
        let left = size - out[0].abs() - out[1].abs();
        out = out.map(|part| part + if part < 0 { -left } else { left });
    }
    let done = |part: i32| if centered { (part >> 1) + middle } else { part } as u32;
    [done(out[0]), done(out[1]), 0, 0]
}

fn half_to_float(half: u32) -> f32 {
    let sign = (half & 0x8000) << 16;
    let (exponent, mantissa) = (half >> 10 & 31, half & 0x3ff);
    let bits = match exponent {
        0 => return f32::from_bits(sign | (mantissa as f32 / 16_777_216.0).to_bits()),
        31 => 0x7f80_0000 | mantissa << 13,
        _ => (exponent + 112) << 23 | mantissa << 13,
    };
    f32::from_bits(sign | bits)
}

fn float_to_half(value: f32) -> u32 {
    let bits = value.to_bits();
    let sign = bits >> 16 & 0x8000;
    let value = value.abs();
    if value.is_nan() {
        return sign | 0x7e00;
    }
    if value >= 65520.0 {
        return sign | 0x7c00;
    }
    if value < 6.103_515_6e-5 {
        return sign | (value * 16_777_216.0).round_ties_even() as u32;
    }
    let bits = bits & 0x7fff_ffff;
    let (whole, rest) = (bits >> 13, bits & 0x1fff);
    let up = rest > 0x1000 || rest == 0x1000 && whole & 1 == 1;
    sign | (whole - (112 << 10) + u32::from(up))
}

fn to_float(value: u32, width: usize) -> f32 {
    if width == 16 {
        half_to_float(value)
    } else {
        f32::from_bits(value)
    }
}

fn from_float(value: f32, width: usize) -> u32 {
    if width == 16 {
        float_to_half(value)
    } else {
        value.to_bits()
    }
}

fn float_delta(streams: &mut [Source], guess: Value, count: usize, width: usize) -> Value {
    let small = if width == 16 { 10 } else { 23 };
    let low = (1u32 << small) - 1;
    let sign_bit = 1u32 << (width - 1);
    let mut out = [0; 4];
    for (slot, guess) in out.iter_mut().zip(guess).take(count) {
        let sign = streams[0].one();
        let exponent = streams[if sign != 0 { 2 } else { 1 }].one();
        let mantissa = if exponent + sign == 0 {
            let raw = big_end(streams[3].one(), width);
            ((raw & 1).wrapping_neg() ^ raw >> 1).wrapping_add(guess) & low
        } else {
            big_end(streams[4].one(), width)
        };
        *slot = guess.wrapping_add(exponent << small) & (sign_bit - 1 - low)
            | (guess & sign_bit) ^ (sign << (width - 1))
            | mantissa;
    }
    out
}

fn big_end(value: u32, width: usize) -> u32 {
    if width == 16 {
        value
    } else {
        value.swap_bytes() >> 8
    }
}

type Point = [f32; 3];

fn minus(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unwrap_corner(points: [Point; 3], known: [[f32; 2]; 2], flipped: bool) -> [f32; 2] {
    let [a, b, c] = points;
    let ab = minus(b, a);
    let ac = minus(c, a);
    let length = dot(ab, ab).max(8.0 * f32::EPSILON);
    let ratio = dot(ab, ac) / length;
    let along = minus(std::array::from_fn(|i| a[i] + ab[i] * ratio), a);
    let away = ((dot(ac, ac) - dot(along, along)) / length).max(0.0);
    let x = known[1][0] - known[0][0];
    let y = known[1][1] - known[0][1];
    let (mut dx, mut dy) = (away.sqrt() * -y, away.sqrt() * x);
    if flipped {
        (dx, dy) = (-dx, -dy);
    }
    [x * ratio + known[0][0] + dx, y * ratio + known[0][1] + dy]
}

pub fn decode(
    frame: &mut Frame,
    streams: &mut Streams,
    zstd: &mut Zstd,
    vertices: &mut Vertices,
    groups: &[Group],
    plain: usize,
) {
    let place = vertices.place(vertices.current);
    if plain == 0 {
        walk(vertices, place, groups, |_, _, _| unreachable!());
        return;
    }
    let format = frame.bits[0].read(7);
    let bytes = place.width.div_ceil(8);
    let wide = bytes == 2;
    let mut inputs: Vec<Source> = Vec::new();
    {
        let mut add = |frame: &mut Frame, wide: bool, tables: usize, count: usize, bytes: usize| {
            let values = streams.values(frame, zstd, wide, tables, count);
            inputs.push(Source {
                values: values.into_iter(),
                bytes,
            });
        };
        let floats =
            |frame: &mut Frame, add: &mut dyn FnMut(&mut Frame, bool, usize, usize, usize)| {
                let positive = frame.number() as usize;
                let close = frame.number() as usize;
                let all = place.count * plain;
                add(frame, false, 1, all, 0);
                add(frame, false, 1, positive, 0);
                add(frame, false, 1, all - positive, 0);
                if place.width == 16 {
                    add(frame, true, 1, close, 0);
                    add(frame, true, 1, all - close, 0);
                } else {
                    add(frame, false, 3, close, 3);
                    add(frame, false, 3, all - close, 3);
                }
            };
        let count = place.count;
        match format {
            0..7 => {
                add(frame, wide, 1, plain, 0);
                add(frame, wide, count - 1, plain, 0);
            }
            7..14 => {
                let new = frame.number() as usize;
                add(frame, wide, 1, new, 0);
                add(frame, wide, count - 1, new, 0);
                add(frame, wide, count, plain - new, 0);
            }
            14..28 => add(frame, false, bytes * count, plain, bytes),
            28..60 => {
                let new = frame.number() as usize;
                add(frame, false, bytes * count, new, bytes);
                add(frame, false, bytes * count, plain - new, bytes);
            }
            60..74 => add(frame, wide, count, plain, 0),
            74..92 => {
                let new = frame.number() as usize;
                add(frame, wide, count, new, 0);
                add(frame, wide, count, plain - new, 0);
            }
            92 | 93 | 98 | 99 => floats(frame, &mut add),
            94..98 => {
                let new = frame.number() as usize;
                let linked = frame.number() as usize;
                add(frame, wide, 3, new, 0);
                add(frame, wide, 3, linked, 0);
                add(frame, wide, 3, plain - new - linked, 0);
            }
            100..103 => {
                add(frame, wide, 3, plain, 0);
                add(frame, false, 1, plain, 0);
            }
            103 | 104 => {
                let new = frame.number() as usize;
                add(frame, true, 2, new, 0);
                add(frame, true, 2, plain - new, 0);
                add(frame, false, 1, plain - new, 0);
            }
            105 | 106 => {
                let flips = frame.number() as usize;
                let positive = frame.number() as usize;
                let close = frame.number() as usize;
                let all = place.count * plain;
                add(frame, false, 1, flips, 0);
                add(frame, false, 1, all, 0);
                add(frame, false, 1, positive, 0);
                add(frame, false, 1, all - positive, 0);
                if place.width == 16 {
                    add(frame, true, 1, close, 0);
                    add(frame, true, 1, all - close, 0);
                } else {
                    add(frame, false, 3, close, 3);
                    add(frame, false, 3, all - close, 3);
                }
            }
            107..110 => {
                add(frame, wide, 2, plain, 0);
                add(frame, wide, 1, plain, 0);
                add(frame, false, 1, plain, 0);
            }
            110..113 => {
                let new = frame.number() as usize;
                add(frame, wide, 2, new, 0);
                add(frame, wide, 1, new, 0);
                add(frame, false, 1, new, 0);
                add(frame, wide, 3, plain - new, 0);
            }
            other => panic!("unknown vertex format {other}"),
        }
    }

    let repeats = std::mem::take(&mut vertices.repeats);
    let links = std::mem::take(&mut vertices.links);
    let count = place.count;
    let old = |data: &[u8], at: usize, back: u32| {
        place.get(data, at - (back >> 3) as usize * place.stride)
    };
    let link = |i: usize| {
        let link = links[i];
        [
            (link & 0x3f_ffff) as usize,
            (link >> 22 & 0x1f_ffff) as usize,
            (link >> 43) as usize,
        ]
    };
    let plus = |a: Value, b: Value| zip(a, b, u32::wrapping_add);
    let previous = |data: &[u8], i: usize, at: usize| {
        if i == 0 {
            [0; 4]
        } else {
            place.get(data, at - place.stride)
        }
    };

    match format {
        0..14 => walk(vertices, place, groups, |data, i, at| {
            if format >= 7 && repeats[i] != 0 {
                return plus(old(data, at, repeats[i]), inputs[2].some(count));
            }
            let mut value = [0; 4];
            value[1..count].fill_with(|| inputs[1].one());
            let sum = value.iter().fold(0u32, |sum, &part| sum.wrapping_add(part));
            value[0] = inputs[0].one().wrapping_add(!sum);
            value
        }),
        14..28 => walk(vertices, place, groups, |_, _, _| inputs[0].some(count)),
        28..60 => walk(vertices, place, groups, |data, i, at| {
            let signs = repeats[i];
            if signs == 0 {
                return inputs[0].some(count);
            }
            let from = old(data, at, signs);
            let from = match format {
                28..46 => from,
                46..49 => flip(from, signs, true),
                49..53 => flip(from, signs, false),
                53 | 54 => mirror(&place, from, signs, false),
                55..58 => mirror(&place, from, signs, true),
                _ => flip_float(from, signs, place.width),
            };
            plus(from, inputs[1].some(count))
        }),
        60..88 => walk(vertices, place, groups, |data, i, at| {
            if format >= 74 && repeats[i] != 0 {
                return plus(old(data, at, repeats[i]), inputs[1].some(count));
            }
            plus(previous(data, i, at), inputs[0].some(count))
        }),
        88..92 | 94..98 => walk(vertices, place, groups, |data, i, at| {
            if format >= 94 && repeats[i] != 0 {
                let from = flip(old(data, at, repeats[i]), repeats[i], false);
                return plus(from, inputs[2].some(count));
            }
            let [far, a, b] = link(i);
            if far == 0 {
                return plus(previous(data, i, at), inputs[0].some(count));
            }
            let [far, a, b] = [far, a, b].map(|back| place.get(data, at - back * place.stride));
            plus(
                zip(plus(a, b), far, u32::wrapping_sub),
                inputs[1].some(count),
            )
        }),
        92 | 93 | 98 | 99 => walk(vertices, place, groups, |data, i, at| {
            let guess = if format >= 98 && repeats[i] != 0 {
                flip_float(old(data, at, repeats[i]), repeats[i], place.width)
            } else {
                let [far, a, b] = link(i);
                if far == 0 {
                    previous(data, i, at)
                } else {
                    let [far, a, b] = [far, a, b].map(|back| {
                        place
                            .get(data, at - back * place.stride)
                            .map(|part| to_float(part, place.width))
                    });
                    std::array::from_fn(|k| from_float(a[k] + b[k] - far[k], place.width))
                }
            };
            float_delta(&mut inputs, guess, count, place.width)
        }),
        100..103 => {
            let sides = [frame.byte(), frame.byte()].map(|index| vertices.place(index.into()));
            let most = (place.mask() >> 1) as f32;
            walk(vertices, place, groups, |data, i, _| {
                let [a, b] = sides.map(|side| {
                    let raw = side.get(data, side.start + i * side.stride);
                    let most = (side.mask() >> 1) as f32;
                    [0, 1, 2].map(|k| side.signed(raw[k]) as f32 / most)
                });
                let mut cross = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                let squared = dot(cross, cross);
                let least = 8.0 * f32::EPSILON;
                if squared > least * least {
                    cross = cross.map(|part| part / squared.sqrt());
                }
                let sign = inputs[1].one().wrapping_neg();
                let guess =
                    cross.map(|part| ((part * most) as i32 as u32 ^ sign).wrapping_sub(sign));
                plus([guess[0], guess[1], guess[2], 0], inputs[0].some(3))
            });
        }
        103..107 => {
            let pick = frame.bits[0].read(5);
            let near = vertices.place((pick >> 1) as usize);
            let float_near = pick & 1 == 1;
            walk(vertices, place, groups, |data, i, at| {
                if links[i] == 0 {
                    let from = previous(data, i, at);
                    return if format < 105 {
                        plus(from, inputs[0].some(2))
                    } else {
                        float_delta(&mut inputs[1..], from, 2, place.width)
                    };
                }
                let [_, a, b] = link(i);
                let points = [a, b, 0].map(|back| {
                    let raw = near.get(data, near.start + (i - back) * near.stride);
                    [0, 1, 2].map(|k| {
                        if float_near {
                            to_float(raw[k], near.width)
                        } else {
                            raw[k] as f32
                        }
                    })
                });
                let known = [a, b].map(|back| {
                    let raw = place.get(data, at - back * place.stride);
                    [0, 1].map(|k| match format {
                        103 => raw[k] as u16 as i16 as f32,
                        104 => raw[k] as f32,
                        _ => to_float(raw[k], place.width),
                    })
                });
                let flipped = inputs[if format < 105 { 2 } else { 0 }].one() != 0;
                let guess = unwrap_corner(points, known, flipped);
                if format < 105 {
                    let guess = guess.map(|part| part.round_ties_even() as i32 as u32);
                    plus([guess[0], guess[1], 0, 0], inputs[1].some(2))
                } else {
                    let guess = guess.map(|part| from_float(part, place.width));
                    float_delta(&mut inputs[1..], [guess[0], guess[1], 0, 0], 2, place.width)
                }
            });
        }
        _ => {
            let most = i64::from(place.mask() >> 1);
            walk(vertices, place, groups, |data, i, at| {
                if format >= 110 && repeats[i] != 0 {
                    let from = flip(old(data, at, repeats[i]), repeats[i], true);
                    return plus(from, inputs[3].some(3));
                }
                let [x, y, ..] = inputs[0].some(2);
                let [a, b] = [x, y].map(|part| i64::from(place.signed(part)));
                let left = (most * most - a * a - b * b).max(0) as f32;
                let z = (left.sqrt().round_ties_even() as u32).wrapping_add(inputs[1].one());
                let z = if inputs[2].one() == 1 {
                    z.wrapping_neg()
                } else {
                    z
                };
                [x, y, z, 0]
            });
        }
    }
    vertices.repeats = repeats;
    vertices.links = links;
}

fn walk(
    vertices: &mut Vertices,
    place: Place,
    groups: &[Group],
    mut next: impl FnMut(&[u8], usize, usize) -> Value,
) {
    let data = &mut vertices.data;
    let mut i = 0;
    for group in groups {
        for _ in 0..group.plain {
            let at = place.start + i * place.stride;
            let value = next(data, i, at);
            place.set(data, at, value);
            i += 1;
        }
        for _ in 0..group.copies {
            let at = place.start + i * place.stride;
            let value = place.get(data, at - group.back);
            place.set(data, at, value);
            i += 1;
        }
    }
}
