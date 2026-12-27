mod data;
mod hooks;
mod nso;
mod port;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub use data::{Files, Row, find_data, search_all, wrong_version};
pub use hooks::{Hook, HookKind, Signature};
pub use nso::Nso;
pub use port::{Confidence, Kind, Port, Porter};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not a valid NSO file")]
    NotNso(PathBuf),
    #[error("{} cannot be read: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub offset: u32,
    pub size: u32,
    pub shard: Option<String>,
    pub name: String,
}

/// Alles, was über eine Spielversion bekannt ist
#[derive(Default)]
pub struct Version {
    pub name: String,
    pub symbols: BTreeMap<u32, String>,
    pub functions: Vec<Function>,
    pub decompiled: Option<PathBuf>,
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })
}

impl Version {
    pub fn load(name: &str, table: Option<&Path>, functions: Option<&Path>) -> Result<Self, Error> {
        let mut version = Self {
            name: name.to_owned(),
            ..Default::default()
        };
        if let Some(path) = table {
            for line in read(path)?.lines() {
                if let Some((offset, name)) = line.split_once('\t')
                    && let Ok(offset) = u32::from_str_radix(offset, 16)
                {
                    version.symbols.insert(offset, name.trim().to_owned());
                }
            }
        }
        if let Some(path) = functions {
            version.functions = parse_functions(&read(path)?);
            if version.functions.first().is_some_and(|f| f.shard.is_some()) {
                version.decompiled = path.parent().map(Path::to_owned);
            }
        }
        Ok(version)
    }

    pub fn function_at(&self, offset: u32) -> Option<&Function> {
        let after = self.functions.partition_point(|f| f.offset <= offset);
        let function = self.functions.get(after.checked_sub(1)?)?;
        (offset < function.offset + function.size.max(4)).then_some(function)
    }

    pub fn name_at(&self, offset: u32) -> Option<&str> {
        if let Some(name) = self.symbols.get(&offset) {
            return Some(name);
        }
        let function = self.function_at(offset)?;
        self.symbols
            .get(&function.offset)
            .map_or(Some(&function.name), Some)
            .map(String::as_str)
    }

    pub fn offset_of(&self, name: &str) -> Option<u32> {
        self.symbols
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(o, _)| *o)
    }

    pub fn search(&self, text: &str, limit: usize) -> Vec<(u32, &str)> {
        let hex = text.trim_start_matches("0x");
        if let Ok(offset) = u32::from_str_radix(hex, 16)
            && hex.len() >= 5
        {
            return self
                .name_at(offset)
                .map(|n| (offset, n))
                .into_iter()
                .collect();
        }
        let text = text.to_lowercase();
        let named = self.symbols.iter().map(|(o, n)| (*o, n.as_str()));
        let functions = self
            .functions
            .iter()
            .filter(|f| !f.name.starts_with("FUN_") && !self.symbols.contains_key(&f.offset))
            .map(|f| (f.offset, f.name.as_str()));
        named
            .chain(functions)
            .filter(|(_, n)| n.to_lowercase().contains(&text))
            .take(limit)
            .collect()
    }

    /// Dekompilierter Code der Funktion, in der der Offset liegt
    pub fn source(&self, offset: u32) -> Option<String> {
        // kleine sprungbretter stehen nicht im export, der echte code kommt direkt dahinter
        let function = self.function_at(offset).or_else(|| {
            let next = self.functions.partition_point(|f| f.offset < offset);
            self.functions.get(next).filter(|f| f.offset - offset <= 8)
        })?;
        let shard = function.shard.as_ref()?;
        let path = self.decompiled.as_ref()?.join(format!("shard_{shard}.c"));
        let text = read(&path).ok()?;
        let start = text.find(&format!("//// FUNC {:x} ", function.offset))?;
        let end = text[start + 4..]
            .find("//// FUNC ")
            .map_or(text.len(), |e| start + 4 + e);
        Some(text[start..end].trim_end().to_owned())
    }
}

/// Liest beide vorhandenen Formate: `functions.tsv` (mit Shard) und `functions.txt`.
fn parse_functions(text: &str) -> Vec<Function> {
    let mut out: Vec<Function> = text
        .lines()
        .filter_map(|line| {
            let (parts, tabs): (Vec<&str>, _) = if line.contains('\t') {
                (line.splitn(4, '\t').collect(), true)
            } else {
                (line.splitn(3, ' ').collect(), false)
            };
            let hex = |i: usize| u32::from_str_radix(parts.get(i)?, 16).ok();
            Some(Function {
                offset: hex(0)?,
                size: hex(1)?,
                shard: tabs
                    .then(|| parts.get(2).map(|s| (*s).to_owned()))
                    .flatten(),
                name: (*parts.last()?).trim().to_owned(),
            })
        })
        .collect();
    out.sort_by_key(|f| f.offset);
    out
}

/// Offsets wie `0x009dcda4` in einer Codezeile, mit Spaltenbereich in Zeichen
pub fn offsets_in(line: &str) -> Vec<(std::ops::Range<usize>, u32)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < chars.len() {
        let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if boundary && chars[i] == '0' && matches!(chars[i + 1], 'x' | 'X') {
            let digits: String = chars[i + 2..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            let end = i + 2 + digits.len();
            if (5..=8).contains(&digits.len())
                && let Ok(value) = u32::from_str_radix(&digits, 16)
            {
                out.push((i..end, value));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}
