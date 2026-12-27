pub mod crash;
pub mod expression;
pub mod ftp;
pub mod gdb;
pub mod log;
pub mod mods;

use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emulator {
    Ryujinx,
    Eden,
}

impl Emulator {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ryujinx => "Ryujinx",
            Self::Eden => "Eden",
        }
    }

    /// Startet das Spiel direkt, ohne Spieldatei nur das Fenster des Emulators.
    pub fn start(self, program: &Path, game: Option<&Path>) -> io::Result<()> {
        let mut command = Command::new(program);
        if let Some(game) = game {
            if self == Self::Eden {
                command.arg("-g");
            }
            command.arg(game);
        }
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
        }
        command.spawn().map(drop)
    }

    fn log_folders(self, program: Option<&Path>) -> Vec<PathBuf> {
        let next_to = program.and_then(Path::parent);
        let appdata = env::var_os("APPDATA").map(PathBuf::from);
        let folders = match self {
            Self::Ryujinx => [
                next_to.map(|p| p.join("Logs")),
                next_to.map(|p| p.join("portable/Logs")),
                appdata.map(|p| p.join("Ryujinx/Logs")),
            ],
            Self::Eden => [
                next_to.map(|p| p.join("user/log")),
                appdata.map(|p| p.join("eden/log")),
                None,
            ],
        };
        folders.into_iter().flatten().collect()
    }

    pub fn newest_log(self, program: Option<&Path>) -> Option<PathBuf> {
        let folders = self.log_folders(program).into_iter();
        folders
            .filter_map(|f| std::fs::read_dir(f).ok())
            .flat_map(|entries| entries.flatten())
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_lowercase();
                name.ends_with(".log") || name == "eden_log.txt"
            })
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| e.path())
    }
}
