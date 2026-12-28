//! `.usd`, `.usda`, `.usdc` und `.usdz`
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};

use super::{
    HashMap, Path, Weld, Z_UP, broken, fan, is_mirrored, joint, origin, turn_normal, turn_point,
    usdc,
};
use crate::{
    Error, Result, fail,
    figure::{Figure, Part, beside},
    math::{self, IDENTITY, Matrix, Vec3},
};

/// Tupel und Listen sind hier einfach alle Zahlen am Stück.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Numbers(Vec<f64>),
    Texts(Vec<String>),
}

impl Value {
    pub fn into_texts(self) -> Vec<String> {
        match self {
            Self::Texts(list) => list,
            Self::Numbers(_) => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reference {
    pub file: String,
    pub prim: String,
}

#[derive(Clone, Debug, Default)]
pub struct Prim {
    pub kind: String,
    pub children: Vec<String>,
    /// Verbindungen heißen `name.connect`, Extras sowas wie `name:interpolation`.
    pub values: HashMap<String, Value>,
    pub references: Vec<Reference>,
    /// Immer Gruppe und Auswahl abwechselnd
    pub chosen: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Stage {
    pub about: HashMap<String, Value>,
    pub prims: BTreeMap<String, Prim>,
}

impl Stage {
    pub fn prim(&mut self, path: &str) -> &mut Prim {
        self.prims.entry(path.to_owned()).or_default()
    }

    fn text(&self, name: &str) -> &str {
        match self.about.get(name) {
            Some(Value::Texts(list)) => list.first().map_or("", String::as_str),
            _ => "",
        }
    }
}

impl Prim {
    fn numbers(&self, name: &str) -> &[f64] {
        match self.values.get(name) {
            Some(Value::Numbers(list)) => list,
            _ => &[],
        }
    }

    fn floats(&self, name: &str) -> Vec<f32> {
        self.numbers(name).iter().map(|v| *v as f32).collect()
    }

    fn texts(&self, name: &str) -> &[String] {
        match self.values.get(name) {
            Some(Value::Texts(list)) => list,
            _ => &[],
        }
    }

    fn text(&self, name: &str) -> &str {
        self.texts(name).first().map_or("", String::as_str)
    }
}

/// Holt Dateien aus dem `.usdz` oder von daneben.
struct Files<'a> {
    inside: HashMap<String, Vec<u8>>,
    path: &'a Path,
}

fn tidy(folder: &str, name: &str) -> String {
    let mut out: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => _ = out.pop(),
            _ => out.push(part),
        }
    }
    out.join("/")
}

impl Files<'_> {
    fn get(&self, folder: &str, name: &str) -> Option<Vec<u8>> {
        // `a.usdz[bild.png]` meint ein bild im archiv
        let name = match name.split_once('[') {
            Some((_, rest)) => rest.trim_end_matches(']'),
            None => name,
        };
        let own = tidy(folder, name);
        let found = self.inside.get(&own).or_else(|| self.inside.get(name));
        if let Some(found) = found {
            return Some(found.clone());
        }
        let near = self.path.parent()?.join(own);
        std::fs::read(near).ok().or_else(|| beside(self.path, name))
    }
}

pub fn read(data: &[u8], path: &Path) -> Result<Figure> {
    let mut files = Files {
        inside: HashMap::new(),
        path,
    };
    let mut first = (String::new(), data.to_vec());
    if data.starts_with(b"PK") {
        let bad = |e: &dyn std::fmt::Display| Error(format!("This USDZ file is damaged: {e}"));
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| bad(&e))?;
        let mut start = None;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| bad(&e))?;
            let mut own = Vec::new();
            let mut limited = (&mut entry).take(1 << 30);
            limited.read_to_end(&mut own).map_err(|e| bad(&e))?;
            let name = entry.name().map_err(|e| bad(&e))?.into_owned();
            let is_stage = [".usd", ".usda", ".usdc"].iter().any(|e| name.ends_with(e));
            if is_stage && start.is_none() {
                start = Some((name.clone(), own.clone()));
            }
            files.inside.insert(name, own);
        }
        first = start.ok_or(Error("There is no 3D model in this file".into()))?;
    }
    let mut stage = open(&files, &first.0, &first.1, 0)?;
    let folder = first.0.rsplit_once('/').map_or("", |f| f.0).to_owned();
    absolute(&mut stage, &folder);
    let scene = Scene {
        stage: &stage,
        files: &files,
        figure: Figure::default(),
        pictures: HashMap::new(),
        skeletons: HashMap::new(),
    };
    scene.figure()
}

/// Bilder stehen ab der Datei, in der sie genannt werden.
fn absolute(stage: &mut Stage, folder: &str) {
    if folder.is_empty() {
        return;
    }
    for prim in stage.prims.values_mut() {
        if let Some(Value::Texts(list)) = prim.values.get_mut("inputs:file") {
            for name in list {
                *name = tidy(folder, name);
            }
        }
    }
}

fn open(files: &Files<'_>, name: &str, data: &[u8], depth: usize) -> Result<Stage> {
    if depth > 8 {
        return broken("USD");
    }
    let mut stage = if data.starts_with(usdc::MAGIC) {
        usdc::read(data)?
    } else {
        text(data)?
    };
    let folder = name.rsplit_once('/').map_or("", |f| f.0).to_owned();
    variants(&mut stage);
    let load = |file: &str| -> Result<Option<Stage>> {
        let Some(data) = files.get(&folder, file) else {
            return Ok(None);
        };
        let own = tidy(&folder, file);
        let mut other = open(files, &own, &data, depth + 1)?;
        let inner = own.rsplit_once('/').map_or("", |f| f.0);
        if inner != folder {
            absolute(&mut other, inner);
        }
        Ok(Some(other))
    };
    for file in stage
        .about
        .get("subLayers")
        .cloned()
        .map_or(Vec::new(), Value::into_texts)
    {
        if let Some(other) = load(&file)? {
            graft(&mut stage, &other, "/", "/");
            for (name, value) in other.about {
                stage.about.entry(name).or_insert(value);
            }
        }
    }
    // verknüpfte teile können selbst wieder welche haben, aber irgendwann ist schluss
    for _ in 0..8 {
        let waiting: Vec<(String, Vec<Reference>)> = stage
            .prims
            .iter_mut()
            .filter(|(_, p)| !p.references.is_empty())
            .map(|(path, p)| (path.clone(), std::mem::take(&mut p.references)))
            .collect();
        if waiting.is_empty() {
            break;
        }
        for (path, links) in waiting {
            for link in links {
                if link.file.is_empty() {
                    if link.prim.len() > 1 && !path.starts_with(&format!("{}/", link.prim)) {
                        let own = stage.clone();
                        graft(&mut stage, &own, &link.prim, &path);
                    }
                    continue;
                }
                if let Some(other) = load(&link.file)? {
                    let from = match link.prim.as_str() {
                        "" | "/" => format!("/{}", other.text("defaultPrim")),
                        prim => prim.to_owned(),
                    };
                    graft(&mut stage, &other, &from, &path);
                }
            }
        }
    }
    Ok(stage)
}

/// Hängt einen fremden Ast ein. Was schon da ist, gewinnt.
fn graft(stage: &mut Stage, other: &Stage, from: &str, to: &str) {
    let base = |path: &str| {
        if path == "/" {
            String::new()
        } else {
            path.to_owned()
        }
    };
    let (old, new) = (base(from), base(to));
    let moved = |path: &str| -> Option<String> {
        let rest = path.strip_prefix(&*old)?;
        (rest.is_empty() || rest.starts_with(['/', '.'])).then(|| match format!("{new}{rest}") {
            path if path.is_empty() => "/".into(),
            path => path,
        })
    };
    for (path, prim) in &other.prims {
        let Some(path) = moved(path) else { continue };
        let own = stage.prim(&path);
        if own.kind.is_empty() {
            own.kind.clone_from(&prim.kind);
        }
        for child in &prim.children {
            if !own.children.contains(child) {
                own.children.push(child.clone());
            }
        }
        own.references.extend(prim.references.iter().cloned());
        for (name, value) in &prim.values {
            let value = match value {
                Value::Texts(list) if list.iter().any(|t| t.starts_with('/')) => {
                    Value::Texts(list.iter().map(|t| moved(t).unwrap_or(t.clone())).collect())
                }
                _ => value.clone(),
            };
            own.values.entry(name.clone()).or_insert(value);
        }
    }
}

/// Bei mehreren Varianten zählt nur die ausgewählte, die rutscht an ihren richtigen Platz.
fn variants(stage: &mut Stage) {
    for _ in 0..8 {
        let mut hits = Vec::new();
        for path in stage.prims.keys() {
            let Some((prim, rest)) = path.split_once('{') else {
                continue;
            };
            let Some((inside, _)) = rest.split_once('}') else {
                continue;
            };
            let Some((group, name)) = inside.split_once('=') else {
                continue;
            };
            let chosen = stage.prims.get(prim).is_some_and(|p| {
                let mut pairs = p.chosen.as_chunks::<2>().0.iter();
                pairs.any(|[g, n]| g == group && n == name)
            });
            let entry = (format!("{prim}{{{inside}}}"), prim.to_owned(), chosen);
            if !hits.contains(&entry) {
                hits.push(entry);
            }
        }
        if hits.is_empty() {
            return;
        }
        for (from, to, chosen) in hits {
            let mut own = Stage::default();
            for (path, prim) in &stage.prims {
                if let Some(rest) = path.strip_prefix(&from) {
                    let rest = match rest.starts_with(['/', '{']) || rest.is_empty() {
                        true => rest.to_owned(),
                        false => format!("/{rest}"),
                    };
                    own.prims.insert(format!("{from}{rest}"), prim.clone());
                }
            }
            stage.prims.retain(|path, _| !path.starts_with(&from));
            if chosen {
                graft(stage, &own, &from, &to);
            }
        }
    }
}

// ---- Textform ----

#[derive(Clone, Debug, PartialEq)]
enum Word {
    Name(String),
    Text(String),
    Asset(String),
    Path(String),
    Number(f64),
    Sign(char),
}

fn words(text: &str) -> Result<Vec<Word>> {
    let damaged = || Error("This USD file is damaged".into());
    let mut out = Vec::new();
    let raw = text.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let c = raw[i];
        match c {
            b'#' => {
                while i < raw.len() && raw[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' | b'\'' => {
                let long = raw[i..].starts_with(&[c, c, c]);
                let quote = if long { 3 } else { 1 };
                i += quote;
                let mut own = Vec::new();
                loop {
                    let rest = raw.get(i..).filter(|r| !r.is_empty()).ok_or_else(damaged)?;
                    if rest.starts_with(&[c, c, c][..quote]) {
                        break;
                    }
                    if rest[0] == b'\\' && rest.len() > 1 {
                        i += 1;
                    }
                    own.push(raw[i]);
                    i += 1;
                }
                i += quote;
                out.push(Word::Text(String::from_utf8_lossy(&own).into_owned()));
            }
            b'@' | b'<' => {
                let end: &str = match c {
                    b'<' => ">",
                    _ if text[i..].starts_with("@@@") => "@@@",
                    _ => "@",
                };
                i += end.len();
                let len = text
                    .get(i..)
                    .and_then(|t| t.find(end))
                    .ok_or_else(damaged)?;
                let own = text[i..i + len].to_owned();
                out.push(if c == b'<' {
                    Word::Path(own)
                } else {
                    Word::Asset(own)
                });
                i += len + end.len();
            }
            b'.' if !raw.get(i + 1).is_some_and(u8::is_ascii_digit) => {
                out.push(Word::Sign('.'));
                i += 1;
            }
            b'0'..=b'9' | b'-' | b'+' | b'.' => {
                let start = i;
                i += 1;
                while i < raw.len()
                    && (raw[i].is_ascii_alphanumeric()
                        || raw[i] == b'.'
                        || matches!(raw[i], b'-' | b'+') && matches!(raw[i - 1], b'e' | b'E'))
                {
                    i += 1;
                }
                let own = &text[start..i];
                out.push(match own.parse() {
                    Ok(value) => Word::Number(value),
                    Err(_) if own == "-inf" => Word::Number(f64::MIN),
                    Err(_) => return Err(damaged()),
                });
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                let start = i;
                while i < raw.len()
                    && (raw[i].is_ascii_alphanumeric()
                        || matches!(raw[i], b'_' | b':')
                        || raw[i] >= 0x80)
                {
                    i += 1;
                }
                out.push(Word::Name(text[start..i].to_owned()));
            }
            _ => {
                if !c.is_ascii_whitespace() && c != b',' {
                    out.push(Word::Sign(c.into()));
                }
                i += 1;
            }
        }
    }
    Ok(out)
}

struct Parser {
    words: Vec<Word>,
    at: usize,
    stage: Stage,
}

fn text(data: &[u8]) -> Result<Stage> {
    let text = String::from_utf8_lossy(data);
    if !text.starts_with("#usda") {
        return broken("USD");
    }
    let mut parser = Parser {
        words: words(&text)?,
        at: 0,
        stage: Stage::default(),
    };
    parser.stage.prim("/");
    if parser.sign('(') {
        let own = parser.notes()?;
        parser.stage.about = own;
    }
    parser.body("/", 0)?;
    Ok(parser.stage)
}

impl Parser {
    fn peek(&self) -> Option<&Word> {
        self.words.get(self.at)
    }

    fn next(&mut self) -> Result<Word> {
        self.at += 1;
        match self.words.get(self.at - 1) {
            Some(word) => Ok(word.clone()),
            None => broken("USD"),
        }
    }

    fn sign(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(&Word::Sign(c));
        self.at += usize::from(hit);
        hit
    }

    fn name(&mut self, name: &str) -> bool {
        let hit = matches!(self.peek(), Some(Word::Name(n)) if n == name);
        self.at += usize::from(hit);
        hit
    }

    /// Bis zur passenden Klammer, die erste ist schon weg
    fn skip(&mut self) -> Result<()> {
        let mut depth = 1;
        while depth > 0 {
            match self.next()? {
                Word::Sign('(' | '[' | '{') => depth += 1,
                Word::Sign(')' | ']' | '}') => depth -= 1,
                _ => {}
            }
        }
        Ok(())
    }

    fn value(&mut self) -> Result<Value> {
        let mut depth = 0;
        let (mut numbers, mut texts) = (Vec::new(), Vec::new());
        loop {
            match self.next()? {
                Word::Sign('(' | '[') => depth += 1,
                Word::Sign(')' | ']') => depth -= 1,
                Word::Sign('{') => {
                    // zeitpunkte oder ein wörterbuch, davon zählt nur der erste wert
                    if let (Some(Word::Number(_)), Some(Word::Sign(':'))) =
                        (self.peek(), self.words.get(self.at + 1))
                    {
                        self.at += 2;
                        let value = self.value()?;
                        self.skip()?;
                        return Ok(value);
                    }
                    self.skip()?;
                }
                Word::Number(v) => numbers.push(v),
                Word::Text(t) | Word::Asset(t) | Word::Path(t) => texts.push(t),
                Word::Name(n) => match n.as_str() {
                    "true" => numbers.push(1.0),
                    "false" => numbers.push(0.0),
                    "inf" | "nan" => numbers.push(f64::MAX),
                    _ => {}
                },
                Word::Sign(_) => return broken("USD"),
            }
            if depth <= 0 {
                break;
            }
        }
        Ok(match texts.is_empty() {
            true => Value::Numbers(numbers),
            false => Value::Texts(texts),
        })
    }

    fn links(&mut self) -> Result<Vec<Reference>> {
        let list = self.sign('[');
        let mut out: Vec<Reference> = Vec::new();
        let mut fresh = true;
        loop {
            match self.peek().cloned() {
                Some(Word::Asset(file)) => {
                    out.push(Reference {
                        file,
                        prim: String::new(),
                    });
                    fresh = false;
                }
                Some(Word::Path(prim)) => match out.last_mut().filter(|_| !fresh) {
                    Some(last) if last.prim.is_empty() => last.prim = prim,
                    _ => out.push(Reference {
                        file: String::new(),
                        prim,
                    }),
                },
                Some(Word::Sign('(')) => {
                    self.at += 1;
                    self.skip()?;
                    continue;
                }
                Some(Word::Sign(']')) if list => {
                    self.at += 1;
                    break;
                }
                _ => break,
            }
            self.at += 1;
        }
        Ok(out)
    }

    /// Das in runden Klammern hinter einem Prim oder Wert
    fn notes(&mut self) -> Result<HashMap<String, Value>> {
        let mut out = HashMap::new();
        while !self.sign(')') {
            match self.next()? {
                Word::Name(name) => {
                    if matches!(
                        name.as_str(),
                        "prepend" | "append" | "add" | "delete" | "reorder"
                    ) {
                        continue;
                    }
                    if !self.sign('=') {
                        continue;
                    }
                    let value = match name.as_str() {
                        "references" | "payload" => {
                            let links = self.links()?.into_iter();
                            Value::Texts(links.flat_map(|l| [l.file, l.prim]).collect())
                        }
                        "variants" if self.sign('{') => {
                            let mut own = Vec::new();
                            while !self.sign('}') {
                                match self.next()? {
                                    Word::Name(n) if n != "string" => own.push(n),
                                    Word::Text(t) => own.push(t),
                                    _ => {}
                                }
                            }
                            Value::Texts(own)
                        }
                        _ if self.name("None") => continue,
                        _ => self.value()?,
                    };
                    out.insert(name, value);
                }
                Word::Text(_) => {}
                Word::Sign('(' | '[' | '{') => self.skip()?,
                _ => {}
            }
        }
        Ok(out)
    }

    fn prim(&mut self, parent: &str, depth: usize) -> Result<()> {
        let kind = match self.next()? {
            Word::Name(kind) => match self.next()? {
                Word::Text(name) => (kind, name),
                _ => return broken("USD"),
            },
            Word::Text(name) => (String::new(), name),
            _ => return broken("USD"),
        };
        let (kind, name) = kind;
        let path = match parent {
            "/" => format!("/{name}"),
            _ if parent.ends_with('}') => format!("{parent}{name}"),
            _ => format!("{parent}/{name}"),
        };
        self.stage.prim(parent).children.push(name);
        self.stage.prim(&path).kind = kind;
        if self.sign('(') {
            let notes = self.notes()?;
            self.about(&path, notes);
        }
        if self.sign('{') {
            self.body(&path, depth + 1)?;
        }
        Ok(())
    }

    fn about(&mut self, path: &str, mut notes: HashMap<String, Value>) {
        let prim = self.stage.prim(path);
        for name in ["references", "payload"] {
            let list = notes.remove(name).map_or(Vec::new(), Value::into_texts);
            for [file, inner] in list.as_chunks::<2>().0 {
                prim.references.push(Reference {
                    file: file.clone(),
                    prim: inner.clone(),
                });
            }
        }
        if let Some(chosen) = notes.remove("variants") {
            prim.chosen = chosen.into_texts();
        }
    }

    fn body(&mut self, path: &str, depth: usize) -> Result<()> {
        if depth > 200 {
            return broken("USD");
        }
        loop {
            if path == "/" && self.peek().is_none() {
                return Ok(());
            }
            if self.sign('}') {
                return Ok(());
            }
            let Word::Name(first) = self.next()? else {
                continue;
            };
            match first.as_str() {
                "def" | "over" | "class" => {
                    if first == "class" {
                        // vorlagen sieht man nicht, außer wenn sie jemand einbaut
                        let from = self.stage.prim(path).children.len();
                        self.prim(path, depth)?;
                        self.stage.prim(path).children.truncate(from);
                    } else {
                        self.prim(path, depth)?;
                    }
                }
                "variantSet" => {
                    let Word::Text(group) = self.next()? else {
                        return broken("USD");
                    };
                    self.sign('=');
                    if !self.sign('{') {
                        return broken("USD");
                    }
                    while !self.sign('}') {
                        let Word::Text(name) = self.next()? else {
                            return broken("USD");
                        };
                        let own = format!("{path}{{{group}={name}}}");
                        self.stage.prim(&own);
                        if self.sign('(') {
                            let notes = self.notes()?;
                            self.about(&own, notes);
                        }
                        if self.sign('{') {
                            self.body(&own, depth + 1)?;
                        }
                    }
                }
                "prepend" | "append" | "add" | "delete" | "custom" | "uniform" | "varying"
                | "config" => {}
                "reorder" => {
                    self.next()?;
                    if self.sign('=') {
                        self.value()?;
                    }
                }
                "rel" => self.property(path)?,
                // das war der typ, jetzt kommt der name
                _ => {
                    if self.sign('[') {
                        self.sign(']');
                    }
                    self.property(path)?;
                }
            }
        }
    }

    fn property(&mut self, path: &str) -> Result<()> {
        let Word::Name(mut name) = self.next()? else {
            return broken("USD");
        };
        let mut timed = false;
        if self.sign('.') {
            let Word::Name(more) = self.next()? else {
                return broken("USD");
            };
            timed = more == "timeSamples";
            if more == "connect" {
                name += ".connect";
            }
        }
        if self.sign('=') && !self.name("None") {
            let value = self.value()?;
            let values = &mut self.stage.prim(path).values;
            if timed {
                values.entry(name.clone()).or_insert(value);
            } else {
                values.insert(name.clone(), value);
            }
        }
        if self.sign('(') {
            for (extra, value) in self.notes()? {
                let values = &mut self.stage.prim(path).values;
                values.insert(format!("{name}:{extra}"), value);
            }
        }
        Ok(())
    }
}

// ---- Vom Baum zum Modell ----

struct Skeleton {
    names: Vec<String>,
    /// Knochen in Ruhe, so wie die Haut dazu gebaut wurde
    first: usize,
    place: Matrix,
}

struct Scene<'a> {
    stage: &'a Stage,
    files: &'a Files<'a>,
    figure: Figure,
    pictures: HashMap<String, Option<usize>>,
    skeletons: HashMap<String, Skeleton>,
}

/// Bei USD steht die Verschiebung in der letzten Zeile statt in der letzten Spalte.
fn matrix(v: &[f64]) -> Option<Matrix> {
    let v: &[f64; 16] = v.try_into().ok()?;
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| v[c * 4 + r] as f32)
    }))
}

fn step(kind: &str, v: &[f64]) -> Option<Matrix> {
    let f: Vec<f32> = v.iter().map(|v| *v as f32).collect();
    let turn = |axis: usize, angle: f32| {
        let mut q = [0.0; 4];
        let (s, c) = (angle.to_radians() / 2.0).sin_cos();
        q[axis] = s;
        q[3] = c;
        math::compose([1.0; 3], q, [0.0; 3])
    };
    const REST: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    Some(match (kind, &f[..]) {
        ("translate", &[x, y, z]) => math::compose([1.0; 3], REST, [x, y, z]),
        ("scale", &[x, y, z]) => math::compose([x, y, z], REST, [0.0; 3]),
        ("rotateX", &[a]) => turn(0, a),
        ("rotateY", &[a]) => turn(1, a),
        ("rotateZ", &[a]) => turn(2, a),
        ("orient", &[w, x, y, z]) => math::compose([1.0; 3], [x, y, z, w], [0.0; 3]),
        ("transform", _) => matrix(v)?,
        (_, &[x, y, z]) => {
            // XYZ heißt, zuerst wird um X gedreht
            let order = kind.strip_prefix("rotate")?;
            let mut m = IDENTITY;
            for axis in order.chars() {
                let one = match axis {
                    'X' => turn(0, x),
                    'Y' => turn(1, y),
                    'Z' => turn(2, z),
                    _ => return None,
                };
                m = math::multiply(&one, &m);
            }
            m
        }
        _ => return None,
    })
}

#[derive(Clone, Default)]
struct Inherited {
    skeleton: String,
    material: String,
    hidden: bool,
}

impl Scene<'_> {
    fn figure(mut self) -> Result<Figure> {
        let unit = match self.stage.about.get("metersPerUnit") {
            Some(Value::Numbers(v)) => v.first().map_or(0.01, |v| *v as f32),
            _ => 0.01,
        };
        let up = match self.stage.text("upAxis") {
            "Z" => Z_UP,
            _ => IDENTITY,
        };
        let start = up.map(|row| row.map(|v| v * unit));
        // erst alle skelette, die netze brauchen sie danach
        for skins in [false, true] {
            let mut budget = 200_000;
            self.walk("/", &start, &Inherited::default(), skins, &mut budget)?;
        }
        if self.figure.parts.is_empty() {
            return fail("There is no 3D model in this file");
        }
        Ok(self.figure)
    }

    fn walk(
        &mut self,
        path: &str,
        above: &Matrix,
        inherited: &Inherited,
        skins: bool,
        budget: &mut usize,
    ) -> Result<()> {
        let Some(prim) = self.stage.prims.get(path) else {
            return Ok(());
        };
        *budget = match budget.checked_sub(1) {
            Some(left) => left,
            None => return broken("USD"),
        };
        let mut own = *above;
        for name in prim.texts("xformOpOrder") {
            if name == "!resetXformStack!" {
                own = IDENTITY;
                continue;
            }
            let (name, back) = match name.strip_prefix("!invert!") {
                Some(name) => (name, true),
                None => (name.as_str(), false),
            };
            let kind = name.split(':').nth(1).unwrap_or_default();
            if let Some(m) = step(kind, prim.numbers(name)) {
                let m = if back { math::invert(&m) } else { m };
                own = math::multiply(&own, &m);
            }
        }
        let mut now = inherited.clone();
        for (slot, name) in [
            (&mut now.skeleton, "skel:skeleton"),
            (&mut now.material, "material:binding"),
        ] {
            if !prim.text(name).is_empty() {
                prim.text(name).clone_into(slot);
            }
        }
        let guide = matches!(prim.text("purpose"), "guide" | "proxy");
        now.hidden |= prim.text("visibility") == "invisible" || guide;
        match prim.kind.as_str() {
            "Skeleton" if !skins => self.skeleton(path, prim, &own),
            "Mesh" if skins && !now.hidden => self.mesh(path, prim, &own, &now)?,
            _ => {}
        }
        for child in &prim.children {
            let next = match path {
                "/" => format!("/{child}"),
                _ => format!("{path}/{child}"),
            };
            self.walk(&next, &own, &now, skins, budget)?;
        }
        Ok(())
    }

    fn skeleton(&mut self, path: &str, prim: &Prim, place: &Matrix) {
        let names = prim.texts("joints").to_vec();
        let bind = prim.numbers("bindTransforms");
        let rest = prim.numbers("restTransforms");
        let first = self.figure.joints.len();
        let mut worlds: Vec<Matrix> = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let above = name.rsplit_once('/').map(|n| n.0);
            let parent = above.and_then(|a| names[..i].iter().position(|n| n == a));
            let part = |list: &[f64]| list.get(i * 16..i * 16 + 16).and_then(matrix);
            let own = part(bind).unwrap_or_else(|| {
                let own = part(rest).unwrap_or(IDENTITY);
                parent.map_or(own, |p| math::multiply(&worlds[p], &own))
            });
            worlds.push(own);
            let short = name.rsplit('/').next().unwrap_or_default();
            let at = origin(&math::multiply(place, &own));
            self.figure
                .joints
                .push(joint(short, parent.map(|p| p + first), at));
        }
        self.skeletons.insert(
            path.to_owned(),
            Skeleton {
                names,
                first,
                place: *place,
            },
        );
    }

    fn mesh(&mut self, path: &str, prim: &Prim, place: &Matrix, now: &Inherited) -> Result<()> {
        let raw = prim.floats("points");
        let points: &[Vec3] = raw.as_chunks().0;
        let counts = prim.numbers("faceVertexCounts");
        let corners: Vec<usize> = prim
            .numbers("faceVertexIndices")
            .iter()
            .map(|v| *v as usize)
            .collect();
        let total: usize = counts.iter().map(|c| *c as usize).sum();
        if total > corners.len() || corners.iter().any(|&i| i >= points.len()) {
            return broken("USD");
        }
        let skeleton = self.skeletons.get(&now.skeleton);
        let mut place = *place;
        let mut weights: Vec<Vec<(usize, f32)>> = Vec::new();
        if let Some(skeleton) = skeleton {
            let own = prim.texts("skel:joints");
            let order: Vec<Option<usize>> = match own.is_empty() {
                true => (0..skeleton.names.len()).map(Some).collect(),
                false => own
                    .iter()
                    .map(|n| skeleton.names.iter().position(|s| s == n))
                    .collect(),
            };
            let bones = prim.numbers("primvars:skel:jointIndices");
            let values = prim.floats("primvars:skel:jointWeights");
            let size = prim.numbers("primvars:skel:jointIndices:elementSize");
            let size = size.first().map_or(1, |s| (*s as usize).max(1));
            let whole = prim.text("primvars:skel:jointIndices:interpolation") == "constant";
            if !bones.is_empty() {
                let shape = matrix(prim.numbers("primvars:skel:geomBindTransform"));
                place = math::multiply(&skeleton.place, &shape.unwrap_or(IDENTITY));
                for i in 0..points.len() {
                    let from = if whole { 0 } else { i * size };
                    let list = (from..from + size).filter_map(|k| {
                        let bone = (*order.get(*bones.get(k)? as usize)?)?;
                        let weight = *values.get(k)?;
                        (weight > 0.0).then_some((skeleton.first + bone, weight))
                    });
                    weights.push(list.collect());
                }
            }
        }
        // jede liste kann je punkt, je ecke, je fläche oder nur einmal da sein
        let spread = |name: &str, corner: usize, face: usize| -> usize {
            let how = prim.text(&format!("{name}:interpolation"));
            match how {
                "faceVarying" => corner,
                "uniform" => face,
                "constant" => 0,
                _ => corners[corner],
            }
        };
        let maps = [
            "primvars:st",
            "primvars:st0",
            "primvars:UVMap",
            "primvars:map1",
        ];
        let known = maps.into_iter().map(str::to_owned);
        let mut others: Vec<String> = prim
            .values
            .keys()
            .filter(|k| {
                let short = k.to_lowercase();
                k.starts_with("primvars:")
                    && k.matches(':').count() == 1
                    && (short.contains("uv") || short.starts_with("primvars:st"))
            })
            .cloned()
            .collect();
        others.sort();
        let map_name = known.chain(others).find(|n| !prim.numbers(n).is_empty());
        let map_name = map_name.unwrap_or_default();
        let map_values = prim.floats(&map_name);
        let map_slots = prim.numbers(&format!("{map_name}:indices"));
        let normal_name = match prim.values.contains_key("primvars:normals") {
            true => "primvars:normals",
            false => "normals",
        };
        let normal_values = prim.floats(normal_name);
        let normal_slots = prim.numbers(&format!("{normal_name}:indices"));
        let pick = |values: &[f32], slots: &[f64], i: usize, width: usize| -> Option<[f32; 3]> {
            let i = match slots.is_empty() {
                true => i,
                false => *slots.get(i)? as usize,
            };
            let row = values.get(i * width..i * width + width)?;
            let mut out = [0.0; 3];
            out[..width].copy_from_slice(row);
            Some(out)
        };
        let mut subsets: Vec<(String, Vec<bool>)> = Vec::new();
        for child in &prim.children {
            let Some(subset) = self.stage.prims.get(&format!("{path}/{child}")) else {
                continue;
            };
            if subset.kind == "GeomSubset" && !subset.text("material:binding").is_empty() {
                let mut own = vec![false; counts.len()];
                for i in subset.numbers("indices") {
                    if let Some(slot) = own.get_mut(*i as usize) {
                        *slot = true;
                    }
                }
                subsets.push((subset.text("material:binding").to_owned(), own));
            }
        }
        let left = (0..counts.len())
            .map(|f| !subsets.iter().any(|s| s.1[f]))
            .collect();
        subsets.push((now.material.clone(), left));
        let flip = (prim.text("orientation") == "leftHanded") != is_mirrored(&place);
        let name = path.rsplit('/').next().unwrap_or_default();
        for (material, wanted) in subsets {
            let mut weld = Weld::new(name);
            let mut from = 0;
            for (face, count) in counts.iter().enumerate() {
                let count = *count as usize;
                let start = from;
                from += count;
                if !wanted[face] {
                    continue;
                }
                for mut triangle in fan(count) {
                    if flip {
                        triangle.reverse();
                    }
                    for corner in triangle.map(|k| start + k) {
                        let i = corners[corner];
                        let normal = spread(normal_name, corner, face);
                        let normal = pick(&normal_values, normal_slots, normal, 3);
                        let map = spread(&map_name, corner, face);
                        let map = pick(&map_values, map_slots, map, 2).unwrap_or_default();
                        weld.corner(
                            turn_point(&place, points[i]),
                            normal.map(|n| turn_normal(&place, n)),
                            [map[0], 1.0 - map[1]],
                            || weights.get(i).cloned().unwrap_or_default(),
                        );
                    }
                }
            }
            let mut part = weld.done();
            part.both_sides = prim.numbers("doubleSided").first() == Some(&1.0);
            if let [r, g, b, ..] = prim.floats("primvars:displayColor")[..] {
                part.color = [r, g, b].map(crate::figure::to_screen);
            }
            self.paint(&material, &mut part);
            self.figure.parts.push(part);
        }
        Ok(())
    }

    /// Läuft von der Farbe aus alle Verbindungen ab, bis irgendwo ein Bild steht.
    fn paint(&mut self, material: &str, part: &mut Part) {
        let all = &self.stage.prims;
        let front = format!("{material}/");
        let surface = all
            .iter()
            .filter(|(path, _)| !material.is_empty() && path.starts_with(&front))
            .find(|(_, p)| p.text("info:id") == "UsdPreviewSurface");
        let Some((_, surface)) = surface else { return };
        if let [r, g, b] = surface.floats("inputs:diffuseColor")[..] {
            part.color = [r, g, b].map(crate::figure::to_screen);
        }
        let link = surface.text("inputs:diffuseColor.connect");
        let glow = surface.text("inputs:emissiveColor.connect");
        let mut waiting = vec![if link.is_empty() { glow } else { link }.to_owned()];
        for _ in 0..32 {
            let Some(next) = waiting.pop() else { break };
            let (path, output) = next.split_once('.').unwrap_or((&next, ""));
            let Some(prim) = all.get(path) else { continue };
            let file = prim.text("inputs:file");
            if !file.is_empty() {
                let file = file.to_owned();
                let found = match self.pictures.get(&file) {
                    Some(known) => *known,
                    None => {
                        let data = self.files.get("", &file);
                        if data.is_none() {
                            self.figure.notes.push(format!(
                                "The picture “{file}” was not found. Put it next to the file"
                            ));
                        }
                        let index = data.map(|data| {
                            self.figure.pictures.push(data);
                            self.figure.pictures.len() - 1
                        });
                        self.pictures.insert(file, index);
                        index
                    }
                };
                if found.is_some() {
                    part.picture = found;
                    part.color = [1.0; 3];
                }
                return;
            }
            // ein knoten dazwischen: erst genau der ausgang, dann alles andere
            let own = prim.texts(&format!("{output}.connect"));
            waiting.extend(own.iter().cloned());
            if own.is_empty() {
                let mut links: Vec<&String> = prim
                    .values
                    .keys()
                    .filter(|k| k.ends_with(".connect"))
                    .collect();
                links.sort();
                waiting.extend(links.iter().flat_map(|k| prim.texts(k)).cloned());
            }
        }
    }
}
