//! Zieht einem Actor eine fremde Hülle über. Skelett, Bewegungen und Physik bleiben vom Original.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use formats::mcpk;
use media::{
    image::Image,
    texture::{Pixels, Textures},
};
use model::{
    Bone, Mesh, Model, Shape,
    animation::{self, Animation},
    clip::{self, Clip},
    figure::{self, Figure, Fit, Fitted, Part},
    material::{self, Kind, Names, Value},
    render,
    rig::Rig,
};

use crate::{GamePath, Workspace};

type Result<T> = std::result::Result<T, String>;

/// Eine 3D-Datei von außen
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shell {
    pub file: PathBuf,
    pub fit: Fit,
    pub moves: Vec<Move>,
}

impl Shell {
    pub fn has_moves(&self) -> bool {
        self.moves.iter().any(|m| !m.clip.is_empty())
    }
}

/// Eine eigene Bewegung statt einer von der Vorlage
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Move {
    /// Leer heißt, sie steckt in der Modelldatei
    pub file: PathBuf,
    pub clip: String,
    pub instead: String,
}

pub struct Preview {
    pub mesh: render::Mesh,
    pub picture: render::Texture,
    /// Arme und Beine wurden erkannt
    pub rigged: bool,
    pub notes: Vec<String>,
    /// Knochen und Gewichte je Punkt, damit man es bewegen kann
    pub bones: Vec<Bone>,
    pub weights: Vec<Vec<(usize, f32)>>,
    pub motions: Arc<Vec<Animation>>,
    /// Bewegungen aus der Modelldatei
    pub clips: Vec<String>,
    /// Nur wenn das Skelett selbst gebaut ist: die Figur in ihrer T-Pose und die Gelenke
    pub rig: Option<(render::Mesh, Rig)>,
}

const SIZE: usize = 2048;
/// Rand um jedes Bild, sonst mischen sich aus der Ferne die Nachbarn rein
const EDGE: usize = 8;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn texture_file(name: &str) -> GamePath {
    GamePath(format!("TexToGo/{name}.txtg"))
}

/// Verschiebt jedes Dreieck so, dass seine Karte bei 0 anfängt. Zurück kommt auch, wie oft das
/// Bild dann nebeneinander passen muss.
fn wrap(part: &Part, mesh: &mut Mesh) -> [usize; 2] {
    let mut most = [1usize; 2];
    let mut known: HashMap<(u32, [i32; 2]), u32> = HashMap::new();
    let old = std::mem::take(mesh);
    let mut new = Mesh {
        name: old.name.clone(),
        normals: old.normals.as_ref().map(|_| Vec::new()),
        weights: old.weights.as_ref().map(|_| Vec::new()),
        maps: vec![Vec::new()],
        ..Mesh::default()
    };
    for corners in old.triangles.as_chunks::<3>().0 {
        let maps = corners.map(|i| part.map.get(i as usize).copied().unwrap_or_default());
        let maps = maps.map(|m| m.map(|v| if v.is_finite() { v } else { 0.0 }));
        let shift: [i32; 2] = std::array::from_fn(|k| {
            let low = maps.iter().map(|m| m[k]).fold(f32::MAX, f32::min);
            (low + 1e-4).floor() as i32
        });
        for (&corner, map) in corners.iter().zip(maps) {
            let map: [f32; 2] = std::array::from_fn(|k| (map[k] - shift[k] as f32).max(0.0));
            for (most, value) in most.iter_mut().zip(map) {
                *most = (*most).max((value - 1e-3).ceil().clamp(1.0, 8.0) as usize);
            }
            let next = new.points.len() as u32;
            let index = *known.entry((corner, shift)).or_insert(next);
            new.triangles.push(index);
            if index == next {
                let i = corner as usize;
                new.points.push(old.points[i]);
                new.maps[0].push(map);
                if let (Some(new), Some(old)) = (&mut new.normals, &old.normals) {
                    new.push(old[i]);
                }
                if let (Some(new), Some(old)) = (&mut new.weights, &old.weights) {
                    new.push(old[i].clone());
                }
            }
        }
    }
    *mesh = new;
    most
}

fn colored(image: &Image, color: [f32; 3]) -> Image {
    let mut image = image.clone();
    for pixel in image.rgba.as_chunks_mut::<4>().0 {
        for (value, factor) in pixel.iter_mut().zip(color) {
            *value = (f32::from(*value) * factor).round() as u8;
        }
        pixel[3] = 255;
    }
    image
}

/// Alle Materialien auf ein Bild, dann reicht im Spiel ein einziges Netz.
fn join(figure: &Figure, fitted: Fitted) -> Result<(Mesh, Image, Vec<String>)> {
    let mut notes = fitted.notes;
    if fitted.long_arms {
        notes.push("The arms were made longer to fit the template".to_owned());
    }
    let mut pictures = Vec::new();
    for data in &figure.pictures {
        let picture = Image::from_any(data);
        if let Err(e) = &picture {
            notes.push(e.to_string());
        }
        pictures.push(picture.ok().filter(|p| p.width > 0 && p.height > 0));
    }
    /// Bild oder keins, Farbe, und wie oft es nebeneinander passt
    struct Cell {
        picture: Option<usize>,
        color: [f32; 3],
        times: [usize; 2],
    }
    let mut cells: Vec<Cell> = Vec::new();
    let mut meshes = fitted.meshes;
    let mut places = Vec::new();
    for (part, mesh) in figure.parts.iter().zip(&mut meshes) {
        let times = wrap(part, mesh);
        let picture = part.picture.filter(|&p| pictures[p].is_some());
        let same = |c: &Cell| c.picture == picture && c.color == part.color;
        let index = cells.iter().position(same).unwrap_or_else(|| {
            cells.push(Cell {
                picture,
                color: part.color,
                times: [1; 2],
            });
            cells.len() - 1
        });
        for (most, times) in cells[index].times.iter_mut().zip(times) {
            *most = (*most).max(times);
        }
        places.push(index);
    }
    // einfache farben brauchen kaum platz und teilen sich ein feld
    let textured = cells.iter().filter(|c| c.picture.is_some()).count();
    let plain = cells.len() - textured;
    let big = textured + usize::from(plain > 0);
    let steps = (1..).find(|n| n * n >= big).unwrap_or(1);
    let single = cells.iter().find_map(|c| pictures[c.picture?].as_ref());
    let size = match (textured, single) {
        (0, _) => 128,
        (1, Some(p)) if plain == 0 => p.width.max(p.height).next_power_of_two().clamp(256, SIZE),
        _ => SIZE,
    };
    let edge = if big == 1 && plain == 0 { 0 } else { EDGE };
    let field = size / steps;
    let small = (1..).find(|n| n * n >= plain).unwrap_or(1);
    let mut atlas = Image {
        width: size,
        height: size,
        rgba: [128, 128, 128, 255].repeat(size * size),
    };
    let (mut pictured, mut flat) = (0, 0);
    let mut areas = Vec::new();
    for cell in &cells {
        let slot = if cell.picture.is_some() {
            pictured += 1;
            pictured - 1
        } else {
            textured
        };
        let (left, top) = (slot % steps * field, slot / steps * field);
        let Some(picture) = cell.picture.and_then(|p| pictures[p].as_ref()) else {
            let own = field / small;
            let (x, y) = (left + flat % small * own, top + flat / small * own);
            flat += 1;
            let color = cell.color.map(|v| (v * 255.0).round() as u8);
            for row in y..y + own {
                for column in x..x + own {
                    let at = (row * size + column) * 4;
                    atlas.rgba[at..at + 3].copy_from_slice(&color);
                }
            }
            areas.push((
                [(x + own / 2) as f32, (y + own / 2) as f32],
                [0.0, 0.0],
                [1, 1],
            ));
            continue;
        };
        let inside = field - edge * 2;
        let parts = cell.times.map(|t| (inside / t).max(1));
        let picture = colored(picture, cell.color).scaled(parts[0], parts[1]);
        let used = [parts[0] * cell.times[0], parts[1] * cell.times[1]];
        for row in 0..field.min(used[1] + edge * 2) {
            for column in 0..field.min(used[0] + edge * 2) {
                let x = (column + parts[0] * 8 - edge.min(parts[0] * 8)) % parts[0];
                let y = (row + parts[1] * 8 - edge.min(parts[1] * 8)) % parts[1];
                let from = (y * parts[0] + x) * 4;
                let to = ((top + row) * size + left + column) * 4;
                atlas.rgba[to..to + 4].copy_from_slice(&picture.rgba[from..from + 4]);
            }
        }
        areas.push((
            [(left + edge) as f32, (top + edge) as f32],
            used.map(|v| v as f32),
            cell.times,
        ));
    }
    let count: usize = meshes.iter().map(|m| m.points.len()).sum();
    let mut out = Mesh {
        normals: Some(Vec::new()),
        weights: Some(Vec::new()),
        maps: vec![Vec::new()],
        ..Mesh::default()
    };
    for ((mesh, part), place) in meshes.into_iter().zip(&figure.parts).zip(places) {
        let (start, extent, times) = areas[place];
        let own = mesh.points.len();
        let maps = mesh.maps[0].iter().map(|m| {
            std::array::from_fn(|k| {
                let inside = (m[k] / times[k] as f32).clamp(0.0, 1.0);
                (start[k] + inside * extent[k]) / size as f32
            })
        });
        let maps: Vec<[f32; 2]> = maps.collect();
        // von hinten sieht man sonst durch umhänge und haare durch
        let sides = if part.both_sides && count < 30_000 {
            2
        } else {
            1
        };
        for side in 0..sides {
            let first = out.points.len() as u32;
            out.points.extend(&mesh.points);
            out.maps[0].extend(&maps);
            let turned = |n: &[f32; 3]| if side == 0 { *n } else { n.map(|v| -v) };
            match (&mut out.normals, &mesh.normals) {
                (Some(all), Some(new)) => all.extend(new.iter().map(turned)),
                (all, _) => *all = None,
            }
            match (&mut out.weights, &mesh.weights) {
                (Some(all), Some(new)) => all.extend(new.iter().cloned()),
                (all, _) => *all = None,
            }
            for &[a, b, c] in mesh.triangles.as_chunks::<3>().0 {
                let corners = if side == 0 { [a, b, c] } else { [a, c, b] };
                out.triangles.extend(corners.map(|i| i + first));
            }
        }
        debug_assert_eq!(own, maps.len());
    }
    if out
        .normals
        .as_ref()
        .is_some_and(|n| n.len() != out.points.len())
    {
        out.normals = None;
    }
    if out
        .weights
        .as_ref()
        .is_some_and(|w| w.len() != out.points.len())
    {
        out.weights = None;
    }
    Ok((out, atlas, notes))
}

/// Das Netz, das den meisten Platz bietet: weich verbiegbar und mit normalem Material
fn main_shape(model: &Model) -> Option<&Shape> {
    let rate = |shape: &&Shape| {
        let has = |name: &str| {
            let material = model.materials.get(shape.material);
            material.is_some_and(|m| m.textures.iter().any(|t| t.0 == name))
        };
        let bends = shape.influences.min(4);
        (has("_a0"), has("_n0"), bends > 1, shape.vertices)
    };
    model.shapes.iter().max_by_key(rate)
}

/// Das Letzte von jeder Sorte, sonst dauert jeder Reglerzug wieder Sekunden.
struct Kept<T>(Mutex<Option<(PathBuf, Option<SystemTime>, T)>>);

impl<T: Clone> Kept<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn get(&self, path: &Path, read: impl FnOnce() -> Result<T>) -> Result<T> {
        let changed = path.metadata().and_then(|m| m.modified()).ok();
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, value)) = kept
            .as_ref()
            .filter(|k| k.0 == path && k.1 == changed && changed.is_some())
        {
            return Ok(value.clone());
        }
        let value = read()?;
        *kept = Some((path.to_owned(), changed, value.clone()));
        Ok(value)
    }
}

pub(crate) fn figure_of(path: &Path) -> Result<Arc<Figure>> {
    static KEPT: Kept<Arc<Figure>> = Kept::new();
    KEPT.get(path, || figure::read(path).map(Arc::new).map_err(text))
}

pub fn clips_of(path: &Path) -> Result<Arc<Vec<Clip>>> {
    static KEPT: Kept<Arc<Vec<Clip>>> = Kept::new();
    KEPT.get(path, || clip::read(path).map(Arc::new).map_err(text))
}

pub(crate) fn open(data: &[u8]) -> Result<Model> {
    let models = Model::open(data).map_err(text)?;
    models.into_iter().next().ok_or("There is no model.".into())
}

impl Workspace {
    fn template_model(&self, actor: &str) -> Result<Model> {
        open(&self.read(&self.model_of(actor)?)?)
    }

    pub fn shell_preview(&self, from: &str, shell: &Shell) -> Result<Preview> {
        let figure = figure_of(&shell.file)?;
        let plain = self.template_model(from)?;
        let (own, rig) = match figure.with_bones(&plain, &shell.fit) {
            Some((figure, rig)) => (Arc::new(figure), rig),
            None => (figure, None),
        };
        let figure = &own;
        let (model, stiff) = shaped(plain, figure, shell)?;
        let fitted = figure.fit(&model, &shell.fit);
        let fitted = fitted.map_err(text)?;
        let rigged = fitted.rigged;
        let (mesh, picture, mut notes) = join(figure, fitted)?;
        notes.extend(stiff);
        let mut motions = Arc::new(Vec::new());
        let mut clips = Vec::new();
        if rigged {
            match clips_of(&shell.file) {
                Ok(all) => clips.extend(all.iter().map(|c| c.name.clone())),
                Err(e) => notes.push(e),
            }
            motions = self.motions_of(from, shell, &model)?;
        }
        let named = |name: &String| model.bones.iter().position(|b| b.name == *name);
        let weights = mesh.weights.iter().flatten().map(|list| {
            let list = list.iter();
            list.filter_map(|(name, w)| Some((named(name)?, *w)))
                .collect()
        });
        let weights = weights.collect();
        Ok(Preview {
            mesh: render::Mesh {
                points: mesh.points,
                normals: mesh.normals.unwrap_or_default(),
                map: mesh.maps.into_iter().next().unwrap_or_default(),
                triangles: mesh.triangles,
                color: [1.0; 3],
                texture: Some(0),
                ..render::Mesh::default()
            },
            picture: render::Texture {
                width: picture.width,
                height: picture.height,
                rgba: picture.rgba,
            },
            rigged,
            notes,
            weights,
            bones: model.bones,
            motions,
            clips,
            rig: rig.map(|rig| (figure.plain(), rig)),
        })
    }

    /// Datei mit den meisten Bewegungen, die dieser Actor benutzt
    pub(crate) fn motion_file(&self, actor: &str) -> Option<(String, GamePath)> {
        let model = self.model_of(actor).ok()?;
        let base = model.name().split('.').next()?.to_owned();
        let mut names = self.motion_projects(actor);
        names.push(base);
        let files = names.into_iter().filter_map(|name| {
            let path = GamePath(format!("Model/{name}.anim.bfres.zs"));
            let size = self.read(&path).ok()?.len();
            Some((size, name, path))
        });
        files.max_by_key(|f| f.0).map(|f| (f.1, f.2))
    }

    /// Alle Bewegungen der Vorlage, die eigenen sind schon drin.
    fn motions_of(&self, from: &str, shell: &Shell, model: &Model) -> Result<Arc<Vec<Animation>>> {
        static KEPT: Kept<Arc<Vec<Animation>>> = Kept::new();
        let Some((_, path)) = self.motion_file(from) else {
            return Ok(Arc::new(Vec::new()));
        };
        let moves = shell.has_moves();
        let read = |data: &[u8]| -> Result<Arc<Vec<Animation>>> {
            let mut all = animation::read(data).map_err(text)?;
            all.retain(|a| a.tracks.len() > 8);
            Ok(Arc::new(all))
        };
        if moves {
            return read(&self.with_moves(&self.read(&path)?, shell, model)?);
        }
        match self.source_file(&path) {
            Some(file) => KEPT.get(&file, || read(&self.read(&path)?)),
            None => read(&self.read(&path)?),
        }
    }

    pub(crate) fn with_moves(&self, data: &[u8], shell: &Shell, model: &Model) -> Result<Vec<u8>> {
        let mut data = data.to_vec();
        for own in shell.moves.iter().filter(|m| !m.clip.is_empty()) {
            let file = if own.file.as_os_str().is_empty() {
                &shell.file
            } else {
                &own.file
            };
            let clips = clips_of(file)?;
            let clip = clips.iter().find(|c| c.name == own.clip).ok_or_else(|| {
                format!("There is no movement “{}” in {}", own.clip, file.display())
            })?;
            let motions = clip.onto(model).map_err(text)?;
            data = animation::replace(&data, &own.instead, &motions).map_err(text)?;
        }
        Ok(data)
    }

    /// Das Aussehen von `look`, falls es ein anderes Skelett hat als `from`. Einfach austauschen
    /// geht dann nicht: Der Gegner taucht nicht auf oder steht nur steif rum.
    pub(crate) fn other_bones(&self, from: &str, look: &str) -> Result<Option<Figure>> {
        if from == look {
            return Ok(None);
        }
        let (own, other) = (self.template_model(from)?, self.template_model(look)?);
        if !figure::other_bones(&own, &other) {
            return Ok(None);
        }
        let picture = |name: &str| {
            let data = self.read(&texture_file(name)).ok()?;
            Textures::open(&data)
                .ok()?
                .image(0, 0, 0)
                .ok()?
                .to_png()
                .ok()
        };
        Figure::of(&other, picture).map(Some).map_err(text)
    }

    /// Schreibt die Texturen und liefert die fertige Modelldatei.
    pub(crate) fn dress(
        &self,
        name: &str,
        data: &[u8],
        figure: &Figure,
        shell: &Shell,
        report: &mut Vec<String>,
    ) -> Result<(Vec<u8>, Model)> {
        let fit = &shell.fit;
        let plain = open(data)?;
        let boned = figure.with_bones(&plain, fit);
        let figure = boned.as_ref().map_or(figure, |b| &b.0);
        let (model, stiff) = shaped(plain, figure, shell)?;
        let main = main_shape(&model).ok_or("The template has no mesh.")?;
        let fitted = figure.fit(&model, fit).map_err(text)?;
        let (mut mesh, picture, notes) = join(figure, fitted)?;
        mesh.name.clone_from(&main.name);
        mesh.add_levels(main.lods.len());
        let middle = mesh.points[0];
        let mut meshes = vec![mesh];
        // ganz löschen darf man sie nicht, die bewegungen suchen danach
        for shape in model.shapes.iter().filter(|s| s.name != main.name) {
            meshes.push(Mesh {
                name: shape.name.clone(),
                points: vec![middle; 3],
                normals: Some(vec![[0.0, 1.0, 0.0]; 3]),
                maps: vec![vec![[0.0; 2]; 3]; 4],
                triangles: vec![0, 1, 2],
                ..Mesh::default()
            });
        }
        let (data, _) = model.replace_meshes(&meshes).map_err(text)?;
        let mut body = mcpk::Package::parse(&data).map_err(text)?.body;
        let names = self.read(&GamePath(material::NAMES.into()))?;
        let names = Names::read(&names).map_err(text)?;
        let sheets = material::read(&body, &names).map_err(text)?;
        let sheet = sheets.first().and_then(|s| s.get(main.material));
        for entry in &sheet.ok_or("The template has no material.")?.entries {
            let (Kind::Texture, Value::Text(old)) = (entry.kind, &entry.value) else {
                continue;
            };
            let Some(kind) = entry.name.strip_prefix('_').and_then(|n| n.chars().next()) else {
                continue;
            };
            let Ok(file) = self.read(&texture_file(old)) else {
                continue;
            };
            let textures = Textures::open(&file).map_err(text)?;
            let Some(texture) = textures.list.first().filter(|t| t.layers == 1) else {
                continue;
            };
            let flat = |color: [u8; 4]| Image {
                width: 16,
                height: 16,
                rgba: color.repeat(256),
            };
            let (pixels, image) = match (entry.name.as_str(), kind) {
                ("_a0", _) => (Some(Pixels::Bc7), picture.clone()),
                (_, 'n') => (texture.pixels, flat([128, 128, 255, 255])),
                (_, 'e') => (texture.pixels, flat([0, 0, 0, 255])),
                // der durchschnitt ist langweilig, passt aber immer zum material
                _ => {
                    let old = textures.image(0, 0, 0).map_err(text)?;
                    (texture.pixels, flat(average(&old)))
                }
            };
            let pixels = pixels.ok_or("This texture has an unknown format.")?;
            let new = textures.rebuild(0, pixels, &image).map_err(text)?;
            let own = format!("{name}{}", entry.name);
            self.write(&texture_file(&own), new)?;
            report.push(format!("{}: own texture", texture_file(&own)));
            material::set(&mut body, entry, &Value::Text(own)).map_err(text)?;
        }
        report.extend(notes);
        report.extend(stiff);
        let data = mcpk::with_body(&data, &body).map_err(text)?;
        Ok((data, model))
    }
}

fn shaped(model: Model, figure: &Figure, shell: &Shell) -> Result<(Model, Option<String>)> {
    let own = if shell.fit.own_shape {
        figure.stretch_bones(&model).map_err(text)?
    } else {
        None
    };
    let model = own.unwrap_or(model);
    // ohne eigene bewegung würden sie eh nur steif dranhängen
    if !shell.has_moves() {
        return Ok((model, None));
    }
    figure.extra_bones(&model, &shell.fit).map_err(text)
}

fn average(image: &Image) -> [u8; 4] {
    let mut sums = [0u64; 4];
    for pixel in image.rgba.as_chunks::<4>().0 {
        for (sum, value) in sums.iter_mut().zip(pixel) {
            *sum += u64::from(*value);
        }
    }
    let count = (image.rgba.len() / 4).max(1) as u64;
    sums.map(|sum| (sum / count) as u8)
}
