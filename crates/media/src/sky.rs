//! Vorberechnete Himmelsfarben (`.skybin`): Durchlass, Streuung und Umgebungslicht als Kommazahlen
use crate::{Result, fail, image::Image};

const WIDTH: usize = 256;
const PIXEL: usize = 8;
const CLEAR: usize = 256 * 64;
const SLICE: [usize; 2] = [32, 128];
const SCATTER: usize = SLICE[0] * SLICE[1] * 32;
const LIGHT: usize = 64;

/// Kommazahl mit 16 Bit
fn half(v: u16) -> f32 {
    let (power, rest) = (i32::from(v >> 10 & 31), f32::from(v & 1023));
    let size = match power {
        0 => rest * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1024.0 + rest) * 2f32.powi(power - 25),
    };
    if v >> 15 == 1 { -size } else { size }
}

fn to_half(v: f32) -> u16 {
    // unter dem kleinsten wert wird es einfach null
    let v = v.clamp(0.0, 65504.0);
    if v < 6.2e-5 {
        return (v * 2f32.powi(24)).round() as u16;
    }
    let bits = v.to_bits() + 0x1000;
    ((bits >> 13) - (112 << 10)) as u16
}

/// Eine Tabelle: wo sie in der Datei anfängt, wo im Bild, wie groß, und der hellste Wert
struct Table {
    from: usize,
    top: usize,
    left: usize,
    size: [usize; 2],
    most: f32,
}

const HEIGHT: usize = 64 + SLICE[1] * 4 + LIGHT;

fn color(p: &[u8; PIXEL]) -> [f32; 3] {
    [0, 2, 4].map(|i| half(u16::from_le_bytes([p[i], p[i + 1]])))
}

/// Alle drei Tabellen untereinander. Jede ist anders hell, also wird sie auf ihren hellsten Wert gestreckt.
fn tables(pixels: &[[u8; PIXEL]]) -> Vec<Table> {
    let most = |from: usize, count: usize| {
        let part = pixels[from..from + count].iter();
        part.flat_map(color).fold(1e-6, f32::max)
    };
    let mut out = vec![Table {
        from: 0,
        top: 0,
        left: 0,
        size: [WIDTH, 64],
        most: most(0, CLEAR),
    }];
    let bright = most(CLEAR, SCATTER);
    out.extend((0..32).map(|i| Table {
        from: CLEAR + i * SLICE[0] * SLICE[1],
        top: 64 + i / 8 * SLICE[1],
        left: i % 8 * SLICE[0],
        size: SLICE,
        most: bright,
    }));
    let last = CLEAR + SCATTER;
    out.push(Table {
        from: last,
        top: HEIGHT - LIGHT,
        left: 0,
        size: [LIGHT, LIGHT],
        most: most(last, LIGHT * LIGHT),
    });
    out
}

impl Table {
    fn places(&self) -> impl Iterator<Item = (usize, usize)> {
        let [w, h] = self.size;
        let (from, top, left) = (self.from, self.top, self.left);
        (0..w * h).map(move |i| (from + i, ((top + i / w) * WIDTH + left + i % w) * 4))
    }

    fn shown(&self, v: f32) -> u8 {
        ((v / self.most).powf(1.0 / 2.2) * 255.0).round() as u8
    }
}

/// Gibt es nur in genau einer Größe und ohne Kennung.
pub fn read(data: &[u8]) -> Option<Image> {
    if data.len() != (CLEAR + SCATTER + LIGHT * LIGHT) * PIXEL {
        return None;
    }
    let (pixels, _) = data.as_chunks::<PIXEL>();
    if pixels
        .iter()
        .flat_map(color)
        .any(|v| !(0.0..=1000.0).contains(&v))
    {
        return None;
    }
    let mut rgba = [0, 0, 0, 255].repeat(WIDTH * HEIGHT);
    for table in tables(pixels) {
        for (from, to) in table.places() {
            for (k, v) in color(&pixels[from]).into_iter().enumerate() {
                rgba[to + k] = table.shown(v);
            }
        }
    }
    Some(Image {
        width: WIDTH,
        height: HEIGHT,
        rgba,
    })
}

/// Was im Bild gleich geblieben ist, behält seinen genauen Wert.
pub fn replace(data: &[u8], image: &Image) -> Result<Vec<u8>> {
    if read(data).is_none() {
        return fail("This is no sky");
    }
    if [image.width, image.height] != [WIDTH, HEIGHT] {
        return fail(format!("A picture with {WIDTH} x {HEIGHT} is needed"));
    }
    let (pixels, _) = data.as_chunks::<PIXEL>();
    let mut out = data.to_vec();
    for table in tables(pixels) {
        for (from, to) in table.places() {
            for (k, old) in color(&pixels[from]).into_iter().enumerate() {
                let new = image.rgba[to + k];
                if new != table.shown(old) {
                    let value = (f32::from(new) / 255.0).powf(2.2) * table.most;
                    let at = from * PIXEL + k * 2;
                    out[at..at + 2].copy_from_slice(&to_half(value).to_le_bytes());
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_floats() {
        for (raw, value) in [
            (0, 0.0),
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x0001, 5.960_464_5e-8),
        ] {
            assert_eq!(half(raw), value);
        }
        for raw in [0u16, 1, 0x0200, 0x0400, 0x3c00, 0x5bff, 0x3555] {
            assert_eq!(to_half(half(raw)), raw);
        }
        assert!(read(&[0; 100]).is_none());
        let sky = read(&vec![0; 1_212_416]).unwrap();
        assert_eq!((sky.width, sky.height), (256, 640));

        let mut data = vec![0; 1_212_416];
        data[..2].copy_from_slice(&0x4000u16.to_le_bytes());
        let mut image = read(&data).unwrap();
        assert_eq!(replace(&data, &image).unwrap(), data);
        image.rgba[4] = 255;
        let new = replace(&data, &image).unwrap();
        assert_eq!(new[8..10], 0x4000u16.to_le_bytes());
    }
}
