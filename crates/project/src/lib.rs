pub mod actor;
pub mod cave;
pub mod check;
pub mod combine;
pub mod connect;
pub mod create;
pub mod easy;
pub mod info;
pub mod map;
mod mods;
pub mod shell;
mod template;
pub mod terrain;
mod workspace;

pub use mods::{Mod, ModKind, copy_template, create_mod};
pub use template::{TEXT_FILES, copy_text_files, find_text_files, has_text_files, unpack_template};
pub use workspace::{Entry, GamePath, Workspace, index, is_archive, size_key};

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Game {
    pub version: String,
    pub build_id: String,
    pub romfs: PathBuf,
    pub exefs: PathBuf,
}

impl Game {
    pub fn is_available(&self) -> bool {
        self.romfs.join("Pack/ZsDic.pack.zs").is_file() && self.exefs.join("main").is_file()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Program {
    pub name: String,
    pub path: PathBuf,
    pub extensions: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SetupStep {
    #[default]
    Folders,
    Tools,
    Finish,
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Ftp {
    pub host: String,
    pub port: u16,
    pub user: String,
}

impl Default for Ftp {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 5000,
            user: "anonymous".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub setup: SetupStep,
    pub draft_romfs: String,
    pub draft_exefs: String,
    pub active_game: usize,
    pub template: Option<PathBuf>,
    pub tool_paths: BTreeMap<String, PathBuf>,
    pub tested_tools: BTreeMap<String, String>,
    pub recent: Vec<PathBuf>,
    pub symbols: Option<PathBuf>,
    pub deploy_ryujinx: bool,
    pub deploy_eden: bool,
    pub ftp: Ftp,
    pub test_in_eden: bool,
    /// Spieldatei für den Emulator je Version
    pub game_files: BTreeMap<String, PathBuf>,
    pub gdb_port: u16,
    /// Zielversionen je Mod-Ordner
    pub targets: BTreeMap<String, Vec<String>>,
    #[serde(rename = "game")]
    pub games: Vec<Game>,
    #[serde(rename = "program")]
    pub programs: Vec<Program>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            setup: SetupStep::default(),
            draft_romfs: String::new(),
            draft_exefs: String::new(),
            active_game: 0,
            template: None,
            tool_paths: BTreeMap::new(),
            tested_tools: BTreeMap::new(),
            recent: Vec::new(),
            symbols: None,
            deploy_ryujinx: true,
            deploy_eden: false,
            ftp: Ftp::default(),
            test_in_eden: false,
            game_files: BTreeMap::new(),
            gdb_port: 55555,
            targets: BTreeMap::new(),
            games: Vec::new(),
            programs: Vec::new(),
        }
    }
}

impl Settings {
    pub fn remember(&mut self, project: &Path) {
        self.recent.retain(|p| p != project);
        self.recent.insert(0, project.to_owned());
        self.recent.truncate(10);
    }

    /// Ist die Datei kaputt, leg ich sie zur Seite. Der zweite Wert sagt dann, was los war.
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join("settings.toml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => {
                let message = format!("{} cannot be read: {e}", path.display());
                return (Self::default(), Some(message));
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(settings) => (settings, None),
            Err(e) => {
                let backup = dir.join("settings.defekt.toml");
                let kept = match fs::rename(&path, &backup) {
                    Ok(()) => format!("The old file is now at {}.", backup.display()),
                    Err(e) => format!("It could not be backed up: {e}"),
                };
                let message = format!("The settings are damaged ({}). {kept}", e.message());
                (Self::default(), Some(message))
            }
        }
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fs::create_dir_all(dir)?;
        write_atomic(&dir.join("settings.toml"), text.as_bytes())
    }

    pub fn game(&self) -> Option<&Game> {
        self.games.get(self.active_game)
    }

    pub fn add_game(&mut self, game: Game) {
        let index = match self.games.iter().position(|g| g.build_id == game.build_id) {
            Some(i) => {
                self.games[i] = game;
                i
            }
            None => {
                self.games.push(game);
                self.games.len() - 1
            }
        };
        self.active_game = index;
    }

    pub fn remove_game(&mut self, index: usize) {
        self.games.remove(index);
        if self.active_game > index || self.active_game >= self.games.len() {
            self.active_game = self.active_game.saturating_sub(1);
        }
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    let mut file = fs::File::create(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

pub fn config_dir() -> PathBuf {
    folder("PURAH_STUDIO_CONFIG", "APPDATA")
}

pub fn data_dir() -> PathBuf {
    folder("PURAH_STUDIO_DATA", "LOCALAPPDATA")
}

fn folder(own: &str, system: &str) -> PathBuf {
    if let Some(dir) = env::var_os(own) {
        return dir.into();
    }
    env::var_os(system)
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("purah-studio")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: &str) -> Game {
        Game {
            version: "1.2.1".into(),
            build_id: id.into(),
            romfs: r"C:\Spiele\Dümp 1\romfs".into(),
            exefs: r"C:\Spiele\Dümp 1\ExeFS".into(),
        }
    }

    #[test]
    fn settings_survive_saving() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings {
            setup: SetupStep::Tools,
            template: Some("D:/Vorlage".into()),
            ..Default::default()
        };
        s.add_game(game("A"));
        s.add_game(game("B"));
        s.add_game(game("A"));
        s.tool_paths.insert("ghidra".into(), "C:/ghidra".into());
        s.save(dir.path()).unwrap();
        assert_eq!((s.games.len(), s.active_game), (2, 0));
        assert_eq!(Settings::load(dir.path()), (s, None));
    }

    #[test]
    fn broken_settings_are_kept_as_backup() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.toml"), "setup = [").unwrap();
        let (settings, message) = Settings::load(dir.path());
        assert_eq!(settings, Settings::default());
        assert!(message.is_some());
        let backup = fs::read_to_string(dir.path().join("settings.defekt.toml")).unwrap();
        assert_eq!(backup, "setup = [");
    }

    #[test]
    fn removing_a_game_keeps_the_active_one() {
        let mut s = Settings::default();
        for id in ["A", "B", "C"] {
            s.add_game(game(id));
        }
        s.remove_game(0);
        assert_eq!(s.game().unwrap().build_id, "C");
        s.remove_game(1);
        assert_eq!(s.game().unwrap().build_id, "B");
        s.remove_game(0);
        assert!(s.game().is_none());
    }
}
