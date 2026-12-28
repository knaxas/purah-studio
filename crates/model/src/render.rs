//! Zeichnet ohne Grafikkarte. Das reicht für eine Vorschau locker und läuft überall gleich.
use crate::math::{self, Matrix, Vec3};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub map: Vec<[f32; 2]>,
    pub triangles: Vec<u32>,
    pub color: [f32; 3],
    /// Farbe je Punkt, zum Beispiel fürs Gelände
    pub colors: Vec<[f32; 3]>,
    pub texture: Option<usize>,
    /// Pixel mit kleinerer Deckkraft fallen weg
    pub cutout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
}

const ANGLE: f32 = 0.7;

impl Camera {
    pub fn around(low: Vec3, high: Vec3) -> Self {
        let size = math::sub(high, low);
        let radius = (math::dot(size, size).sqrt() / 2.0).max(0.01);
        Self {
            target: std::array::from_fn(|k| (low[k] + high[k]) / 2.0),
            distance: radius / (ANGLE / 2.0).sin() * 1.05,
            yaw: 0.6,
            pitch: 0.25,
        }
    }

    /// Zeilen: rechts, oben, nach hinten
    pub fn view(&self) -> Matrix {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let back = [sy * cp, sp, cy * cp];
        let right = [cy, 0.0, -sy];
        let up = math::cross(back, right);
        let eye: Vec3 = std::array::from_fn(|k| self.target[k] + back[k] * self.distance);
        [right, up, back].map(|v| [v[0], v[1], v[2], -math::dot(v, eye)])
    }

    pub fn eye(&self) -> Vec3 {
        let back = self.view()[2];
        std::array::from_fn(|k| self.target[k] + back[k] * self.distance)
    }

    fn scale(height: f32) -> f32 {
        height / 2.0 / (ANGLE / 2.0).tan()
    }

    fn near(&self) -> f32 {
        (self.distance * 0.002).max(0.001)
    }

    /// Wo ein Punkt im Bild landet, dahinter seine Entfernung
    pub fn project(&self, size: [usize; 2], p: Vec3) -> Option<[f32; 3]> {
        let [x, y, z] = math::point(&self.view(), p);
        let scale = Self::scale(size[1] as f32);
        (-z > self.near()).then(|| {
            [
                size[0] as f32 / 2.0 + x / -z * scale,
                size[1] as f32 / 2.0 - y / -z * scale,
                -z,
            ]
        })
    }

    /// Verschiebt den Blickpunkt um so viele Pixel.
    pub fn pan(&mut self, height: f32, x: f32, y: f32) {
        let view = self.view();
        let step = self.distance / Self::scale(height);
        for k in 0..3 {
            self.target[k] += (-view[0][k] * x + view[1][k] * y) * step;
        }
    }

    /// In welche Richtung man schaut, wenn man durch diesen Pixel guckt
    pub fn ray(&self, size: [usize; 2], x: f32, y: f32) -> Vec3 {
        let view = self.view();
        let scale = Self::scale(size[1] as f32);
        let right = (x - size[0] as f32 / 2.0) / scale;
        let up = (size[1] as f32 / 2.0 - y) / scale;
        math::normalize(std::array::from_fn(|k| {
            view[0][k] * right + view[1][k] * up - view[2][k]
        }))
    }
}

/// Die gleiche Textur in immer kleiner, gegen Flimmern
pub struct Levels(Vec<Texture>);

impl Levels {
    pub fn new(texture: Texture) -> Self {
        let mut levels = vec![texture];
        while let Some(last) = levels.last().filter(|t| t.width > 1 || t.height > 1) {
            let (width, height) = ((last.width / 2).max(1), (last.height / 2).max(1));
            let mut rgba = Vec::with_capacity(width * height * 4);
            for y in 0..height {
                for x in 0..width {
                    for c in 0..4 {
                        let mut sum = 0;
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let sx = (x * 2 + dx).min(last.width - 1);
                            let sy = (y * 2 + dy).min(last.height - 1);
                            sum += u32::from(last.rgba[(sy * last.width + sx) * 4 + c]);
                        }
                        rgba.push((sum / 4) as u8);
                    }
                }
            }
            levels.push(Texture {
                width,
                height,
                rgba,
            });
        }
        Self(levels)
    }

    fn sample(&self, level: usize, u: f32, v: f32) -> [f32; 4] {
        let t = &self.0[level.min(self.0.len() - 1)];
        let x = (u - u.floor()) * t.width as f32 - 0.5;
        let y = (v - v.floor()) * t.height as f32 - 0.5;
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (x0, y0) = (x.floor() as i32, y.floor() as i32);
        let read = |x: i32, y: i32| {
            let x = x.rem_euclid(t.width as i32) as usize;
            let y = y.rem_euclid(t.height as i32) as usize;
            let at = (y * t.width + x) * 4;
            [0, 1, 2, 3].map(|c| f32::from(t.rgba[at + c]) / 255.0)
        };
        let (a, b) = (read(x0, y0), read(x0 + 1, y0));
        let (c, d) = (read(x0, y0 + 1), read(x0 + 1, y0 + 1));
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            top + (bottom - top) * fy
        })
    }
}

#[derive(Clone, Copy)]
struct Corner {
    at: Vec3,
    normal: Vec3,
    map: [f32; 2],
    color: Vec3,
}

impl Corner {
    fn between(&self, other: &Self, t: f32) -> Self {
        let mix = |a: Vec3, b: Vec3| std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
        Self {
            at: mix(self.at, other.at),
            normal: mix(self.normal, other.normal),
            map: std::array::from_fn(|k| self.map[k] + (other.map[k] - self.map[k]) * t),
            color: mix(self.color, other.color),
        }
    }
}

struct Flat {
    /// Pixel x, y und 1 durch Entfernung
    screen: [Vec3; 3],
    corners: [Corner; 3],
    mesh: usize,
    level: usize,
}

/// Liefert RGBA. Der Hintergrund bleibt durchsichtig.
pub fn draw(meshes: &[Mesh], textures: &[Levels], camera: &Camera, size: [usize; 2]) -> Vec<u8> {
    let [width, height] = size;
    let mut pixels = vec![0u8; width * height * 4];
    if width == 0 || height == 0 {
        return pixels;
    }
    let view = camera.view();
    let (near, scale) = (camera.near(), Camera::scale(height as f32));
    let mut flats = Vec::new();
    for (index, mesh) in meshes.iter().enumerate() {
        let moved: Vec<Vec3> = mesh.points.iter().map(|p| math::point(&view, *p)).collect();
        for &corners in mesh.triangles.as_chunks::<3>().0 {
            let corner = |i: u32| {
                let i = i as usize;
                Some(Corner {
                    at: *moved.get(i)?,
                    normal: mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                    map: mesh.map.get(i).copied().unwrap_or_default(),
                    color: mesh.colors.get(i).copied().unwrap_or(mesh.color),
                })
            };
            let [Some(a), Some(b), Some(c)] = corners.map(corner) else {
                continue;
            };
            clip([a, b, c], near, |corners| {
                let screen = corners.map(|c| {
                    let near = 1.0 / -c.at[2];
                    [
                        width as f32 / 2.0 + c.at[0] * near * scale,
                        height as f32 / 2.0 - c.at[1] * near * scale,
                        near,
                    ]
                });
                let outside = |k: usize, end: f32| {
                    screen.iter().all(|s| s[k] < 0.0) || screen.iter().all(|s| s[k] > end)
                };
                if outside(0, width as f32) || outside(1, height as f32) {
                    return;
                }
                let mut level = 0;
                if let Some(texture) = mesh.texture.and_then(|t| textures.get(t)) {
                    let first = &texture.0[0];
                    let [m0, m1, m2] = corners.map(|c| c.map);
                    let texels = cross2(m0, m1, m2).abs() * (first.width * first.height) as f32;
                    let [s0, s1, s2] = screen.map(|s| [s[0], s[1]]);
                    let area = cross2(s0, s1, s2).abs().max(1e-6);
                    level = ((texels / area).max(1.0).log2() / 2.0).round() as usize;
                }
                flats.push(Flat {
                    screen,
                    corners,
                    mesh: index,
                    level,
                });
            });
        }
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    let rows = height.div_ceil(threads * 3).max(1);
    let bands = pixels.chunks_mut(rows * width * 4).enumerate();
    let bands = std::sync::Mutex::new(bands);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let next = bands.lock().ok().and_then(|mut bands| bands.next());
                    let Some((i, band)) = next else { break };
                    paint(&flats, meshes, textures, &view, width, i * rows, band);
                }
            });
        }
    });
    pixels
}

fn cross2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Schneidet ab, was hinter der Kamera liegt.
fn clip(corners: [Corner; 3], near: f32, mut out: impl FnMut([Corner; 3])) {
    let inside = |c: &Corner| -c.at[2] > near;
    let count = corners.iter().filter(|c| inside(c)).count();
    if count == 3 {
        return out(corners);
    }
    if count == 0 {
        return;
    }
    let mut list = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (&corners[i], &corners[(i + 1) % 3]);
        if inside(a) {
            list.push(*a);
        }
        if inside(a) != inside(b) {
            let t = (-near * 1.0001 - a.at[2]) / (b.at[2] - a.at[2]);
            list.push(a.between(b, t));
        }
    }
    for i in 1..list.len() - 1 {
        out([list[0], list[i], list[i + 1]]);
    }
}

fn paint(
    flats: &[Flat],
    meshes: &[Mesh],
    textures: &[Levels],
    view: &Matrix,
    width: usize,
    top: usize,
    band: &mut [u8],
) {
    let rows = band.len() / 4 / width;
    let mut depth = vec![0.0f32; width * rows];
    // licht kommt schräg von der kamera
    let light = math::normalize(std::array::from_fn(|k| {
        view[2][k] + view[1][k] * 0.6 + view[0][k] * 0.4
    }));
    for flat in flats {
        let [a, b, c] = flat.screen;
        let area = cross2([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
        if area.abs() < 1e-9 || !area.is_finite() {
            continue;
        }
        let range = |k: usize, start: usize, end: usize| {
            let low = a[k].min(b[k]).min(c[k]).floor().max(start as f32) as usize;
            let high = (a[k].max(b[k]).max(c[k]).ceil() as isize).clamp(0, end as isize) as usize;
            low..high
        };
        let columns = range(0, 0, width);
        let texture = meshes[flat.mesh].texture.and_then(|t| textures.get(t));
        for y in range(1, top, top + rows) {
            for x in columns.clone() {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let u = cross2([b[0], b[1]], [c[0], c[1]], p) / area;
                let v = cross2([c[0], c[1]], [a[0], a[1]], p) / area;
                let w = 1.0 - u - v;
                if u < 0.0 || v < 0.0 || w < 0.0 {
                    continue;
                }
                let near = u * a[2] + v * b[2] + w * c[2];
                let slot = (y - top) * width + x;
                if near <= depth[slot] {
                    continue;
                }
                let parts = [u * a[2] / near, v * b[2] / near, w * c[2] / near];
                let mix = |pick: fn(&Corner) -> Vec3| -> Vec3 {
                    let all = [0, 1, 2].map(|i| pick(&flat.corners[i]));
                    std::array::from_fn(|k| (0..3).map(|i| all[i][k] * parts[i]).sum())
                };
                let mut color = mix(|c| c.color);
                if let Some(texture) = texture {
                    let [u, v, _] = mix(|c| [c.map[0], c.map[1], 0.0]);
                    let texel = texture.sample(flat.level, u, v);
                    if meshes[flat.mesh].cutout && texel[3] < 0.5 {
                        continue;
                    }
                    for k in 0..3 {
                        color[k] *= texel[k];
                    }
                }
                depth[slot] = near;
                let normal = math::normalize(mix(|c| c.normal));
                let bright = 0.35 + 0.65 * math::dot(normal, light).abs();
                let at = slot * 4;
                for k in 0..3 {
                    band[at + k] = (color[k] * bright * 255.0).clamp(0.0, 255.0) as u8;
                }
                band[at + 3] = 255;
            }
        }
    }
}
