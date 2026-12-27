use std::path::PathBuf;

use eframe::egui::{Frame, ScrollArea, TextEdit, Ui};
use project::Program;

use crate::{
    folders::FolderPicker,
    shared::{BAD, GOOD, Shared, WARNING, title},
};

#[derive(Default)]
pub struct SettingsPage {
    adding: Option<FolderPicker>,
}

impl SettingsPage {
    pub fn add_game(&mut self) {
        self.adding = Some(FolderPicker::default());
    }

    pub fn ui(&mut self, ui: &mut Ui, shared: &mut Shared) {
        ScrollArea::vertical().show(ui, |ui| {
            title(ui, "Game versions");
            self.games(ui, shared);
            title(ui, "Mod template");
            template(ui, shared);
            title(ui, "Text on the screen");
            text_files(ui, shared);
            title(ui, "Your own programs");
            Self::programs(ui, shared);
        });
    }

    fn games(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let mut remove = None;
        let mut activate = None;
        for (i, game) in shared.settings.games.iter().enumerate() {
            Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let active = i == shared.settings.active_game;
                    if ui
                        .radio(active, format!("Version {}", game.version))
                        .clicked()
                    {
                        activate = Some(i);
                    }
                    if ui
                        .button("Remove from list")
                        .on_hover_text("The folders themselves are not touched.")
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
                ui.weak(format!("RomFS: {}", game.romfs.display()));
                ui.weak(format!("ExeFS: {}", game.exefs.display()));
                if !game.is_available() {
                    ui.colored_label(BAD, "The folders are gone. Choose them again below.");
                }
            });
        }
        if let Some(i) = activate {
            shared.settings.active_game = i;
            shared.save();
        }
        if let Some(i) = remove {
            shared.settings.remove_game(i);
            shared.save();
        }

        let Some(picker) = &mut self.adding else {
            if ui.button("Add game version or search again").clicked() {
                self.add_game();
            }
            return;
        };
        picker.ui(ui, shared);
        let game = picker.game();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(game.is_some(), |ui| {
                if ui.button("Apply").clicked()
                    && let Some(game) = game
                {
                    shared.settings.add_game(game);
                    shared.save();
                    self.adding = None;
                }
            });
            if ui.button("Cancel").clicked() {
                self.adding = None;
            }
        });
    }

    fn programs(ui: &mut Ui, shared: &mut Shared) {
        ui.label("For example Switch Toolbox. You start them from the “Tools” menu.");
        let mut changed = false;
        let mut remove = None;
        for (i, program) in shared.settings.programs.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                changed |= ui
                    .add(TextEdit::singleline(&mut program.name).desired_width(180.0))
                    .lost_focus();
                ui.label("File extensions:");
                let mut text = program.extensions.join(" ");
                let edit = ui.add(
                    TextEdit::singleline(&mut text)
                        .desired_width(160.0)
                        .hint_text("bfres bntx"),
                );
                if edit.changed() {
                    // leerzeichen am ende stehen lassen, sonst kann man kein zweites wort tippen
                    program.extensions = text.split(' ').map(str::to_owned).collect();
                }
                if edit.lost_focus() {
                    program.extensions = text
                        .split_whitespace()
                        .map(|e| e.trim_start_matches(['*', '.']).to_lowercase())
                        .collect();
                    changed = true;
                }
                if ui.button("Remove").clicked() {
                    remove = Some(i);
                }
            });
            ui.weak(program.path.display().to_string());
        }
        if let Some(i) = remove {
            shared.settings.programs.remove(i);
            changed = true;
        }
        if ui.button("Add program …").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Program", &["exe", "bat", "cmd"])
                .pick_file()
        {
            shared.settings.programs.push(Program {
                name: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                path,
                extensions: Vec::new(),
            });
            changed = true;
        }
        if changed {
            shared.save();
        }
    }
}

fn template(ui: &mut Ui, shared: &mut Shared) {
    ui.label(
        "A mod skeleton with build.ps1. The editor uses it to test devkitPro with a real build.",
    );
    let shown = match (&shared.settings.template, shared.template()) {
        (Some(path), _) => path.display().to_string(),
        (None, Some(path)) if path.starts_with(&shared.folders.data) => "built in".to_owned(),
        (None, Some(path)) => format!("{} (found automatically)", path.display()),
        (None, None) => "none".to_owned(),
    };
    ui.weak(shown);
    ui.horizontal(|ui| {
        let mut choose = |path: Option<PathBuf>| {
            shared.settings.template = path;
            shared.save();
        };
        if ui.button("Choose template …").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            choose(Some(path));
        }
        if ui.button("Search automatically").clicked() {
            choose(None);
        }
    });
}

fn text_files(ui: &mut Ui, shared: &mut Shared) {
    if shared.text_files().is_some() {
        ui.colored_label(GOOD, "Ready. New mods get the font by themselves.");
    } else {
        ui.colored_label(
            WARNING,
            "Off. Mods build and run, but OnDraw and Easy mode functions that show text stay invisible.",
        );
    }
    ui.label(
        "Text in your mod needs a font and shaders that are not part of the normal game, and we may not include them. The totk-lotuskit project has them in its romfs folder. Download it and choose the folder here.",
    );
    ui.horizontal(|ui| {
        ui.hyperlink_to(
            "totk-lotuskit",
            "https://github.com/aquacluck/totk-lotuskit",
        );
        if ui.button("Choose folder …").clicked()
            && let Some(folder) = rfd::FileDialog::new().pick_folder()
        {
            let result = match project::find_text_files(&folder) {
                Some(from) => project::copy_text_files(&from, &shared.folders.data.join("text"))
                    .map_err(|e| format!("The files could not be copied: {e}")),
                None => Err(format!(
                    "{} has no Lib/sead folder with all six files.",
                    folder.display()
                )),
            };
            if let Err(e) = result {
                shared.notices.push(e);
            }
        }
    });
}
