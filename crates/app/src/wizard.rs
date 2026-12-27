use eframe::egui::Ui;
use project::SetupStep;

use crate::{
    folders::FolderPicker,
    shared::{GOOD, Shared, title},
    tools_page::ToolsPage,
};

pub struct Wizard {
    picker: FolderPicker,
}

impl Wizard {
    pub fn new(shared: &Shared) -> Self {
        let s = &shared.settings;
        Self {
            picker: FolderPicker::new(&s.draft_romfs, &s.draft_exefs),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, shared: &mut Shared, tools: &mut ToolsPage) {
        let step = shared.settings.setup;
        let number = match step {
            SetupStep::Folders => 1,
            SetupStep::Tools => 2,
            SetupStep::Finish | SetupStep::Done => 3,
        };
        ui.add_space(8.0);
        ui.weak(format!("Setup, step {number} of 3"));
        match step {
            SetupStep::Folders => self.folders(ui, shared),
            SetupStep::Tools => {
                let (mut back, mut next) = (false, false);
                ui.horizontal(|ui| {
                    back = ui.button("Previous").clicked();
                    next = ui.button("Next").clicked();
                    ui.weak("Everything here is optional and can be done later.");
                });
                tools.ui(ui, shared);
                if back {
                    go(shared, SetupStep::Folders);
                } else if next {
                    go(shared, SetupStep::Finish);
                }
            }
            SetupStep::Finish | SetupStep::Done => finish(ui, shared),
        }
    }

    fn folders(&mut self, ui: &mut Ui, shared: &mut Shared) {
        title(ui, "Where are your game files?");
        ui.label("Purah Studio needs your own unpacked copy of Tears of the Kingdom: the RomFS folder with the game data and the ExeFS folder with the program. They tell it which game version you have. The folders are only read.");
        ui.add_space(8.0);
        self.picker.ui(ui, shared);

        let drafts = (&shared.settings.draft_romfs, &shared.settings.draft_exefs);
        let typing = ui.memory(|m| m.focused().is_some());
        if !typing && drafts != (&self.picker.romfs, &self.picker.exefs) {
            shared.settings.draft_romfs = self.picker.romfs.clone();
            shared.settings.draft_exefs = self.picker.exefs.clone();
            shared.save();
        }

        ui.add_space(12.0);
        let game = self.picker.game();
        ui.add_enabled_ui(game.is_some(), |ui| {
            if ui.button("Next").clicked()
                && let Some(game) = game
            {
                shared.settings.draft_romfs = game.romfs.display().to_string();
                shared.settings.draft_exefs = game.exefs.display().to_string();
                shared.settings.add_game(game);
                go(shared, SetupStep::Tools);
            }
        });
    }
}

fn finish(ui: &mut Ui, shared: &mut Shared) {
    title(ui, "Done");
    if let Some(game) = shared.settings.game() {
        ui.colored_label(
            GOOD,
            format!("Tears of the Kingdom {} is set up.", game.version),
        );
    }
    ui.label("You can add more game versions and paths later in the settings.");
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Previous").clicked() {
            go(shared, SetupStep::Tools);
        }
        if ui.button("Let's go").clicked() {
            shared.settings.draft_romfs.clear();
            shared.settings.draft_exefs.clear();
            go(shared, SetupStep::Done);
        }
    });
}

fn go(shared: &mut Shared, step: SetupStep) {
    shared.settings.setup = step;
    shared.save();
}
