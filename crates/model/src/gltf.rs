//! glTF 2.0, damit man die Modelle in Blender und Co. aufmachen kann
use std::{collections::HashMap, path::Path};

use serde_json::{Value, json};

use crate::{
    Error, Model, Result,
    animation::{Animation, Motion, Pose, RATE},
    clip::Clip,
    fail,
    figure::{Figure, Joint, Part, mix, position, to_screen, upright},
    import::{Mesh, maps_of},
    math::{self, IDENTITY, Matrix, Vec3},
};

const FLOAT: u32 = 5126;
const U32: u32 = 5125;
const U16: u32 = 5123;

#[derive(Default)]
struct Out {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Out {
    fn view(&mut self, data: &[u8]) -> usize {
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        self.views.push(json!({
            "buffer": 0, "byteOffset": self.data.len(), "byteLength": data.len(),
        }));
        self.data.extend(data);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]], limits: bool) -> usize {
        let bytes: Vec<u8> = values
            .as_flattened()
            .iter()
            .flat_map(|v| if v.is_finite() { *v } else { 0.0 }.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        let kind = match N {
            1 => "SCALAR",
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => "MAT4",
        };
        let mut accessor = json!({
            "bufferView": view, "componentType": FLOAT, "count": values.len(), "type": kind,
        });
        if limits {
            let edge = |pick: fn(f32, f32) -> f32| -> Vec<f32> {
                (0..N)
                    .map(|k| values.iter().map(|v| v[k]).reduce(pick).unwrap_or(0.0))
                    .collect()
            };
            accessor["min"] = json!(edge(f32::min));
            accessor["max"] = json!(edge(f32::max));
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn joints(&mut self, values: &[[u16; 4]]) -> usize {
        let bytes: Vec<u8> = values
            .as_flattened()
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let view = self.view(&bytes);
        self.accessors.push(json!({
            "bufferView": view, "componentType": U16, "count": values.len(), "type": "VEC4",
        }));
        self.accessors.len() - 1
    }

    fn indices(&mut self, values: &[u32]) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessors.push(json!({
            "bufferView": view, "componentType": U32, "count": values.len(), "type": "SCALAR",
        }));
        self.accessors.len() - 1
    }
}

/// `picture` liefert zu einem Texturnamen ein fertiges PNG.
pub fn export(
    model: &Model,
    animations: &[Animation],
    mut picture: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut out = Out::default();
    let mut nodes = Vec::new();
    for bone in &model.bones {
        nodes.push(json!({
            "name": bone.name,
            "translation": bone.position,
            "rotation": unit(bone.rotation),
            "scale": bone.scale,
        }));
    }
    for (i, node) in nodes.iter_mut().enumerate() {
        let children: Vec<usize> = (0..model.bones.len())
            .filter(|&k| model.bones[k].parent == Some(i))
            .collect();
        if !children.is_empty() {
            node["children"] = json!(children);
        }
    }
    let mut roots: Vec<usize> = (0..model.bones.len())
        .filter(|&i| model.bones[i].parent.is_none())
        .collect();

    let mut images = Vec::new();
    let mut known: HashMap<String, Option<usize>> = HashMap::new();
    let mut materials = Vec::new();
    for material in &model.materials {
        let mut texture = |sampler: &str| -> Option<usize> {
            let name = &material.textures.iter().find(|t| t.0 == sampler)?.1;
            if let Some(index) = known.get(name) {
                return *index;
            }
            let index = picture(name).map(|png| {
                let view = out.view(&png);
                images.push(json!({ "name": name, "bufferView": view, "mimeType": "image/png" }));
                images.len() - 1
            });
            known.insert(name.clone(), index);
            index
        };
        let mut json = json!({
            "name": material.name,
            "pbrMetallicRoughness": { "metallicFactor": 0.0, "roughnessFactor": 0.8 },
        });
        if let Some(index) = texture("_a0") {
            json["pbrMetallicRoughness"]["baseColorTexture"] = json!({ "index": index });
        }
        if let Some(index) = texture("_n0") {
            json["normalTexture"] = json!({ "index": index });
        }
        materials.push(json);
    }

    let mut meshes = Vec::new();
    for shape in &model.shapes {
        let points = model
            .placed(shape, "_p0", true)
            .ok_or_else(|| Error(format!("The mesh {} has no points", shape.name)))?;
        let mut attributes = json!({ "POSITION": out.floats(&points, true) });
        if let Some(normals) = model.placed(shape, "_n0", false) {
            // blender meckert bei richtungen ohne länge
            let normals: Vec<Vec3> = normals.into_iter().map(some_direction).collect();
            attributes["NORMAL"] = json!(out.floats(&normals, false));
        }
        if let (Some(way), Some(raw)) = (
            model.placed(shape, "_t0", false),
            model.attribute(shape, "_t0"),
        ) {
            let tangents: Vec<[f32; 4]> = std::iter::zip(way, raw)
                .map(|(v, raw)| {
                    let [x, y, z] = some_direction(v);
                    [x, y, z, if raw[3] < 0.0 { -1.0 } else { 1.0 }]
                })
                .collect();
            attributes["TANGENT"] = json!(out.floats(&tangents, false));
        }
        for (i, map) in maps_of(shape).enumerate() {
            let values: Vec<[f32; 2]> = model
                .values(shape, map)?
                .into_iter()
                .map(|v| [v[0], v[1]])
                .collect();
            attributes[format!("TEXCOORD_{i}")] = json!(out.floats(&values, false));
        }
        if let Some(colors) = model.attribute(shape, "_c0") {
            attributes["COLOR_0"] = json!(out.floats(&colors, false));
        }
        if !model.bones.is_empty() {
            let weights = model
                .weights(shape)
                .unwrap_or_else(|| vec![vec![(shape.bone, 1.0)]; shape.vertices]);
            for set in 0..shape.influences.max(1).div_ceil(4) {
                let part = |i: usize, k: usize| weights[i].get(set * 4 + k);
                let joints: Vec<[u16; 4]> = (0..weights.len())
                    .map(|i| std::array::from_fn(|k| part(i, k).map_or(0, |w| w.0 as u16)))
                    .collect();
                let values: Vec<[f32; 4]> = (0..weights.len())
                    .map(|i| std::array::from_fn(|k| part(i, k).map_or(0.0, |w| w.1)))
                    .collect();
                attributes[format!("JOINTS_{set}")] = json!(out.joints(&joints));
                attributes[format!("WEIGHTS_{set}")] = json!(out.floats(&values, false));
            }
        }
        let mut primitive = json!({
            "attributes": attributes,
            "indices": out.indices(&model.triangles(shape, 0)?),
        });
        if shape.material < materials.len() {
            primitive["material"] = json!(shape.material);
        }
        let mut node = json!({ "name": shape.name, "mesh": meshes.len() });
        if !model.bones.is_empty() {
            node["skin"] = json!(0);
        }
        meshes.push(json!({ "name": shape.name, "primitives": [primitive] }));
        roots.push(nodes.len());
        nodes.push(node);
    }

    let mut json = json!({
        "asset": { "version": "2.0", "generator": "Purah Studio" },
        "scene": 0,
        "scenes": [{ "name": model.name, "nodes": roots }],
        "nodes": nodes,
    });
    if !model.bones.is_empty() {
        let inverse: Vec<[f32; 16]> = model
            .bones
            .iter()
            .map(|bone| columns(&math::invert(&bone.world)))
            .collect();
        json["skins"] = json!([{
            "joints": (0..model.bones.len()).collect::<Vec<_>>(),
            "inverseBindMatrices": out.floats(&inverse, false),
        }]);
    }
    let motions: Vec<Value> = animations
        .iter()
        .filter_map(|animation| motion(model, animation, &mut out))
        .collect();
    let mut add = |name: &str, list: Vec<Value>| {
        if !list.is_empty() {
            json[name] = Value::Array(list);
        }
    };
    add("animations", motions);
    add("meshes", meshes);
    add("materials", materials);
    add(
        "textures",
        (0..images.len()).map(|i| json!({ "source": i })).collect(),
    );
    add("images", images);
    add("accessors", out.accessors);
    add("bufferViews", out.views);
    out.data.resize(out.data.len().next_multiple_of(4), 0);
    if !out.data.is_empty() {
        json["buffers"] = json!([{ "byteLength": out.data.len() }]);
    }
    Ok(pack(&json, out.data))
}

/// Netze ohne alles, nur Punkte und Dreiecke
pub fn simple(meshes: &[Mesh]) -> Vec<u8> {
    let mut out = Out::default();
    let mut list = Vec::new();
    for mesh in meshes {
        let points = out.floats(&mesh.points, true);
        let indices = out.indices(&mesh.triangles);
        let primitive = json!({ "attributes": { "POSITION": points }, "indices": indices });
        list.push(json!({ "name": mesh.name, "primitives": [primitive] }));
    }
    let nodes = meshes.iter().enumerate();
    let nodes: Vec<Value> = nodes
        .map(|(i, m)| json!({ "name": m.name, "mesh": i }))
        .collect();
    let json = json!({
        "asset": { "version": "2.0", "generator": "Purah Studio" },
        "scene": 0,
        "scenes": [{ "nodes": (0..nodes.len()).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": list,
        "accessors": out.accessors,
        "bufferViews": out.views,
        "buffers": [{ "byteLength": out.data.len() }],
    });
    pack(&json, out.data)
}

fn pack(json: &Value, data: Vec<u8>) -> Vec<u8> {
    let mut text = json.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut file = b"glTF".to_vec();
    let total = 12 + 8 + text.len() + 8 + data.len();
    for word in [2, total, text.len(), 0x4e4f_534a] {
        file.extend((word as u32).to_le_bytes());
    }
    file.extend(text);
    for word in [data.len(), 0x004e_4942] {
        file.extend((word as u32).to_le_bytes());
    }
    file.extend(data);
    file
}

fn motion(model: &Model, animation: &Animation, out: &mut Out) -> Option<Value> {
    let times: Vec<[f32; 1]> = (0..=animation.frames).map(|i| [i as f32 / RATE]).collect();
    let mut input = None;
    let (mut samplers, mut channels) = (Vec::new(), Vec::new());
    for track in &animation.tracks {
        let Some(node) = model.bones.iter().position(|b| b.name == track.bone) else {
            continue;
        };
        let rest = Pose::of(&model.bones[node]);
        let poses: Vec<Pose> = (0..=animation.frames)
            .map(|i| track.pose(i as f32, animation.euler, &rest))
            .collect();
        let mut last = [0.0; 4];
        let turns: Vec<[f32; 4]> = poses
            .iter()
            .map(|pose| {
                let same: f32 = std::iter::zip(pose.rotation, last)
                    .map(|(a, b)| a * b)
                    .sum();
                last = unit(pose.rotation.map(|v| if same < 0.0 { -v } else { v }));
                last
            })
            .collect();
        let scales: Vec<Vec3> = poses.iter().map(|p| p.scale).collect();
        let places: Vec<Vec3> = poses.iter().map(|p| p.position).collect();
        let input = *input.get_or_insert_with(|| out.floats(&times, true));
        for (path, values) in [
            ("translation", out.floats(&places, false)),
            ("rotation", out.floats(&turns, false)),
            ("scale", out.floats(&scales, false)),
        ] {
            channels.push(json!({
                "sampler": samplers.len(), "target": { "node": node, "path": path },
            }));
            samplers.push(json!({ "input": input, "output": values }));
        }
    }
    (!channels.is_empty())
        .then(|| json!({ "name": animation.name, "samplers": samplers, "channels": channels }))
}

fn unit(q: [f32; 4]) -> [f32; 4] {
    let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 1e-12 {
        q.map(|v| v / length)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn some_direction(v: Vec3) -> Vec3 {
    let v = math::normalize(v);
    if math::dot(v, v) > 0.5 {
        v
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn columns(m: &Matrix) -> [f32; 16] {
    std::array::from_fn(|i| match (i % 4, i / 4) {
        (3, 3) => 1.0,
        (3, _) => 0.0,
        (row, column) => m[row][column],
    })
}

/// Was in einer glTF-Datei drin war
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub meshes: Vec<Mesh>,
    /// Name, dann eine Bewegung je Knochen
    pub animations: Vec<(String, Vec<Motion>)>,
}

struct In {
    json: Value,
    buffers: Vec<Vec<u8>>,
}

pub fn read(path: &Path) -> Result<Scene> {
    let error = |e: std::io::Error| Error(format!("{} cannot be read: {e}", path.display()));
    let data = std::fs::read(path).map_err(error)?;
    parse(&data, |name| {
        let file = path.parent().unwrap_or(Path::new("")).join(unescape(name));
        std::fs::read(&file).map_err(|e| Error(format!("{} cannot be read: {e}", file.display())))
    })
}

pub fn parse(data: &[u8], file: impl Fn(&str) -> Result<Vec<u8>>) -> Result<Scene> {
    open(data, file)?.scene()
}

pub(crate) fn clips(path: &Path) -> Result<Vec<Clip>> {
    let error = |e: std::io::Error| Error(format!("{} cannot be read: {e}", path.display()));
    let data = std::fs::read(path).map_err(error)?;
    open(&data, |name| {
        let file = path.parent().unwrap_or(Path::new("")).join(unescape(name));
        std::fs::read(&file).map_err(|e| Error(format!("{} cannot be read: {e}", file.display())))
    })?
    .clips()
}

/// Dieselbe Datei, aber mit Materialien, Bildern und Knochen
pub fn figure(path: &Path) -> Result<Figure> {
    let error = |e: std::io::Error| Error(format!("{} cannot be read: {e}", path.display()));
    let data = std::fs::read(path).map_err(error)?;
    let file = |name: &str| {
        let file = path.parent().unwrap_or(Path::new("")).join(unescape(name));
        std::fs::read(&file).map_err(|e| Error(format!("{} cannot be read: {e}", file.display())))
    };
    open(&data, file)?.figure(file)
}

fn open(data: &[u8], file: impl Fn(&str) -> Result<Vec<u8>>) -> Result<In> {
    let broken = || Error("This glTF file is damaged".into());
    let word = |at: usize| -> Result<usize> {
        let raw = data.get(at..at + 4).ok_or_else(broken)?;
        Ok(u32::from_le_bytes(raw.try_into().expect("4 Bytes")) as usize)
    };
    let (text, own) = if data.starts_with(b"glTF") {
        let len = word(12)?;
        let text = data.get(20..20 + len).ok_or_else(broken)?;
        let own = match word(20 + len) {
            Ok(size) => data.get(28 + len..28 + len + size).ok_or_else(broken)?,
            Err(_) => &[],
        };
        (text, own)
    } else {
        (data, &[][..])
    };
    let json: Value =
        serde_json::from_slice(text).map_err(|e| Error(format!("This is not a glTF file: {e}")))?;
    for name in json["extensionsRequired"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        let fine = [
            "KHR_texture_transform",
            "KHR_mesh_quantization",
            "EXT_texture_webp",
        ];
        if !fine.contains(&name) && !name.starts_with("KHR_materials_") && !name.starts_with("VRM")
        {
            return fail(format!(
                "The file uses {name}, which does not work here. Export it without compression"
            ));
        }
    }
    let mut buffers = Vec::new();
    for buffer in json["buffers"].as_array().into_iter().flatten() {
        buffers.push(match buffer["uri"].as_str() {
            None => own.to_vec(),
            Some(uri) => match uri.strip_prefix("data:") {
                Some(rest) => base64(rest.split_once(',').ok_or_else(broken)?.1)?,
                None => file(uri)?,
            },
        });
    }
    Ok(In { json, buffers })
}

fn unescape(uri: &str) -> String {
    let mut out = Vec::new();
    let bytes = uri.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let code = uri
            .get(i + 1..i + 3)
            .and_then(|c| u8::from_str_radix(c, 16).ok());
        match code {
            Some(code) if bytes[i] == b'%' => {
                out.push(code);
                i += 3;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64(text: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| !matches!(c, b'=' | b'\n' | b'\r')) {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return fail("This glTF file is damaged"),
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Ok(out)
}

fn number(value: &Value) -> Option<usize> {
    value.as_u64().map(|v| v as usize)
}

impl In {
    fn list(&self, name: &str) -> &[Value] {
        self.json[name].as_array().map_or(&[], Vec::as_slice)
    }

    /// Alle Werte als Kommazahlen, `N` Stück pro Eintrag, was fehlt, wird aufgefüllt
    fn values<const N: usize>(&self, accessor: usize, fill: f32) -> Result<Vec<[f32; N]>> {
        let broken = || Error("This glTF file is damaged".into());
        let accessor = self.list("accessors").get(accessor).ok_or_else(broken)?;
        if !accessor["sparse"].is_null() {
            return fail("Sparse data does not work here. Turn it off when exporting");
        }
        let count = number(&accessor["count"]).ok_or_else(broken)?;
        let Some(view) = number(&accessor["bufferView"]) else {
            return Ok(vec![[0.0; N]; count]);
        };
        let view = self.list("bufferViews").get(view).ok_or_else(broken)?;
        let buffer = number(&view["buffer"])
            .and_then(|i| self.buffers.get(i))
            .ok_or_else(broken)?;
        let kind = number(&accessor["componentType"]).ok_or_else(broken)?;
        let size = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            _ => 4,
        };
        let parts = match accessor["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            _ => return Err(broken()),
        };
        let normalized = accessor["normalized"].as_bool() == Some(true);
        let stride = number(&view["byteStride"]).unwrap_or(size * parts);
        let start =
            number(&view["byteOffset"]).unwrap_or(0) + number(&accessor["byteOffset"]).unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            let mut row = [fill; N];
            for (k, slot) in row.iter_mut().enumerate().take(parts) {
                let at = start + i * stride + k * size;
                let raw = buffer.get(at..at + size).ok_or_else(broken)?;
                *slot = match (kind, raw) {
                    (5120, &[a]) if normalized => (f32::from(a as i8) / 127.0).max(-1.0),
                    (5120, &[a]) => f32::from(a as i8),
                    (5121, &[a]) if normalized => f32::from(a) / 255.0,
                    (5121, &[a]) => a.into(),
                    (5122, &[a, b]) => {
                        let value = f32::from(i16::from_le_bytes([a, b]));
                        if normalized {
                            (value / 32767.0).max(-1.0)
                        } else {
                            value
                        }
                    }
                    (5123, &[a, b]) => {
                        let value = f32::from(u16::from_le_bytes([a, b]));
                        if normalized { value / 65535.0 } else { value }
                    }
                    (5125, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]) as f32,
                    (5126, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
                    _ => return Err(broken()),
                };
            }
            out.push(row);
        }
        Ok(out)
    }

    fn local(node: &Value) -> Matrix {
        let list = |name: &str| -> Option<Vec<f32>> {
            let list = node[name].as_array()?;
            Some(
                list.iter()
                    .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                    .collect(),
            )
        };
        if let Some(m) = list("matrix").filter(|m| m.len() == 16) {
            return std::array::from_fn(|row| std::array::from_fn(|column| m[column * 4 + row]));
        }
        let pose = Self::rest(node);
        math::compose(pose.scale, pose.rotation, pose.position)
    }

    fn rest(node: &Value) -> Pose {
        let part =
            |name: &str, i: usize, other: f32| node[name][i].as_f64().map_or(other, |v| v as f32);
        Pose {
            scale: std::array::from_fn(|i| part("scale", i, 1.0)),
            rotation: std::array::from_fn(|i| part("rotation", i, if i == 3 { 1.0 } else { 0.0 })),
            position: std::array::from_fn(|i| part("translation", i, 0.0)),
        }
    }

    fn scene(&self) -> Result<Scene> {
        let nodes = self.list("nodes");
        let (_, worlds) = self.worlds();
        let mut scene = Scene::default();
        for (i, node) in nodes.iter().enumerate() {
            let Some(mesh) = number(&node["mesh"]).and_then(|m| self.list("meshes").get(m)) else {
                continue;
            };
            let skin = number(&node["skin"]).and_then(|s| self.list("skins").get(s));
            let name = node["name"].as_str().or(mesh["name"].as_str());
            let mut out = Mesh {
                name: name.unwrap_or_default().to_owned(),
                ..Mesh::default()
            };
            let m = if skin.is_some() { IDENTITY } else { worlds[i] };
            let primitives = mesh["primitives"].as_array();
            for (k, primitive) in primitives.into_iter().flatten().enumerate() {
                self.primitive(primitive, skin, &m, k == 0, &mut out)?;
            }
            if !out.points.is_empty() {
                scene.meshes.push(out);
            }
        }
        for animation in self.list("animations") {
            let motions = self.motions(animation)?;
            let name = animation["name"].as_str().unwrap_or_default().to_owned();
            scene.animations.push((name, motions));
        }
        Ok(scene)
    }

    fn primitive(
        &self,
        primitive: &Value,
        skin: Option<&Value>,
        m: &Matrix,
        first: bool,
        out: &mut Mesh,
    ) -> Result<()> {
        if number(&primitive["mode"]).unwrap_or(4) != 4 {
            return fail(format!("“{}” does not consist of triangles", out.name));
        }
        let find = |name: &str| number(&primitive["attributes"][name]);
        let Some(points) = find("POSITION") else {
            return Ok(());
        };
        let points = self.values::<3>(points, 0.0)?;
        let start = out.points.len();
        let count = points.len();
        let flat = math::invert(m);
        // normalen brauchen die transponierte inverse, sonst kippen sie beim strecken
        let turn: Matrix =
            std::array::from_fn(|r| std::array::from_fn(|c| if c < 3 { flat[c][r] } else { 0.0 }));
        out.points.extend(points.iter().map(|p| math::point(m, *p)));

        /// Teile ohne diese Eigenschaft schalten sie fürs ganze Netz ab
        fn join<T>(all: &mut Option<Vec<T>>, new: Option<Vec<T>>, first: bool, count: usize) {
            let new = new.filter(|new| new.len() == count);
            *all = match (all.take(), new) {
                (None, Some(new)) if first => Some(new),
                (Some(mut all), Some(new)) => {
                    all.extend(new);
                    Some(all)
                }
                _ => None,
            };
        }
        let normals = find("NORMAL")
            .map(|a| self.values::<3>(a, 0.0))
            .transpose()?;
        let turned = |list: Vec<Vec3>| {
            let turned = list
                .iter()
                .map(|v| math::normalize(math::direction(&turn, *v)));
            turned.collect::<Vec<_>>()
        };
        join(&mut out.normals, normals.map(turned), first, count);
        let tangents = find("TANGENT")
            .map(|a| self.values::<4>(a, 1.0))
            .transpose()?;
        let turned = |list: Vec<[f32; 4]>| {
            let turn = |v: &[f32; 4]| {
                let [x, y, z] = math::normalize(math::direction(m, [v[0], v[1], v[2]]));
                [x, y, z, v[3]]
            };
            list.iter().map(turn).collect::<Vec<_>>()
        };
        join(&mut out.tangents, tangents.map(turned), first, count);
        let colors = find("COLOR_0")
            .map(|a| self.values::<4>(a, 1.0))
            .transpose()?;
        join(&mut out.colors, colors, first, count);

        let mut maps = Vec::new();
        while let Some(map) = find(&format!("TEXCOORD_{}", maps.len())) {
            maps.push(self.values::<2>(map, 0.0)?);
        }
        if first {
            out.maps = maps;
        } else {
            out.maps.truncate(maps.len());
            for (all, new) in out.maps.iter_mut().zip(maps) {
                all.extend(new);
            }
        }

        let mut weights = None;
        if let Some(skin) = skin {
            let names: Vec<String> = skin["joints"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|j| {
                    let node = number(j).and_then(|j| self.list("nodes").get(j));
                    let name = node.and_then(|n| n["name"].as_str());
                    name.unwrap_or_default().to_owned()
                })
                .collect();
            let mut list = vec![Vec::new(); count];
            let mut set = 0;
            while let (Some(joints), Some(values)) = (
                find(&format!("JOINTS_{set}")),
                find(&format!("WEIGHTS_{set}")),
            ) {
                let joints = self.values::<4>(joints, 0.0)?;
                let values = self.values::<4>(values, 0.0)?;
                for (list, (joints, values)) in list.iter_mut().zip(joints.iter().zip(values)) {
                    for (joint, weight) in joints.iter().zip(values) {
                        if weight > 0.0
                            && let Some(name) = names.get(*joint as usize)
                        {
                            list.push((name.clone(), weight));
                        }
                    }
                }
                set += 1;
            }
            weights = (set > 0).then_some(list);
        }
        join(&mut out.weights, weights, first, count);

        match number(&primitive["indices"]) {
            Some(indices) => {
                // bis 16 millionen sind kommazahlen genau genug
                let indices = self.values::<1>(indices, 0.0)?;
                let indices = indices.iter().map(|i| i[0] as u32 + start as u32);
                out.triangles.extend(indices);
            }
            None => out.triangles.extend(start as u32..(start + count) as u32),
        }
        Ok(())
    }

    /// Wo jeder Knoten steht, samt allem darüber
    fn worlds(&self) -> (Vec<Option<usize>>, Vec<Matrix>) {
        let nodes = self.list("nodes");
        let mut parents = vec![None; nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            for child in node["children"].as_array().into_iter().flatten() {
                if let Some(slot) = number(child).and_then(|c| parents.get_mut(c)) {
                    *slot = Some(i);
                }
            }
        }
        let worlds = (0..nodes.len()).map(|mut i| {
            let mut m = Self::local(&nodes[i]);
            // mehr ebenen als knoten kann es nur geben, wenn sich was im kreis dreht
            for _ in 0..nodes.len() {
                let Some(parent) = parents[i] else { break };
                m = math::multiply(&Self::local(&nodes[parent]), &m);
                i = parent;
            }
            m
        });
        let worlds = worlds.collect();
        (parents, worlds)
    }

    fn figure(&self, file: impl Fn(&str) -> Result<Vec<u8>>) -> Result<Figure> {
        let nodes = self.list("nodes");
        let (parents, worlds) = self.worlds();
        let mut figure = Figure::default();
        for (i, node) in nodes.iter().enumerate() {
            figure.joints.push(Joint {
                name: node["name"].as_str().unwrap_or_default().to_owned(),
                parent: parents[i],
                at: std::array::from_fn(|k| worlds[i][k][3]),
            });
        }
        let mut pictures: HashMap<usize, Option<usize>> = HashMap::new();
        for (i, node) in nodes.iter().enumerate() {
            let Some(mesh) = number(&node["mesh"]).and_then(|m| self.list("meshes").get(m)) else {
                continue;
            };
            let skin = number(&node["skin"]).and_then(|s| self.list("skins").get(s));
            let joints: Vec<usize> = skin
                .and_then(|s| s["joints"].as_array())
                .into_iter()
                .flatten()
                .map(|j| number(j).filter(|&j| j < nodes.len()).unwrap_or(0))
                .collect();
            let bind = skin.and_then(|s| number(&s["inverseBindMatrices"]));
            let bind = bind.map(|a| self.values::<16>(a, 0.0)).transpose()?;
            let moved: Vec<Matrix> = joints
                .iter()
                .enumerate()
                .map(|(k, &joint)| match bind.as_ref().and_then(|b| b.get(k)) {
                    Some(m) => {
                        let bind = std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r]));
                        math::multiply(&worlds[joint], &bind)
                    }
                    None => worlds[joint],
                })
                .collect();
            for primitive in mesh["primitives"].as_array().into_iter().flatten() {
                let mode = number(&primitive["mode"]).unwrap_or(4);
                let name = node["name"].as_str().or(mesh["name"].as_str());
                let Some(points) = number(&primitive["attributes"]["POSITION"]) else {
                    continue;
                };
                if mode < 4 {
                    continue;
                }
                let points = self.values::<3>(points, 0.0)?;
                let count = points.len();
                let find = |name: &str| number(&primitive["attributes"][name]);
                let mut weights: Vec<Vec<(usize, f32)>> = vec![Vec::new(); count];
                let mut set = 0;
                while let (Some(a), Some(b), Some(_)) = (
                    find(&format!("JOINTS_{set}")),
                    find(&format!("WEIGHTS_{set}")),
                    skin,
                ) {
                    let (a, b) = (self.values::<4>(a, 0.0)?, self.values::<4>(b, 0.0)?);
                    for (list, (a, b)) in weights.iter_mut().zip(a.iter().zip(b)) {
                        let pairs = a.iter().map(|j| *j as usize).zip(b);
                        list.extend(pairs.filter(|(j, w)| *w > 0.0 && *j < joints.len()));
                    }
                    set += 1;
                }
                let places: Vec<Matrix> = weights
                    .iter()
                    .map(|list| mix(list, |j| moved[j]).unwrap_or(worlds[i]))
                    .collect();
                for list in &mut weights {
                    match list.is_empty() {
                        true => list.push((i, 1.0)),
                        false => list.iter_mut().for_each(|w| w.0 = joints[w.0]),
                    }
                }
                let normals = find("NORMAL")
                    .map(|a| self.values::<3>(a, 0.0))
                    .transpose()?;
                let normals = normals.filter(|n| n.len() == count).map(|normals| {
                    std::iter::zip(normals, &places)
                        .map(|(n, m)| math::normalize(math::direction(&upright(m), n)))
                        .collect()
                });
                let mut triangles: Vec<u32> = match number(&primitive["indices"]) {
                    Some(a) => {
                        let list = self.values::<1>(a, 0.0)?;
                        list.iter().map(|v| v[0] as u32).collect()
                    }
                    None => (0..count as u32).collect(),
                };
                if mode > 4 {
                    let corner = |k: usize| match (mode, k % 2) {
                        (5, 0) => [k, k + 1, k + 2],
                        (5, _) => [k + 1, k, k + 2],
                        _ => [0, k + 1, k + 2],
                    };
                    let all = (0..triangles.len().saturating_sub(2)).flat_map(corner);
                    triangles = all.map(|k| triangles[k]).collect();
                }
                triangles.truncate(triangles.len() / 3 * 3);
                if triangles.iter().any(|&t| t as usize >= count) {
                    return fail("This glTF file is damaged");
                }
                let mut part = Part {
                    name: name.unwrap_or_default().to_owned(),
                    points: std::iter::zip(&points, &places)
                        .map(|(p, m)| math::point(m, *p))
                        .collect(),
                    normals,
                    map: vec![[0.0; 2]; count],
                    triangles,
                    weights,
                    color: [1.0; 3],
                    ..Part::default()
                };
                self.paint(primitive, &mut part, &mut figure, &mut pictures, &file)?;
                figure.parts.push(part);
            }
        }
        Ok(figure)
    }

    fn paint(
        &self,
        primitive: &Value,
        part: &mut Part,
        figure: &mut Figure,
        pictures: &mut HashMap<usize, Option<usize>>,
        file: &impl Fn(&str) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let material = number(&primitive["material"]);
        let Some(material) = material.and_then(|m| self.list("materials").get(m)) else {
            part.color = [0.8; 3];
            return Ok(());
        };
        part.both_sides = material["doubleSided"].as_bool() == Some(true);
        let basic = &material["pbrMetallicRoughness"];
        let gloss = &material["extensions"]["KHR_materials_pbrSpecularGlossiness"];
        let maps = [
            (&basic["baseColorTexture"], &basic["baseColorFactor"]),
            (&gloss["diffuseTexture"], &gloss["diffuseFactor"]),
            (&material["emissiveTexture"], &material["emissiveFactor"]),
        ];
        let none = (
            &Value::Null,
            if gloss.is_null() {
                maps[0].1
            } else {
                maps[1].1
            },
        );
        let (texture, factor) = maps.into_iter().find(|m| !m.0.is_null()).unwrap_or(none);
        if let Some(factor) = factor.as_array() {
            part.color = std::array::from_fn(|k| {
                let value = factor.get(k).and_then(Value::as_f64);
                to_screen(value.unwrap_or(1.0) as f32)
            });
        }
        let Some(index) = number(&texture["index"]) else {
            return Ok(());
        };
        let change = &texture["extensions"]["KHR_texture_transform"];
        let set = number(&change["texCoord"]).or(number(&texture["texCoord"]));
        let map = number(&primitive["attributes"][format!("TEXCOORD_{}", set.unwrap_or(0))]);
        if let Some(map) = map {
            let map = self.values::<2>(map, 0.0)?;
            let get = |name: &str, k: usize, other: f32| {
                change[name][k].as_f64().map_or(other, |v| v as f32)
            };
            let (sin, cos) = (change["rotation"].as_f64().unwrap_or(0.0) as f32).sin_cos();
            let turned = |[u, v]: [f32; 2]| {
                let (u, v) = (u * get("scale", 0, 1.0), v * get("scale", 1, 1.0));
                [
                    cos * u + sin * v + get("offset", 0, 0.0),
                    cos * v - sin * u + get("offset", 1, 0.0),
                ]
            };
            if map.len() == part.map.len() {
                part.map = map.into_iter().map(turned).collect();
            }
        }
        let texture = &self.list("textures").get(index).unwrap_or(&Value::Null);
        let other = &texture["extensions"]["EXT_texture_webp"]["source"];
        let Some(source) = number(&texture["source"]).or(number(other)) else {
            return Ok(());
        };
        if let Some(known) = pictures.get(&source) {
            part.picture = *known;
            return Ok(());
        }
        let broken = || Error("This glTF file is damaged".into());
        let image = self.list("images").get(source).ok_or_else(broken)?;
        let data = match (image["uri"].as_str(), number(&image["bufferView"])) {
            (Some(uri), _) => match uri.strip_prefix("data:") {
                Some(rest) => Some(base64(rest.split_once(',').ok_or_else(broken)?.1)?),
                None => file(uri).ok(),
            },
            (None, Some(view)) => {
                let view = self.list("bufferViews").get(view).ok_or_else(broken)?;
                let buffer = number(&view["buffer"]).and_then(|b| self.buffers.get(b));
                let start = number(&view["byteOffset"]).unwrap_or(0);
                let end = start + number(&view["byteLength"]).unwrap_or(0);
                let data = buffer.and_then(|b| b.get(start..end));
                Some(data.ok_or_else(broken)?.to_vec())
            }
            _ => None,
        };
        if data.is_none() {
            let name = image["uri"].as_str().unwrap_or_default();
            let note = format!("The picture {name} was not found. Put it next to the file");
            figure.notes.push(note);
        }
        part.picture = data.map(|data| {
            figure.pictures.push(data);
            figure.pictures.len() - 1
        });
        pictures.insert(source, part.picture);
        Ok(())
    }

    fn clips(&self) -> Result<Vec<Clip>> {
        let (parents, rest) = self.worlds();
        let nodes = self.list("nodes");
        let joints: Vec<Joint> = (0..nodes.len())
            .map(|i| Joint {
                name: nodes[i]["name"].as_str().unwrap_or_default().to_owned(),
                parent: parents[i],
                at: position(&rest[i]),
            })
            .collect();
        // eltern kommen in der datei nicht immer zuerst
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        let deep = |mut i: usize| {
            let mut count = 0;
            while let Some(parent) = parents[i].filter(|_| count < nodes.len()) {
                (i, count) = (parent, count + 1);
            }
            count
        };
        order.sort_by_key(|&i| deep(i));
        let mut out = Vec::new();
        for animation in self.list("animations") {
            let motions = self.moves(animation)?;
            let count = motions.iter().map(|m| m.1.len()).max().unwrap_or(0);
            if count < 2 {
                continue;
            }
            let motions: HashMap<usize, Vec<Pose>> = motions.into_iter().collect();
            let frames = (0..count).map(|frame| {
                let mut worlds = rest.clone();
                for &i in &order {
                    let local = match motions.get(&i) {
                        Some(poses) => {
                            let pose = poses[frame.min(poses.len() - 1)];
                            math::compose(pose.scale, pose.rotation, pose.position)
                        }
                        None => Self::local(&nodes[i]),
                    };
                    worlds[i] = match parents[i] {
                        Some(parent) => math::multiply(&worlds[parent], &local),
                        None => local,
                    };
                }
                worlds
            });
            out.push(Clip {
                name: animation["name"].as_str().unwrap_or_default().to_owned(),
                joints: joints.clone(),
                rest: rest.clone(),
                frames: frames.collect(),
            });
        }
        Ok(out)
    }

    fn motions(&self, animation: &Value) -> Result<Vec<Motion>> {
        let nodes = self.list("nodes");
        let all = self.moves(animation)?.into_iter().map(|(i, poses)| Motion {
            bone: nodes[i]["name"].as_str().unwrap_or_default().to_owned(),
            poses,
        });
        Ok(all.collect())
    }

    fn moves(&self, animation: &Value) -> Result<Vec<(usize, Vec<Pose>)>> {
        struct Channel {
            node: usize,
            path: String,
            times: Vec<f32>,
            values: Vec<[f32; 4]>,
            kind: String,
        }
        let mut channels = Vec::new();
        for channel in animation["channels"].as_array().into_iter().flatten() {
            let Some(node) = number(&channel["target"]["node"]) else {
                continue;
            };
            let sampler = number(&channel["sampler"]).unwrap_or(0);
            let sampler = &animation["samplers"][sampler];
            let (Some(input), Some(output)) =
                (number(&sampler["input"]), number(&sampler["output"]))
            else {
                continue;
            };
            let path = channel["target"]["path"].as_str().unwrap_or_default();
            if path == "weights" {
                continue;
            }
            channels.push(Channel {
                node,
                path: path.to_owned(),
                times: self.values::<1>(input, 0.0)?.iter().map(|t| t[0]).collect(),
                values: self.values::<4>(output, 0.0)?,
                kind: sampler["interpolation"]
                    .as_str()
                    .unwrap_or("LINEAR")
                    .to_owned(),
            });
        }
        let ends = channels.iter().filter_map(|c| c.times.last());
        let last = ends.copied().fold(0.0, f32::max);
        let frames = (last * RATE).round().clamp(0.0, 32766.0) as usize;
        let mut nodes: Vec<usize> = channels.iter().map(|c| c.node).collect();
        nodes.sort_unstable();
        nodes.dedup();
        let mut out = Vec::new();
        for index in nodes {
            let Some(node) = self.list("nodes").get(index) else {
                continue;
            };
            let mut poses = vec![Self::rest(node); frames + 1];
            for channel in channels.iter().filter(|c| c.node == index) {
                let turn = channel.path == "rotation";
                for (i, pose) in poses.iter_mut().enumerate() {
                    let time = i as f32 / RATE;
                    let v = sample(&channel.times, &channel.values, &channel.kind, turn, time);
                    match (channel.path.as_str(), v) {
                        ("translation", Some([x, y, z, _])) => pose.position = [x, y, z],
                        ("scale", Some([x, y, z, _])) => pose.scale = [x, y, z],
                        ("rotation", Some(v)) => pose.rotation = unit(v),
                        _ => {}
                    }
                }
            }
            out.push((index, poses));
        }
        Ok(out)
    }
}

fn sample(
    times: &[f32],
    values: &[[f32; 4]],
    kind: &str,
    turn: bool,
    time: f32,
) -> Option<[f32; 4]> {
    let cubic = kind == "CUBICSPLINE";
    let value = |i: usize| values.get(if cubic { i * 3 + 1 } else { i }).copied();
    let i = times.partition_point(|&t| t <= time).saturating_sub(1);
    let (Some(&from), Some(&to)) = (times.get(i), times.get(i + 1)) else {
        return value(i);
    };
    let (a, mut b) = (value(i)?, value(i + 1)?);
    let step = to - from;
    let t = if step > 0.0 {
        ((time - from) / step).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if kind == "STEP" {
        return Some(a);
    }
    if cubic {
        let (leave, arrive) = (values.get(i * 3 + 2)?, values.get(i * 3 + 3)?);
        let (t2, t3) = (t * t, t * t * t);
        return Some(std::array::from_fn(|k| {
            (2.0 * t3 - 3.0 * t2 + 1.0) * a[k]
                + step * (t3 - 2.0 * t2 + t) * leave[k]
                + (3.0 * t2 - 2.0 * t3) * b[k]
                + step * (t3 - t2) * arrive[k]
        }));
    }
    if turn {
        let same: f32 = std::iter::zip(a, b).map(|(a, b)| a * b).sum();
        if same < 0.0 {
            b = b.map(|v| -v);
        }
        let angle = same.abs().min(1.0).acos();
        if angle > 1e-3 {
            let (x, y) = (((1.0 - t) * angle).sin(), (t * angle).sin());
            return Some(std::array::from_fn(|k| (a[k] * x + b[k] * y) / angle.sin()));
        }
    }
    Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
}
