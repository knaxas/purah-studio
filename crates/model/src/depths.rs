//! `.quad`: Netze der Untergrundwelt. Jede Datei hat 4096 Vierecke, und nahe Stufen teilen jedes
//! davon nochmal in 4×4 kleine.
use formats::zs::{self, Dictionaries};

use crate::{
    Mesh, Result,
    cave::{Cave, Node, Part},
    fail,
    import::smooth_normals,
    math::Vec3,
};

const COUNT: usize = 4096;
/// Feiner werden die Zellen in den Dateien nicht, ab da wird nur noch anders sortiert.
const FINEST: u16 = 3;

pub(crate) struct Quads {
    /// Ursprung in den unteren 18 Bit, dahinter die Größe
    places: Vec<u32>,
    points: Vec<u32>,
    /// Punkte pro Viereck, 4 oder 25
    pub(crate) each: usize,
}

/// 11, 10 und 11 Bit, alle mit Vorzeichen
fn steps(packed: u32) -> [i32; 3] {
    let p = packed as i32;
    [p << 21 >> 21, p << 11 >> 22, p >> 21]
}

impl Quads {
    pub(crate) fn open(id: u32, data: &[u8]) -> Result<Self> {
        let Some((head, packed)) = data.split_at_checked(4) else {
            return fail("The mesh file is too short");
        };
        if head != id.to_le_bytes() {
            return fail("This mesh file belongs to another cave");
        }
        if !zs::is_compressed(packed) {
            return fail("This mesh file is damaged");
        }
        let data = Dictionaries::default().decompress(packed)?;
        let each = match data.len() / COUNT {
            144 => 4,
            236 => 25,
            _ => return fail("This kind of mesh file is unknown"),
        };
        let words = |from: usize, size: usize| -> Vec<u32> {
            let part = &data[from * COUNT..(from + size) * COUNT];
            let words = part.as_chunks::<4>().0.iter();
            words.map(|w| u32::from_le_bytes(*w)).collect()
        };
        Ok(Self {
            places: words(100, 8).into_iter().step_by(2).collect(),
            points: words(108, each * 4),
            each,
        })
    }

    fn point(&self, quad: usize, number: usize, base: Vec3, cell: f32) -> Vec3 {
        let place = self.places[quad];
        let size = 2f32.powi((place >> 18 & 15) as i32 - 4);
        let steps = steps(self.points[quad * self.each + number]);
        std::array::from_fn(|k| {
            let origin = (place >> (6 * k) & 63) as f32 / 32.0 - 0.5;
            // die höhe hat ein bit weniger und dafür doppelte schritte
            let step = if k == 1 { 8192.0 } else { 16384.0 };
            base[k] + cell * (origin + steps[k] as f32 * size / step)
        })
    }
}

impl Cave {
    pub(crate) fn quads(
        &self,
        node: &Node,
        part: &Part,
        quads: &Quads,
        fine: bool,
        number: usize,
    ) -> Result<Mesh> {
        let range = part.first..part.first + part.triangles / 2;
        if range.end > COUNT {
            return fail("A part of this cave is outside of its file");
        }
        let level = node.level.min(FINEST);
        let cell = self.leaf / f32::from(1u16 << level);
        let base = std::array::from_fn(|k| {
            self.origin[k] + f32::from(node.place[k] >> (node.level - level)) * cell
        });
        // ohne `fine` reichen die vier ecken
        let (side, skip) = match (quads.each, fine) {
            (25, true) => (5, 1),
            (25, false) => (2, 4),
            _ => (2, 1),
        };
        let line = if quads.each == 25 { 5 } else { 2 };
        let mut mesh = Mesh {
            name: format!("Depths_{number}"),
            ..Mesh::default()
        };
        for quad in range {
            let first = mesh.points.len() as u32;
            for (row, column) in (0..side).flat_map(|r| (0..side).map(move |c| (r, c))) {
                let number = (row * line + column) * skip;
                mesh.points.push(quads.point(quad, number, base, cell));
            }
            let side = side as u32;
            for (row, column) in (1..side).flat_map(|r| (1..side).map(move |c| (r - 1, c - 1))) {
                let a = first + row * side + column;
                let (b, c, d) = (a + 1, a + side, a + side + 1);
                mesh.triangles.extend([a, b, c, b, d, c]);
            }
        }
        mesh.normals = Some(smooth_normals(&mesh.points, &mesh.triangles));
        Ok(mesh)
    }
}
