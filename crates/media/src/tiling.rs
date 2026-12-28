/// Wie die Switch ihre Bilder im Speicher verwürfelt (Block Linear, Kacheln mit 64 Byte mal 8 Zeilen)
#[derive(Clone, Copy, Debug)]
pub struct Tiling {
    pub row: usize,
    pub rows: usize,
    pub block_height: usize,
}

impl Tiling {
    fn at(&self, x: usize, y: usize) -> usize {
        let high = 8 * self.block_height;
        let line = (y / high) * 512 * self.block_height * self.row.div_ceil(64);
        line + (x / 64) * 512 * self.block_height
            + (y % high / 8) * 512
            + (x % 64 / 32) * 256
            + (y % 8 / 2) * 64
            + (x % 32 / 16) * 32
            + (y % 2) * 16
            + x % 16
    }

    fn pieces(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        (0..self.rows).flat_map(move |y| {
            (0..self.row).step_by(16).map(move |x| {
                let len = 16.min(self.row - x);
                (y * self.row + x, self.at(x, y), len)
            })
        })
    }

    /// So viele Bytes braucht die Fläche mindestens.
    pub fn size(&self) -> usize {
        self.pieces()
            .map(|(_, at, len)| at + len)
            .max()
            .unwrap_or(0)
    }

    pub fn to_linear(self, tiled: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0; self.row * self.rows];
        for (to, from, len) in self.pieces() {
            out[to..to + len].copy_from_slice(tiled.get(from..from + len)?);
        }
        Some(out)
    }

    pub fn to_tiled(self, linear: &[u8], tiled: &mut [u8]) {
        for (from, to, len) in self.pieces() {
            tiled[to..to + len].copy_from_slice(&linear[from..from + len]);
        }
    }

    /// Kleine Stufen brauchen weniger hohe Blöcke.
    pub fn for_mip(row: usize, rows: usize, mut block_height: usize) -> Self {
        while block_height > 1 && rows <= block_height * 4 {
            block_height /= 2;
        }
        Self {
            row,
            rows,
            block_height,
        }
    }
}

pub fn default_block_height(rows: usize) -> usize {
    match rows + rows / 2 {
        128.. => 16,
        64.. => 8,
        32.. => 4,
        16.. => 2,
        _ => 1,
    }
}
