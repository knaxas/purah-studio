//! USD in binär. Alles liegt in Tabellen, und die Zahlen sind sogar doppelt gepackt.
use super::{
    Bytes, HashMap, broken,
    usd::{Prim, Reference, Stage, Value},
};
use crate::{Error, Result};

pub const MAGIC: &[u8] = b"PXR-USDC";

struct Tables<'a> {
    data: &'a [u8],
    version: [u8; 3],
    tokens: Vec<String>,
    strings: Vec<usize>,
    paths: Vec<String>,
}

fn damaged() -> Error {
    Error("This USD file is damaged".into())
}

fn unpack(raw: &[u8], size: usize) -> Result<Vec<u8>> {
    let (&chunks, rest) = raw.split_first().ok_or_else(damaged)?;
    let block =
        |raw: &[u8], size: usize| lz4_flex::block::decompress(raw, size).map_err(|_| damaged());
    // mehr als 255 zu 1 schafft lz4 nicht, `size` ist oft nur grob geschätzt
    let size = size.min(raw.len().saturating_mul(256) + 64);
    if chunks == 0 {
        return block(rest, size);
    }
    let mut out = Vec::new();
    let mut r = Bytes::new(rest, "USD");
    for _ in 0..chunks {
        let len = r.count(1)?;
        out.extend(block(r.take(len)?, (size - out.len()).min(0x7e00_0000))?);
    }
    Ok(out)
}

/// Ganze Zahlen: gespeichert ist nur, um wie viel jede größer ist als die davor.
fn integers(r: &mut Bytes<'_>, count: usize, wide: bool) -> Result<Vec<i64>> {
    let len = r.u64()? as usize;
    let raw = r.take(len)?;
    let size = if wide { 8 } else { 4 };
    if count > raw.len().saturating_mul(1024) {
        return Err(damaged());
    }
    let most = size + count.div_ceil(4) + count * size;
    let data = unpack(raw, most)?;
    let mut codes = Bytes::new(&data, "USD");
    let one = |r: &mut Bytes<'_>, size: usize| -> Result<i64> {
        Ok(match size {
            1 => i64::from(r.u8()? as i8),
            2 => i64::from(r.u16()? as i16),
            4 => i64::from(r.i32()?),
            _ => r.u64()? as i64,
        })
    };
    let common = one(&mut codes, size)?;
    let kinds = codes.take(count.div_ceil(4))?;
    let mut last = 0i64;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let step = match kinds[i / 4] >> (i % 4 * 2) & 3 {
            0 => common,
            1 => one(&mut codes, size / 4)?,
            2 => one(&mut codes, size / 2)?,
            _ => one(&mut codes, size)?,
        };
        last = last.wrapping_add(step);
        if !wide {
            last = i64::from(last as i32);
        }
        out.push(last);
    }
    Ok(out)
}

fn half(raw: u16) -> f64 {
    let sign = if raw & 0x8000 == 0 { 1.0 } else { -1.0 };
    let (power, rest) = (i32::from(raw >> 10 & 31), f64::from(raw & 0x3ff));
    sign * match power {
        0 => rest * 2f64.powi(-24),
        31 => f64::NAN,
        _ => (1.0 + rest / 1024.0) * 2f64.powi(power - 15),
    }
}

#[derive(Clone, Copy)]
enum Number {
    U8,
    I32,
    U32,
    I64,
    U64,
    Half,
    F32,
    F64,
}

impl Number {
    fn size(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::Half => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }

    fn read(self, r: &mut Bytes<'_>) -> Result<f64> {
        Ok(match self {
            Self::U8 => r.u8()?.into(),
            Self::I32 => r.i32()?.into(),
            Self::U32 => r.u32()?.into(),
            Self::I64 => r.u64()? as i64 as f64,
            Self::U64 => r.u64()? as f64,
            Self::Half => half(r.u16()?),
            Self::F32 => r.f32()?.into(),
            Self::F64 => f64::from_bits(r.u64()?),
        })
    }
}

/// Art der Zahl und wie viele zusammengehören
fn layout(kind: u8) -> Option<(Number, usize)> {
    use Number::{F32, F64, Half, I32, I64, U8, U32, U64};
    Some(match kind {
        1 | 2 => (U8, 1),
        3 => (I32, 1),
        4 => (U32, 1),
        5 => (I64, 1),
        6 => (U64, 1),
        7 => (Half, 1),
        8 => (F32, 1),
        9 | 56 => (F64, 1),
        13 => (F64, 4),
        14 => (F64, 9),
        15 => (F64, 16),
        16 | 27 => (F64, 4),
        17 | 28 => (F32, 4),
        18 | 29 => (Half, 4),
        19 => (F64, 2),
        20 => (F32, 2),
        21 => (Half, 2),
        22 => (I32, 2),
        23 => (F64, 3),
        24 => (F32, 3),
        25 => (Half, 3),
        26 => (I32, 3),
        30 => (I32, 4),
        _ => return None,
    })
}

impl Tables<'_> {
    fn at(&self, at: usize) -> Result<Bytes<'_>> {
        let mut r = Bytes::new(self.data, "USD");
        r.take(at)?;
        Ok(r)
    }

    fn token(&self, i: usize) -> Result<String> {
        self.tokens.get(i).cloned().ok_or_else(damaged)
    }

    fn string(&self, i: usize) -> Result<String> {
        self.token(*self.strings.get(i).ok_or_else(damaged)?)
    }

    fn path(&self, i: usize) -> Result<String> {
        self.paths.get(i).cloned().ok_or_else(damaged)
    }

    /// `None` heißt, das braucht hier keiner.
    fn value(&self, rep: u64) -> Result<Option<Value>> {
        let kind = (rep >> 48) as u8;
        let payload = (rep & 0xffff_ffff_ffff) as usize;
        let (array, inline, packed) = (rep >> 63 & 1 != 0, rep >> 62 & 1 != 0, rep >> 61 & 1 != 0);
        if array {
            return self.array(kind, payload, packed);
        }
        if let 10..=12 = kind {
            let index = match inline {
                true => payload,
                false => self.at(payload)?.u32()? as usize,
            };
            let text = match kind {
                10 => self.string(index)?,
                _ => self.token(index)?,
            };
            return Ok(Some(Value::Texts(vec![text])));
        }
        if let Some((number, count)) = layout(kind) {
            if !inline {
                let mut r = self.at(payload)?;
                let all = (0..count).map(|_| number.read(&mut r));
                return Ok(Some(Value::Numbers(all.collect::<Result<_>>()?)));
            }
            let raw = (payload as u32).to_le_bytes();
            let small = |i: usize| f64::from(raw[i] as i8);
            let all = match (kind, count) {
                // von matrizen steht nur die diagonale da
                (13..=15, _) => {
                    let side = [2, 3, 4][usize::from(kind - 13)];
                    let cell = |i: usize| {
                        if i.is_multiple_of(side + 1) {
                            small(i / side)
                        } else {
                            0.0
                        }
                    };
                    (0..count).map(cell).collect()
                }
                (_, 1) => vec![match number {
                    Number::U8 => f64::from(raw[0]),
                    Number::I32 | Number::I64 => f64::from(payload as u32 as i32),
                    Number::U32 | Number::U64 => f64::from(payload as u32),
                    Number::Half => half(payload as u16),
                    Number::F32 | Number::F64 => f64::from(f32::from_bits(payload as u32)),
                }],
                _ => (0..count).map(small).collect(),
            };
            return Ok(Some(Value::Numbers(all)));
        }
        let mut r = self.at(payload)?;
        Ok(match kind {
            // listen, die man über mehrere dateien verändern kann
            32..=34 => {
                let flags = r.u8()?;
                let mut out = Vec::new();
                for bit in [2, 4, 32, 64, 8, 16] {
                    if flags & bit == 0 {
                        continue;
                    }
                    for _ in 0..r.long_count(4)? {
                        let index = r.u32()? as usize;
                        let text = match kind {
                            32 => self.token(index)?,
                            33 => self.string(index)?,
                            _ => self.path(index)?,
                        };
                        if bit != 8 && bit != 16 {
                            out.push(text);
                        }
                    }
                }
                Some(Value::Texts(out))
            }
            40 | 41 | 50 => {
                let mut out = Vec::new();
                for _ in 0..r.long_count(4)? {
                    let index = r.u32()? as usize;
                    out.push(match kind {
                        40 => self.path(index)?,
                        41 => self.token(index)?,
                        _ => self.string(index)?,
                    });
                }
                Some(Value::Texts(out))
            }
            45 => {
                let mut out = Vec::new();
                for _ in 0..r.long_count(8)? {
                    out.push(self.string(r.u32()? as usize)?);
                    out.push(self.string(r.u32()? as usize)?);
                }
                Some(Value::Texts(out))
            }
            // bewegte werte: davon zählt nur der erste
            46 => {
                let start = r.at;
                let step = r.u64()? as usize;
                let mut r = self.at(start.saturating_add(step))?;
                r.u64()?;
                let start = r.at;
                let step = r.u64()? as usize;
                let mut r = self.at(start.saturating_add(step))?;
                if r.long_count(8)? == 0 {
                    return Ok(None);
                }
                let first = r.u64()?;
                if (first >> 48) as u8 == 46 {
                    return Err(damaged());
                }
                self.value(first)?
            }
            _ => None,
        })
    }

    fn array(&self, kind: u8, at: usize, packed: bool) -> Result<Option<Value>> {
        let texts = matches!(kind, 10..=12);
        if at == 0 {
            return Ok(Some(match texts {
                true => Value::Texts(Vec::new()),
                false => Value::Numbers(Vec::new()),
            }));
        }
        let mut r = self.at(at)?;
        if self.version < [0, 5, 0] {
            r.u32()?;
        }
        let count = match self.version < [0, 7, 0] {
            true => r.u32()? as usize,
            false => r.u64()? as usize,
        };
        if texts {
            let mut out = Vec::new();
            for _ in 0..count {
                let index = r.u32()? as usize;
                out.push(match kind {
                    10 => self.string(index)?,
                    _ => self.token(index)?,
                });
            }
            return Ok(Some(Value::Texts(out)));
        }
        let Some((number, width)) = layout(kind) else {
            return Ok(None);
        };
        // kurze listen lohnen sich nicht und liegen dann doch offen da
        if packed && count >= 16 && width == 1 {
            let whole = |list: Vec<i64>| list.into_iter().map(|v| v as f64).collect();
            let out: Vec<f64> = match number {
                Number::I32 => whole(integers(&mut r, count, false)?),
                Number::U32 => {
                    let list = integers(&mut r, count, false)?;
                    list.into_iter().map(|v| f64::from(v as u32)).collect()
                }
                Number::I64 | Number::U64 => whole(integers(&mut r, count, true)?),
                _ => match r.u8()? {
                    b'i' => whole(integers(&mut r, count, false)?),
                    b't' => {
                        let len = r.count(number.size())?;
                        let table: Vec<f64> = (0..len)
                            .map(|_| number.read(&mut r))
                            .collect::<Result<_>>()?;
                        let list = integers(&mut r, count, false)?;
                        let all = list.into_iter().map(|i| table.get(i as usize).copied());
                        all.collect::<Option<_>>().ok_or_else(damaged)?
                    }
                    _ => return Err(damaged()),
                },
            };
            return Ok(Some(Value::Numbers(out)));
        }
        let total = count.checked_mul(width).ok_or_else(damaged)?;
        if total.saturating_mul(number.size()) > r.rest() {
            return Err(damaged());
        }
        let all = (0..total).map(|_| number.read(&mut r));
        Ok(Some(Value::Numbers(all.collect::<Result<_>>()?)))
    }

    fn references(&self, rep: u64, payload: bool) -> Result<Vec<Reference>> {
        let mut r = self.at((rep & 0xffff_ffff_ffff) as usize)?;
        let kind = (rep >> 48) as u8;
        let one = |r: &mut Bytes<'_>| -> Result<Reference> {
            let file = self.string(r.u32()? as usize)?;
            let prim = self.path(r.u32()? as usize)?;
            if !payload || self.version >= [0, 8, 0] {
                r.take(16)?;
            }
            Ok(Reference { file, prim })
        };
        if kind == 47 {
            return Ok(vec![one(&mut r)?]);
        }
        let flags = r.u8()?;
        let mut out = Vec::new();
        for bit in [2, 4, 32, 64] {
            if flags & bit == 0 {
                continue;
            }
            for _ in 0..r.long_count(8)? {
                out.push(one(&mut r)?);
                if !payload && r.u64()? != 0 {
                    // eigene notizen an der verknüpfung, wie lang die sind, weiß man nicht
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }
}

impl Bytes<'_> {
    fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn long_count(&mut self, each: usize) -> Result<usize> {
        let count = self.u64()? as usize;
        if count.saturating_mul(each) > self.rest() {
            return broken(self.what);
        }
        Ok(count)
    }
}

/// Der Baum steht flach da: wer Kinder hat, wer noch Geschwister, und wie weit weg die sind
fn paths(r: &mut Bytes<'_>, tokens: &[String]) -> Result<Vec<String>> {
    let total = r.u64()? as usize;
    let count = r.u64()? as usize;
    let slots = integers(r, count, false)?;
    let names = integers(r, count, false)?;
    let jumps = integers(r, count, false)?;
    if total > count.saturating_add(1).saturating_mul(2) {
        return Err(damaged());
    }
    let mut out = vec![String::new(); total.max(count)];
    let mut waiting = vec![(0usize, String::new())];
    let mut steps = 0;
    while let Some((mut at, mut parent)) = waiting.pop() {
        while at < count {
            steps += 1;
            if steps > count {
                return Err(damaged());
            }
            let own = if parent.is_empty() {
                "/".to_owned()
            } else {
                let name = tokens.get(names[at].unsigned_abs() as usize);
                let name = name.ok_or_else(damaged)?;
                let front = if parent == "/" { "" } else { &parent };
                match names[at] < 0 {
                    true => format!("{parent}.{name}"),
                    false if name.starts_with('{') || parent.ends_with('}') => {
                        format!("{parent}{name}")
                    }
                    false => format!("{front}/{name}"),
                }
            };
            let slot = usize::try_from(slots[at]).ok();
            let slot = slot.and_then(|s| out.get_mut(s)).ok_or_else(damaged)?;
            slot.clone_from(&own);
            let jump = jumps[at];
            let has_child = jump > 0 || jump == -1;
            if has_child {
                if jump > 0 {
                    waiting.push((at + jump as usize, parent.clone()));
                }
                parent = own;
            } else if jump < 0 {
                break;
            }
            at += 1;
        }
    }
    Ok(out)
}

pub fn read(data: &[u8]) -> Result<Stage> {
    let mut r = Bytes::new(data, "USD");
    r.take(8)?;
    let version: [u8; 8] = r.array()?;
    let mut tables = Tables {
        data,
        version: [version[0], version[1], version[2]],
        tokens: Vec::new(),
        strings: Vec::new(),
        paths: Vec::new(),
    };
    if tables.version < [0, 4, 0] {
        return crate::fail("This USD file is too old. Save it again with a newer program");
    }
    let toc = r.u64()? as usize;
    let mut r = tables.at(toc)?;
    let mut sections: HashMap<String, usize> = HashMap::new();
    for _ in 0..r.long_count(32)? {
        let name = String::from_utf8_lossy(super::fixed(r.take(16)?)).into_owned();
        sections.insert(name, r.u64()? as usize);
        r.u64()?;
    }
    let section = |name: &str| -> Result<Bytes<'_>> {
        let at = *sections.get(name).ok_or_else(damaged)?;
        let mut r = Bytes::new(data, "USD");
        r.take(at)?;
        Ok(r)
    };
    let mut r = section("TOKENS")?;
    let (count, size) = (r.u64()? as usize, r.u64()? as usize);
    let len = r.u64()? as usize;
    let raw = unpack(r.take(len)?, size)?;
    let names = raw.split(|&b| b == 0).take(count);
    tables.tokens = names
        .map(|t| String::from_utf8_lossy(t).into_owned())
        .collect();
    let mut r = section("STRINGS")?;
    for _ in 0..r.long_count(4)? {
        tables.strings.push(r.u32()? as usize);
    }
    let mut r = section("FIELDS")?;
    let count = r.u64()? as usize;
    let names = integers(&mut r, count, false)?;
    let len = r.u64()? as usize;
    let raw = unpack(r.take(len)?, count.saturating_mul(8))?;
    let reps = raw
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b));
    let fields: Vec<(usize, u64)> = names.iter().map(|&n| n as usize).zip(reps).collect();
    let mut r = section("FIELDSETS")?;
    let count = r.u64()? as usize;
    let sets = integers(&mut r, count, false)?;
    tables.paths = paths(&mut section("PATHS")?, &tables.tokens)?;
    let mut r = section("SPECS")?;
    let count = r.u64()? as usize;
    let own_paths = integers(&mut r, count, false)?;
    let own_sets = integers(&mut r, count, false)?;
    let kinds = integers(&mut r, count, false)?;

    let mut stage = Stage::default();
    for i in 0..count {
        let path = tables.path(own_paths[i] as usize)?;
        let list = sets.get(own_sets[i] as usize..).ok_or_else(damaged)?;
        let mut own: HashMap<&str, u64> = HashMap::new();
        for &field in list.iter().take_while(|&&f| f != -1) {
            let (name, rep) = *fields.get(field as usize).ok_or_else(damaged)?;
            own.insert(tables.tokens.get(name).ok_or_else(damaged)?, rep);
        }
        let get = |name: &str| match own.get(name) {
            Some(rep) => tables.value(*rep),
            None => Ok(None),
        };
        match kinds[i] {
            7 => {
                for name in ["upAxis", "metersPerUnit", "defaultPrim", "subLayers"] {
                    if let Some(value) = get(name)? {
                        stage.about.insert(name.into(), value);
                    }
                }
                if let Some(value) = get("primChildren")? {
                    stage.prim("/").children = value.into_texts();
                }
            }
            6 | 10 => {
                let kind = get("typeName")?.map(Value::into_texts);
                let children = get("primChildren")?.map(Value::into_texts);
                let chosen = get("variantSelection")?.map(Value::into_texts);
                let mut links = Vec::new();
                for (name, payload) in [("references", false), ("payload", true)] {
                    if let Some(rep) = own.get(name) {
                        links.extend(tables.references(*rep, payload)?);
                    }
                }
                let prim: &mut Prim = stage.prim(&path);
                prim.kind = kind.and_then(|k| k.into_iter().next()).unwrap_or_default();
                prim.children = children.unwrap_or_default();
                prim.references = links;
                prim.chosen = chosen.unwrap_or_default();
            }
            1 | 8 => {
                let Some((prim, name)) = path.rsplit_once('.') else {
                    continue;
                };
                let mut values = Vec::new();
                let main = match get("default")? {
                    Some(value) => Some(value),
                    None => get("timeSamples")?,
                };
                values.extend(main.map(|v| (name.to_owned(), v)));
                values.extend(get("targetPaths")?.map(|v| (name.to_owned(), v)));
                values.extend(get("connectionPaths")?.map(|v| (format!("{name}.connect"), v)));
                for extra in ["interpolation", "elementSize"] {
                    values.extend(get(extra)?.map(|v| (format!("{name}:{extra}"), v)));
                }
                stage.prim(prim).values.extend(values);
            }
            _ => {}
        }
    }
    Ok(stage)
}
