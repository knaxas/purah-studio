use std::path::{Path, PathBuf};

use eframe::egui::{Grid, TextEdit, Ui};
use gamedump::{GameDump, find_exefs, find_romfs, inspect, suggest_exefs, suggest_romfs};
use project::Game;

use crate::{
    jobs::Job,
    shared::{BAD, GOOD, Shared, WARNING},
};

type Check = Result<GameDump, String>;

/// Hier sucht man RomFS und ExeFS aus und sieht gleich, ob sie passen. Für Assistent und Einstellungen
#[derive(Default)]
pub struct FolderPicker {
    pub romfs: String,
    pub exefs: String,
    checked: (String, String),
    job: Option<Job<Check>>,
    result: Option<Check>,
}

impl FolderPicker {
    pub fn new(romfs: &str, exefs: &str) -> Self {
        Self {
            romfs: romfs.to_owned(),
            exefs: exefs.to_owned(),
            ..Default::default()
        }
    }

    pub fn game(&self) -> Option<Game> {
        if self.checked != (self.romfs.clone(), self.exefs.clone()) {
            return None;
        }
        let dump = self.result.as_ref()?.as_ref().ok()?;
        Some(Game {
            version: dump.version.clone(),
            build_id: dump.build_id.clone(),
            romfs: dump.romfs.clone(),
            exefs: dump.exefs.clone(),
        })
    }

    pub fn ui(&mut self, ui: &mut Ui, shared: &Shared) {
        Grid::new("folders").num_columns(3).show(ui, |ui| {
            if row(ui, "RomFS folder", &mut self.romfs, find_romfs) && self.exefs.is_empty() {
                fill(&mut self.exefs, suggest_exefs(Path::new(&self.romfs)));
            }
            if row(ui, "ExeFS folder", &mut self.exefs, find_exefs) && self.romfs.is_empty() {
                fill(&mut self.romfs, suggest_romfs(Path::new(&self.exefs)));
            }
        });
        self.check(ui, shared);

        ui.add_space(8.0);
        match &self.result {
            _ if self.job.is_some() => _ = ui.label("Checking folders …"),
            None => _ = ui.weak("Choose both folders, then the version is detected."),
            Some(Err(e)) => _ = ui.colored_label(BAD, e),
            Some(Ok(dump)) => {
                ui.colored_label(GOOD, format!("Detected: version {}", dump.version));
                if !dump.known {
                    ui.colored_label(
                        WARNING,
                        "This version is not in the list yet and is untested. You can continue anyway.",
                    );
                }
                ui.weak(format!("Build ID {}", dump.build_id));
            }
        }
    }

    fn check(&mut self, ui: &Ui, shared: &Shared) {
        let current = (self.romfs.clone(), self.exefs.clone());
        if current != self.checked {
            self.checked = current;
            self.result = None;
            self.job = None;
            if !self.romfs.is_empty() && !self.exefs.is_empty() {
                let (romfs, exefs) = (PathBuf::from(&self.romfs), PathBuf::from(&self.exefs));
                let versions = shared.versions.clone();
                self.job = Some(Job::start(ui.ctx(), move |_| {
                    inspect(&romfs, &exefs, &versions).map_err(|e| e.to_string())
                }));
            }
        }
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            self.result = Some(result.unwrap_or(Err("The check crashed".into())));
        }
    }
}

fn fill(text: &mut String, path: Option<PathBuf>) {
    if let Some(path) = path {
        *text = path.display().to_string();
    }
}

fn row(
    ui: &mut Ui,
    label: &str,
    text: &mut String,
    find: impl Fn(&Path) -> Option<PathBuf>,
) -> bool {
    let name = ui.label(label);
    let edit = ui
        .add_sized([520.0, 22.0], TextEdit::singleline(text))
        .labelled_by(name.id);
    let mut done = edit.lost_focus();
    if ui.button("Choose …").clicked()
        && let Some(path) = rfd::FileDialog::new().set_title(label).pick_folder()
    {
        *text = path.display().to_string();
        done = true;
    }
    if done {
        // „als pfad kopieren“ im explorer setzt anführungszeichen drum
        *text = text.trim().trim_matches('"').to_owned();
        fill(text, find(Path::new(text.as_str())));
    }
    ui.end_row();
    done
}
