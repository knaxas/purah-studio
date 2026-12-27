//! Werkstatt: Assistenten, die mehrere Dateien auf einmal ändern
use std::{path::PathBuf, process::Command as Process, sync::Arc, time::Duration};

use eframe::egui::{CollapsingHeader, ComboBox, Context, ProgressBar, ScrollArea, TextEdit, Ui};
use project::{
    Mod, Workspace,
    actor::{NewActor, pack},
    check::Change,
    combine::find_romfs,
    info::{self, Info},
};
use toolchain::Control;

use crate::{
    forms::Request,
    jobs::Job,
    shared::{BAD, GOOD, Shared},
};

struct Done {
    title: String,
    text: String,
    wrote: bool,
}

pub enum Outcome {
    /// Ergebnis anzeigen, bei `true` haben sich Dateien geändert
    Report(String, String, bool),
    Open(Request),
}

#[derive(Default)]
pub struct Workshop {
    actor: NewActor,
    values: String,
    actors: Option<Arc<Vec<String>>>,
    files: String,
    key: String,
    change: String,
    used: String,
    used_in: String,
    import_version: String,
    info: Option<(PathBuf, Info)>,
    group: String,
    option: String,
    job: Option<(String, Job<Result<Done, String>>)>,
    message: Option<Result<String, String>>,
}

/// Oft gebrauchte Dateien, die man sonst nie findet
const FORMS: [(&str, &str); 3] = [
    ("Recipes", "Cooking/CookingTable.game__cooking__Table.bgyml"),
    ("Quests", "Challenge"),
    ("Places on the map", "Location"),
];

fn field(ui: &mut Ui, name: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let label = ui.label(name);
        ui.add(
            TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
    });
}

fn suggestions(ui: &mut Ui, value: &mut String, actors: Option<&Arc<Vec<String>>>) {
    let Some(actors) = actors else { return };
    if value.len() < 3 || actors.contains(value) {
        return;
    }
    let query = value.to_lowercase();
    let hits = actors.iter().filter(|a| a.to_lowercase().contains(&query));
    let mut chosen = None;
    for name in hits.take(8) {
        if ui.small_button(name).clicked() {
            chosen = Some(name.clone());
        }
    }
    if let Some(name) = chosen {
        *value = name;
    }
}

impl Workshop {
    pub fn reset(&mut self) {
        self.actors = None;
        self.info = None;
    }

    pub fn copy_actor(&mut self, name: &str) {
        name.clone_into(&mut self.actor.from);
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn poll(&mut self) -> Option<Outcome> {
        let result = self.job.as_ref()?.1.poll()?;
        self.job = None;
        match result.unwrap_or(Err("Something crashed.".into())) {
            Ok(done) => {
                self.message = Some(Ok(format!("{}: done", done.title)));
                self.actors = None;
                Some(Outcome::Report(done.title, done.text, done.wrote))
            }
            Err(e) => {
                self.message = Some(Err(e));
                None
            }
        }
    }

    fn start(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        title: &str,
        wrote: bool,
        work: impl FnOnce(&Workspace) -> Result<String, String> + Send + 'static,
    ) {
        self.start_long(ctx, workspace, title, wrote, move |ws, _| work(ws));
    }

    fn start_long(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        title: &str,
        wrote: bool,
        work: impl FnOnce(&Workspace, &Control) -> Result<String, String> + Send + 'static,
    ) {
        let (workspace, name) = (workspace.clone(), title.to_owned());
        let job = Job::start(ctx, move |control| {
            work(&workspace, control).map(|text| Done {
                title: name,
                text,
                wrote,
            })
        });
        self.message = None;
        self.job = Some((title.to_owned(), job));
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        workspace: Option<&Arc<Workspace>>,
        unsaved: bool,
    ) -> Option<Outcome> {
        let Some(workspace) = workspace else {
            ui.weak("No game version is set up.");
            return None;
        };
        if self.actors.is_none() {
            self.actors = workspace.actors().ok().map(Arc::new);
        }
        let mut outcome = None;
        if let Some((title, job)) = &self.job {
            let progress = job.control.progress();
            match progress.fraction {
                Some(fraction) => {
                    ui.label(format!("{title} … This can take a while."));
                    ui.add(ProgressBar::new(fraction).show_percentage());
                    ui.horizontal(|ui| {
                        ui.weak(progress.text);
                        if ui.button("Cancel").clicked() {
                            job.control.cancel();
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                None => {
                    _ = ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("{title} …"));
                    })
                }
            }
        }
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
        let can_write = project.is_some() && !unsaved && self.job.is_none();
        if project.is_none() {
            ui.weak("Open a mod to change something.");
        } else if unsaved {
            ui.weak("Save your open files first.");
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            CollapsingHeader::new("Edit values").default_open(true).show(ui, |ui| {
                ui.weak("Damage, life, price, drops and more of a weapon, armor, enemy or item.");
                field(ui, "Actor", &mut self.values, "Weapon_Sword_070");
                suggestions(ui, &mut self.values, self.actors.as_ref());
                let known = self.actors.as_ref().is_some_and(|a| a.contains(&self.values));
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(known, eframe::egui::Button::new("Show values")).clicked() {
                        outcome = Some(Outcome::Open(Request::Actor(self.values.clone())));
                    }
                    for (name, file) in FORMS {
                        if ui.button(name).clicked() {
                            let path = match file.contains('/') {
                                true => Ok(project::GamePath(file.into())),
                                false => workspace.table(file),
                            };
                            match path {
                                Ok(path) => outcome = Some(Outcome::Open(Request::File(path))),
                                Err(e) => self.message = Some(Err(e)),
                            }
                        }
                    }
                });
            });
            CollapsingHeader::new("New actor").show(ui, |ui| {
                ui.weak("Copies a weapon, item, enemy or object under a new name and registers it everywhere.");
                field(ui, "Copy of", &mut self.actor.from, "Weapon_Sword_070");
                suggestions(ui, &mut self.actor.from, self.actors.as_ref());
                field(ui, "New name", &mut self.actor.name, "Weapon_Sword_Mine");
                field(ui, "Shown name", &mut self.actor.title, "empty: like the original");
                field(ui, "Description", &mut self.actor.caption, "empty: like the original");
                let exists = workspace.read(&pack(&self.actor.name)).is_ok();
                if exists && !self.actor.name.is_empty() {
                    ui.colored_label(BAD, "This name is already taken.");
                }
                ui.add_enabled_ui(can_write && !exists, |ui| {
                    if ui.button("Create actor").clicked() {
                        let new = self.actor.clone();
                        self.start(ui.ctx(), workspace, "New actor", true, move |ws| {
                            Ok(format!("{}\n\n{}", new.name, ws.create_actor(&new)?.join("\n")))
                        });
                    }
                });
            });
            CollapsingHeader::new("Change many files").show(ui, |ui| {
                ui.weak("Changes one value in all files whose path contains the text.");
                field(ui, "Files", &mut self.files, "Pack/Actor/Enemy_//Life/");
                field(ui, "Value", &mut self.key, "MaxLife");
                field(ui, "Change", &mut self.change, "500, *2, +10 or -10");
                ui.horizontal(|ui| {
                    for (name, title, write) in [
                        ("Preview", "Preview", false),
                        ("Change all", "Change many files", true),
                    ] {
                        let enabled = self.job.is_none() && (can_write || !write);
                        if ui.add_enabled(enabled, eframe::egui::Button::new(name)).clicked() {
                            match self.change.parse::<Change>() {
                                Ok(change) => {
                                    let (files, key) = (self.files.clone(), self.key.clone());
                                    self.start(ui.ctx(), workspace, title, write, move |ws| {
                                        let all = ws.change_all(&files, &key, &change, write)?;
                                        Ok(format!("{} values\n\n{}", all.len(), all.join("\n")))
                                    });
                                }
                                Err(e) => self.message = Some(Err(e)),
                            }
                        }
                    }
                });
            });
            CollapsingHeader::new("Where is it used?").show(ui, |ui| {
                field(ui, "Name", &mut self.used, "Weapon_Sword_070");
                field(ui, "Only in", &mut self.used_in, "empty: all files");
                if ui.add_enabled(self.job.is_none(), eframe::egui::Button::new("Find uses")).clicked() {
                    let (name, part) = (self.used.clone(), self.used_in.clone());
                    self.start_long(ui.ctx(), workspace, "Uses", false, move |ws, control| {
                        control.report("Listing the files …", Some(0.0));
                        let all = ws.users_of(&name, &part, |done, all, hits| {
                            let text = format!("{done} of {all} files, {hits} places found");
                            control.report(text, Some(done as f32 / all.max(1) as f32));
                            !control.is_cancelled()
                        })?;
                        let hint = if all.is_empty() { "" } else { ". Ctrl+click a file to open it" };
                        Ok(format!("{} places{hint}\n\n{}", all.len(), all.join("\n")))
                    });
                }
            });
            CollapsingHeader::new("Check and clean up").show(ui, |ui| {
                ui.add_enabled_ui(can_write, |ui| {
                    if ui.button("Look for mistakes").clicked() {
                        self.start(ui.ctx(), workspace, "Check", false, |ws| {
                            let found = ws.check()?;
                            Ok(match found.len() {
                                0 => "No mistakes found.".into(),
                                _ => found.join("\n"),
                            })
                        });
                    }
                    if ui.button("Remove files without changes").clicked() {
                        self.start(ui.ctx(), workspace, "Clean up", true, |ws| {
                            let all = ws.drop_unchanged()?;
                            Ok(format!("{} files removed\n\n{}", all.len(), all.join("\n")))
                        });
                    }
                });
            });
            CollapsingHeader::new("Import or merge a mod").show(ui, |ui| {
                ui.weak("Takes over only what the other mod really changed, entry by entry. Also moves a mod to another game version.");
                if self.import_version.is_empty()
                    && let Some(game) = shared.settings.game()
                {
                    self.import_version.clone_from(&game.version);
                }
                ui.horizontal(|ui| {
                    ui.label("Made for");
                    ComboBox::from_id_salt("import-version")
                        .selected_text(&self.import_version)
                        .show_ui(ui, |ui| {
                            for game in &shared.settings.games {
                                let value = game.version.clone();
                                ui.selectable_value(&mut self.import_version, value, &game.version);
                            }
                        });
                });
                ui.add_enabled_ui(can_write, |ui| {
                    if ui.button("Choose the mod folder …").clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        self.import(ui.ctx(), shared, workspace, folder);
                    }
                });
            });
            if let Some(project) = project {
                CollapsingHeader::new("About this mod").show(ui, |ui| self.about(ui, project));
                CollapsingHeader::new("Git").show(ui, |ui| {
                    for (name, arguments) in [
                        ("What changed", &["status", "--short", "--branch"][..]),
                        ("Differences", &["diff", "--stat", "-p", "HEAD"][..]),
                        ("History", &["log", "--oneline", "--graph", "-n", "200"][..]),
                    ] {
                        if ui.add_enabled(self.job.is_none(), eframe::egui::Button::new(name)).clicked() {
                            let root = project.root.clone();
                            self.start(ui.ctx(), workspace, name, false, move |_| git(&root, arguments));
                        }
                    }
                });
            }
        });
        outcome
    }

    pub fn import(
        &mut self,
        ctx: &Context,
        shared: &Shared,
        workspace: &Arc<Workspace>,
        folder: PathBuf,
    ) {
        let games = &shared.settings.games;
        let base = games.iter().find(|g| g.version == self.import_version);
        let base = base.map_or_else(|| workspace.dump.clone(), |g| g.romfs.clone());
        self.start(ctx, workspace, "Import", true, move |ws| {
            let romfs = find_romfs(&folder).ok_or("There is no romfs folder in this mod.")?;
            let base = Workspace::open(&base, None)?;
            Ok(ws.take_over(&romfs, &base)?.text())
        });
    }

    fn about(&mut self, ui: &mut Ui, project: &Mod) {
        if self
            .info
            .as_ref()
            .is_none_or(|(root, _)| *root != project.root)
        {
            match Info::load(project) {
                Ok(info) => self.info = Some((project.root.clone(), info)),
                Err(e) => _ = ui.colored_label(BAD, e),
            }
        }
        let Some((_, info)) = &mut self.info else {
            return;
        };
        field(ui, "Title", &mut info.name, "");
        field(ui, "Author", &mut info.author, "");
        field(ui, "Version", &mut info.version, "");
        ui.label("What it does");
        ui.add(TextEdit::multiline(&mut info.description).desired_width(f32::INFINITY));
        if ui.button("Save details").clicked() {
            self.message = Some(info.save(project).map(|()| "Saved".into()));
        }
        match info::picture(project) {
            Some(path) => ui.weak(format!("Picture: {}", path.display())),
            None => ui.weak("For a picture, put a thumbnail.png into the mod folder."),
        };
        ui.separator();
        ui.label("Options players can switch on");
        for choice in info::choices(project) {
            ui.weak(format!("{}: {}", choice.group, choice.name));
        }
        field(ui, "Group", &mut self.group, "Difficulty");
        field(ui, "Option", &mut self.option, "Hard");
        if ui.button("Add option").clicked() {
            let made = info::add_choice(project, &self.group, &self.option);
            self.message =
                Some(made.map(|p| format!("Put its files into {}", p.join("romfs").display())));
        }
    }
}

fn git(root: &std::path::Path, arguments: &[&str]) -> Result<String, String> {
    let mut command = Process::new("git");
    command
        .arg("-C")
        .arg(root)
        .arg("--no-pager")
        .args(arguments);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let out = command
        .output()
        .map_err(|e| format!("Git does not start: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(if text.trim().is_empty() {
        "Nothing.".into()
    } else {
        text
    })
}
