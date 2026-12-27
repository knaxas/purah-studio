use std::{path::PathBuf, sync::Arc};

use eframe::egui::{ComboBox, Context, Grid, ProgressBar, RichText, ScrollArea, TextEdit, Ui};
use project::Game;
use symbols::{Confidence, Kind, Nso, Port, Porter, Row, Version, find_data, search_all};
use toolchain::{Analysis, Detector, ToolId, analyze};

use crate::{
    jobs::Job,
    panels::Command,
    shared::{BAD, GOOD, Shared, WARNING},
};

pub struct Ported {
    pub old: u32,
    pub name: String,
    pub result: Option<Port>,
    pub take: bool,
}

#[derive(Default)]
struct Transfer {
    from: usize,
    to: usize,
    document: Option<u64>,
    job: Option<Job<Result<Vec<Ported>, String>>>,
    rows: Vec<Ported>,
    error: Option<String>,
}

/// Was über den Spielcode aller Versionen bekannt ist, samt der Seite dazu
#[derive(Default)]
pub struct Knowledge {
    pub versions: Arc<Vec<Version>>,
    /// Zählt hoch, wenn neue Daten geladen sind
    pub generation: u64,
    loading: Option<Job<Vec<Version>>>,
    source: Option<(Option<PathBuf>, Vec<Game>)>,
    query: String,
    searched: Option<(String, u64)>,
    rows: Vec<Row>,
    transfer: Transfer,
    asking: bool,
    analysis: Option<Job<Result<(), String>>>,
    analysis_result: Option<Result<(), String>>,
}

fn own_folder(shared: &Shared) -> PathBuf {
    shared.folders.data.join("analyse")
}

impl Knowledge {
    pub fn is_busy(&self) -> bool {
        self.loading.is_some() || self.transfer.job.is_some()
    }

    pub fn is_analysing(&self) -> bool {
        self.analysis.is_some()
    }

    fn load(&mut self, ctx: &Context, shared: &Shared) {
        let folders = match &shared.settings.symbols {
            Some(folder) => vec![folder.clone()],
            // neben den dumps liegen meist die mods mit ihren ghidra-ordnern
            None => {
                let mut folders: Vec<PathBuf> = Vec::new();
                let games = shared.settings.games.iter();
                for root in games.filter_map(|g| Some(g.romfs.parent()?.parent()?.to_owned())) {
                    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
                        let path = entry.path().join("ghidra");
                        if path.is_dir() && !folders.contains(&path) {
                            folders.push(path);
                        }
                    }
                }
                folders
            }
        };
        let own = own_folder(shared);
        self.loading = Some(Job::start(ctx, move |_| {
            let files = find_data(&folders, &own);
            let all = files.iter().map(|(name, files)| {
                Version::load(name, files.table.as_deref(), files.functions.as_deref())
            });
            all.filter_map(Result::ok).collect()
        }));
    }

    pub fn update(&mut self, ctx: &Context, shared: &Shared) {
        let source = (
            shared.settings.symbols.clone(),
            shared.settings.games.clone(),
        );
        if self.source.as_ref() != Some(&source) {
            self.source = Some(source);
            self.load(ctx, shared);
        }
        if let Some(result) = self.loading.as_ref().and_then(Job::poll) {
            self.loading = None;
            self.versions = Arc::new(result.unwrap_or_default());
            self.generation += 1;
        }
        if let Some(result) = self.transfer.job.as_ref().and_then(Job::poll) {
            self.transfer.job = None;
            match result.unwrap_or(Err("The search crashed.".into())) {
                Ok(rows) => self.transfer.rows = rows,
                Err(e) => self.transfer.error = Some(e),
            }
        }
        if let Some(result) = self.analysis.as_ref().and_then(Job::poll) {
            self.analysis = None;
            let result = result.unwrap_or(Err("The analysis crashed.".into()));
            if result.is_ok() {
                self.load(ctx, shared);
            }
            self.analysis_result = Some(result);
        }
        if self.analysis.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    pub fn find(&self, version: &str) -> Option<&Version> {
        self.versions.iter().find(|v| v.name == version)
    }

    /// Text für den Hover über einem Offset
    pub fn describe(&self, offset: u32) -> String {
        let mut lines = Vec::new();
        for version in self.versions.iter() {
            let Some(name) = version.name_at(offset) else {
                continue;
            };
            let inside = version.function_at(offset).filter(|f| f.offset != offset);
            let mut line = format!("{}: {name}", version.name);
            if let Some(f) = inside {
                line += &format!(" (function starting at {:#010x})", f.offset);
            }
            lines.push(line);
            let exact = version.symbols.contains_key(&offset);
            let others = self
                .versions
                .iter()
                .filter(|v| exact && v.name != version.name);
            let others = others.filter_map(|v| Some((&v.name, v.offset_of(name)?)));
            lines.extend(others.map(|(v, o)| format!("    in {v}: {o:#010x}")));
        }
        if lines.is_empty() {
            return "This offset is not known in any version.".into();
        }
        lines.push("F12 opens the decompiled code".into());
        lines.join("\n")
    }

    /// Dekompilierter Code, möglichst aus der gewünschten Version
    pub fn source(&self, version: &str, offset: u32) -> Result<(String, String), String> {
        let wanted = self.find(version).into_iter();
        let known = |v: &&Version| v.symbols.contains_key(&offset);
        let candidates = wanted
            .filter(known)
            .chain(self.versions.iter().filter(known));
        let all = candidates.chain(self.find(version));
        for version in all {
            if let Some(code) = version.source(offset) {
                let name = version.name_at(offset).unwrap_or("Function").to_owned();
                return Ok((format!("{name} ({})", version.name), code));
            }
        }
        Err(format!(
            "There is no decompiled code for {offset:#010x}. You can have the version analyzed on the “Symbols” page."
        ))
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        active: Option<(u64, String, String)>,
        commands: &mut Vec<Command>,
    ) {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.search_ui(ui, shared, commands);
                ui.add_space(8.0);
                ui.collapsing("Transfer offsets to another version", |ui| {
                    self.transfer_ui(ui, shared, active, commands);
                });
                ui.collapsing("Analyze game code", |ui| self.analysis_ui(ui, shared));
            });
    }

    fn search_ui(&mut self, ui: &mut Ui, shared: &mut Shared, commands: &mut Vec<Command>) {
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("Name or offset, e.g. procCalc or 0x009dcda4")
                    .desired_width(340.0),
            );
            if self.loading.is_some() {
                ui.spinner();
            }
        });
        if self.versions.is_empty() && self.loading.is_none() {
            ui.colored_label(WARNING, "There are no symbol tables.");
        }
        ui.horizontal_wrapped(|ui| {
            let folder = &shared.settings.symbols;
            ui.weak(match folder {
                Some(folder) => format!("Folder: {}", folder.display()),
                None => "Folder: automatically next to the dumps".into(),
            });
            if ui.small_button("Choose folder …").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                shared.settings.symbols = Some(folder);
                shared.save();
            }
            if shared.settings.symbols.is_some() && ui.small_button("Automatic").clicked() {
                shared.settings.symbols = None;
                shared.save();
            }
        });
        let state = (self.query.clone(), self.generation);
        if self.searched.as_ref() != Some(&state) {
            self.rows = if self.query.trim().len() < 2 {
                Vec::new()
            } else {
                search_all(&self.versions, &self.query, 200)
            };
            self.searched = Some(state);
        }
        if self.rows.is_empty() {
            for v in self.versions.iter() {
                ui.weak(format!(
                    "{}: {} symbols, {} functions{}",
                    v.name,
                    v.symbols.len(),
                    v.functions.len(),
                    if v.decompiled.is_some() {
                        ", with code"
                    } else {
                        ""
                    }
                ));
            }
            return;
        }
        ScrollArea::both()
            .id_salt("treffer")
            .max_height(320.0)
            .show(ui, |ui| {
                Grid::new("symbole").striped(true).show(ui, |ui| {
                    ui.strong("Name");
                    self.versions.iter().for_each(|v| _ = ui.strong(&v.name));
                    ui.end_row();
                    for row in &self.rows {
                        ui.label(&row.name);
                        for (version, offset) in self.versions.iter().zip(&row.offsets) {
                            let Some(offset) = *offset else {
                                ui.weak("-");
                                continue;
                            };
                            let text = RichText::new(format!("{offset:#010x}")).monospace();
                            let link = ui
                                .link(text)
                                .on_hover_text("Click: code, right-click: more");
                            if link.clicked() {
                                commands.push(Command::Code(version.name.clone(), offset));
                            }
                            link.context_menu(|ui| {
                                if ui.button("Copy offset").clicked() {
                                    ui.copy_text(format!("{offset:#010x}"));
                                    ui.close();
                                }
                                if ui.button("Create hook …").clicked() {
                                    commands.push(Command::NewHook(version.name.clone(), offset));
                                    ui.close();
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
            });
    }

    fn transfer_ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        active: Option<(u64, String, String)>,
        commands: &mut Vec<Command>,
    ) {
        let games = &shared.settings.games;
        if games.len() < 2 {
            ui.label("This needs two game versions in the settings.");
            return;
        }
        let t = &mut self.transfer;
        if t.from == t.to {
            t.to = (t.from + 1) % games.len();
        }
        ui.horizontal(|ui| {
            for (name, value) in [("from", &mut t.from), ("to", &mut t.to)] {
                *value = (*value).min(games.len() - 1);
                ComboBox::from_label(name)
                    .selected_text(&games[*value].version)
                    .show_ui(ui, |ui| {
                        for (i, game) in games.iter().enumerate() {
                            ui.selectable_value(value, i, &game.version);
                        }
                    });
            }
        });
        let Some((id, name, text)) = active else {
            ui.weak("Open the file with the offsets, for example offsets.hpp.");
            return;
        };
        if t.job.is_some() {
            ui.spinner();
        } else if ui.button(format!("Find offsets from {name}")).clicked() {
            let mut offsets: Vec<u32> = text
                .lines()
                .flat_map(|l| symbols::offsets_in(l).into_iter().map(|(_, o)| o))
                .collect();
            offsets.sort_unstable();
            offsets.dedup();
            let (from, to) = (games[t.from].clone(), games[t.to].clone());
            let versions = self.versions.clone();
            t.document = Some(id);
            t.rows.clear();
            t.error = None;
            t.job = Some(Job::start(ui.ctx(), move |_| {
                port(&versions, &from, &to, &offsets)
            }));
        }
        if let Some(e) = &t.error {
            ui.colored_label(BAD, e);
        }
        if t.rows.is_empty() {
            return;
        }
        Grid::new("transferred").striped(true).show(ui, |ui| {
            for row in &mut t.rows {
                ui.add_enabled(
                    row.result.is_some(),
                    eframe::egui::Checkbox::without_text(&mut row.take),
                );
                ui.monospace(format!("{:#010x}", row.old));
                match row.result {
                    Some(port) => {
                        ui.monospace(format!("{:#010x}", port.offset));
                        match port.confidence {
                            Confidence::Safe => ui.colored_label(GOOD, "safe"),
                            Confidence::Unsure => {
                                ui.colored_label(WARNING, "uncertain, please check")
                            }
                        }
                    }
                    None => {
                        ui.label("");
                        ui.colored_label(BAD, "not found")
                    }
                };
                ui.weak(&row.name);
                ui.end_row();
            }
        });
        ui.weak("Uncertain matches are never ticked automatically.");
        if t.document == Some(id)
            && ui
                .button(format!("Replace ticked ones in {name}"))
                .clicked()
        {
            let taken = t.rows.iter().filter(|r| r.take);
            let pairs = taken
                .filter_map(|r| Some((r.old, r.result?.offset)))
                .collect();
            commands.push(Command::ReplaceOffsets(id, pairs));
            t.rows.clear();
        }
    }

    fn analysis_ui(&mut self, ui: &mut Ui, shared: &Shared) {
        let Some(game) = shared.settings.game() else {
            ui.label("This needs a game version to be set up.");
            return;
        };
        if let Some(job) = &self.analysis {
            let progress = job.control.progress();
            ui.label(&progress.text);
            ui.add(ProgressBar::new(progress.fraction.unwrap_or(0.0)).show_percentage());
            if ui.button("Cancel").clicked() {
                job.control.cancel();
            }
            return;
        }
        match &self.analysis_result {
            Some(Ok(())) => _ = ui.colored_label(GOOD, "The analysis is finished."),
            Some(Err(e)) => _ = ui.colored_label(BAD, e),
            None => {}
        }
        if self
            .find(&game.version)
            .is_some_and(|v| v.decompiled.is_some())
        {
            ui.label(format!("The code for {} is already there.", game.version));
        }
        if !self.asking {
            let text = format!("Analyze version {} …", game.version);
            self.asking = ui.button(text).clicked();
            return;
        }
        ui.label("Ghidra takes the whole game apart. This takes several hours, about 8 GB of memory and a few GB of disk space. You can cancel, finished parts are kept. The editor has to stay open.");
        ui.weak(format!(
            "Target: {}",
            own_folder(shared).join(&game.version).display()
        ));
        ui.horizontal(|ui| {
            if ui.button("Start analysis").clicked() {
                self.asking = false;
                self.start_analysis(ui.ctx(), shared, game);
            }
            if ui.button("Never mind").clicked() {
                self.asking = false;
            }
        });
    }

    fn start_analysis(&mut self, ctx: &Context, shared: &Shared, game: &Game) {
        let detector = Detector {
            folders: shared.folders.clone(),
            overrides: shared.settings.tool_paths.clone(),
            tested: shared.settings.tested_tools.clone(),
        };
        let ghidra = shared.tools.get(ToolId::Ghidra).cloned();
        let jdk = shared.tools.get(ToolId::Jdk).cloned();
        let folder = own_folder(shared).join(&game.version);
        let main = game.exefs.join("main");
        let table = shared.settings.symbols.iter().cloned();
        let near = game
            .romfs
            .parent()
            .and_then(|p| p.parent())
            .map(PathBuf::from);
        let search: Vec<PathBuf> = table.chain(near).collect();
        let version = game.version.clone();
        self.analysis_result = None;
        self.analysis = Some(Job::start(ctx, move |control| {
            let find = |tool: Option<toolchain::Tool>| detector.detect(&tool?).path;
            let ghidra = find(ghidra).ok_or("Ghidra is missing, see Tools.")?;
            let jdk = find(jdk);
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let elf = folder.join("main.elf");
            if !elf.is_file() {
                control.report("Converting the game", None);
                let nso = Nso::load(&main).map_err(|e| e.to_string())?;
                let data = nso.to_elf().ok_or("The main file has an unknown layout.")?;
                project::write_atomic(&elf, &data).map_err(|e| e.to_string())?;
            }
            let tables = find_data(&search, &folder);
            let job = Analysis {
                ghidra: &ghidra,
                jdk: jdk.as_deref(),
                elf: &elf,
                symbols: tables.get(&version).and_then(|f| f.table.as_deref()),
                folder: &folder,
                limit: None,
            };
            analyze(&job, control).map(drop).map_err(|e| e.to_string())
        }));
    }
}

fn port(
    versions: &[Version],
    from: &Game,
    to: &Game,
    offsets: &[u32],
) -> Result<Vec<Ported>, String> {
    let load = |g: &Game| Nso::load(&g.exefs.join("main")).map_err(|e| e.to_string());
    let (old, new) = (load(from)?, load(to)?);
    let known = versions.iter().find(|v| v.name == from.version);
    let functions = known.map_or(&[][..], |v| &v.functions);
    let porter = Porter {
        from: &old,
        to: &new,
        functions,
    };
    // jede suche geht einmal durchs ganze spiel, also auf ein paar kerne verteilen
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().div_ceil(2));
    let size = offsets.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = offsets
            .chunks(size)
            .map(|part| {
                let porter = &porter;
                scope.spawn(move || {
                    let one = |&old: &u32| {
                        let kind = porter.kind_of(old);
                        let result = porter.port(kind, old);
                        let name = known.and_then(|v| v.name_at(old)).unwrap_or_default();
                        let what = match kind {
                            Kind::Function => "",
                            Kind::Inline => " (in the middle of the function)",
                            Kind::Data => "Data",
                        };
                        Ported {
                            old,
                            name: format!("{name}{what}"),
                            result,
                            take: result.is_some_and(|r| r.confidence == Confidence::Safe),
                        }
                    };
                    part.iter().map(one).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut out = Vec::new();
        for part in parts {
            out.extend(part.join().map_err(|_| "The search crashed.")?);
        }
        Ok(out)
    })
}
