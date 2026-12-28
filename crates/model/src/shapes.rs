use formats::{bytes::Reader, mcpk};

use crate::{
    Attribute, Error, Format, Result, fail,
    math::{self, IDENTITY, Matrix, Vec3},
    unpack,
};

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub scale: Vec3,
    /// Als Quaternion, egal wie es in der Datei steht
    pub rotation: [f32; 4],
    pub position: Vec3,
    pub world: Matrix,
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    /// Sampler wie `_a0` und die Textur dazu
    pub textures: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Lod {
    pub(crate) at: usize,
    pub(crate) offset: usize,
    pub(crate) wide: bool,
    pub count: usize,
    pub(crate) first: usize,
    pub parts: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub name: String,
    pub material: usize,
    pub bone: usize,
    pub influences: usize,
    pub vertices: usize,
    pub attributes: Vec<Attribute>,
    pub lods: Vec<Lod>,
    pub(crate) at: usize,
    pub(crate) vertex_at: usize,
    pub(crate) buffers: Vec<(usize, usize)>,
}

#[derive(Clone)]
pub struct Model {
    pub name: String,
    pub bones: Vec<Bone>,
    /// Auf welchen Knochen die Zahlen in `_i0` zeigen
    pub skin: Vec<usize>,
    pub materials: Vec<Material>,
    pub shapes: Vec<Shape>,
    pub(crate) body: Vec<u8>,
    pub(crate) geometry: Vec<u8>,
}

pub(crate) struct Source<'a>(pub Reader<'a>);

impl<'a> Source<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self(Reader::little(data))
    }

    pub fn pointer(&self, at: usize) -> Result<usize> {
        usize::try_from(self.0.u64(at)?).map_err(|_| Error("A pointer is damaged".into()))
    }

    pub fn string(&self, at: usize) -> Result<String> {
        let at = self.pointer(at)?;
        if at == 0 {
            return Ok(String::new());
        }
        let len = usize::from(self.0.u16(at)?);
        Ok(String::from_utf8_lossy(self.0.slice(at + 2, len)?).into_owned())
    }

    pub fn names(&self, dictionary: usize) -> Result<Vec<String>> {
        if dictionary == 0 {
            return Ok(Vec::new());
        }
        let count = self.0.offset(dictionary + 4)?;
        self.0.slice(dictionary, count.saturating_mul(16))?;
        (1..=count)
            .map(|i| self.string(dictionary + 8 + i * 16 + 8))
            .collect()
    }

    pub fn f32(&self, at: usize) -> Result<f32> {
        Ok(f32::from_bits(self.0.u32(at)?))
    }

    pub fn floats<const N: usize>(&self, at: usize) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.f32(at + i * 4)?;
        }
        Ok(out)
    }

    pub fn index(&self, at: usize) -> Result<usize> {
        Ok(self.0.u16(at)?.into())
    }
}

impl Model {
    /// Eine Datei mit `.mc` oder eine schon entpackte BFRES, die dann keine Geometrie hat.
    pub fn open(data: &[u8]) -> Result<Vec<Self>> {
        let (body, geometry) = if mcpk::is_mcpk(data) {
            let package = mcpk::Package::parse(data)?;
            let geometry = match package.geometry {
                None => Vec::new(),
                Some(geometry) => unpack::geometry(&data[geometry.section..])?,
            };
            (package.body, geometry)
        } else {
            (data.to_vec(), Vec::new())
        };
        Self::read(body, geometry)
    }

    pub fn read(body: Vec<u8>, geometry: Vec<u8>) -> Result<Vec<Self>> {
        if !body.starts_with(b"FRES") {
            return fail("This is not a model");
        }
        let source = Source::new(&body);
        let first = source.pointer(0x28)?;
        let count = source.names(source.pointer(0x30)?)?.len();
        let mut models = Vec::new();
        for i in 0..count {
            let mut model = read_model(&source, first + i * 0x78)?;
            model.body.clone_from(&body);
            model.geometry.clone_from(&geometry);
            models.push(model);
        }
        Ok(models)
    }

    pub fn has_mesh(&self) -> bool {
        !self.geometry.is_empty()
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// Rechnet nach einer Änderung aus, wo die Knochen jetzt im Modell sind.
    pub fn update_bones(&mut self) {
        for i in 0..self.bones.len() {
            let bone = &self.bones[i];
            let mut world = math::compose(bone.scale, bone.rotation, bone.position);
            if let Some(parent) = bone.parent {
                world = math::multiply(&self.bones[parent].world, &world);
            }
            self.bones[i].world = world;
        }
    }

    /// Schreibt geänderte Knochenpositionen in die Datei, samt den Gegenstücken für die Haut.
    pub fn write_bones(&mut self) -> Result<()> {
        let source = Source::new(&self.body);
        let skeleton = source.pointer(source.pointer(0x28)? + 0x18)?;
        let bones = source.pointer(skeleton + 0x10)?;
        let inverse = source.pointer(skeleton + 0x20)?;
        let smooth = source.index(skeleton + 0x3a)?;
        self.update_bones();
        let mut values = Vec::new();
        for (i, bone) in self.bones.iter().enumerate() {
            values.push((bones + i * 0x58 + 0x4c, bone.position.to_vec()));
        }
        for (i, &bone) in self.skin.iter().take(smooth).enumerate() {
            let back = math::invert(&self.bones[bone].world);
            values.push((inverse + i * 48, back.as_flattened().to_vec()));
        }
        for (at, list) in values {
            let raw: Vec<u8> = list.iter().flat_map(|v| v.to_le_bytes()).collect();
            let Some(place) = self.body.get_mut(at..at + raw.len()) else {
                return fail("The skeleton is damaged");
            };
            place.copy_from_slice(&raw);
        }
        Ok(())
    }

    /// Die rohen Werte von einer Eigenschaft, eine Zeile pro Punkt
    pub fn values(&self, shape: &Shape, attribute: &Attribute) -> Result<Vec<[f32; 4]>> {
        let (start, stride) = shape.buffers[attribute.buffer];
        let mut out = Vec::with_capacity(shape.vertices);
        for i in 0..shape.vertices {
            let at = start + i * stride + attribute.offset;
            let Some(data) = self.geometry.get(at..at + attribute.format.size()) else {
                return fail(format!("The mesh {} is damaged", shape.name));
            };
            out.push(attribute.format.read(data)?);
        }
        Ok(out)
    }

    pub fn attribute(&self, shape: &Shape, name: &str) -> Option<Vec<[f32; 4]>> {
        let attribute = shape.attributes.iter().find(|a| a.name == name)?;
        self.values(shape, attribute).ok()
    }

    pub fn triangles(&self, shape: &Shape, lod: usize) -> Result<Vec<u32>> {
        let damaged = || Error(format!("The mesh {} is damaged", shape.name));
        let lod = shape.lods.get(lod).ok_or_else(damaged)?;
        let size = if lod.wide { 4 } else { 2 };
        let data = self
            .geometry
            .get(lod.offset..lod.offset + lod.count * size)
            .ok_or_else(damaged)?;
        let indices: Vec<u32> = data
            .chunks_exact(size)
            .map(|raw| raw.iter().rev().fold(0, |v, &b| v << 8 | u32::from(b)) + lod.first as u32)
            .collect();
        if indices.iter().any(|&i| i as usize >= shape.vertices) {
            return Err(damaged());
        }
        Ok(indices)
    }

    /// Welche Knochen mit welchem Gewicht an jedem Punkt ziehen
    pub fn weights(&self, shape: &Shape) -> Option<Vec<Vec<(usize, f32)>>> {
        if shape.influences == 0 {
            return None;
        }
        let mut out = vec![Vec::new(); shape.vertices];
        for set in 0..2 {
            let Some(bones) = self.attribute(shape, &format!("_i{set}")) else {
                continue;
            };
            let weights = self.attribute(shape, &format!("_w{set}"));
            for (i, list) in out.iter_mut().enumerate() {
                for k in 0..4 {
                    if set * 4 + k >= shape.influences {
                        break;
                    }
                    let weight = weights.as_ref().map_or(1.0, |weights| weights[i][k]);
                    let bone = self.skin.get(bones[i][k] as usize).copied();
                    if weight > 0.0 {
                        list.push((bone.unwrap_or(0), weight));
                    }
                }
            }
        }
        Some(out)
    }

    /// Diese Matrix bringt die Punkte einer Form an ihren Platz im Modell.
    pub fn placement(&self, shape: &Shape) -> Matrix {
        if shape.influences == 0 {
            self.bones.get(shape.bone).map_or(IDENTITY, |b| b.world)
        } else {
            IDENTITY
        }
    }

    /// Punkte und Richtungen im Raum des ganzen Modells
    pub fn placed(&self, shape: &Shape, name: &str, is_point: bool) -> Option<Vec<Vec3>> {
        let values = self.attribute(shape, name)?;
        let own = self.placement(shape);
        let bones = (shape.influences == 1)
            .then(|| self.weights(shape))
            .flatten();
        let turn = |(i, v): (usize, [f32; 4])| {
            let m = match &bones {
                Some(bones) => bones[i].first().map_or(IDENTITY, |b| self.bones[b.0].world),
                None => own,
            };
            let v = [v[0], v[1], v[2]];
            if is_point {
                math::point(&m, v)
            } else {
                math::normalize(math::direction(&m, v))
            }
        };
        Some(values.into_iter().enumerate().map(turn).collect())
    }
}

fn read_model(source: &Source<'_>, at: usize) -> Result<Model> {
    let r = &source.0;
    if r.slice(at, 4)? != b"FMDL" {
        return fail("This model has an unknown structure");
    }
    let mut model = Model {
        name: source.string(at + 8)?,
        bones: Vec::new(),
        skin: Vec::new(),
        materials: Vec::new(),
        shapes: Vec::new(),
        body: Vec::new(),
        geometry: Vec::new(),
    };
    let skeleton = source.pointer(at + 0x18)?;
    if skeleton != 0 {
        read_bones(source, skeleton, &mut model)?;
    }
    let shapes = source.pointer(at + 0x28)?;
    let materials = source.pointer(at + 0x38)?;
    for i in 0..source.index(at + 0x6c)? {
        model
            .materials
            .push(read_material(source, materials + i * 0xb0)?);
    }
    for i in 0..source.index(at + 0x6a)? {
        model.shapes.push(read_shape(source, shapes + i * 0x60)?);
    }
    Ok(model)
}

fn read_bones(source: &Source<'_>, at: usize, model: &mut Model) -> Result<()> {
    let r = &source.0;
    let bones = source.pointer(at + 0x10)?;
    let links = source.pointer(at + 0x18)?;
    let count = source.index(at + 0x38)?;
    for i in 0..source.index(at + 0x3a)? + source.index(at + 0x3c)? {
        model.skin.push(source.index(links + i * 2)?);
    }
    for i in 0..count {
        let at = bones + i * 0x58;
        let parent = source.index(at + 0x22)?;
        let flags = r.u32(at + 0x2c)?;
        let turn: [f32; 4] = source.floats(at + 0x3c)?;
        let mut bone = Bone {
            name: source.string(at)?,
            parent: (parent < i).then_some(parent),
            scale: source.floats(at + 0x30)?,
            rotation: if flags >> 12 & 7 == 1 {
                math::from_euler([turn[0], turn[1], turn[2]])
            } else {
                turn
            },
            position: source.floats(at + 0x4c)?,
            world: IDENTITY,
        };
        bone.world = math::compose(bone.scale, bone.rotation, bone.position);
        if let Some(parent) = bone.parent {
            bone.world = math::multiply(&model.bones[parent].world, &bone.world);
        }
        model.bones.push(bone);
    }
    if model.skin.iter().any(|&bone| bone >= count) {
        return fail("The skeleton is damaged");
    }
    Ok(())
}

fn read_material(source: &Source<'_>, at: usize) -> Result<Material> {
    let names = source.pointer(at + 0x20)?;
    let samplers = source.names(source.pointer(at + 0x38)?)?;
    let count = usize::from(source.0.u8(at + 0xa3)?);
    let mut textures = Vec::new();
    for i in 0..count {
        let sampler = samplers.get(i).cloned().unwrap_or_default();
        textures.push((sampler, source.string(names + i * 8)?));
    }
    Ok(Material {
        name: source.string(at + 8)?,
        textures,
    })
}

fn read_shape(source: &Source<'_>, at: usize) -> Result<Shape> {
    let r = &source.0;
    let vertex_at = source.pointer(at + 0x10)?;
    let meshes = source.pointer(at + 0x18)?;
    let attributes = source.pointer(vertex_at + 8)?;
    let sizes = source.pointer(vertex_at + 0x30)?;
    let strides = source.pointer(vertex_at + 0x38)?;
    let mut start = r.offset(vertex_at + 0x48)?;
    let mut buffers = Vec::new();
    for i in 0..usize::from(r.u8(vertex_at + 0x4d)?) {
        buffers.push((start, r.offset(strides + i * 16)?));
        start = (start + r.offset(sizes + i * 16)?).next_multiple_of(8);
    }
    let mut shape = Shape {
        name: source.string(at + 8)?,
        material: source.index(at + 0x52)?,
        bone: source.index(at + 0x54)?,
        influences: r.u8(at + 0x5a)?.into(),
        vertices: r.offset(vertex_at + 0x50)?,
        attributes: Vec::new(),
        lods: Vec::new(),
        at,
        vertex_at,
        buffers,
    };
    for i in 0..usize::from(r.u8(vertex_at + 0x4c)?) {
        let at = attributes + i * 16;
        let [high, low] = r.array(at + 8)?;
        let attribute = Attribute {
            name: source.string(at)?,
            format: Format(u16::from_be_bytes([high, low])),
            offset: source.index(at + 12)?,
            buffer: source.index(at + 14)?,
        };
        if attribute.buffer >= shape.buffers.len() {
            return fail(format!("The mesh {} is damaged", shape.name));
        }
        shape.attributes.push(attribute);
    }
    for i in 0..usize::from(r.u8(at + 0x5b)?) {
        let at = meshes + i * 0x38;
        let parts = source.pointer(at)?;
        let mut lod = Lod {
            at,
            offset: r.offset(at + 0x20)?,
            wide: r.u32(at + 0x28)? == 2,
            count: r.offset(at + 0x2c)?,
            first: r.offset(at + 0x30)?,
            parts: Vec::new(),
        };
        if r.u32(at + 0x24)? != 3 {
            return fail(format!("The mesh {} does not use triangles", shape.name));
        }
        for k in 0..source.index(at + 0x34)? {
            lod.parts
                .push((r.offset(parts + k * 8)?, r.offset(parts + k * 8 + 4)?));
        }
        shape.lods.push(lod);
    }
    Ok(shape)
}
