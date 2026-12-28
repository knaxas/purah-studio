use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, CentralPanel, Context, Id, Key, MenuBar, Modal, Modifiers, Panel, Ui, ViewportCommand,
};
use project::{GamePath, SetupStep};

use crate::{
    docs::{Action, Docs},
    document::Source,
    panels::Command as Order,
    settings_page::SettingsPage,
    shared::{BAD, GOOD, Shared, WARNING, title},
    tools_page::ToolsPage,
    wizard::Wizard,
    workbench::{After, Tab, Workbench, pressed},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Start,
    Work,
    Tools,
    Settings,
    Docs,
}

pub struct App {
    shared: Shared,
    page: Page,
    wizard: Wizard,
    tools: ToolsPage,
    settings: SettingsPage,
    docs: Docs,
    bench: Workbench,
    closing: bool,
    may_close: bool,
    show_about: bool,
}

impl App {
    pub fn new(ctx: &Context, config: PathBuf, data: PathBuf, file: Option<&Path>) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        ctx.all_styles_mut(|s| s.visuals.weak_text_color = Some(egui::Color32::from_gray(150)));
        let mut shared = Shared::load(config, data);
        let bench = Workbench::new(ctx, &mut shared);
        let mut app = Self {
            page: if bench.active.is_some() {
                Page::Work
            } else {
                Page::Start
            },
            wizard: Wizard::new(&shared),
            shared,
            tools: ToolsPage::default(),
            settings: SettingsPage::default(),
            docs: Docs::default(),
            bench,
            closing: false,
            may_close: false,
            show_about: false,
        };
        if let Some(file) = file {
            app.open(ctx, file);
        }
        app
    }

    /// Mod-Ordner oder einzelne Datei
    pub fn open(&mut self, ctx: &Context, path: &Path) {
        self.bench.open_path(ctx, &mut self.shared, path);
        self.page = Page::Work;
    }

    pub fn open_game(&mut self, ctx: &Context, path: &str) {
        let source = Source::Game(GamePath(path.to_owned()));
        self.bench.open(ctx, source, None);
        self.page = Page::Work;
    }

    pub fn open_map(&mut self, ctx: &Context, path: &str) {
        self.bench.show_map(ctx, path);
        self.page = Page::Work;
    }

    /// Dauer von Index und Suche plus Trefferzahl, für die Tests
    pub fn measure_search(&mut self, ctx: &Context, query: &str) -> (Duration, Duration, usize) {
        let start = Instant::now();
        while let Some(workspace) = self.bench.workspace.clone()
            && !self.bench.game.is_indexed()
        {
            self.bench.game.update_index(ctx, &workspace);
            std::thread::sleep(Duration::from_millis(1));
        }
        let indexed = start.elapsed();
        let found = self.bench.game.search(query).len();
        (indexed, self.bench.game.search_time, found)
    }

    pub fn follow_log(&mut self, path: &Path) {
        self.bench.testing.start_log(path);
        self.bench.show(Tab::Testing);
        self.page = Page::Work;
    }

    pub fn is_busy(&self) -> bool {
        self.bench.is_busy()
    }

    /// Bild oder Ton auf die passende offene Datei gezogen
    pub fn drop_file(&mut self, ctx: &Context, path: &Path) -> bool {
        self.page == Page::Work && self.bench.drop_file(ctx, path)
    }

    fn choose_file(&mut self, ctx: &Context) {
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            self.open(ctx, &path);
        }
    }

    fn choose_project(&mut self) {
        if let Some(path) = rfd::FileDialog::new().pick_folder()
            && self.bench.open_project(&mut self.shared, &path)
        {
            self.page = Page::Work;
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.tools.update(&ctx, &mut self.shared);
        self.bench.update_game(&mut self.shared);
        self.bench.update(&ctx, &mut self.shared);
        self.watch_close(&ctx);
        if std::mem::take(&mut self.bench.needs_tools) {
            self.page = Page::Tools;
        }
        let ready = self.shared.settings.setup == SetupStep::Done;
        // mit offenem dokument auch ohne einrichtung normal arbeiten lassen
        let in_wizard = !ready && self.page == Page::Start;

        if pressed(ui, Modifiers::CTRL, Key::O) {
            self.choose_file(&ctx);
        }
        if pressed(ui, Modifiers::NONE, Key::F1) {
            self.page = Page::Docs;
        }
        // in der doku steht überall "press F5", also soll das auch dort gehen
        if self.page == Page::Docs
            && self.bench.project.is_some()
            && pressed(ui, Modifiers::NONE, Key::F5)
        {
            self.page = Page::Work;
            self.bench.build(&ctx, &mut self.shared, true, false);
        }
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if !self.drop_file(&ctx, file.path()) {
                self.open(&ctx, file.path());
            }
        }
        Panel::top("menu").show(ui, |ui| self.menu(ui));
        self.notices(ui);
        if self.page == Page::Work {
            Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
            CentralPanel::no_frame().show(ui, |ui| self.bench.ui(ui, &mut self.shared));
        } else if self.page == Page::Docs {
            let action = CentralPanel::no_frame()
                .frame(egui::Frame::new().fill(ui.visuals().panel_fill))
                .show(ui, |ui| self.docs.ui(ui, self.bench.workspace.as_ref()))
                .inner;
            if let Some(action) = action {
                self.follow(&ctx, action);
            }
        } else {
            CentralPanel::default().show(ui, |ui| match self.page {
                _ if in_wizard => self.wizard.ui(ui, &mut self.shared, &mut self.tools),
                Page::Tools => self.tools.ui(ui, &mut self.shared),
                Page::Settings => self.settings.ui(ui, &mut self.shared),
                Page::Start | Page::Work | Page::Docs => self.start_page(ui),
            });
        }
        if self.bench.dialogs(&ctx, &mut self.shared) {
            self.page = Page::Work;
        }
        self.unsaved_dialog(&ctx);
        self.about(&ctx);
    }

    /// Knopf aus der Doku
    fn follow(&mut self, ctx: &Context, action: Action) {
        let result = match action {
            Action::Tools => {
                self.page = Page::Tools;
                return;
            }
            Action::Settings => {
                self.page = Page::Settings;
                return;
            }
            Action::Easy => {
                self.bench.show(Tab::Easy);
                Ok(())
            }
            Action::Testing => {
                self.bench.show(Tab::Testing);
                Ok(())
            }
            Action::Symbols => {
                self.bench.show(Tab::Symbols);
                Ok(())
            }
            Action::Files(query) => {
                self.bench.game.look_for(&query);
                self.bench.show(Tab::Game);
                Ok(())
            }
            Action::Code(version, offset) => {
                self.bench.commands.push(Order::Code(version, offset));
                Ok(())
            }
            Action::Hook(version, offset) => self
                .bench
                .code_root()
                .map(|_| self.bench.commands.push(Order::NewHook(version, offset))),
            Action::Main => self.bench.open_main(ctx),
            Action::Insert(place, code) => self.bench.insert_example(ctx, place, &code),
        };
        match result {
            Ok(()) => self.page = Page::Work,
            Err(e) => {
                if !self.shared.notices.contains(&e) {
                    self.shared.notices.push(e);
                }
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New mod …").clicked() {
                    self.bench.new_mod(&self.shared);
                }
                if ui.button("Open mod …").clicked() {
                    self.choose_project();
                }
                ui.menu_button("Recently opened", |ui| self.recent(ui));
                ui.separator();
                if ui.button("Open file …   Ctrl+O").clicked() {
                    self.choose_file(&ctx);
                }
                ui.add_enabled_ui(self.bench.document().is_some(), |ui| {
                    if ui.button("Save   Ctrl+S").clicked()
                        && let Some(id) = self.bench.active
                    {
                        self.bench.save(&ctx, id);
                    }
                    if ui.button("Save all   Ctrl+Shift+S").clicked() {
                        self.bench.save_all(&ctx, None);
                    }
                });
                ui.separator();
                if ui.button("Settings").clicked() {
                    self.page = Page::Settings;
                }
                if ui.button("Quit").clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            });
            ui.menu_button("Mod", |ui| self.mod_menu(ui));
            ui.menu_button("Code", |ui| {
                ui.add_enabled_ui(self.bench.document().is_some(), |ui| {
                    if ui.button("Go to definition   F12").clicked() {
                        self.bench.go_to_definition(&self.shared);
                    }
                    if ui.button("Find references   Shift+F12").clicked() {
                        self.bench.find_references();
                    }
                    if ui.button("Rename   F2").clicked() {
                        self.bench.rename_symbol();
                    }
                    if ui.button("Fix the problem here   Ctrl+.").clicked() {
                        self.bench.find_fixes();
                    }
                    if ui.button("Format   Alt+Shift+F").clicked() {
                        self.bench.format_code();
                    }
                });
            });
            ui.menu_button("View", |ui| {
                let tabs = [
                    ("Mod folder   Ctrl+Shift+E", Tab::Project),
                    ("Easy mode", Tab::Easy),
                    ("Workshop", Tab::Workshop),
                    ("Map", Tab::Map),
                    ("3D map", Tab::World),
                    ("Game files", Tab::Game),
                    ("Search   Ctrl+Shift+F", Tab::Search),
                    ("Output", Tab::Output),
                    ("Symbols   Ctrl+T", Tab::Symbols),
                    ("Testing", Tab::Testing),
                ];
                for (name, tab) in tabs {
                    if ui.button(name).clicked() {
                        self.bench.show(tab);
                        self.page = Page::Work;
                    }
                }
            });
            ui.menu_button("Tools", |ui| {
                if ui.button("Install and check").clicked() {
                    self.page = Page::Tools;
                }
                if !self.shared.settings.programs.is_empty() {
                    ui.separator();
                }
                for program in &self.shared.settings.programs {
                    if ui.button(&program.name).clicked()
                        && let Err(e) = Command::new(&program.path).spawn()
                    {
                        let text = format!("{} does not start: {e}", program.name);
                        self.shared.notices.push(text);
                    }
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Documentation   F1").clicked() {
                    self.page = Page::Docs;
                }
                if ui.button("About Purah Studio").clicked() {
                    self.show_about = true;
                }
            });
            ui.separator();
            let start = if self.shared.settings.setup == SetupStep::Done {
                "Start"
            } else {
                "Setup"
            };
            ui.selectable_value(&mut self.page, Page::Start, start);
            ui.selectable_value(&mut self.page, Page::Work, "Workspace");
            ui.selectable_value(&mut self.page, Page::Docs, "Documentation");
        });
    }

    fn notices(&mut self, ui: &mut Ui) {
        if self.shared.notices.is_empty() {
            return;
        }
        Panel::top("notices").show(ui, |ui| {
            let mut remove = None;
            for (i, notice) in self.shared.notices.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("OK").clicked() {
                        remove = Some(i);
                    }
                    ui.colored_label(WARNING, notice);
                });
            }
            if let Some(i) = remove {
                self.shared.notices.remove(i);
            }
        });
    }

    fn status_bar(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(project) = &self.bench.project {
                ui.label(&project.name);
                ui.separator();
            }
            if let Some(document) = self.bench.document() {
                ui.label(document.status());
                ui.separator();
                let status = &self.bench.status;
                if document.is_modified() {
                    ui.label("Not saved");
                    if !status.is_empty() && !status.ends_with(" saved") {
                        ui.separator();
                        ui.label(status);
                    }
                } else {
                    ui.label(status);
                }
            }
        });
    }

    fn recent(&mut self, ui: &mut Ui) {
        let recent = self.shared.settings.recent.clone();
        if recent.is_empty() {
            ui.weak("Nothing yet");
        }
        for path in recent {
            if ui.button(path.display().to_string()).clicked()
                && self.bench.open_project(&mut self.shared, &path)
            {
                self.page = Page::Work;
            }
        }
    }

    fn mod_menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let root = self.bench.project.as_ref().map(|p| p.root.clone());
        ui.add_enabled_ui(root.is_some() && self.bench.output.job.is_none(), |ui| {
            for (name, deploy, clean) in [
                ("Build and copy   F5", true, false),
                ("Build only   Ctrl+Shift+B", false, false),
                ("Rebuild everything", false, true),
            ] {
                if ui.button(name).clicked() {
                    self.page = Page::Work;
                    self.bench.build(&ctx, &mut self.shared, deploy, clean);
                }
            }
        });
        ui.add_enabled_ui(root.is_some(), |ui| {
            if ui.button("Create hook …").clicked() {
                self.bench.start_hook(&self.shared);
            }
            let romfs = self.bench.project.as_ref().filter(|p| p.has_code());
            let romfs = romfs.map(|p| p.romfs());
            if let Some(romfs) = romfs.filter(|r| !project::has_text_files(r))
                && ui.button("Add font for text on the screen").clicked()
            {
                match self.shared.add_text_files(&romfs) {
                    Ok(true) => {}
                    Ok(false) => self.page = Page::Settings,
                    Err(e) => self.shared.notices.push(e),
                }
            }
            for (name, cheats) in [("Patches …", false), ("Cheats …", true)] {
                let hint = "Small changes to the game's code, no compiler needed";
                if ui.button(name).on_hover_text(hint).clicked() {
                    self.page = Page::Work;
                    self.bench.open_patches(&ctx, &mut self.shared, cheats);
                }
            }
            ui.menu_button("Export as ZIP", |ui| {
                for (name, format) in [
                    ("For the console …", build::Format::Atmosphere),
                    ("For emulators …", build::Format::Emulator),
                    ("For TKMM …", build::Format::Tkmm),
                ] {
                    if ui.button(name).clicked() {
                        self.export_zip(format);
                    }
                }
            });
        });
        ui.separator();
        ui.label("F5 copies to");
        let settings = &mut self.shared.settings;
        let changed = ui
            .checkbox(&mut settings.deploy_ryujinx, "Ryujinx")
            .changed()
            | ui.checkbox(&mut settings.deploy_eden, "Eden").changed();
        if changed {
            self.shared.save();
        }
        let Some(root) = root else { return };
        ui.separator();
        ui.label("The mod is for version");
        let mut targets = self.shared.targets(&root).cloned().unwrap_or_default();
        let names: Vec<String> = self
            .shared
            .versions
            .versions
            .iter()
            .map(|v| v.name.clone())
            .collect();
        for name in names {
            let mut on = targets.contains(&name);
            if ui.checkbox(&mut on, &name).changed() {
                targets.retain(|t| *t != name);
                if on {
                    targets.push(name);
                    targets.sort();
                }
                self.shared.set_targets(&root, targets.clone());
            }
        }
    }

    fn export_zip(&mut self, format: build::Format) {
        let Some(project) = &self.bench.project else {
            return;
        };
        let name = format!("{}.zip", project.name);
        if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
            match build::export_zip(project, format, &path) {
                Ok(()) => self.bench.status = format!("{} written", path.display()),
                Err(e) => self.shared.notices.push(e.to_string()),
            }
        }
    }

    fn start_page(&mut self, ui: &mut Ui) {
        title(ui, "Purah Studio");
        match self.shared.settings.game() {
            Some(game) if game.is_available() => {
                ui.colored_label(GOOD, format!("Tears of the Kingdom {}", game.version));
            }
            Some(game) => {
                ui.colored_label(
                    BAD,
                    format!(
                        "The game folders of version {} are gone: {}",
                        game.version,
                        game.romfs.display()
                    ),
                );
                if ui.button("Search again").clicked() {
                    self.settings.add_game();
                    self.page = Page::Settings;
                }
            }
            None => {
                ui.colored_label(WARNING, "No game version set up yet.");
                if ui.button("Add game version").clicked() {
                    self.settings.add_game();
                    self.page = Page::Settings;
                }
            }
        }
        ui.add_space(12.0);
        ui.label("First time here? The documentation explains everything from zero.");
        if ui.button("Show me how it works").clicked() {
            self.page = Page::Docs;
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("New mod").clicked() {
                self.bench.new_mod(&self.shared);
            }
            if ui.button("Open mod").clicked() {
                self.choose_project();
            }
            let easy = ui.button("Easy mode");
            if easy
                .on_hover_text("Ready-made functions, no C++ needed")
                .clicked()
            {
                self.bench.show(Tab::Easy);
                self.page = Page::Work;
            }
            if ui.button("Browse game files").clicked() {
                self.bench.show(Tab::Game);
                self.page = Page::Work;
            }
        });
        if !self.shared.settings.recent.is_empty() {
            ui.add_space(12.0);
            ui.strong("Recently opened");
            self.recent(ui);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("Check tools").clicked() {
                self.page = Page::Tools;
            }
            if ui.button("Settings").clicked() {
                self.page = Page::Settings;
            }
        });
    }

    fn watch_close(&mut self, ctx: &Context) {
        if self.may_close || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let working = self.tools.is_installing() || self.bench.knowledge.is_analysing();
        if self.bench.is_modified() || self.bench.is_saving() || working {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.closing = true;
        } else {
            self.bench.finish();
        }
    }

    fn unsaved_dialog(&mut self, ctx: &Context) {
        if std::mem::take(&mut self.bench.quit_now) {
            self.quit(ctx);
        }
        if !self.closing {
            return;
        }
        let modified = self.bench.is_modified();
        let (mut save, mut discard, mut cancel) = (false, false, false);
        Modal::new(Id::unique("unsaved")).show(ctx, |ui| {
            if self.tools.is_installing() {
                ui.label("An installation is still running. Quitting will cancel it.");
            }
            if self.bench.knowledge.is_analysing() {
                ui.label("The game code analysis is still running. Quitting will cancel it, finished parts are kept.");
            }
            if modified {
                ui.label("These files have unsaved changes:");
                for document in self.bench.documents.values().filter(|d| d.is_modified()) {
                    ui.label(document.source.name());
                }
                if self.bench.map.is_modified() {
                    ui.label("Map");
                }
            }
            ui.horizontal(|ui| {
                if modified {
                    save = ui.button("Save all").clicked();
                }
                let text = if modified { "Discard" } else { "Quit" };
                discard = ui.button(text).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            self.closing = false;
            self.bench.save_all(ctx, Some(After::Quit));
        } else if cancel {
            self.closing = false;
        } else if discard {
            self.quit(ctx);
        }
    }

    fn quit(&mut self, ctx: &Context) {
        self.may_close = true;
        self.bench.finish();
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn about(&mut self, ctx: &Context) {
        if !self.show_about {
            return;
        }
        Modal::new(Id::unique("about")).show(ctx, |ui| {
            title(ui, "Purah Studio");
            ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));
            ui.label("Mod editor for The Legend of Zelda: Tears of the Kingdom.");
            ui.label("An unofficial fan project, not affiliated with Nintendo.");
            ui.add_space(8.0);
            if ui.button("Close").clicked() {
                self.show_about = false;
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
