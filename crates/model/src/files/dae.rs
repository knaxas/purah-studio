//! `.dae` (Collada): alles verweist kreuz und quer über Namen aufeinander
use roxmltree::{Document, Node};

use super::{
    HashMap, Path, Pictures, Weld, Z_UP, broken, fan, is_mirrored, joint, origin, turn_normal,
    turn_point,
};
use crate::{
    Error, Result, fail,
    figure::{Figure, mix},
    math::{self, IDENTITY, Matrix, Vec3},
};

type Element<'a> = Node<'a, 'a>;

fn child<'a>(node: Element<'a>, name: &str) -> Option<Element<'a>> {
    node.children()
        .find(|c| c.has_tag_name(name) || c.tag_name().name() == name)
}

fn children<'a>(node: Element<'a>, name: &'a str) -> impl Iterator<Item = Element<'a>> {
    node.children().filter(move |c| c.tag_name().name() == name)
}

fn inside<'a>(node: Element<'a>, name: &str) -> Option<Element<'a>> {
    node.descendants().find(|c| c.tag_name().name() == name)
}

fn numbers<T: std::str::FromStr>(node: Element<'_>) -> Vec<T> {
    let text = node.text().unwrap_or_default();
    let words = text.split_ascii_whitespace();
    words.filter_map(|w| w.parse().ok()).collect()
}

fn matrix(v: &[f32]) -> Option<Matrix> {
    (v.len() >= 12).then(|| std::array::from_fn(|r| std::array::from_fn(|c| v[r * 4 + c])))
}

struct Source {
    values: Vec<f32>,
    names: Vec<String>,
    stride: usize,
}

struct Scene<'a> {
    ids: HashMap<&'a str, Element<'a>>,
    figure: Figure,
    pictures: Pictures,
    /// Zu jedem Knoten sein Platz und seine Nummer
    places: HashMap<roxmltree::NodeId, (Matrix, usize)>,
    path: &'a Path,
    budget: usize,
}

/// Ein Knoten, der ein Netz zeigt, dazu sein Platz und seine Nummer
struct Shown<'a> {
    instance: Element<'a>,
    place: Matrix,
    number: usize,
}

struct Skin {
    /// Knochennummer und die Matrix, die Punkte aus dem Netz zu ihm bringt
    bones: Vec<(usize, Matrix)>,
    weights: Vec<Vec<(usize, f32)>>,
}

pub fn read(data: &[u8], path: &Path) -> Result<Figure> {
    let text = match data {
        [0xff, 0xfe, rest @ ..] => {
            let words = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            String::from_utf16_lossy(&words.collect::<Vec<_>>())
        }
        _ => String::from_utf8_lossy(data).into_owned(),
    };
    let text = text.trim_start_matches('\u{feff}');
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        ..roxmltree::ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options)
        .map_err(|e| Error(format!("This DAE file is damaged: {e}")))?;
    let root = document.root_element();
    if root.tag_name().name() != "COLLADA" {
        return broken("DAE");
    }
    let ids = root
        .descendants()
        .filter_map(|n| Some((n.attribute("id")?, n)));
    let mut scene = Scene {
        ids: ids.collect(),
        figure: Figure::default(),
        pictures: Pictures::default(),
        places: HashMap::new(),
        path,
        budget: 100_000,
    };
    let asset = child(root, "asset");
    let unit = asset.and_then(|a| child(a, "unit")?.attribute("meter")?.parse::<f32>().ok());
    let unit = unit.filter(|u| u.is_finite() && *u > 0.0).unwrap_or(1.0);
    let up = asset
        .and_then(|a| child(a, "up_axis")?.text())
        .unwrap_or("Y_UP");
    let turned = match up.trim() {
        "Z_UP" => Z_UP,
        "X_UP" => [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        _ => IDENTITY,
    };
    let start = turned.map(|row| row.map(|v| v * unit));
    let shown = child(root, "scene").and_then(|s| child(s, "instance_visual_scene"));
    let visual = shown
        .and_then(|s| scene.link(s.attribute("url")?))
        .or_else(|| inside(root, "visual_scene"));
    let Some(visual) = visual else {
        return fail("There is no 3D model in this file");
    };
    let mut all = Vec::new();
    for node in children(visual, "node") {
        scene.walk(node, &start, None, &mut all)?;
    }
    for shown in all {
        scene.show(&shown)?;
    }
    Ok(scene.figure)
}

impl<'a> Scene<'a> {
    fn link(&self, url: &str) -> Option<Element<'a>> {
        self.ids.get(url.trim().trim_start_matches('#')).copied()
    }

    fn walk(
        &mut self,
        node: Element<'a>,
        above: &Matrix,
        parent: Option<usize>,
        all: &mut Vec<Shown<'a>>,
    ) -> Result<()> {
        // sonst könnte sich ein knoten selbst einbauen, bis der speicher voll ist
        self.budget = match self.budget.checked_sub(1) {
            Some(left) => left,
            None => return broken("DAE"),
        };
        let mut own = *above;
        for part in node.children().filter(Element::is_element) {
            let v: Vec<f32> = numbers(part);
            let step = match (part.tag_name().name(), &v[..]) {
                ("matrix", _) => matrix(&v),
                ("translate", &[x, y, z]) => {
                    Some(math::compose([1.0; 3], [0., 0., 0., 1.], [x, y, z]))
                }
                ("scale", &[x, y, z]) => Some(math::compose([x, y, z], [0., 0., 0., 1.], [0.0; 3])),
                ("rotate", &[x, y, z, angle]) => {
                    let (s, c) = (angle.to_radians() / 2.0).sin_cos();
                    let [x, y, z] = math::normalize([x, y, z]).map(|v| v * s);
                    Some(math::compose([1.0; 3], [x, y, z, c], [0.0; 3]))
                }
                _ => None,
            };
            if let Some(step) = step {
                own = math::multiply(&own, &step);
            }
        }
        let number = self.figure.joints.len();
        let name = [
            node.attribute("name"),
            node.attribute("sid"),
            node.attribute("id"),
        ];
        let name = name.into_iter().flatten().next().unwrap_or_default();
        self.figure.joints.push(joint(name, parent, origin(&own)));
        self.places.insert(node.id(), (own, number));
        for part in node.children().filter(Element::is_element) {
            match part.tag_name().name() {
                "instance_geometry" | "instance_controller" => all.push(Shown {
                    instance: part,
                    place: own,
                    number,
                }),
                "instance_node" => {
                    let other = part.attribute("url").and_then(|u| self.link(u));
                    if let Some(other) = other {
                        self.walk(other, &own, Some(number), all)?;
                    }
                }
                "node" => self.walk(part, &own, Some(number), all)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn source(&self, url: &str) -> Option<Source> {
        let node = self.link(url)?;
        let accessor = inside(node, "accessor");
        let stride = accessor.and_then(|a| a.attribute("stride")?.parse().ok());
        let names = ["Name_array", "IDREF_array"];
        let names = names.iter().find_map(|n| child(node, n)?.text());
        let names = names.unwrap_or_default().split_ascii_whitespace();
        Some(Source {
            values: child(node, "float_array").map(numbers).unwrap_or_default(),
            names: names.map(str::to_owned).collect(),
            stride: stride.unwrap_or(1).max(1),
        })
    }

    fn input(&self, node: Element<'a>, semantic: &str) -> Option<Source> {
        let mut inputs = children(node, "input");
        let input = inputs.find(|i| i.attribute("semantic") == Some(semantic))?;
        self.source(input.attribute("source")?)
    }

    fn skin(&self, skin: Element<'a>, instance: Element<'a>) -> Option<Skin> {
        let shape = child(skin, "bind_shape_matrix")
            .map(numbers)
            .unwrap_or_default();
        let shape = matrix(&shape).unwrap_or(IDENTITY);
        let joints = child(skin, "joints")?;
        let names = self.input(joints, "JOINT")?.names;
        let back = self.input(joints, "INV_BIND_MATRIX")?.values;
        let starts: Vec<Element<'a>> = children(instance, "skeleton")
            .filter_map(|s| self.link(s.text()?))
            .collect();
        let find = |name: &str| -> Option<&(Matrix, usize)> {
            let known = |n: &Element<'a>| self.places.contains_key(&n.id());
            let named = |n: &Element<'a>| {
                known(n)
                    && [n.attribute("sid"), n.attribute("id"), n.attribute("name")]
                        .contains(&Some(name))
            };
            let near = starts.iter().find_map(|s| s.descendants().find(named));
            let any = || skin.document().descendants().find(named);
            self.places.get(&near.or_else(any)?.id())
        };
        let bones = names.iter().enumerate().map(|(i, name)| {
            let (world, number) = find(name)?;
            let back = back.get(i * 16..).and_then(matrix).unwrap_or(IDENTITY);
            let m = math::multiply(&math::multiply(world, &back), &shape);
            Some((*number, m))
        });
        let bones: Vec<_> = bones.collect::<Option<_>>()?;
        let list = child(skin, "vertex_weights")?;
        let offset = |semantic: &str| {
            let mut inputs = children(list, "input");
            let input = inputs.find(|i| i.attribute("semantic") == Some(semantic))?;
            input.attribute("offset")?.parse::<usize>().ok()
        };
        let (a, b) = (offset("JOINT")?, offset("WEIGHT")?);
        let steps = children(list, "input")
            .filter_map(|i| i.attribute("offset")?.parse::<usize>().ok())
            .max()?
            + 1;
        let values = self.input(list, "WEIGHT")?.values;
        let counts: Vec<usize> = numbers(child(list, "vcount")?);
        let v: Vec<i64> = numbers(child(list, "v")?);
        let mut rows = v.chunks_exact(steps);
        let mut weights = Vec::new();
        for count in counts {
            let mut own = Vec::new();
            for row in rows.by_ref().take(count) {
                let bone = usize::try_from(row[a]).ok().filter(|&b| b < bones.len());
                let weight = values.get(usize::try_from(row[b]).ok()?).copied();
                if let (Some(bone), Some(weight)) = (bone, weight.filter(|w| *w > 0.0)) {
                    own.push((bone, weight));
                }
            }
            weights.push(own);
        }
        Some(Skin { bones, weights })
    }

    fn show(&mut self, shown: &Shown<'a>) -> Result<()> {
        let instance = shown.instance;
        let Some(mut target) = instance.attribute("url").and_then(|u| self.link(u)) else {
            return Ok(());
        };
        let mut skin = None;
        // skin und morph können ineinander stecken
        for _ in 0..4 {
            if target.tag_name().name() != "controller" {
                break;
            }
            let Some(inner) = target.children().find(Element::is_element) else {
                return Ok(());
            };
            if inner.tag_name().name() == "skin" {
                skin = self.skin(inner, instance);
                if skin.is_none() {
                    self.figure
                        .notes
                        .push("The bones of one mesh are damaged".into());
                }
            }
            let next = inner.attribute("source").and_then(|s| self.link(s));
            let Some(next) = next else { return Ok(()) };
            target = next;
        }
        let Some(mesh) = child(target, "mesh") else {
            return Ok(());
        };
        let name = target.attribute("name").unwrap_or_default().to_owned();
        for primitive in mesh.children().filter(Element::is_element) {
            let kind = primitive.tag_name().name();
            if !["triangles", "polylist", "polygons", "tristrips", "trifans"].contains(&kind) {
                continue;
            }
            self.primitive(primitive, &name, shown, skin.as_ref())?;
        }
        Ok(())
    }

    fn primitive(
        &mut self,
        node: Element<'a>,
        name: &str,
        shown: &Shown<'a>,
        skin: Option<&Skin>,
    ) -> Result<()> {
        let mut points = None;
        let mut normals = None;
        let mut maps = None;
        let mut steps = 1;
        for input in children(node, "input") {
            let offset = input.attribute("offset").and_then(|o| o.parse().ok());
            let offset: usize = offset.unwrap_or(0);
            steps = steps.max(offset + 1);
            let url = input.attribute("source").unwrap_or_default();
            match input.attribute("semantic") {
                Some("VERTEX") => {
                    let Some(vertices) = self.link(url) else {
                        return broken("DAE");
                    };
                    points = self.input(vertices, "POSITION").map(|s| (s, offset));
                    if let Some(own) = self.input(vertices, "NORMAL") {
                        normals = Some((own, offset));
                    }
                    if let Some(own) = self.input(vertices, "TEXCOORD") {
                        maps = Some((own, offset));
                    }
                }
                Some("NORMAL") => normals = self.source(url).map(|s| (s, offset)),
                Some("TEXCOORD") if maps.is_none() => {
                    maps = self.source(url).map(|s| (s, offset));
                }
                _ => {}
            }
        }
        let Some((points, at)) = points else {
            return broken("DAE");
        };
        let kind = node.tag_name().name();
        let lists: Vec<Vec<usize>> = children(node, "p").map(numbers).collect();
        let mut triangles: Vec<[&[usize]; 3]> = Vec::new();
        for (n, list) in lists.iter().enumerate() {
            let rows: Vec<&[usize]> = list.chunks_exact(steps).collect();
            match kind {
                "triangles" => triangles.extend(rows.as_chunks::<3>().0),
                "polylist" => {
                    if n > 0 {
                        break;
                    }
                    let counts = child(node, "vcount").map(numbers).unwrap_or_default();
                    let mut from = 0usize;
                    for count in counts {
                        let count: usize = count;
                        let Some(own) = rows.get(from..from.saturating_add(count)) else {
                            return broken("DAE");
                        };
                        triangles.extend(fan(count).map(|t| t.map(|k| own[k])));
                        from += count;
                    }
                }
                "tristrips" => triangles.extend((2..rows.len()).map(|k| match k % 2 {
                    0 => [rows[k - 2], rows[k - 1], rows[k]],
                    _ => [rows[k - 1], rows[k - 2], rows[k]],
                })),
                _ => triangles.extend(fan(rows.len()).map(|t| t.map(|k| rows[k]))),
            }
        }
        let three = |s: &Source, i: usize| -> Option<Vec3> {
            let row = s.values.get(i.checked_mul(s.stride)?..)?;
            Some([*row.first()?, *row.get(1)?, *row.get(2)?])
        };
        let mut weld = Weld::new(name);
        for triangle in triangles {
            let mut corners = triangle;
            if is_mirrored(&shown.place) && skin.is_none() {
                corners.reverse();
            }
            for row in corners {
                let i = row[at];
                let Some(p) = three(&points, i) else {
                    return broken("DAE");
                };
                let own = skin.and_then(|s| s.weights.get(i)).map(Vec::as_slice);
                let own = own.unwrap_or_default();
                let m = skin
                    .and_then(|s| mix(own, |b| s.bones[b].1))
                    .unwrap_or(shown.place);
                let normal = normals.as_ref().and_then(|(s, o)| three(s, row[*o]));
                let normal = normal.map(|n| turn_normal(&m, n));
                let map = maps.as_ref().and_then(|(s, o)| {
                    let from = row[*o].checked_mul(s.stride)?;
                    Some([*s.values.get(from)?, 1.0 - *s.values.get(from + 1)?])
                });
                weld.corner(
                    turn_point(&m, p),
                    normal,
                    map.unwrap_or_default(),
                    || match skin {
                        Some(s) if !own.is_empty() => {
                            own.iter().map(|&(b, w)| (s.bones[b].0, w)).collect()
                        }
                        _ => vec![(shown.number, 1.0)],
                    },
                );
            }
        }
        let mut part = weld.done();
        let symbol = node.attribute("material").unwrap_or_default();
        let mut bound = shown.instance.descendants().filter(|n| {
            n.tag_name().name() == "instance_material" && n.attribute("symbol") == Some(symbol)
        });
        let material = bound.next().and_then(|b| b.attribute("target"));
        if let Some(material) = self.link(material.unwrap_or(symbol)) {
            self.paint(material, &mut part);
        }
        self.figure.parts.push(part);
        Ok(())
    }

    fn paint(&mut self, material: Element<'a>, part: &mut crate::figure::Part) {
        let name = material
            .attribute("name")
            .or(material.attribute("id"))
            .unwrap_or_default();
        let effect = inside(material, "instance_effect")
            .and_then(|e| e.attribute("url"))
            .and_then(|u| self.link(u));
        let Some(effect) = effect else { return };
        let by_sid = |sid: &str| {
            let mut all = effect.descendants();
            all.find(|n| n.tag_name().name() == "newparam" && n.attribute("sid") == Some(sid))
        };
        let shade = ["diffuse", "emission"].iter().find_map(|n| {
            let node = inside(effect, n)?;
            inside(node, "texture").map(|t| (n, t))
        });
        let mut file = String::new();
        if let Some((_, texture)) = shade {
            // von texture über sampler und surface zum bild, manche lassen stufen weg
            let mut id = texture.attribute("texture").unwrap_or_default();
            for _ in 0..3 {
                let Some(next) = by_sid(id) else { break };
                let step = inside(next, "source").or_else(|| inside(next, "init_from"));
                let step = step.and_then(|n| n.text());
                let image = inside(next, "instance_image").and_then(|i| i.attribute("url"));
                match step.or(image) {
                    Some(step) => id = step.trim().trim_start_matches('#'),
                    None => break,
                }
            }
            if let Some(from) = self.link(id).and_then(|i| inside(i, "init_from")) {
                let from = inside(from, "ref").unwrap_or(from);
                from.text().unwrap_or_default().trim().clone_into(&mut file);
            }
            file = file.replace("%20", " ");
            if let Some(rest) = file.strip_prefix("file://") {
                file = rest.trim_start_matches('/').to_owned();
            }
        }
        part.picture = self.pictures.find(&mut self.figure, self.path, &file, name);
        if part.picture.is_some() {
            part.color = [1.0; 3];
        } else if let Some(color) = inside(effect, "diffuse").and_then(|d| inside(d, "color"))
            && let [r, g, b, ..] = numbers::<f32>(color)[..]
        {
            part.color = [r, g, b];
        }
        part.both_sides = inside(effect, "double_sided")
            .and_then(|d| d.text())
            .is_some_and(|t| matches!(t.trim(), "1" | "true"));
    }
}
