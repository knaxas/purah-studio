//! `.3mf` aus dem 3D-Druck: ein ZIP mit XML drin
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};

use super::{HashMap, Weld, Z_UP, broken, is_mirrored, turn_point};
use crate::{
    Error, Result,
    figure::Figure,
    math::{self, IDENTITY, Matrix, Vec3},
};

#[derive(Default)]
struct Object {
    points: Vec<Vec3>,
    /// Ecken und Farbe
    faces: Vec<([usize; 3], Paint)>,
    parts: Vec<(String, Matrix)>,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Paint {
    color: Option<[f32; 3]>,
    picture: Option<(usize, [[f32; 2]; 3])>,
}

#[derive(Default)]
struct Group {
    colors: Vec<[f32; 3]>,
    maps: Vec<[f32; 2]>,
    picture: Option<usize>,
}

fn matrix(text: Option<&str>) -> Matrix {
    let v: Vec<f32> = text
        .unwrap_or_default()
        .split_ascii_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    if v.len() != 12 {
        return IDENTITY;
    }
    std::array::from_fn(|r| std::array::from_fn(|c| v[c * 3 + r]))
}

fn color(text: &str) -> Option<[f32; 3]> {
    let part = |k: usize| {
        let raw = text.get(1 + k * 2..3 + k * 2)?;
        Some(f32::from(u8::from_str_radix(raw, 16).ok()?) / 255.0)
    };
    Some([part(0)?, part(1)?, part(2)?])
}

fn number<T: std::str::FromStr>(node: Node<'_, '_>, name: &str) -> Option<T> {
    node.attribute(name)?.parse().ok()
}

fn key(file: &str, id: &str) -> String {
    format!("{}#{id}", file.trim_start_matches('/').to_lowercase())
}

pub fn read(data: &[u8]) -> Result<Figure> {
    let damaged = |e: &dyn std::fmt::Display| Error(format!("This 3MF file is damaged: {e}"));
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| damaged(&e))?;
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| damaged(&e))?;
        let mut own = Vec::new();
        let mut limited = (&mut entry).take(1 << 30);
        limited.read_to_end(&mut own).map_err(|e| damaged(&e))?;
        let name = entry.name().map_err(|e| damaged(&e))?;
        files.insert(name.trim_start_matches('/').to_lowercase(), own);
    }
    let main = files
        .get("_rels/.rels")
        .and_then(|raw| {
            let text = String::from_utf8_lossy(raw).into_owned();
            let document = Document::parse(&text).ok()?;
            let mut all = document.descendants();
            let link = all.find(|n| n.attribute("Type").is_some_and(|t| t.ends_with("3dmodel")))?;
            let target = link.attribute("Target")?;
            Some(target.trim_start_matches('/').to_lowercase())
        })
        .unwrap_or("3d/3dmodel.model".into());
    let mut figure = Figure::default();
    let mut objects: HashMap<String, Object> = HashMap::new();
    let mut build: Vec<(String, Matrix)> = Vec::new();
    let mut unit = 0.001;
    for (name, raw) in &files {
        if !name.ends_with(".model") {
            continue;
        }
        let text = String::from_utf8_lossy(raw);
        let document =
            Document::parse(text.trim_start_matches('\u{feff}')).map_err(|e| damaged(&e))?;
        let root = document.root_element();
        let link = |node: Node<'_, '_>| {
            let path = node.attributes().find(|a| a.name() == "path");
            let id = node.attribute("objectid").unwrap_or_default();
            key(path.map_or(name.as_str(), |p| p.value()), id)
        };
        if *name == main {
            unit = match root.attribute("unit") {
                Some("micron") => 1e-6,
                Some("centimeter") => 0.01,
                Some("inch") => 0.0254,
                Some("foot") => 0.3048,
                Some("meter") => 1.0,
                _ => 0.001,
            };
            for item in root.descendants().filter(|n| n.tag_name().name() == "item") {
                build.push((link(item), matrix(item.attribute("transform"))));
            }
        }
        let mut pictures: HashMap<&str, usize> = HashMap::new();
        let mut groups: HashMap<&str, Group> = HashMap::new();
        for node in root.descendants() {
            let id = node.attribute("id").unwrap_or_default();
            let parts = || node.children().filter(Node::is_element);
            match node.tag_name().name() {
                "texture2d" => {
                    let path = node.attribute("path").unwrap_or_default();
                    let path = path.trim_start_matches('/').to_lowercase();
                    if let Some(raw) = files.get(&path) {
                        pictures.insert(id, figure.pictures.len());
                        figure.pictures.push(raw.clone());
                    }
                }
                "basematerials" => {
                    let colors = parts().map(|b| color(b.attribute("displaycolor")?));
                    let colors = colors.map(|c| c.unwrap_or([0.8; 3])).collect();
                    groups.insert(
                        id,
                        Group {
                            colors,
                            ..Group::default()
                        },
                    );
                }
                "colorgroup" => {
                    let colors = parts().map(|b| color(b.attribute("color")?));
                    let colors = colors.map(|c| c.unwrap_or([0.8; 3])).collect();
                    groups.insert(
                        id,
                        Group {
                            colors,
                            ..Group::default()
                        },
                    );
                }
                "texture2dgroup" => {
                    let maps = parts().map(|m| {
                        let v: f32 = number(m, "v").unwrap_or(0.0);
                        [number(m, "u").unwrap_or(0.0), 1.0 - v]
                    });
                    let picture = node.attribute("texid").and_then(|t| pictures.get(t));
                    groups.insert(
                        id,
                        Group {
                            maps: maps.collect(),
                            picture: picture.copied(),
                            ..Group::default()
                        },
                    );
                }
                "object" => {
                    let mut object = Object::default();
                    let whole = (node.attribute("pid"), number(node, "pindex"));
                    for part in node.descendants() {
                        match part.tag_name().name() {
                            "vertex" => {
                                let all = ["x", "y", "z"].map(|n| number(part, n).unwrap_or(0.0));
                                object.points.push(all);
                            }
                            "triangle" => {
                                let corners = ["v1", "v2", "v3"]
                                    .map(|n| number(part, n).unwrap_or(usize::MAX));
                                let own = part.attribute("pid").or(whole.0);
                                let first = number(part, "p1").or(whole.1);
                                let slots = ["p1", "p2", "p3"].map(|n| number(part, n).or(first));
                                let group = own.and_then(|id| groups.get(id));
                                let paint = group.and_then(|g| {
                                    let first: usize = first?;
                                    Some(match g.picture {
                                        Some(picture) => Paint {
                                            picture: Some((
                                                picture,
                                                slots.map(|s: Option<usize>| {
                                                    s.and_then(|s| g.maps.get(s))
                                                        .copied()
                                                        .unwrap_or_default()
                                                }),
                                            )),
                                            color: None,
                                        },
                                        None => Paint {
                                            color: g.colors.get(first).copied(),
                                            picture: None,
                                        },
                                    })
                                });
                                object.faces.push((corners, paint.unwrap_or_default()));
                            }
                            "component" => object
                                .parts
                                .push((link(part), matrix(part.attribute("transform")))),
                            _ => {}
                        }
                    }
                    objects.insert(key(name, id), object);
                }
                _ => {}
            }
        }
    }
    let start = Z_UP.map(|row| row.map(|v| v * unit));
    let mut welds: Vec<(Paint, Weld)> = Vec::new();
    let mut budget = 10_000;
    let mut waiting: Vec<(String, Matrix)> = build
        .into_iter()
        .map(|(id, m)| (id, math::multiply(&start, &m)))
        .collect();
    while let Some((id, m)) = waiting.pop() {
        budget -= 1;
        if budget == 0 {
            return broken("3MF");
        }
        let Some(object) = objects.get(&id) else {
            continue;
        };
        for (other, own) in &object.parts {
            waiting.push((other.clone(), math::multiply(&m, own)));
        }
        let points: Vec<Vec3> = object.points.iter().map(|p| turn_point(&m, *p)).collect();
        for (corners, paint) in &object.faces {
            if corners.iter().any(|&i| i >= points.len()) {
                return broken("3MF");
            }
            let same = |other: &Paint| {
                other.color == paint.color
                    && other.picture.map(|p| p.0) == paint.picture.map(|p| p.0)
            };
            let index = welds.iter().position(|w| same(&w.0)).unwrap_or_else(|| {
                welds.push((*paint, Weld::new("3mf")));
                welds.len() - 1
            });
            let maps = paint.picture.map_or([[0.0; 2]; 3], |p| p.1);
            let mut order = [0, 1, 2];
            if is_mirrored(&m) {
                order.reverse();
            }
            for k in order {
                welds[index]
                    .1
                    .corner(points[corners[k]], None, maps[k], Vec::new);
            }
        }
    }
    for (paint, weld) in welds {
        let mut part = weld.done();
        part.color = paint.color.unwrap_or([0.8; 3]);
        if let Some((picture, _)) = paint.picture {
            part.picture = Some(picture);
            part.color = [1.0; 3];
        }
        figure.parts.push(part);
    }
    Ok(figure)
}
