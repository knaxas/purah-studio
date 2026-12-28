use std::path::{Path, PathBuf};

use eframe::egui::{Color32, RichText, Ui};
use gamedump::VersionList;
use project::Settings;
use toolchain::{Folders, ToolList};

pub const GOOD: Color32 = Color32::from_rgb(0x6c, 0xc6, 0x8a);
pub const WARNING: Color32 = Color32::from_rgb(0xe5, 0xc0, 0x4b);
pub const BAD: Color32 = Color32::from_rgb(0xf0, 0x7a, 0x6a);

pub struct Shared {
    pub config: PathBuf,
    pub folders: Folders,
    pub settings: Settings,
    pub versions: VersionList,
    pub tools: ToolList,
    pub notices: Vec<String>,
}

impl Shared {
    pub fn load(config: PathBuf, data: PathBuf) -> Self {
        let (settings, notice) = Settings::load(&config);
        let mut notices: Vec<String> = notice.into_iter().collect();
        if let Err(e) = project::unpack_template(&data.join("template")) {
            notices.push(format!("The mod template could not be unpacked: {e}"));
        }
        let own = |name: &str| std::fs::read_to_string(config.join(name)).ok();
        let versions = own("versions.toml").map(|t| VersionList::parse(&t));
        let tools = own("tools.toml").map(|t| ToolList::parse(&t));
        let mut broken = |name: &str, e: String| {
            notices.push(format!(
                "Your {name} is invalid, the bundled list is used instead: {e}"
            ));
        };
        Self {
            versions: match versions {
                Some(Ok(list)) => list,
                Some(Err(e)) => {
                    broken("versions.toml", e.to_string());
                    VersionList::bundled()
                }
                None => VersionList::bundled(),
            },
            tools: match tools {
                Some(Ok(list)) => list,
                Some(Err(e)) => {
                    broken("tools.toml", e.to_string());
                    ToolList::bundled()
                }
                None => ToolList::bundled(),
            },
            notices,
            settings,
            folders: Folders { data },
            config,
        }
    }

    pub fn save(&mut self) {
        if let Err(e) = self.settings.save(&self.config) {
            let text = format!("The settings could not be saved: {e}");
            if !self.notices.contains(&text) {
                self.notices.push(text);
            }
        }
    }

    pub fn targets(&self, root: &Path) -> Option<&Vec<String>> {
        let targets = self.settings.targets.get(&root.display().to_string());
        targets.filter(|t| !t.is_empty())
    }

    pub fn set_targets(&mut self, root: &Path, targets: Vec<String>) {
        let key = root.display().to_string();
        self.settings.targets.insert(key, targets);
        self.save();
    }

    fn sample(&self) -> Option<PathBuf> {
        self.settings.games.iter().find_map(|g| {
            let path = g.romfs.parent()?.parent()?.join("sample");
            path.join("build.ps1").is_file().then_some(path)
        })
    }

    /// Die Mod-Vorlage aus den Einstellungen, sonst ein `sample`-Ordner neben den Dumps
    pub fn template(&self) -> Option<PathBuf> {
        if let Some(path) = &self.settings.template {
            return Some(path.clone());
        }
        // ein alter ordner würde mods machen, mit denen der easy mode nix anfangen kann
        let new = |p: &PathBuf| p.join("code/source/program/world.hpp").is_file();
        self.sample().filter(new).or_else(|| {
            let path = self.folders.data.join("template");
            path.join("build.ps1").is_file().then_some(path)
        })
    }

    /// Ordner mit Schrift und Shadern für OnDraw, wie eine romfs aufgebaut
    pub fn text_files(&self) -> Option<PathBuf> {
        let kept = self.folders.data.join("text");
        let others = [self.template(), self.sample()].into_iter().flatten();
        let mut all = std::iter::once(kept).chain(others.map(|t| t.join("romfs")));
        all.find(|p| project::has_text_files(p))
    }

    /// Legt die Dateien in einen Mod, der sie noch nicht hat. `false`, wenn es keine gibt.
    pub fn add_text_files(&self, romfs: &Path) -> Result<bool, String> {
        if project::has_text_files(romfs) {
            return Ok(true);
        }
        let Some(from) = self.text_files() else {
            return Ok(false);
        };
        let copied = project::copy_text_files(&from, romfs);
        copied.map_err(|e| format!("The files for text on the screen could not be copied: {e}"))?;
        Ok(true)
    }
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).size(22.0).strong());
    ui.add_space(6.0);
}
