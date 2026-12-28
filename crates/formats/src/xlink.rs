//! ELink und SLink (`.belnk`, `.bslnk`): welcher Actor bei welchem Ereignis welchen Effekt oder Ton kriegt.
//! Jeder Nutzer wird einzeln als Text bearbeitet, alles zusammen wäre viel zu lang.
use std::collections::HashMap;

use crate::{
    Error, Result,
    baev::{list, need, only},
    bytes::Reader,
    invalid,
    text::{Doc, Kind, parse_f32, parse_hex, parse_int, write_f32, write_hex},
};

const NONE: u32 = u32::MAX;
const CALL: usize = 0x30;
const COMPARE: [&str; 6] = ["==", ">", ">=", "<", "<=", "!="];
const KINDS: [&str; 7] = [
    "Switch",
    "Random",
    "RandomNoRepeat",
    "Blend",
    "Sequence",
    "Grid",
    "Jump",
];
/// Verweisart in den Werten, 4 und 5 sind keine Zufallswerte
const RANDOM: [(u32, &str); 13] = [
    (3, "Random"),
    (6, "RandomPowHalf2"),
    (7, "RandomPowHalf3"),
    (8, "RandomPowHalf4"),
    (9, "RandomPowHalf1Point5"),
    (10, "RandomPow2"),
    (11, "RandomPow3"),
    (12, "RandomPow4"),
    (13, "RandomPow1Point5"),
    (14, "RandomPowComplement2"),
    (15, "RandomPowComplement3"),
    (16, "RandomPowComplement4"),
    (17, "RandomPowComplement1Point5"),
];

#[derive(Clone)]
struct Param {
    name: String,
    kind: u32,
}

#[derive(Clone)]
pub struct User {
    pub hash: u32,
    raw: Vec<u8>,
}

#[derive(Clone)]
pub struct XLink {
    head: Vec<u8>,
    /// Namen aller Eigenschaften, so wie sie in der Datei stehen
    define: Vec<u8>,
    user_params: Vec<Param>,
    asset_params: Vec<Param>,
    trigger_params: Vec<Param>,
    assets: Vec<u8>,
    overwrites: Vec<u8>,
    overwrite_count: u32,
    locals: Vec<u32>,
    enums: Vec<u32>,
    direct: Vec<u32>,
    random: Vec<[u32; 2]>,
    curves: Vec<[u8; 24]>,
    points: Vec<[u32; 2]>,
    arrange: Vec<u8>,
    users: Vec<User>,
    conditions: Vec<u8>,
    names: Vec<u8>,
    places: HashMap<String, u32>,
    known_assets: HashMap<Vec<u8>, u32>,
}

fn params(r: &Reader<'_>, at: usize, count: usize, names: usize) -> Result<Vec<Param>> {
    (0..count)
        .map(|i| {
            let at = at + i * 24;
            Ok(Param {
                name: r.c_str(names + r.offset(at)?)?.to_owned(),
                kind: r.u32(at + 8)?,
            })
        })
        .collect()
}

fn words(data: &mut Vec<u8>, values: &[u32]) {
    data.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}

fn set(data: &mut [u8], at: usize, v: u32) {
    data[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub fn hash(text: &str) -> u32 {
    crc32fast::hash(text.as_bytes())
}

fn hex(v: u32) -> Doc {
    Doc::plain(format!("{v:#010x}"))
}

fn pairs(items: Vec<(&str, Doc)>) -> Doc {
    let items = items.into_iter().map(|(k, v)| (k.to_owned(), v));
    Doc::new(Kind::Map(items.collect()))
}

fn texts(doc: &Doc) -> Result<&str> {
    match &doc.kind {
        Kind::Scalar { text, .. } => Ok(text),
        _ => doc.error("A text is expected here"),
    }
}

fn number(doc: &Doc, key: &str) -> Result<u32> {
    doc.get(key).map_or(Ok(0), parse_int)
}

fn truth(doc: &Doc, key: &str) -> Result<bool> {
    match doc.get(key) {
        None => Ok(false),
        Some(v) => boolean(v),
    }
}

fn boolean(doc: &Doc) -> Result<bool> {
    match texts(doc)? {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => doc.error("true or false is expected here"),
    }
}

/// Ein Nutzer, komplett auseinandergenommen
struct Parts {
    properties: usize,
    params: usize,
    calls: usize,
    count: usize,
    containers: usize,
    triggers: usize,
    /// Plätze, Aktionen, Auslöser, Eigenschaften, deren Auslöser, dauerhafte
    counts: [usize; 6],
}

impl XLink {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(b"XLNK")
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        let r = Reader::little(data);
        if !Self::detect(data) || ![0x21, 0x24].contains(&r.u32(8)?) || r.offset(4)? != data.len() {
            return invalid("This XLNK version is unknown");
        }
        let count = |at: usize| r.offset(at);
        let users = count(0x48)?;
        let table = (0x60 + users * 4).next_multiple_of(8);
        r.slice(table, users.saturating_mul(8))?;
        let define = table + users * 8;
        let size = r.offset(define)?;
        let kinds = [4, 8, 16].map(|o| r.offset(define + o));
        let [user_count, asset_count, trigger_count] = kinds;
        let (user_count, asset_count, trigger_count) = (user_count?, asset_count?, trigger_count?);
        let entries = define + 24;
        let texts = entries + 24 * (user_count + asset_count + trigger_count);
        if asset_count > 64 || trigger_count > 32 || user_count > 256 {
            return invalid("This XLNK file has too many properties");
        }
        let assets = define + size;
        let overwrites = r.offset(0x18)?;
        let locals = r.offset(0x20)?;
        let sizes = [0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c].map(count);
        let [locals_count, enums_count, direct, random, curves, points] = sizes;
        let enums = locals + locals_count? * 8;
        let first_direct = enums + enums_count? * 8;
        let first_random = first_direct + direct? * 4;
        let first_curve = first_random + random? * 8;
        let first_point = first_curve + curves? * 24;
        let arrange = r.offset(0x40)?;
        let conditions = r.offset(0x50)?;
        let names = r.offset(0x58)?;
        if first_point + points? * 8 != arrange || names > data.len() {
            return invalid("This XLNK file has an unknown layout");
        }
        let list = |from: usize, to: usize, step: usize| -> Result<Vec<u32>> {
            (from..to).step_by(step).map(|at| r.u32(at)).collect()
        };
        let part = |from: usize, to: usize| -> Result<Vec<u8>> {
            match to.checked_sub(from) {
                Some(len) => Ok(r.slice(from, len)?.to_vec()),
                None => invalid("The parts of this XLNK file are in an unknown order"),
            }
        };
        let two = |v: Vec<u32>| v.as_chunks::<2>().0.to_vec();
        let mut starts = Vec::new();
        for i in 0..users {
            starts.push(r.offset(table + i * 8)?);
        }
        let first = starts.first().copied().unwrap_or(conditions);
        starts.push(conditions);
        let mut all = Vec::new();
        for (i, pair) in starts.windows(2).enumerate() {
            all.push(User {
                hash: r.u32(0x60 + i * 4)?,
                raw: part(pair[0], pair[1])?,
            });
        }
        let pool = part(names, data.len())?;
        let mut places = HashMap::new();
        let mut at = 0;
        for text in pool.split(|b| *b == 0) {
            if let Ok(text) = std::str::from_utf8(text) {
                places.entry(text.to_owned()).or_insert(at as u32);
            }
            at += text.len() + 1;
        }
        // hinter dem letzten text kommen nur auffüllnullen
        places.insert(String::new(), 0);
        let mut link = Self {
            head: part(0, 0x60)?,
            define: part(define, assets)?,
            user_params: params(&r, entries, user_count, texts)?,
            asset_params: params(&r, entries + user_count * 24, asset_count, texts)?,
            trigger_params: params(
                &r,
                entries + (user_count + asset_count) * 24,
                trigger_count,
                texts,
            )?,
            assets: part(assets, overwrites)?,
            overwrites: part(overwrites, locals)?,
            overwrite_count: r.u32(0x14)?,
            locals: list(locals, enums, 8)?,
            enums: list(enums, first_direct, 8)?,
            direct: list(first_direct, first_random, 4)?,
            random: two(list(first_random, first_curve, 4)?),
            curves: part(first_curve, first_point)?.as_chunks().0.to_vec(),
            points: two(list(first_point, arrange, 4)?),
            arrange: part(arrange, first)?,
            users: all,
            conditions: part(conditions, names)?,
            names: pool,
            places,
            known_assets: HashMap::new(),
        };
        link.index_assets()?;
        Ok(link)
    }

    fn index_assets(&mut self) -> Result<()> {
        let r = Reader::little(&self.assets);
        let mut at = 0;
        while at < self.assets.len() {
            let bits = (r.u64(at)?).count_ones() as usize;
            let raw = r.slice(at, 8 + bits * 4)?;
            self.known_assets.entry(raw.to_vec()).or_insert(at as u32);
            at += raw.len();
        }
        Ok(())
    }

    pub fn users(&self) -> &[User] {
        &self.users
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.find_hash(hash(name))
    }

    fn find_hash(&self, hash: u32) -> Option<usize> {
        self.users.binary_search_by_key(&hash, |u| u.hash).ok()
    }

    /// Neuer Nutzer mit allem, was `like` hat. Das Spiel findet ihn über den Namen.
    pub fn add(&mut self, name: &str, like: usize) -> Result<usize> {
        let hash = hash(name);
        match self.users.binary_search_by_key(&hash, |u| u.hash) {
            _ if name.is_empty() => invalid("Please enter a name"),
            Ok(_) => invalid(format!("“{name}” already exists")),
            Err(place) => {
                let Some(like) = self.users.get(like) else {
                    return invalid("This entry does not exist");
                };
                let raw = like.raw.clone();
                self.users.insert(place, User { hash, raw });
                Ok(place)
            }
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.users.len() {
            self.users.remove(index);
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = self.head.clone();
        let mut heads = |at: usize, v: usize| set(&mut out, at, v as u32);
        heads(0xc, self.asset_words());
        heads(0x10, self.asset_blocks()?);
        heads(0x14, self.overwrite_count as usize);
        heads(0x30, self.direct.len());
        heads(0x34, self.random.len());
        heads(0x38, self.curves.len());
        heads(0x3c, self.points.len());
        heads(0x48, self.users.len());
        for user in &self.users {
            out.extend(user.hash.to_le_bytes());
        }
        out.resize(out.len().next_multiple_of(8), 0);
        let table = out.len();
        out.resize(table + self.users.len() * 8, 0);
        out.extend(&self.define);
        out.extend(&self.assets);
        let at = out.len() as u32;
        set(&mut out, 0x18, at);
        out.extend(&self.overwrites);
        let at = out.len() as u32;
        set(&mut out, 0x20, at);
        for name in self.locals.iter().chain(&self.enums) {
            words(&mut out, &[*name, 0]);
        }
        words(&mut out, &self.direct);
        words(&mut out, self.random.as_flattened());
        out.extend(self.curves.as_flattened());
        words(&mut out, self.points.as_flattened());
        let at = out.len() as u32;
        set(&mut out, 0x40, at);
        out.extend(&self.arrange);
        for (i, user) in self.users.iter().enumerate() {
            let at = out.len() as u32;
            set(&mut out, table + i * 8, at);
            out.extend(&user.raw);
        }
        let at = out.len() as u32;
        set(&mut out, 0x50, at);
        out.extend(&self.conditions);
        let at = out.len() as u32;
        set(&mut out, 0x58, at);
        out.extend(&self.names);
        let Ok(size) = u32::try_from(out.len()) else {
            return invalid("The file would be too large");
        };
        set(&mut out, 4, size);
        Ok(out)
    }

    fn asset_blocks(&self) -> Result<usize> {
        let r = Reader::little(&self.assets);
        let (mut at, mut count) = (0, 0);
        while at < self.assets.len() {
            at += 8 + r.u64(at)?.count_ones() as usize * 4;
            count += 1;
        }
        Ok(count)
    }

    /// Im Kopf steht die Zahl aller Werte.
    fn asset_words(&self) -> usize {
        let blocks = self.asset_blocks().unwrap_or(0);
        self.assets.len().saturating_sub(blocks * 8) / 4
    }

    fn name(&self, at: u32) -> Result<&str> {
        Reader::little(&self.names).c_str(at as usize)
    }

    fn place(&mut self, text: &str) -> Result<u32> {
        if let Some(place) = self.places.get(text) {
            return Ok(*place);
        }
        if text.contains('\0') {
            return invalid("A name must not contain zero characters");
        }
        let place = self.names.len() as u32;
        if place > 0xff_ffff {
            return invalid("There is no more room for names");
        }
        self.names.extend(text.as_bytes());
        self.names.push(0);
        self.places.insert(text.to_owned(), place);
        Ok(place)
    }

    fn parts(&self, raw: &[u8]) -> Result<Parts> {
        let r = Reader::little(raw);
        let properties = usize::from(r.u16(4)?);
        let count = r.offset(8)?;
        let params = 0x38 + properties * 8;
        let calls = params + self.user_params.len() * 4 + count.saturating_mul(2);
        let calls = calls.next_multiple_of(4);
        let mut counts = [0; 6];
        for (i, count) in counts.iter_mut().enumerate() {
            *count = r.offset(0x14 + i * 4)?;
        }
        r.slice(calls, count.saturating_mul(CALL))?;
        Ok(Parts {
            properties,
            params,
            calls,
            count,
            containers: calls + count * CALL,
            triggers: r.offset(0x30)?,
            counts,
        })
    }

    // ---- Lesen ----

    fn value(&self, kind: u32, value: u32) -> Result<Doc> {
        let index = (value & 0xff_ffff) as usize;
        let missing = Error::Truncated(index);
        Ok(match value >> 24 {
            0 => {
                let v = *self.direct.get(index).ok_or(missing.clone())?;
                match kind {
                    1 => write_f32(f32::from_bits(v)),
                    2 if v < 2 => Doc::plain(v == 1),
                    _ => Doc::plain(v as i32),
                }
            }
            1 => Doc::string(self.name(index as u32)?),
            2 => self.curve(index)?,
            4 => pairs(vec![("Arrange", Doc::plain(index))]),
            5 => pairs(vec![("Bits", Doc::plain(format!("{index:#x}")))]),
            other => {
                let Some((_, name)) = RANDOM.iter().find(|r| r.0 == other) else {
                    return invalid(format!("Unknown value type {other}"));
                };
                let range = self.random.get(index).ok_or(missing.clone())?;
                let range = range.map(|v| write_f32(f32::from_bits(v)));
                pairs(vec![(name, Doc::new(Kind::List(range.to_vec())))])
            }
        })
    }

    fn curve(&self, index: usize) -> Result<Doc> {
        let raw = self.curves.get(index).ok_or(Error::Truncated(index))?;
        let r = Reader::little(raw);
        let (start, count) = (usize::from(r.u16(0)?), usize::from(r.u16(2)?));
        let points = self.points.get(start..start + count);
        let points = points.ok_or(Error::Truncated(start))?;
        let points = points.iter().map(|p| {
            let p = p.map(|v| write_f32(f32::from_bits(v)));
            Doc::new(Kind::List(p.to_vec()))
        });
        let mut out = vec![("Property", Doc::string(self.name(r.u32(8)?)?))];
        if r.u16(6)? != 0 {
            out.push(("Global", Doc::plain(true)));
        }
        for (name, v) in [("Kind", r.u16(4)?), ("Mode", r.u16(22)?)] {
            if v != 0 {
                out.push((name, Doc::plain(v)));
            }
        }
        out.push(("Points", Doc::new(Kind::List(points.collect()))));
        Ok(pairs(vec![("Curve", pairs(out))]))
    }

    fn values(&self, params: &[Param], bits: u64, r: &Reader<'_>, at: usize) -> Result<Doc> {
        let mut out = Vec::new();
        for (_, param) in params
            .iter()
            .enumerate()
            .filter(|(i, _)| bits >> i & 1 == 1)
        {
            let value = r.u32(at + out.len() * 4)?;
            let value = self.value(param.kind, value);
            out.push((param.name.as_str(), value?));
        }
        Ok(pairs(out))
    }

    fn condition(&self, at: u32) -> Result<Doc> {
        let r = Reader::little(&self.conditions);
        let at = at as usize;
        let kind = r.u32(at)?;
        let real = |o: usize| Ok::<_, Error>(write_f32(f32::from_bits(r.u32(at + o)?)));
        Ok(pairs(match kind {
            0 => {
                let [property, compare, _, global] = r.array::<4>(at + 4)?;
                let compare = COMPARE.get(usize::from(compare));
                let compare = compare.ok_or(Error::Truncated(at))?;
                let value = match property {
                    0 => Doc::string(self.name(r.u32(at + 16)?)?),
                    1 => Doc::plain(r.u32(at + 12)? as i32),
                    _ => real(12)?,
                };
                let mut out = vec![("If", Doc::string(*compare)), ("Value", value)];
                if global != 0 {
                    out.push(("Global", Doc::plain(true)));
                }
                out
            }
            1 | 2 => vec![("Weight", real(4)?)],
            3 => {
                let kinds = write_hex(r.slice(at + 12, 4)?);
                vec![
                    ("From", real(4)?),
                    ("To", real(8)?),
                    ("Fade", Doc::plain(kinds)),
                ]
            }
            4 => vec![("Continue", Doc::plain(r.u32(at + 4)? != 0))],
            other => return invalid(format!("Unknown condition {other}")),
        }))
    }

    /// Ein Nutzer als Text
    pub fn to_text(&self, index: usize) -> Result<String> {
        let Some(user) = self.users.get(index) else {
            return invalid("This entry does not exist");
        };
        let r = Reader::little(&user.raw);
        let parts = self.parts(&user.raw)?;
        let mut out = Vec::new();
        let properties = (0..parts.properties)
            .map(|i| Ok(Doc::string(self.name(r.u32(0x38 + i * 8)?)?)))
            .collect::<Result<Vec<_>>>()?;
        out.push(("Properties", Doc::new(Kind::List(properties))));
        let extra = r.u16(6)?;
        if extra != 0 {
            out.push(("Extra", Doc::plain(extra)));
        }
        let all = u64::MAX;
        out.push((
            "Settings",
            self.values(&self.user_params, all, &r, parts.params)?,
        ));
        let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut guids = Vec::new();
        for i in 0..parts.count {
            let at = parts.calls + i * CALL;
            children.entry(r.u32(at + 16)?).or_default().push(i);
            guids.push(r.u32(at + 20)?);
        }
        out.push((
            "Assets",
            self.calls(&r, &parts, &children, &guids, NONE, 0)?,
        ));
        self.triggers(&r, &parts, &guids, &mut out)?;
        Ok(pairs(out).to_text())
    }

    fn calls(
        &self,
        r: &Reader<'_>,
        parts: &Parts,
        children: &HashMap<u32, Vec<usize>>,
        guids: &[u32],
        parent: u32,
        depth: usize,
    ) -> Result<Doc> {
        if depth > 64 {
            return invalid("The entries are nested too deeply");
        }
        let mut out = Vec::new();
        for i in children.get(&parent).into_iter().flatten() {
            let at = parts.calls + i * CALL;
            let flags = r.u16(at + 10)?;
            let mut item = vec![
                ("Name", Doc::string(self.name(r.u32(at)?)?)),
                ("Id", hex(guids[*i])),
            ];
            let condition = r.u32(at + 40)?;
            if condition != NONE {
                item.push(("Condition", self.condition(condition)?));
            }
            if flags & !1 != 0 {
                item.push(("Flags", Doc::plain(format!("{:#x}", flags & !1))));
            }
            let duration = r.u32(at + 12)?;
            if duration != 1 {
                item.push(("Duration", Doc::plain(duration)));
            }
            let target = r.offset(at + 32)?;
            if flags & 1 == 0 {
                let assets = Reader::little(&self.assets);
                let bits = assets.u64(target)?;
                let values = self.values(&self.asset_params, bits, &assets, target + 8)?;
                item.push(("Values", values));
            } else {
                self.container(r, parts.containers + target, guids, &mut item)?;
            }
            let inner = self.calls(r, parts, children, guids, *i as u32, depth + 1)?;
            if !inner.is_empty() {
                item.push(("Children", inner));
            }
            out.push(pairs(item));
        }
        Ok(Doc::new(Kind::List(out)))
    }

    fn container(
        &self,
        r: &Reader<'_>,
        at: usize,
        guids: &[u32],
        item: &mut Vec<(&str, Doc)>,
    ) -> Result<()> {
        let kind = r.u32(at)?;
        let Some(name) = KINDS.get((kind & 0xff) as usize) else {
            return invalid(format!("Unknown group type {kind}"));
        };
        item.push(("Kind", Doc::plain(name)));
        let watch = |at: usize| Ok::<_, Error>(Doc::string(self.name(r.u32(at)?)?));
        match kind {
            0 => {
                item.push(("Watch", watch(at + 16)?));
                if r.u8(at + 30)? != 0 {
                    item.push(("Global", Doc::plain(true)));
                }
                if r.u8(at + 31)? != 0 {
                    item.push(("ByAction", Doc::plain(true)));
                }
            }
            0x103 => item.push(("Watch", watch(at + 16)?)),
            5 => {
                item.push(("Watch", watch(at + 16)?));
                item.push(("Watch2", watch(at + 24)?));
                let (width, height) = (usize::from(r.u8(at + 38)?), usize::from(r.u8(at + 39)?));
                let list = |from: usize, count: usize| -> Result<Doc> {
                    let values = (0..count).map(|i| Ok(hex(r.u32(from + i * 4)?)));
                    Ok(Doc::new(Kind::List(values.collect::<Result<_>>()?)))
                };
                let from = at + 40;
                item.push(("Columns", list(from, width)?));
                item.push(("Rows", list(from + width * 4, height)?));
                let from = from + (width + height) * 4;
                item.push(("Cells", list(from, width * height)?));
                if r.u16(at + 36)? != 0 {
                    item.push(("Mode", Doc::plain(r.u16(at + 36)?)));
                }
            }
            6 => {
                let target = r.u32(at + 4)?;
                let goal = guids.get(target as usize);
                item.push((
                    "To",
                    match goal {
                        Some(goal) => hex(*goal),
                        None if target == NONE => Doc::plain("nothing"),
                        None => return Err(Error::Truncated(at + 4)),
                    },
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn triggers(
        &self,
        r: &Reader<'_>,
        parts: &Parts,
        guids: &[u32],
        out: &mut Vec<(&str, Doc)>,
    ) -> Result<()> {
        let [slots, actions, fired, properties, changed, always] = parts.counts;
        let first_action = parts.triggers + slots * 16;
        let first_fired = first_action + actions * 16;
        let first_property = first_fired + fired * 40;
        let first_changed = first_property + properties * 24;
        let first_always = first_changed + changed * 32;
        let asset = |v: u32| match guids.get(v as usize / CALL) {
            Some(guid) => Ok(hex(*guid)),
            None => invalid("A trigger points to nowhere"),
        };
        // die letzten vier bytes sind so ne art prüfzahl, die bleiben wie sie sind
        let finish = |item: &mut Vec<(&str, Doc)>, flags: u32, overwrite: u32| -> Result<()> {
            if flags & 0xffff != 0 {
                item.push(("Flags", Doc::plain(format!("{:#x}", flags & 0xffff))));
            }
            item.push(("Check", Doc::plain(format!("{:#06x}", flags >> 16))));
            if overwrite != NONE {
                let r = Reader::little(&self.overwrites);
                let at = overwrite as usize;
                let bits = r.u32(at)?.into();
                item.push((
                    "Values",
                    self.values(&self.trigger_params, bits, &r, at + 4)?,
                ));
            }
            Ok(())
        };
        let range = |start: usize, end: usize| if start <= end { start..end + 1 } else { 0..0 };
        let mut list = Vec::new();
        for s in 0..slots {
            let at = parts.triggers + s * 16;
            let (from, to) = (r.u16(at + 8)?, r.u16(at + 10)?);
            let mut inner = Vec::new();
            for a in range(from.into(), to.into()) {
                if a >= actions {
                    return invalid("An action is missing");
                }
                let at = first_action + a * 16;
                let mut triggers = Vec::new();
                for t in range(r.offset(at + 8)?, r.offset(at + 12)?) {
                    if t >= fired {
                        return invalid("A trigger is missing");
                    }
                    let at = first_fired + t * 40;
                    let flags = r.u32(at + 28)?;
                    let mut item = vec![("Id", hex(r.u32(at)?)), ("Asset", asset(r.u32(at + 8)?)?)];
                    if flags & 0x10 != 0 {
                        item.push(("After", Doc::string(self.name(r.u32(at + 16)?)?)));
                    } else {
                        item.push(("Start", Doc::plain(r.u32(at + 16)? as i32)));
                    }
                    let end = r.u32(at + 24)?;
                    if end != i32::MAX as u32 {
                        item.push(("End", Doc::plain(end as i32)));
                    }
                    finish(&mut item, flags, r.u32(at + 32)?)?;
                    triggers.push(pairs(item));
                }
                inner.push(pairs(vec![
                    ("Name", Doc::string(self.name(r.u32(at)?)?)),
                    ("Triggers", Doc::new(Kind::List(triggers))),
                ]));
            }
            list.push(pairs(vec![
                ("Slot", Doc::string(self.name(r.u32(at)?)?)),
                ("Actions", Doc::new(Kind::List(inner))),
            ]));
        }
        out.push(("Actions", Doc::new(Kind::List(list))));
        let mut list = Vec::new();
        for p in 0..properties {
            let at = first_property + p * 24;
            let mut triggers = Vec::new();
            for t in range(r.offset(at + 12)?, r.offset(at + 16)?) {
                if t >= changed {
                    return invalid("A trigger is missing");
                }
                let at = first_changed + t * 32;
                let mut item = vec![("Id", hex(r.u32(at)?)), ("Asset", asset(r.u32(at + 8)?)?)];
                let condition = r.u32(at + 16)?;
                if condition != NONE {
                    item.push(("Condition", self.condition(condition)?));
                }
                finish(&mut item, r.u32(at + 4)?, r.u32(at + 24)?)?;
                triggers.push(pairs(item));
            }
            let mut item = vec![("Watch", Doc::string(self.name(r.u32(at)?)?))];
            if r.u32(at + 8)? != 0 {
                item.push(("Global", Doc::plain(true)));
            }
            item.push(("Triggers", Doc::new(Kind::List(triggers))));
            list.push(pairs(item));
        }
        out.push(("PropertyTriggers", Doc::new(Kind::List(list))));
        let mut list = Vec::new();
        for t in 0..always {
            let at = first_always + t * 24;
            let mut item = vec![("Id", hex(r.u32(at)?)), ("Asset", asset(r.u32(at + 8)?)?)];
            finish(&mut item, r.u32(at + 4)?, r.u32(at + 16)?)?;
            list.push(pairs(item));
        }
        out.push(("AlwaysTriggers", Doc::new(Kind::List(list))));
        Ok(())
    }

    // ---- Schreiben ----

    fn encode(&mut self, param: usize, params: Table, doc: &Doc) -> Result<u32> {
        let kind = self.table(params)[param].kind;
        if let Kind::Map(items) = &doc.kind {
            let [(name, value)] = items.as_slice() else {
                return doc.error("Exactly one of Curve, Random, Bits is expected here");
            };
            return match name.as_str() {
                "Curve" => Ok(2 << 24 | self.add_curve(value)?),
                "Arrange" => Ok(4 << 24 | parse_int::<u32>(value)? & 0xff_ffff),
                "Bits" => Ok(5 << 24 | parse_int::<u32>(value)? & 0xff_ffff),
                _ => {
                    let Some((number, _)) = RANDOM.iter().find(|r| r.1 == name) else {
                        return doc.error(format!("“{name}” does not exist here"));
                    };
                    let [low, high] = list(Some(value))? else {
                        return value.error("Two numbers are expected here");
                    };
                    let range = [parse_f32(low)?.to_bits(), parse_f32(high)?.to_bits()];
                    let place = self.random.iter().position(|r| *r == range);
                    let place = place.unwrap_or_else(|| {
                        self.random.push(range);
                        self.random.len() - 1
                    });
                    Ok(number << 24 | place as u32)
                }
            };
        }
        let value = match kind {
            1 => parse_f32(doc)?.to_bits(),
            2 if matches!(texts(doc)?, "true" | "false") => boolean(doc)?.into(),
            4 => return Ok(1 << 24 | self.place(texts(doc)?)?),
            _ => parse_int::<i32>(doc)? as u32,
        };
        let place = self.direct.iter().position(|v| *v == value);
        let place = place.unwrap_or_else(|| {
            self.direct.push(value);
            self.direct.len() - 1
        });
        Ok(place as u32)
    }

    fn table(&self, table: Table) -> &[Param] {
        match table {
            Table::User => &self.user_params,
            Table::Asset => &self.asset_params,
            Table::Trigger => &self.trigger_params,
        }
    }

    fn local(&self, name: u32) -> Option<u32> {
        let place = self.locals.iter().position(|v| *v == name);
        place.map(|p| p as u32)
    }

    fn add_curve(&mut self, doc: &Doc) -> Result<u32> {
        only(doc, &["Property", "Global", "Kind", "Mode", "Points"])?;
        let name = need(doc, "Property")?;
        let global = truth(doc, "Global")?;
        let place = self.place(texts(name)?)?;
        let local = if global { None } else { self.local(place) };
        if !global && local.is_none() {
            return name.error(format!("The game has no property “{}”", texts(name)?));
        }
        let mut points = Vec::new();
        for point in list(doc.get("Points"))? {
            let [x, y] = list(Some(point))? else {
                return point.error("Two numbers are expected here");
            };
            points.push([parse_f32(x)?.to_bits(), parse_f32(y)?.to_bits()]);
        }
        if points.is_empty() {
            return doc.error("A curve needs points");
        }
        let start = self.points.windows(points.len()).position(|w| w == points);
        let start = start.unwrap_or_else(|| {
            self.points.extend(&points);
            self.points.len() - points.len()
        });
        let short =
            |v: usize| u16::try_from(v).or_else(|_| invalid("There is no more room for curves"));
        let mut raw = Vec::new();
        for v in [short(start)?, short(points.len())?] {
            raw.extend(v.to_le_bytes());
        }
        raw.extend((number(doc, "Kind")? as u16).to_le_bytes());
        raw.extend(u16::from(global).to_le_bytes());
        words(&mut raw, &[place, 0, 0]);
        raw.extend(local.map_or(u16::MAX, |v| v as u16).to_le_bytes());
        raw.extend((number(doc, "Mode")? as u16).to_le_bytes());
        // gleiche punkte können mehrfach da sein, dann zählt der inhalt
        let same = |c: &[u8; 24]| {
            let from = usize::from(u16::from_le_bytes([c[0], c[1]]));
            c[2..] == raw[2..] && self.points.get(from..from + points.len()) == Some(&points[..])
        };
        if let Some(known) = self.curves.iter().position(same) {
            return Ok(known as u32);
        }
        self.curves.extend(raw.as_chunks().0);
        Ok(self.curves.len() as u32 - 1)
    }

    fn encode_values(&mut self, table: Table, doc: Option<&Doc>) -> Result<(u64, Vec<u32>)> {
        let Some(doc) = doc else {
            return Ok((0, Vec::new()));
        };
        let Kind::Map(items) = &doc.kind else {
            // eine leere liste sieht im text genauso aus
            return match doc.is_empty() {
                true => Ok((0, Vec::new())),
                false => doc.error("“Name: value” is expected here"),
            };
        };
        let mut found = Vec::new();
        for (name, value) in items {
            let place = self.table(table).iter().position(|p| p.name == *name);
            let Some(place) = place else {
                let names: Vec<_> = self.table(table).iter().map(|p| p.name.as_str()).collect();
                return value.error(format!(
                    "“{name}” does not exist here, possible is: {}",
                    names.join(", ")
                ));
            };
            found.push((place, self.encode(place, table, value)?));
        }
        found.sort_by_key(|f| f.0);
        let mut bits = 0;
        for (place, _) in &found {
            if bits >> place & 1 == 1 {
                return doc.error("A value is there twice");
            }
            bits |= 1 << place;
        }
        Ok((bits, found.into_iter().map(|f| f.1).collect()))
    }

    fn encode_condition(&mut self, doc: Option<&Doc>) -> Result<u32> {
        let Some(doc) = doc else {
            return Ok(NONE);
        };
        let mut raw = Vec::new();
        if let Some(compare) = doc.get("If") {
            only(doc, &["If", "Value", "Global"])?;
            let name = texts(compare)?;
            let Some(compare) = COMPARE.iter().position(|c| *c == name) else {
                return compare.error(format!("One of {} is expected here", COMPARE.join(" ")));
            };
            let global = truth(doc, "Global")?;
            let value = need(doc, "Value")?;
            let mut head = [0, compare as u8, 0, global.into()];
            words(&mut raw, &[0]);
            // texte stehen meistens ohne anführungszeichen da
            let is_text = parse_int::<i32>(value).is_err() && parse_f32(value).is_err();
            if is_text {
                let text = texts(value)?;
                let place = self.place(text)?;
                let known = self.enums.iter().position(|e| *e == place);
                if !global && known.is_none() {
                    return value.error(format!("The game has no property value “{text}”"));
                }
                let known = known.filter(|_| !global);
                raw.extend(head);
                words(&mut raw, &[known.map_or(NONE, |k| k as u32), 0, place, 0]);
            } else {
                let bits = match parse_int::<i32>(value) {
                    Ok(v) => {
                        head[0] = 1;
                        v as u32
                    }
                    Err(_) => {
                        head[0] = 2;
                        parse_f32(value)?.to_bits()
                    }
                };
                raw.extend(head);
                words(&mut raw, &[NONE, bits]);
            }
        } else if let Some(weight) = doc.get("Weight") {
            only(doc, &["Weight"])?;
            // ob 1 oder 2 weiß nur die gruppe drüber, die trägt das nach
            words(&mut raw, &[1, parse_f32(weight)?.to_bits()]);
        } else if doc.get("From").is_some() {
            only(doc, &["From", "To", "Fade"])?;
            let (from, to) = (need(doc, "From")?, need(doc, "To")?);
            words(
                &mut raw,
                &[3, parse_f32(from)?.to_bits(), parse_f32(to)?.to_bits()],
            );
            let fade = parse_hex(need(doc, "Fade")?)?;
            if fade.len() != 4 {
                return doc.error("Fade needs four bytes");
            }
            raw.extend(fade);
        } else {
            only(doc, &["Continue"])?;
            words(&mut raw, &[4, truth(doc, "Continue")?.into()]);
        }
        self.add_condition(&raw)
    }

    fn add_condition(&mut self, raw: &[u8]) -> Result<u32> {
        let r = Reader::little(&self.conditions);
        let mut at = 0;
        while at < self.conditions.len() {
            let size = match (r.u32(at)?, r.u8(at + 4)?) {
                (0, 0) => 24,
                (0 | 3, _) => 16,
                _ => 8,
            };
            if self.conditions.get(at..at + size) == Some(raw) {
                return Ok(at as u32);
            }
            at += size;
        }
        self.conditions.extend(raw);
        Ok(at as u32)
    }

    /// Zufallsgruppen haben zwei Sorten Gewichte.
    fn weight_kind(&mut self, condition: u32, no_repeat: bool) -> Result<u32> {
        let at = condition as usize;
        let mut raw = Reader::little(&self.conditions).slice(at, 8)?.to_vec();
        if raw[0] != 1 || !no_repeat {
            return Ok(condition);
        }
        raw[0] = 2;
        self.add_condition(&raw)
    }

    /// Nimmt den geänderten Text von einem Nutzer und baut ihn ein.
    pub fn set_text(&mut self, index: usize, text: &str) -> Result<()> {
        if self.users.get(index).is_none() {
            return invalid("This entry does not exist");
        }
        let doc = Doc::parse(text)?;
        only(
            &doc,
            &[
                "Properties",
                "Extra",
                "Settings",
                "Assets",
                "Actions",
                "PropertyTriggers",
                "AlwaysTriggers",
            ],
        )?;
        let mut out = vec![0; 0x38];
        let mut properties = Vec::new();
        for property in list(doc.get("Properties"))? {
            properties.push((texts(property)?.to_owned(), property));
        }
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, doc) in &properties {
            let place = self.place(name)?;
            if self.local(place).is_none() {
                return doc.error(format!("The game has no property “{name}”"));
            }
            words(&mut out, &[place, 0]);
        }
        let settings = need(&doc, "Settings")?;
        let (bits, values) = self.encode_values(Table::User, Some(settings))?;
        if bits.count_ones() as usize != self.user_params.len() {
            return settings.error("Settings are missing");
        }
        words(&mut out, &values);

        // erst alle nebeneinander, dann eine ebene tiefer, so macht es das original auch
        let mut calls: Vec<Call<'_>> = Vec::new();
        for doc in list(doc.get("Assets"))? {
            calls.push(Call::new(doc, NONE)?);
        }
        let mut i = 0;
        while i < calls.len() {
            let doc = calls[i].doc;
            let inner = list(doc.get("Children"))?;
            calls[i].children = Some((calls.len(), inner.len()));
            for doc in inner {
                calls.push(Call::new(doc, i as u32)?);
            }
            i += 1;
        }
        if calls.len() > 0xffff {
            return doc.error("There are too many assets");
        }
        let mut numbers = HashMap::new();
        for (i, call) in calls.iter().enumerate() {
            if numbers.insert(call.guid, i as u32).is_some() {
                let id = call.guid;
                return call.doc.error(format!("The Id {id:#010x} is there twice"));
            }
        }
        let mut order: Vec<usize> = (0..calls.len()).collect();
        order.sort_by_key(|i| calls[*i].name);
        for i in &order {
            out.extend((*i as u16).to_le_bytes());
        }
        out.resize(out.len().next_multiple_of(4), 0);
        let mut containers = Vec::new();
        let (mut assets, mut randoms) = (0u16, 0);
        for call in &calls {
            let doc = call.doc;
            only(doc, call.allowed()?)?;
            let name = self.place(call.name)?;
            let mut flags = number(doc, "Flags")? as u16 & !1;
            let mut condition = self.encode_condition(doc.get("Condition"))?;
            if condition != NONE && call.parent != NONE {
                let parent = calls[call.parent as usize].kind;
                condition = self.weight_kind(condition, parent == Some(2))?;
            }
            let (number_, target) = if call.kind.is_some() {
                flags |= 1;
                randoms += u32::from(call.kind == Some(2));
                let at = containers.len() as u32;
                self.encode_container(call, &numbers, &mut containers)?;
                (u16::MAX, at)
            } else {
                assets += 1;
                (assets - 1, self.encode_asset(doc.get("Values"))?)
            };
            words(&mut out, &[name, 0]);
            out.extend(number_.to_le_bytes());
            out.extend(flags.to_le_bytes());
            let duration = doc.get("Duration").map_or(Ok(1), parse_int)?;
            words(
                &mut out,
                &[
                    duration,
                    call.parent,
                    call.guid,
                    hash(call.name),
                    0,
                    target,
                    0,
                    condition,
                    0,
                ],
            );
        }
        out.extend(containers);
        let triggers = out.len() as u32;
        let counts = self.encode_triggers(&doc, &numbers, &mut out)?;
        out[4..6].copy_from_slice(&(properties.len() as u16).to_le_bytes());
        out[6..8].copy_from_slice(&(number(&doc, "Extra")? as u16).to_le_bytes());
        set(&mut out, 8, calls.len() as u32);
        set(&mut out, 0xc, assets.into());
        set(&mut out, 0x10, randoms);
        for (i, count) in counts.into_iter().enumerate() {
            set(&mut out, 0x14 + i * 4, count as u32);
        }
        set(&mut out, 0x30, triggers);
        self.users[index].raw = out;
        Ok(())
    }

    fn encode_asset(&mut self, doc: Option<&Doc>) -> Result<u32> {
        let (bits, values) = self.encode_values(Table::Asset, doc)?;
        let mut raw = bits.to_le_bytes().to_vec();
        words(&mut raw, &values);
        if let Some(known) = self.known_assets.get(&raw) {
            return Ok(*known);
        }
        let at = self.assets.len() as u32;
        self.assets.extend(&raw);
        self.known_assets.insert(raw, at);
        Ok(at)
    }

    fn encode_container(
        &mut self,
        call: &Call<'_>,
        numbers: &HashMap<u32, u32>,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let doc = call.doc;
        let kind = call.kind.unwrap_or(0);
        let (first, count) = call.children.unwrap_or((0, 0));
        if kind == 6 {
            let to = need(doc, "To")?;
            if texts(to)? == "nothing" {
                words(out, &[6, NONE, NONE, 0]);
                return Ok(());
            }
            let Some(target) = numbers.get(&parse_int(to)?) else {
                return to.error("There is no asset with this Id");
            };
            words(out, &[6, *target, *target, 0]);
            return Ok(());
        }
        if count == 0 {
            return doc.error("This group needs children");
        }
        let range = [first as u32, (first + count - 1) as u32, 0];
        let watched = kind == 3 && doc.get("Watch").is_some();
        words(out, &[kind | if watched { 0x100 } else { 0 }]);
        words(out, &range);
        if kind == 0 || watched {
            let watch = need(doc, "Watch")?;
            let name = self.place(texts(watch)?)?;
            let global = kind == 0 && truth(doc, "Global")?;
            let by_action = kind == 0 && truth(doc, "ByAction")?;
            let local = self.local(name).filter(|_| !global && !by_action);
            if local.is_none() && !global && !by_action && name != 0 {
                let missing = format!("The game has no property “{}”", texts(watch)?);
                return watch.error(missing);
            }
            words(out, &[name, 0, NONE]);
            out.extend(local.map_or(u16::MAX, |l| l as u16).to_le_bytes());
            out.extend([u8::from(global), u8::from(by_action)]);
        }
        if kind == 5 {
            let mut locals = Vec::new();
            for key in ["Watch", "Watch2"] {
                let watch = need(doc, key)?;
                let name = self.place(texts(watch)?)?;
                let Some(local) = self.local(name) else {
                    let missing = format!("The game has no property “{}”", texts(watch)?);
                    return watch.error(missing);
                };
                words(out, &[name, 0]);
                locals.extend((local as u16).to_le_bytes());
            }
            out.extend(locals);
            out.extend((number(doc, "Mode")? as u16).to_le_bytes());
            let columns = list(doc.get("Columns"))?;
            let rows = list(doc.get("Rows"))?;
            let cells = list(doc.get("Cells"))?;
            if cells.len() != columns.len() * rows.len() || columns.len().max(rows.len()) > 255 {
                return doc.error("Cells needs one value for each row and column");
            }
            out.extend([columns.len() as u8, rows.len() as u8]);
            for v in columns.iter().chain(rows).chain(cells) {
                words(out, &[parse_int(v)?]);
            }
        }
        Ok(())
    }

    fn encode_triggers(
        &mut self,
        doc: &Doc,
        numbers: &HashMap<u32, u32>,
        out: &mut Vec<u8>,
    ) -> Result<[usize; 6]> {
        let asset = |doc: &Doc| {
            let asset = need(doc, "Asset")?;
            match numbers.get(&parse_int(asset)?) {
                Some(place) => Ok(place * CALL as u32),
                None => asset.error("There is no asset with this Id"),
            }
        };
        let span = |start: usize, count: usize| match count {
            0 => (1u32, 0u32),
            _ => (start as u32, (start + count - 1) as u32),
        };
        let (mut slots, mut actions, mut fired) = (Vec::new(), Vec::new(), Vec::new());
        let mut counts = [0; 6];
        for slot in list(doc.get("Actions"))? {
            only(slot, &["Slot", "Actions"])?;
            let inner = list(slot.get("Actions"))?;
            let name = self.place(texts(need(slot, "Slot")?)?)?;
            let (from, to) = span(counts[1], inner.len());
            words(&mut slots, &[name, 0, from | to << 16, 0]);
            counts[0] += 1;
            for action in inner {
                only(action, &["Name", "Triggers"])?;
                let inner = list(action.get("Triggers"))?;
                let name = self.place(texts(need(action, "Name")?)?)?;
                let (from, to) = span(counts[2], inner.len());
                words(&mut actions, &[name, 0, from, to]);
                counts[1] += 1;
                for item in inner {
                    only(
                        item,
                        &[
                            "Id", "Asset", "Start", "After", "End", "Flags", "Check", "Values",
                        ],
                    )?;
                    let (flags, overwrite) = self.finish(item)?;
                    let start = match item.get("After") {
                        Some(name) if flags & 0x10 != 0 => self.place(texts(name)?)?,
                        Some(name) => return name.error("“After” needs Flags with 0x10"),
                        None if flags & 0x10 != 0 => return item.error("“After” is missing"),
                        None => item.get("Start").map_or(Ok(0), parse_int::<i32>)? as u32,
                    };
                    let end = item.get("End").map_or(Ok(i32::MAX), parse_int::<i32>)?;
                    let id = parse_int(need(item, "Id")?)?;
                    words(
                        &mut fired,
                        &[
                            id,
                            0,
                            asset(item)?,
                            0,
                            start,
                            0,
                            end as u32,
                            flags,
                            overwrite,
                            0,
                        ],
                    );
                    counts[2] += 1;
                }
            }
        }
        if counts[1] > 0xffff {
            return doc.error("There are too many actions");
        }
        let (mut properties, mut changed, mut always) = (Vec::new(), Vec::new(), Vec::new());
        for property in list(doc.get("PropertyTriggers"))? {
            only(property, &["Watch", "Global", "Triggers"])?;
            let inner = list(property.get("Triggers"))?;
            let name = self.place(texts(need(property, "Watch")?)?)?;
            let (from, to) = span(counts[4], inner.len());
            let global = truth(property, "Global")?.into();
            words(&mut properties, &[name, 0, global, from, to, 0]);
            counts[3] += 1;
            for item in inner {
                only(
                    item,
                    &["Id", "Asset", "Condition", "Flags", "Check", "Values"],
                )?;
                let condition = self.encode_condition(item.get("Condition"))?;
                let (flags, overwrite) = self.finish(item)?;
                let id = parse_int(need(item, "Id")?)?;
                words(
                    &mut changed,
                    &[id, flags, asset(item)?, 0, condition, 0, overwrite, 0],
                );
                counts[4] += 1;
            }
        }
        for item in list(doc.get("AlwaysTriggers"))? {
            only(item, &["Id", "Asset", "Flags", "Check", "Values"])?;
            let (flags, overwrite) = self.finish(item)?;
            let id = parse_int(need(item, "Id")?)?;
            words(&mut always, &[id, flags, asset(item)?, 0, overwrite, 0]);
            counts[5] += 1;
        }
        for part in [slots, actions, fired, properties, changed, always] {
            out.extend(part);
        }
        Ok(counts)
    }

    fn finish(&mut self, item: &Doc) -> Result<(u32, u32)> {
        let flags = number(item, "Flags")? & 0xffff;
        let check = number(item, "Check")? & 0xffff;
        let Some(values) = item.get("Values") else {
            return Ok((check << 16 | flags, NONE));
        };
        let (bits, values) = self.encode_values(Table::Trigger, Some(values))?;
        let mut raw = Vec::new();
        words(&mut raw, &[bits as u32]);
        words(&mut raw, &values);
        let r = Reader::little(&self.overwrites);
        let mut at = 0;
        while at < self.overwrites.len() {
            let size = 4 + r.u32(at)?.count_ones() as usize * 4;
            if self.overwrites.get(at..at + size) == Some(&raw) {
                return Ok((check << 16 | flags, at as u32));
            }
            at += size;
        }
        self.overwrites.extend(raw);
        self.overwrite_count += 1;
        Ok((check << 16 | flags, at as u32))
    }
}

#[derive(Clone, Copy)]
enum Table {
    User,
    Asset,
    Trigger,
}

struct Call<'a> {
    doc: &'a Doc,
    name: &'a str,
    guid: u32,
    parent: u32,
    kind: Option<u32>,
    children: Option<(usize, usize)>,
}

impl<'a> Call<'a> {
    fn new(doc: &'a Doc, parent: u32) -> Result<Self> {
        let kind = match doc.get("Kind") {
            None => None,
            Some(kind) => {
                let name = texts(kind)?;
                let Some(place) = KINDS.iter().position(|k| *k == name) else {
                    return kind.error(format!("One of {} is expected here", KINDS.join(", ")));
                };
                Some(place as u32)
            }
        };
        Ok(Self {
            doc,
            name: texts(need(doc, "Name")?)?,
            guid: parse_int(need(doc, "Id")?)?,
            parent,
            kind,
            children: None,
        })
    }

    fn allowed(&self) -> Result<&'static [&'static str]> {
        Ok(match self.kind {
            None => &[
                "Name",
                "Id",
                "Condition",
                "Flags",
                "Duration",
                "Values",
                "Children",
            ],
            Some(_) => &[
                "Name",
                "Id",
                "Condition",
                "Flags",
                "Duration",
                "Kind",
                "Watch",
                "Watch2",
                "Global",
                "ByAction",
                "Columns",
                "Rows",
                "Cells",
                "Mode",
                "To",
                "Children",
            ],
        })
    }
}
