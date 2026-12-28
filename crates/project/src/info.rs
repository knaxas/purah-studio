//! Was andere über den Mod wissen wollen: Name, Version, Beschreibung, Bild und Extras zum Aussuchen
use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Mod, write_atomic};

const FILE: &str = "mod.toml";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
}

impl Default for Info {
    fn default() -> Self {
        Self {
            name: String::new(),
            author: String::new(),
            version: "1.0.0".into(),
            description: String::new(),
        }
    }
}

/// Ein Extra liegt in `options/Gruppe/Name` und hat ein eigenes romfs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub group: String,
    pub name: String,
    pub folder: PathBuf,
}

impl Info {
    pub fn load(project: &Mod) -> Result<Self, String> {
        let mut info = match fs::read_to_string(project.root.join(FILE)) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{FILE}: {e}"))?,
            Err(_) => Self::default(),
        };
        if info.name.is_empty() {
            info.name.clone_from(&project.name);
        }
        Ok(info)
    }

    pub fn save(&self, project: &Mod) -> Result<(), String> {
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&project.root.join(FILE), text.as_bytes()).map_err(|e| e.to_string())
    }
}

pub fn picture(project: &Mod) -> Option<PathBuf> {
    ["thumbnail.png", "thumbnail.jpg", "thumbnail.webp"]
        .iter()
        .map(|n| project.root.join(n))
        .find(|p| p.is_file())
}

fn folders(path: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort();
    all
}

pub fn choices(project: &Mod) -> Vec<Choice> {
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let groups = folders(&project.root.join("options"));
    let all = groups.iter().flat_map(|group| {
        folders(group).into_iter().map(|folder| Choice {
            group: name(group),
            name: name(&folder),
            folder,
        })
    });
    all.collect()
}

pub fn add_choice(project: &Mod, group: &str, name: &str) -> Result<PathBuf, String> {
    crate::mods::check_name(group)?;
    crate::mods::check_name(name)?;
    let folder = project.root.join("options").join(group).join(name);
    if folder.exists() {
        return Err("This option already exists.".into());
    }
    fs::create_dir_all(folder.join("romfs")).map_err(|e| e.to_string())?;
    Ok(folder)
}
