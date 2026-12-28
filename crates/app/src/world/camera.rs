use model::math::{self, Vec3};

/// Fliegt frei herum. Bei `yaw` 0 geht der Blick nach Norden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

/// So viel vom Bild ist es von der Mitte nach oben, wenn etwas einen Meter weg ist.
const HALF: f32 = 0.466;

pub fn add(a: Vec3, b: Vec3, much: f32) -> Vec3 {
    std::array::from_fn(|k| a[k] + b[k] * much)
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        [sy * cp, sp, -cy * cp]
    }

    pub fn right(&self) -> Vec3 {
        [self.yaw.cos(), 0.0, self.yaw.sin()]
    }

    pub fn up(&self) -> Vec3 {
        math::cross(self.right(), self.forward())
    }

    pub fn turn(&mut self, x: f32, y: f32) {
        self.yaw = (self.yaw + x * 0.004).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - y * 0.004).clamp(-1.55, 1.55);
    }

    /// Schaut aus dieser Entfernung auf einen Punkt, die Richtung bleibt.
    pub fn look_at(&mut self, target: Vec3, distance: f32) {
        self.eye = add(target, self.forward(), -distance);
    }

    /// Pixel pro Meter bei einem Meter Abstand
    pub fn focal(height: f32) -> f32 {
        height / 2.0 / HALF
    }

    /// Bildpunkt und wie weit weg, `None` hinter der Kamera
    pub fn project(&self, [w, h]: [f32; 2], p: Vec3) -> Option<[f32; 3]> {
        let way = math::sub(p, self.eye);
        let far = math::dot(way, self.forward());
        let focal = Self::focal(h);
        (far > 0.05).then(|| {
            [
                w / 2.0 + math::dot(way, self.right()) / far * focal,
                h / 2.0 - math::dot(way, self.up()) / far * focal,
                far,
            ]
        })
    }

    pub fn ray(&self, [w, h]: [f32; 2], x: f32, y: f32) -> Vec3 {
        let focal = Self::focal(h);
        let way = add(self.forward(), self.right(), (x - w / 2.0) / focal);
        math::normalize(add(way, self.up(), (h / 2.0 - y) / focal))
    }

    /// Spaltenweise für OpenGL. Das Auge ist der Nullpunkt, sonst zittert weit draußen alles.
    pub fn matrix(&self, aspect: f32, near: f32, far: f32) -> [f32; 16] {
        let (r, u, f) = (self.right(), self.up(), self.forward());
        let (sx, sy) = (1.0 / HALF / aspect, 1.0 / HALF);
        let a = (far + near) / (far - near);
        let b = -2.0 * far * near / (far - near);
        let mut m = [0.0; 16];
        for k in 0..3 {
            m[k * 4] = r[k] * sx;
            m[k * 4 + 1] = u[k] * sy;
            m[k * 4 + 2] = f[k] * a;
            m[k * 4 + 3] = f[k];
        }
        m[14] = b;
        m
    }

    /// Die vier Seiten vom Sichtfeld, zeigen nach innen
    pub fn sides(&self, aspect: f32) -> [Vec3; 4] {
        let (r, u, f) = (self.right(), self.up(), self.forward());
        let wide = HALF * aspect;
        [
            math::normalize(add(r, f, wide)),
            math::normalize(add(r.map(|v| -v), f, wide)),
            math::normalize(add(u, f, HALF)),
            math::normalize(add(u.map(|v| -v), f, HALF)),
        ]
    }
}

/// Ob eine Kugel wenigstens ein Stück im Bild ist
pub fn sees(sides: &[Vec3; 4], way: Vec3, radius: f32) -> bool {
    sides.iter().all(|side| math::dot(*side, way) > -radius)
}

/// Wo der Strahl das Dreieck trifft, als Vielfaches von `way`
pub fn hit(from: Vec3, way: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let (ab, ac) = (math::sub(b, a), math::sub(c, a));
    let p = math::cross(way, ac);
    let det = math::dot(ab, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let t = math::sub(from, a);
    let u = math::dot(t, p) / det;
    let q = math::cross(t, ab);
    let v = math::dot(way, q) / det;
    let far = math::dot(ac, q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far > 0.0).then_some(far)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_and_pictures_agree() {
        let camera = Camera {
            eye: [100.0, 50.0, -20.0],
            yaw: 0.7,
            pitch: -0.4,
        };
        let size = [800.0, 600.0];
        let point = add(camera.eye, camera.ray(size, 123.0, 456.0), 80.0);
        let [x, y, _] = camera.project(size, point).unwrap();
        assert!((x - 123.0).abs() < 0.1 && (y - 456.0).abs() < 0.1);

        let m = camera.matrix(800.0 / 600.0, 1.0, 1000.0);
        let way = math::sub(point, camera.eye);
        let row = |i: usize| (0..3).map(|k| m[k * 4 + i] * way[k]).sum::<f32>() + m[12 + i];
        let (x, y) = (row(0) / row(3), row(1) / row(3));
        assert!((400.0 + x * 400.0 - 123.0).abs() < 0.1);
        assert!((300.0 - y * 300.0 - 456.0).abs() < 0.1);
        assert!(row(2).abs() < row(3));

        let sides = camera.sides(800.0 / 600.0);
        assert!(sees(&sides, way, 0.0));
        assert!(!sees(&sides, way.map(|v| -v), 0.0));
    }

    #[test]
    fn triangles_are_hit() {
        let triangle = [[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [0.0, 0.0, 1.0]];
        let down = [0.0, -1.0, 0.0];
        assert_eq!(hit([0.0, 5.0, 0.0], down, triangle), Some(5.0));
        assert_eq!(hit([3.0, 5.0, 0.0], down, triangle), None);
        assert_eq!(hit([0.0, -5.0, 0.0], down, triangle), None);
    }
}
