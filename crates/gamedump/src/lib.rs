use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::Deserialize;

const DICTIONARIES: &str = "Pack/ZsDic.pack.zs";
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

#[derive(Debug, thiserror::Error)]
pub enum DumpError {
    #[error(
        "The RomFS folder has no Pack\\ZsDic.pack.zs. Is this the unpacked RomFS folder of TotK?"
    )]
    NoRomfs,
    #[error(
        "The ExeFS folder has no file called “main”. Is this the unpacked ExeFS folder of TotK?"
    )]
    NoExefs,
    #[error("“main” is not a Switch program file (NSO). The file is damaged or still encrypted.")]
    NotNso,
    #[error("Pack\\ZsDic.pack.zs is damaged or still encrypted.")]
    BadDictionaries,
    #[error(
        "RomFS and ExeFS belong to different game versions (RomFS {romfs}, ExeFS {exefs}). Please choose two folders of the same version."
    )]
    Mismatch { romfs: String, exefs: String },
    #[error("{} cannot be read: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameDump {
    pub romfs: PathBuf,
    pub exefs: PathBuf,
    pub version: String,
    pub build_id: String,
    pub known: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Version {
    pub name: String,
    pub code: String,
    pub build_id: Option<String>,
    pub symbols: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct VersionList {
    #[serde(rename = "version")]
    pub versions: Vec<Version>,
}

impl VersionList {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn bundled() -> Self {
        Self::parse(include_str!("../../../data/versions.toml"))
            .expect("data/versions.toml is invalid")
    }

    fn by_build_id(&self, id: &str) -> Option<&Version> {
        self.versions.iter().find(|v| {
            v.build_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(id))
        })
    }

    fn by_code(&self, code: &str) -> Option<&Version> {
        self.versions.iter().find(|v| v.code == code)
    }
}

/// Nimmt auch den Ordner darüber an, also zum Beispiel `Dump_1.2.1`.
pub fn find_romfs(path: &Path) -> Option<PathBuf> {
    [path.to_owned(), path.join("romfs")]
        .into_iter()
        .find(|p| p.join(DICTIONARIES).is_file())
}

pub fn find_exefs(path: &Path) -> Option<PathBuf> {
    [path.to_owned(), path.join("exefs")]
        .into_iter()
        .find(|p| p.join("main").is_file())
}

pub fn suggest_exefs(romfs: &Path) -> Option<PathBuf> {
    find_exefs(find_romfs(romfs)?.parent()?)
}

pub fn suggest_romfs(exefs: &Path) -> Option<PathBuf> {
    find_romfs(find_exefs(exefs)?.parent()?)
}

pub fn inspect(romfs: &Path, exefs: &Path, versions: &VersionList) -> Result<GameDump, DumpError> {
    let romfs = find_romfs(romfs).ok_or(DumpError::NoRomfs)?;
    let exefs = find_exefs(exefs).ok_or(DumpError::NoExefs)?;
    if read_start::<4>(&romfs.join(DICTIONARIES))? != Some(ZSTD_MAGIC) {
        return Err(DumpError::BadDictionaries);
    }
    let build_id = read_build_id(&exefs.join("main"))?;
    let (code, romfs_id) = read_region_mask(&romfs)?;

    let known = versions.by_build_id(&build_id);
    if let Some(romfs_id) = &romfs_id
        && *romfs_id != build_id
    {
        let name = |id: &str| match versions.by_build_id(id) {
            Some(v) => v.name.clone(),
            None => format!("Build ID {}", &id[..16]),
        };
        return Err(DumpError::Mismatch {
            romfs: code
                .as_deref()
                .map(|c| version_name(c, versions))
                .unwrap_or_else(|| name(romfs_id)),
            exefs: name(&build_id),
        });
    }
    let listed = known.or_else(|| versions.by_code(code.as_deref()?));
    Ok(GameDump {
        version: match (listed, &code) {
            (Some(v), _) => v.name.clone(),
            (None, Some(code)) => version_name(code, versions),
            (None, None) => "unknown".to_owned(),
        },
        known: listed.is_some(),
        romfs,
        exefs,
        build_id,
    })
}

fn version_name(code: &str, versions: &VersionList) -> String {
    if let Some(v) = versions.by_code(code) {
        return v.name.clone();
    }
    if code.len() == 3 {
        let digits: Vec<String> = code.chars().map(String::from).collect();
        return digits.join(".");
    }
    code.to_owned()
}

fn read_build_id(main: &Path) -> Result<String, DumpError> {
    let header = read_start::<0x54>(main)?.ok_or(DumpError::NotNso)?;
    if &header[..4] != b"NSO0" {
        return Err(DumpError::NotNso);
    }
    Ok(header[0x40..].iter().map(|b| format!("{b:02X}")).collect())
}

fn read_region_mask(romfs: &Path) -> Result<(Option<String>, Option<String>), DumpError> {
    let path = romfs.join("System/RegionLangMask.txt");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((None, None)),
        Err(source) => return Err(DumpError::Io { path, source }),
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines().skip(2).map(str::trim);
    let code = lines
        .next()
        .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_digit()));
    let id = lines
        .next()
        .filter(|l| l.len() == 40 && l.chars().all(|c| c.is_ascii_hexdigit()));
    Ok((code.map(str::to_owned), id.map(str::to_ascii_uppercase)))
}

fn read_start<const N: usize>(path: &Path) -> Result<Option<[u8; N]>, DumpError> {
    let mut buffer = [0; N];
    let result = File::open(path).and_then(|mut f| f.read_exact(&mut buffer));
    match result {
        Ok(()) => Ok(Some(buffer)),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(source) => Err(DumpError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}
