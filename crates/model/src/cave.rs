//! Höhlen: `C.crbin` ist das Verzeichnis, die Netze liegen daneben in `C.crbin.<nummer>/*.chunk`.
//! Die Untergrundwelt nutzt eine ältere Bauart mit `.quad`, die steht in `depths.rs`.
use formats::bytes::Reader;

use crate::{
    Result,
    depths::Quads,
    fail,
    import::{Mesh, smooth_normals},
    math::Vec3,
    render, unpack,
};

pub(crate) const POINT: usize = 28;
/// Mehr zeichnet die Vorschau nicht mehr flüssig
const ENOUGH: usize = 400_000;
/// Die Untergrundwelt ist riesig, noch feiner wären es über 100 Millionen Dreiecke
const DEPTHS: u16 = 2;

#[derive(Clone)]
pub(crate) struct Part {
    pub(crate) first: usize,
    pub(crate) triangles: usize,
    pub(crate) chunk: usize,
}

#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) place: [u16; 3],
    pub(crate) level: u16,
    pub(crate) children: std::ops::Range<usize>,
    pub(crate) low: Vec3,
    pub(crate) high: Vec3,
    pub(crate) parts: std::ops::Range<usize>,
    /// Dieselben Dreiecke nochmal, aber nach Art getrennt
    pub(crate) kinds: std::ops::Range<usize>,
}

/// Wo in der Datei was steht, zum Zurückschreiben
#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) boxes: usize,
    pub(crate) parts: usize,
    pub(crate) rooms: usize,
}

pub struct Cave {
    /// Steht im Namen vom Ordner mit den Netzen
    pub id: u32,
    pub chunks: usize,
    pub(crate) origin: Vec3,
    pub(crate) leaf: f32,
    pub(crate) depth: u16,
    pub(crate) nodes: Vec<Node>,
    pub(crate) parts: Vec<Part>,
    pub(crate) tables: Tables,
    depths: bool,
}

pub fn is_cave(data: &[u8]) -> bool {
    data.starts_with(b"cave017")
}

impl Cave {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let r = Reader::little(data);
        let version = r.u32(12)?;
        let id = r.u32(16)?;
        let table = match version {
            3 => 0xf4,
            5 => 0x68,
            _ => return fail(format!("Caves of version {version} are unknown")),
        };
        let area = |k: usize, size: usize| -> Result<(usize, usize)> {
            let (at, count) = (r.offset(table + k * 8)?, r.offset(table + k * 8 + 4)?);
            r.slice(at, count.saturating_mul(size))?;
            Ok((at, count))
        };
        let real = |at: usize| r.u32(at).map(f32::from_bits);
        let vec = |at: usize| -> Result<Vec3> { Ok([real(at)?, real(at + 4)?, real(at + 8)?]) };
        let (keys, count) = area(0, 8)?;
        let children = area(1, 8)?;
        let boxes = area(if version == 3 { 6 } else { 3 }, 24)?;
        if children.1 != count || boxes.1 != count {
            return fail("The tables of this cave do not fit together");
        }
        let mut cave = Self {
            id,
            chunks: area(8, 8)?.1,
            origin: [0.0; 3],
            leaf: 0.0,
            depth: 0,
            nodes: Vec::with_capacity(count),
            parts: Vec::new(),
            tables: Tables {
                boxes: boxes.0,
                parts: 0,
                rooms: area(8, 8)?.0,
            },
            depths: version == 3,
        };
        let mut lists = (0, 0);
        if version == 5 {
            cave.origin = vec(0xb8)?;
            cave.leaf = real(0xc4)?;
            cave.depth = r.u16(0xc8)?;
            lists = area(4, 16)?;
            if lists.1 != count {
                return fail("The tables of this cave do not fit together");
            }
            let (at, count) = area(6, 12)?;
            cave.tables.parts = at;
            for at in (0..count).map(|i| at + i * 12) {
                cave.parts.push(Part {
                    first: r.offset(at)?,
                    triangles: r.offset(at + 4)?,
                    chunk: r.u16(at + 10)?.into(),
                });
            }
        }
        if version == 3 {
            // hier ist es die größte zelle, nicht die kleinste
            cave.origin = vec(0x13c)?;
            cave.leaf = real(0x148)? - cave.origin[0];
            lists = area(2, 8)?;
            let (at, count) = area(7, 6)?;
            for at in (0..count).map(|i| at + i * 6) {
                cave.parts.push(Part {
                    first: r.u16(at + 2)?.into(),
                    triangles: usize::from(r.u16(at + 4)?) * 2,
                    chunk: usize::from(r.u16(at)? & 0x1fff),
                });
            }
        }
        for i in 0..count {
            let key = keys + i * 8;
            let children = children.0 + i * 8;
            let area = boxes.0 + i * 24;
            let parts;
            let mut kinds = 0..0;
            if version == 5 {
                // erst kommt alles am stück, danach nochmal aufgeteilt nach art
                let at = lists.0 + i * 16;
                let first = r.offset(at)?;
                let sizes = r.slice(at + 4, 12)?;
                let size = sizes.iter().find(|n| **n > 0).copied().unwrap_or(0);
                let end = sizes.iter().max().copied().unwrap_or(0);
                parts = first..first + usize::from(size);
                kinds = parts.end..first + usize::from(end);
            } else {
                let at = lists.0 + i * 8;
                parts = r.offset(at)?..r.offset(at + 4)?;
            }
            let node = Node {
                place: [r.u16(key)?, r.u16(key + 2)?, r.u16(key + 4)?],
                level: r.u16(key + 6)?,
                children: r.offset(children)?..r.offset(children + 4)?,
                low: vec(area)?,
                high: vec(area + 12)?,
                parts,
                kinds,
            };
            if node.children.end > count
                || node.kinds.end.max(node.parts.end) > cave.parts.len()
                || node.parts.start > node.parts.end
                || (version == 5 && node.level > cave.depth)
            {
                return fail("The tables of this cave do not fit together");
            }
            cave.nodes.push(node);
        }
        Ok(cave)
    }

    /// Die Untergrundwelt lässt sich nur ansehen und exportieren.
    pub fn is_depths(&self) -> bool {
        self.depths
    }

    pub fn ending(&self) -> &'static str {
        if self.depths { "quad" } else { "chunk" }
    }

    /// Kleinste und größte Ecke in der Welt
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for node in &self.nodes {
            for k in 0..3 {
                low[k] = low[k].min(node.low[k]);
                high[k] = high[k].max(node.high[k]);
            }
        }
        (low, high)
    }

    fn cut(&self, level: u16) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .filter(move |n| n.level == level || n.level < level && n.children.is_empty())
    }

    fn triangles(&self, level: u16) -> usize {
        self.cut(level)
            .flat_map(|n| &self.parts[n.parts.clone()])
            .map(|p| p.triangles)
            .sum()
    }

    /// Netze in Weltkoordinaten. `load` holt eine gepackte `.chunk`- oder `.quad`-Datei. Ohne `all` nur so fein,
    /// dass es sich noch zeichnen lässt, mit `only` nur der Teil aus dieser einen Datei.
    pub fn meshes(
        &self,
        load: impl Fn(usize) -> Result<Vec<u8>> + Sync,
        only: Option<usize>,
        all: bool,
    ) -> Result<Vec<Mesh>> {
        let mut level = if self.depths { DEPTHS } else { self.depth };
        while !all && level > 0 && self.triangles(level) > ENOUGH {
            level -= 1;
        }
        let nodes: Vec<&Node> = match only {
            // in den vorderen dateien stecken nur die groben stufen
            Some(_) => self.nodes.iter().collect(),
            None => self.cut(level).collect(),
        };
        let mut wanted: Vec<usize> = nodes
            .iter()
            .flat_map(|n| &self.parts[n.parts.clone()])
            .map(|p| p.chunk)
            .filter(|c| only.is_none_or(|o| o == *c))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            let mut out = Vec::new();
            while let Some(&index) =
                wanted.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            {
                let data = load(index)?;
                out.push((
                    index,
                    match self.depths {
                        true => Content::Quads(Quads::open(self.id, &data)?),
                        false => Content::Chunk(Chunk::open(self.id, &data)?),
                    },
                ));
            }
            Ok(out)
        };
        let chunks: Vec<Result<Vec<(usize, Content)>>> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..wanted.len().min(6)).map(|_| s.spawn(work)).collect();
            let results = threads.into_iter().map(|t| t.join());
            results
                .map(|r| r.unwrap_or_else(|_| fail("Something crashed while unpacking")))
                .collect()
        });
        let mut chunks: Vec<_> = chunks
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        chunks.sort_by_key(|c| c.0);
        let mut out = Vec::new();
        // bei einer einzelnen datei würden sich die stufen sonst überdecken
        let finest = nodes
            .iter()
            .filter(|n| {
                self.parts[n.parts.clone()]
                    .iter()
                    .any(|p| Some(p.chunk) == only)
            })
            .map(|n| n.level);
        // im untergrund stehen feine stufen nochmal als ganzes in der gröbsten
        let finest = if self.depths {
            finest.min()
        } else {
            finest.max()
        };
        for node in nodes {
            if only.is_some() && Some(node.level) != finest {
                continue;
            }
            for part in &self.parts[node.parts.clone()] {
                let Ok(at) = chunks.binary_search_by_key(&part.chunk, |c| c.0) else {
                    continue;
                };
                out.push(match &chunks[at].1 {
                    Content::Chunk(chunk) => self.mesh(node, part, chunk, out.len())?,
                    Content::Quads(quads) => {
                        self.quads(node, part, quads, only.is_some(), out.len())?
                    }
                });
            }
        }
        Ok(out)
    }

    pub(crate) fn grid(&self, node: &Node) -> Grid {
        let size = self.leaf * f32::from(2u16.saturating_pow((self.depth - node.level).into()));
        let base = |k: usize| self.origin[k] + f32::from(node.place[k]) * size;
        Grid {
            base: std::array::from_fn(base),
            size,
        }
    }

    fn mesh(&self, node: &Node, part: &Part, chunk: &Chunk, number: usize) -> Result<Mesh> {
        let end = part
            .triangles
            .checked_mul(3)
            .and_then(|n| n.checked_add(part.first));
        let Some(indices) = end.and_then(|end| chunk.words.get(part.first..end)) else {
            return fail("A part of this cave is outside of its file");
        };
        let grid = self.grid(node);
        let mut known = std::collections::HashMap::new();
        let mut mesh = Mesh {
            name: format!("Cave_{number}"),
            ..Mesh::default()
        };
        for &index in indices {
            let at = usize::from(index);
            let new = match known.get(&index) {
                Some(new) => *new,
                None => {
                    let Some(packed) = chunk.points.get(at) else {
                        return fail("A part of this cave is outside of its file");
                    };
                    mesh.points.push(grid.world(raw(packed)));
                    let new = mesh.points.len() as u32 - 1;
                    known.insert(index, new);
                    new
                }
            };
            mesh.triangles.push(new);
        }
        mesh.normals = Some(smooth_normals(&mesh.points, &mesh.triangles));
        Ok(mesh)
    }
}

enum Content {
    Chunk(Chunk),
    Quads(Quads),
}

/// Punkte werden in Schritten ab der Ecke der Zelle gespeichert.
pub(crate) struct Grid {
    pub(crate) base: Vec3,
    pub(crate) size: f32,
}

impl Grid {
    pub(crate) fn world(&self, raw: Raw) -> Vec3 {
        std::array::from_fn(|k| self.base[k] + (raw[k] as f32 - 2048.0) * self.size / 4096.0)
    }

    /// `None`, wenn der Punkt zu weit weg ist
    pub(crate) fn raw(&self, p: Vec3) -> Option<Raw> {
        let raw = p.map(|v| v.is_finite());
        if raw.contains(&false) {
            return None;
        }
        let raw: [f32; 3] =
            std::array::from_fn(|k| ((p[k] - self.base[k]) * 4096.0 / self.size + 2048.0).round());
        let fits = raw.iter().all(|v| (0.0..8192.0).contains(v));
        fits.then(|| raw.map(|v| v as i32))
    }
}

pub(crate) type Raw = [i32; 3];

/// Jeder Punkt hat zwei Plätze: vorne den in der gröberen Stufe, dahinter seinen eigenen.
pub(crate) fn raw(packed: &[u32; 7]) -> Raw {
    [packed[4] >> 6, packed[4] >> 19, packed[5]].map(|v| (v & 0x1fff) as i32)
}

pub(crate) struct Chunk {
    /// Jeweils ein ganzer Punkt, so wie er in der Datei steht
    pub(crate) points: Vec<[u32; 7]>,
    pub(crate) words: Vec<u16>,
}

impl Chunk {
    pub(crate) fn open(id: u32, packed: &[u8]) -> Result<Self> {
        let r = Reader::little(packed);
        if r.u32(0)? != id {
            return fail("This mesh file belongs to another cave");
        }
        let size = r.offset(4)?;
        let data = unpack::geometry(packed)?;
        let Some(points) = data.get(..size) else {
            return fail("The mesh file is too short");
        };
        let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let points = points.as_chunks::<POINT>().0.iter();
        let words = data.as_chunks::<2>().0.iter();
        Ok(Self {
            points: points
                .map(|p| std::array::from_fn(|k| word(&p[k * 4..])))
                .collect(),
            words: words.map(|b| u16::from_le_bytes(*b)).collect(),
        })
    }
}

/// Zum Zeichnen, jeder Teil bekommt einen leicht anderen Ton.
pub fn preview(meshes: &[Mesh]) -> Vec<render::Mesh> {
    let tone = |i: usize| {
        let t = (i * 7 % 11) as f32 / 11.0;
        [0.62 + 0.16 * t, 0.58 + 0.12 * t, 0.52 + 0.06 * t]
    };
    let one = |(i, mesh): (usize, &Mesh)| render::Mesh {
        points: mesh.points.clone(),
        normals: mesh.normals.clone().unwrap_or_default(),
        triangles: mesh.triangles.clone(),
        color: tone(i),
        ..render::Mesh::default()
    };
    meshes.iter().enumerate().map(one).collect()
}
