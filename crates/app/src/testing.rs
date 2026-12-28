use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use build::TITLE_ID;
use eframe::egui::{
    Button, CollapsingHeader, ComboBox, Context, DragValue, Label, ProgressBar, RichText,
    ScrollArea, TextEdit, TextStyle, Ui,
};
use emulator::{
    Emulator,
    crash::{Module, Modules, Place, source_lines},
    expression::{self, KINDS},
    ftp::Ftp,
    gdb::Watch,
    log::Follower,
    mods::{Collision, Installed, scan},
};
use project::Mod;
use toolchain::{Detector, ToolId};

use crate::{
    debugger::{Action, Breakpoint, Debugger, Names, Snapshot},
    document::Source,
    jobs::Job,
    knowledge::Knowledge,
    live::Wish,
    panels::{Command, clickable},
    shared::{BAD, GOOD, Shared, WARNING},
};

const MAX_LINES: usize = 100_000;

struct Line {
    text: String,
    /// Führt in eigenen Code oder ins Spiel
    address: Option<(Module, u32)>,
}

struct Resolved {
    title: String,
    places: Vec<Place>,
    offset: Option<u32>,
}

#[derive(Default)]
struct Programs {
    ryujinx: Option<PathBuf>,
    eden: Option<PathBuf>,
    devkit: Option<PathBuf>,
}

struct Overview {
    emulator: &'static str,
    mods: Vec<Installed>,
    collisions: Vec<Collision>,
}

type Places = Result<Vec<Place>, String>;

struct Cheats {
    follow: bool,
    last: Option<Instant>,
    place: [f32; 3],
    actor: String,
    hearts: f32,
    rupees: i32,
    hour: f32,
}

impl Cheats {
    /// Das laufende Spiel ändern, ganz ohne Mod
    fn ui(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Wish> {
        let cheats = self;
        let mut wish = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Look now").clicked() {
                wish = Some(Wish::Look);
            }
            ui.checkbox(&mut cheats.follow, "Every second")
                .on_hover_text(
                    "Stops the game for a tiny moment each time. The map shows Link too.",
                );
        });
        if let Some(live) = &state.live {
            let mut parts = vec![format!("Version {}", live.version)];
            if let Some([x, y, z]) = live.position {
                parts.push(format!("Link at {x:.1} {y:.1} {z:.1}"));
            }
            if let Some((now, full)) = live.hearts {
                parts.push(format!("{now} of {full} hearts"));
            }
            if let Some(stamina) = live.stamina {
                parts.push(format!("Stamina {stamina:.0}"));
            }
            if let Some(hour) = live.hour {
                let minutes = (hour * 60.0) as u32;
                parts.push(format!("{:02}:{:02}", minutes / 60, minutes % 60));
            }
            if let Some(rupees) = live.rupees {
                parts.push(format!("{rupees} rupees"));
            }
            ui.label(parts.join(", "));
        }
        ui.horizontal_wrapped(|ui| {
            for (name, value) in ["x", "y", "z"].into_iter().zip(&mut cheats.place) {
                let label = ui.label(name);
                ui.add(DragValue::new(value).speed(1.0))
                    .labelled_by(label.id);
            }
            if ui.button("Teleport Link").clicked() {
                wish = Some(Wish::Teleport(cheats.place));
            }
            if let Some(place) = state.live.as_ref().and_then(|l| l.position)
                && ui.button("Take his place").clicked()
            {
                cheats.place = place;
            }
        });
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Actor");
            let name = TextEdit::singleline(&mut cheats.actor).desired_width(170.0);
            ui.add(name).labelled_by(label.id);
            let name = cheats.actor.trim();
            let valid = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let valid = (1..64).contains(&name.len()) && name.chars().all(valid);
            if ui.add_enabled(valid, Button::new("Spawn it")).clicked() {
                wish = Some(Wish::Spawn(name.into(), 1.0));
            }
        });
        ui.horizontal_wrapped(|ui| {
            let hearts = DragValue::new(&mut cheats.hearts).range(0.25..=40.0);
            let label = ui.label("Hearts");
            ui.add(hearts.speed(0.25)).labelled_by(label.id);
            if ui.button("Set hearts").clicked() {
                wish = Some(Wish::Hearts(cheats.hearts));
            }
            let label = ui.label("Rupees");
            let rupees = DragValue::new(&mut cheats.rupees).range(-999_999..=999_999);
            ui.add(rupees).labelled_by(label.id);
            if ui.button("Add rupees").clicked() {
                wish = Some(Wish::Rupees(cheats.rupees));
            }
        });
        ui.horizontal_wrapped(|ui| {
            let hour = DragValue::new(&mut cheats.hour).range(0.0..=23.9);
            let label = ui.label("Hour");
            ui.add(hour.speed(0.1)).labelled_by(label.id);
            if ui.button("Set hour").clicked() {
                wish = Some(Wish::Hour(cheats.hour));
            }
            for (name, number) in [
                ("Clear", 0),
                ("Cloudy", 1),
                ("Rain", 2),
                ("Heavy rain", 3),
                ("Thunder", 6),
                ("Storm", 7),
            ] {
                if ui.button(name).clicked() {
                    wish = Some(Wish::Weather(number));
                }
            }
        });
        ui.weak("The game changes the weather back after a moment. Better save before you try things here.");
        wish
    }
}

impl Default for Cheats {
    fn default() -> Self {
        Self {
            follow: false,
            last: None,
            place: [0.0; 3],
            actor: "Item_Fruit_A".into(),
            hearts: 3.0,
            rupees: 100,
            hour: 12.0,
        }
    }
}

/// Alles zum Ausprobieren: Emulator, Log, Absturzsuche, Debugger, Switch
/// Was man bei Speicher schreiben und beobachten eingetippt hat
struct Write {
    to: String,
    kind: &'static str,
    value: String,
    watch: Watch,
}

impl Default for Write {
    fn default() -> Self {
        Self {
            to: String::new(),
            kind: "u32",
            value: String::new(),
            watch: Watch::Write,
        }
    }
}

#[derive(Default)]
pub struct Testing {
    programs: Option<Programs>,
    finding: Option<Job<Programs>>,
    follower: Option<Follower>,
    last_look: Option<Instant>,
    lines: Vec<Line>,
    shown: Vec<usize>,
    filtered: Option<(usize, String, bool)>,
    filter: String,
    only_mod: bool,
    modules: Modules,
    running_version: Option<String>,
    address: String,
    resolved: Vec<Resolved>,
    resolving: Vec<(String, Option<u32>, Job<Places>)>,
    error: Option<String>,
    installed: Option<Vec<Overview>>,
    debugger: Option<Debugger>,
    cheats: Cheats,
    seen_modules: String,
    breakpoint: String,
    condition: String,
    values: Vec<String>,
    new_value: String,
    memory: String,
    write: Write,
    password: String,
    upload: Option<Job<Result<usize, String>>>,
    uploaded: Option<Result<usize, String>>,
}

impl Testing {
    pub fn is_busy(&self) -> bool {
        self.finding.is_some() || !self.resolving.is_empty() || self.upload.is_some()
    }

    fn emulator(shared: &Shared) -> Emulator {
        if shared.settings.test_in_eden {
            Emulator::Eden
        } else {
            Emulator::Ryujinx
        }
    }

    fn program(&self, shared: &Shared) -> Option<PathBuf> {
        let programs = self.programs.as_ref()?;
        match Self::emulator(shared) {
            Emulator::Ryujinx => programs.ryujinx.clone(),
            Emulator::Eden => programs.eden.clone(),
        }
    }

    /// Das Log liest auch mit, wenn die Seite zu ist, sonst fehlen später die Modul-Adressen.
    pub fn update(&mut self, ctx: &Context, shared: &Shared) {
        self.keep_looking(ctx);
        if let Some(result) = self.finding.as_ref().and_then(Job::poll) {
            self.finding = None;
            self.programs = Some(result.unwrap_or_default());
        }
        let mut i = 0;
        while i < self.resolving.len() {
            let Some(result) = self.resolving[i].2.poll() else {
                i += 1;
                continue;
            };
            let (title, offset, _) = self.resolving.remove(i);
            match result.unwrap_or(Err("The search crashed.".into())) {
                Ok(places) => self.resolved.push(Resolved {
                    title,
                    places,
                    offset,
                }),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(result) = self.upload.as_ref().and_then(Job::poll) {
            self.upload = None;
            self.uploaded = Some(result.unwrap_or(Err("The transfer crashed.".into())));
        }
        if self.follower.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
            if self
                .last_look
                .is_none_or(|t| t.elapsed() > Duration::from_millis(400))
            {
                self.last_look = Some(Instant::now());
                self.read_log(shared);
            }
        }
        if let Some(debugger) = &self.debugger {
            let text = debugger.state().modules;
            if text != self.seen_modules {
                text.lines().for_each(|l| self.modules.read(l));
                self.seen_modules = text;
            }
        }
    }

    fn follow(&mut self, shared: &Shared) {
        let program = self.program(shared);
        if let Some(path) = Self::emulator(shared).newest_log(program.as_deref()) {
            self.start_log(&path);
        }
    }

    pub fn start_log(&mut self, path: &std::path::Path) {
        self.follower = Some(Follower::new(path));
        self.lines.clear();
        self.filtered = None;
        self.modules = Modules::default();
        self.running_version = None;
        self.last_look = None;
    }

    fn read_log(&mut self, shared: &Shared) {
        // ryujinx fängt bei jedem start ne neue datei an
        let program = self.program(shared);
        let newest = Self::emulator(shared).newest_log(program.as_deref());
        if let (Some(newest), Some(follower)) = (newest, &self.follower)
            && follower.path.parent() == newest.parent()
            && follower.path != newest
        {
            self.start_log(&newest);
        }
        let Some(follower) = &mut self.follower else {
            return;
        };
        match follower.read() {
            Ok(lines) => {
                for text in lines {
                    self.modules.read(&text);
                    if let Some((_, rest)) = text.split_once("Tears of the Kingdom v") {
                        self.running_version = rest.split_whitespace().next().map(str::to_owned);
                    }
                    let address = self.modules.find(&text).map(|a| (a.module, a.offset));
                    let address = address.filter(|(m, _)| !matches!(m, Module::Other(_)));
                    self.lines.push(Line { text, address });
                }
                if self.lines.len() > MAX_LINES {
                    self.lines.drain(..MAX_LINES / 10);
                    self.filtered = None;
                }
                self.error = None;
            }
            Err(e) => self.error = Some(format!("The log cannot be read: {e}")),
        }
    }

    fn resolve(
        &mut self,
        ctx: &Context,
        shared: &Shared,
        project: Option<&Mod>,
        knowledge: &Knowledge,
        module: &Module,
        offset: u32,
    ) {
        self.error = None;
        match module {
            Module::Game => {
                let version = self.game_version(shared);
                let name = knowledge.find(&version).and_then(|v| v.name_at(offset));
                let name = name.unwrap_or("unknown function");
                self.resolved.push(Resolved {
                    title: format!("Game {version}, {offset:#010x}: {name}"),
                    places: Vec::new(),
                    offset: Some(offset),
                });
            }
            Module::Mod => {
                let Some(project) = project else {
                    self.error = Some("First open the mod this log belongs to.".into());
                    return;
                };
                let devkit = self.programs.as_ref().and_then(|p| p.devkit.clone());
                let devkit = devkit.unwrap_or_else(|| r"C:\devkitPro".into());
                let root = project.root.clone();
                let title = format!("{}, {offset:#x}", project.name);
                let job = Job::start(ctx, move |_| source_lines(&devkit, &root, offset));
                self.resolving.push((title, None, job));
            }
            Module::Other(name) => {
                self.error = Some(format!(
                    "{name} belongs neither to the game nor to your mod."
                ));
            }
        }
    }

    fn game_version(&self, shared: &Shared) -> String {
        let chosen = shared.settings.game().map(|g| g.version.clone());
        self.running_version.clone().or(chosen).unwrap_or_default()
    }

    /// Name zu einer Adresse in der Aufrufliste
    fn name_of(&self, shared: &Shared, knowledge: &Knowledge, address: u64) -> String {
        let Some(found) = self.modules.resolve(address) else {
            return String::new();
        };
        let offset = found.offset;
        match found.module {
            Module::Game => {
                let version = self.game_version(shared);
                let name = knowledge.find(&version).and_then(|v| v.name_at(offset));
                format!("main+{offset:#x} {}", name.unwrap_or_default())
            }
            Module::Mod => format!("Mod+{offset:#x}"),
            Module::Other(name) => format!("{name}+{offset:#x}"),
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        project: Option<&Mod>,
        knowledge: &Knowledge,
        commands: &mut Vec<Command>,
    ) {
        if self.programs.is_none() && self.finding.is_none() {
            let detector = Detector {
                folders: shared.folders.clone(),
                overrides: shared.settings.tool_paths.clone(),
                tested: shared.settings.tested_tools.clone(),
            };
            let tools = shared.tools.clone();
            self.finding = Some(Job::start(ui.ctx(), move |_| {
                let find = |id| detector.detect(tools.get(id)?).path;
                Programs {
                    ryujinx: find(ToolId::Ryujinx),
                    eden: find(ToolId::Eden),
                    devkit: find(ToolId::Devkitpro),
                }
            }));
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.start_ui(ui, shared, project);
                if let Some(e) = &self.error {
                    ui.colored_label(BAD, e);
                }
                self.crash_ui(ui, shared, project, knowledge, commands);
                CollapsingHeader::new("Installed mods").show(ui, |ui| self.mods_ui(ui));
                CollapsingHeader::new("Debugger (GDB)")
                    .show(ui, |ui| self.debugger_ui(ui, shared, project, knowledge));
                CollapsingHeader::new("Copy to the Switch (FTP)")
                    .show(ui, |ui| self.ftp_ui(ui, shared, project));
                self.log_ui(ui, shared, project, knowledge);
            });
    }

    fn start_ui(&mut self, ui: &mut Ui, shared: &mut Shared, project: Option<&Mod>) {
        let before = shared.settings.test_in_eden;
        ui.horizontal_wrapped(|ui| {
            let eden = &mut shared.settings.test_in_eden;
            ui.radio_value(eden, false, "Ryujinx");
            ui.radio_value(eden, true, "Eden");
            let emulator = Self::emulator(shared);
            let version = shared.settings.game().map(|g| g.version.clone());
            let version = version.unwrap_or_default();
            let file = shared.settings.game_files.get(&version).cloned();
            match self.program(shared) {
                Some(program) => {
                    let text = match &file {
                        Some(_) => format!("Start game {version}"),
                        None => format!("Open {}", emulator.name()),
                    };
                    if ui.button(text).clicked() {
                        match emulator.start(&program, file.as_deref()) {
                            Ok(()) => self.follow(shared),
                            Err(e) => self.error = Some(format!("{}: {e}", program.display())),
                        }
                    }
                }
                None if self.finding.is_some() => _ = ui.spinner(),
                None => {
                    let text = format!("{} is missing, see Tools", emulator.name());
                    ui.colored_label(WARNING, text);
                }
            }
            if ui.button("Show newest log").clicked() {
                self.follow(shared);
            }
            if ui.button(format!("Game file for {version} …")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Game", &["nsp", "xci"])
                    .pick_file()
            {
                shared.settings.game_files.insert(version, path);
                shared.save();
            }
        });
        if before != shared.settings.test_in_eden {
            shared.save();
            self.follower = None;
        }
        ui.weak("You choose the game update in the emulator.");
        if let (Some(running), Some(project)) = (&self.running_version, project) {
            let targets = shared.targets(&project.root);
            if targets.is_some_and(|t| !t.contains(running)) {
                let text =
                    format!("The emulator is running {running}, the mod is not made for that.");
                ui.colored_label(WARNING, text);
            }
        }
    }

    fn crash_ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        knowledge: &Knowledge,
        commands: &mut Vec<Command>,
    ) {
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.address)
                    .hint_text("Crash address, e.g. subsdk9+0x1234")
                    .desired_width(260.0),
            );
            if ui.button("Find location").clicked() {
                match self.modules.find(&self.address) {
                    Some(a) => {
                        self.resolve(ui.ctx(), shared, project, knowledge, &a.module, a.offset);
                    }
                    None => self.error = Some("The address does not belong to a known module. Put the module name in front, for example main+0x9dcda4.".into()),
                }
            }
            if !self.resolved.is_empty() && ui.button("Clear").clicked() {
                self.resolved.clear();
            }
        });
        for entry in &self.resolved {
            match entry.offset {
                Some(offset) => {
                    if clickable(ui, RichText::new(&entry.title).underline()) {
                        commands.push(Command::Code(self.game_version(shared), offset));
                    }
                }
                None if entry.places.is_empty() => {
                    let text = format!(
                        "{}: no source line. Was the mod rebuilt since then?",
                        entry.title
                    );
                    ui.label(text);
                }
                None => _ = ui.label(&entry.title),
            }
            for place in &entry.places {
                let name = place.file.file_name().unwrap_or_default().to_string_lossy();
                let text = format!("    {name}, line {}, in {}", place.line, place.function);
                if clickable(ui, RichText::new(text).underline()) {
                    let target = Some((place.line - 1, 0));
                    commands.push(Command::Open(Source::File(place.file.clone()), target));
                }
            }
        }
    }

    fn mods_ui(&mut self, ui: &mut Ui) {
        if ui.button("Reload").clicked() || self.installed.is_none() {
            let folders = [
                ("Ryujinx", build::ryujinx_mods()),
                ("Eden", build::eden_mods()),
            ];
            let found = folders.into_iter().filter_map(|(name, folder)| {
                let (mods, collisions) = scan(&folder?);
                Some(Overview {
                    emulator: name,
                    mods,
                    collisions,
                })
            });
            self.installed = Some(found.collect());
        }
        for Overview {
            emulator,
            mods,
            collisions,
        } in self.installed.iter().flatten()
        {
            ui.strong(*emulator);
            if mods.is_empty() {
                ui.weak("No mods installed");
            }
            for m in mods {
                let modules = if m.modules.is_empty() {
                    String::new()
                } else {
                    format!(", {}", m.modules.join(", "))
                };
                ui.label(format!("{}: {} files{modules}", m.name, m.files));
            }
            for c in collisions.iter().take(30) {
                let text = format!("{} is in several mods: {}", c.file, c.mods.join(", "));
                ui.colored_label(WARNING, text);
            }
            if collisions.len() > 30 {
                ui.colored_label(WARNING, format!("… and {} more", collisions.len() - 30));
            }
        }
        ui.weak("The editor cannot see whether a mod is disabled in the emulator.");
    }

    fn debugger_ui(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        project: Option<&Mod>,
        knowledge: &Knowledge,
    ) {
        let Some(state) = self.debugger.as_ref().map(Debugger::state) else {
            ui.label("In Ryujinx, the GDB stub must be enabled under Settings, Debug.");
            ui.horizontal(|ui| {
                ui.label("Port");
                let port = ui.add(eframe::egui::DragValue::new(&mut shared.settings.gdb_port));
                if port.lost_focus() || port.drag_stopped() {
                    shared.save();
                }
                if ui.button("Connect").clicked() {
                    let port = shared.settings.gdb_port;
                    self.debugger = Some(Debugger::connect(ui.ctx(), port));
                }
            });
            return;
        };
        if let Some(e) = &state.error {
            ui.colored_label(BAD, e);
        }
        if state.ended {
            if ui.button("Close").clicked() {
                self.debugger = None;
            }
            return;
        }
        if !state.is_connected {
            ui.spinner();
            return;
        }
        let mut action = None;
        ui.horizontal(|ui| {
            if state.is_running {
                if ui.button("Pause").clicked() {
                    action = Some(Action::Pause);
                }
            } else {
                if ui.button("Continue").clicked() {
                    action = Some(Action::Resume);
                }
                if ui.button("Step").clicked() {
                    action = Some(Action::Step);
                }
                let over = ui
                    .button("Step over")
                    .on_hover_text("Runs called functions at once");
                if over.clicked() {
                    action = Some(Action::Over);
                }
                let out = ui
                    .button("Step out")
                    .on_hover_text("Runs until this function returns");
                if out.clicked() {
                    action = Some(Action::Out);
                }
                ComboBox::from_label("Thread")
                    .selected_text(&state.thread)
                    .show_ui(ui, |ui| {
                        for id in &state.threads {
                            if ui.selectable_label(*id == state.thread, id).clicked() {
                                action = Some(Action::Thread(id.clone()));
                            }
                        }
                    });
            }
            if ui.button("Disconnect").clicked() {
                self.debugger = None;
            }
        });
        if !self.modules.is_located() {
            ui.colored_label(
                WARNING,
                "The module locations are still unknown. Open the matching log.",
            );
        }
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.breakpoint)
                    .hint_text("Breakpoint: main+0x9dcda4, subsdk9+0x… or symbol name"),
            );
            ui.add(
                TextEdit::singleline(&mut self.condition)
                    .hint_text("only if, like w1 == 5 && f32[x0+0x10] > 1"),
            );
            if ui.button("Set").clicked() {
                match self.address_of(shared, knowledge, &self.breakpoint) {
                    Some(address) => {
                        let point = Breakpoint {
                            address,
                            names: self.names(shared, knowledge, &self.condition),
                            condition: self.condition.clone(),
                            hits: 0,
                        };
                        action = Some(Action::Breakpoint(point, true));
                    }
                    None => self.error = Some("This breakpoint is unknown.".into()),
                }
            }
        });
        for point in &state.breakpoints {
            ui.horizontal(|ui| {
                if ui.small_button("Remove").clicked() {
                    action = Some(Action::Breakpoint(point.clone(), false));
                }
                let name = self.name_of(shared, knowledge, point.address);
                let mut text = format!("{:#x} {name}", point.address);
                if !point.condition.is_empty() {
                    text += &format!("  if {}", point.condition);
                }
                ui.monospace(text);
                ui.weak(format!("{} hits", point.hits));
            });
        }
        CollapsingHeader::new("Live")
            .default_open(true)
            .show(ui, |ui| {
                if !self.is_live() {
                    ui.weak("Needs the module locations from the log.");
                } else if let Some(wish) = self.cheats.ui(ui, &state) {
                    self.wish(wish);
                }
            });
        self.memory_ui(ui, shared, knowledge, &state, &mut action);
        if let (Some(debugger), Some(action)) = (&self.debugger, action) {
            debugger.send(action);
        }
        if state.is_running {
            return;
        }
        let mut wanted = None;
        ui.strong("Call stack");
        for address in &state.backtrace {
            let text = format!("{address:#x} {}", self.name_of(shared, knowledge, *address));
            if clickable(ui, RichText::new(text).monospace()) {
                wanted = self.modules.resolve(*address);
            }
        }
        if let Some(a) = wanted {
            self.resolve(ui.ctx(), shared, project, knowledge, &a.module, a.offset);
        }
        if let Some(registers) = &state.registers {
            ui.strong("Registers");
            let names = (0..31).map(|i| format!("x{i}"));
            let values = names.zip(registers.x.iter().copied());
            let special = [
                ("sp".to_owned(), registers.sp),
                ("pc".to_owned(), registers.pc),
            ];
            let all: Vec<_> = values.chain(special).collect();
            for row in all.chunks(3) {
                let row = row.iter().map(|(n, v)| format!("{n:>3} {v:016x}"));
                ui.monospace(row.collect::<Vec<_>>().join("  "));
            }
        }
    }

    /// Wo Link gerade ist, falls das Spiel verbunden ist
    pub fn link(&self) -> Option<[f32; 3]> {
        self.debugger.as_ref()?.state().live?.position
    }

    pub fn is_live(&self) -> bool {
        let state = self.debugger.as_ref().map(Debugger::state);
        state.is_some_and(|s| s.is_connected) && self.modules.base(&Module::Game).is_some()
    }

    pub fn wish(&mut self, wish: Wish) {
        let base = self.modules.base(&Module::Game);
        if let (Some(debugger), Some(base)) = (&self.debugger, base) {
            debugger.send(Action::Live(base, wish));
        }
    }

    /// Schaut jede Sekunde nach, auch wenn gerade nur die Karte offen ist.
    fn keep_looking(&mut self, ctx: &Context) {
        if !self.cheats.follow || !self.is_live() {
            return;
        }
        let running = self.debugger.as_ref().is_some_and(|d| d.state().is_running);
        let due = self
            .cheats
            .last
            .is_none_or(|l| l.elapsed() > Duration::from_secs(1));
        if running && due {
            self.cheats.last = Some(Instant::now());
            self.wish(Wish::Look);
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Werte beobachten, Speicher ansehen und ändern
    fn memory_ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        knowledge: &Knowledge,
        state: &Snapshot,
        action: &mut Option<Action>,
    ) {
        ui.strong("Values");
        let before = self.values.len();
        let mut removed = None;
        for (i, text) in self.values.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("Remove").clicked() {
                    removed = Some(i);
                }
                ui.monospace(text);
                match state.values.iter().find(|v| v.0 == *text).map(|v| &v.1) {
                    Some(Ok(value)) => _ = ui.monospace(value),
                    Some(Err(e)) => _ = ui.colored_label(BAD, e),
                    None => _ = ui.weak("shown at the next stop"),
                }
            });
        }
        if let Some(i) = removed {
            self.values.remove(i);
        }
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.new_value)
                .hint_text("x0, u32[x0+0x10], f32[symbol] or [sp]");
            let label = ui.label("Value");
            ui.add(field).labelled_by(label.id);
            let new = self.new_value.trim();
            if ui.button("Add").clicked()
                && !new.is_empty()
                && !self.values.iter().any(|v| v == new)
            {
                self.values.push(new.into());
                self.new_value.clear();
            }
        });
        if self.values.len() != before {
            let names = self.names(shared, knowledge, &self.values.join(" + "));
            *action = Some(Action::Values(self.values.clone(), names));
        }

        ui.strong("Memory");
        ui.horizontal(|ui| {
            let label = ui.label("Address");
            let field = TextEdit::singleline(&mut self.memory).hint_text("[x0] or 0x80004000");
            ui.add(field).labelled_by(label.id);
            if ui.button("Show").clicked() {
                let names = self.names(shared, knowledge, &self.memory);
                *action = Some(Action::Memory(self.memory.clone(), names));
            }
            if let Some((at, _)) = &state.memory {
                for (text, to) in [("Up", at.wrapping_sub(256)), ("Down", at.wrapping_add(256))] {
                    if ui.button(text).clicked() {
                        let names = Names::default();
                        *action = Some(Action::Memory(format!("{to:#x}"), names));
                    }
                }
            }
        });
        if let Some((at, data)) = &state.memory {
            for (i, row) in data.chunks(16).enumerate() {
                let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                let plain = |b: &u8| {
                    if (32..127).contains(b) {
                        *b as char
                    } else {
                        '.'
                    }
                };
                let text: String = row.iter().map(plain).collect();
                ui.monospace(format!(
                    "{:012x}  {}  {text}",
                    at + i as u64 * 16,
                    hex.join(" ")
                ));
            }
        }
        ui.horizontal_wrapped(|ui| {
            let write = &mut self.write;
            ComboBox::from_id_salt("zahlenart")
                .selected_text(write.kind)
                .width(50.0)
                .show_ui(ui, |ui| {
                    for (kind, _) in KINDS {
                        ui.selectable_value(&mut write.kind, kind, kind);
                    }
                });
            let to = TextEdit::singleline(&mut write.to).hint_text("address or register");
            ui.add(to.desired_width(160.0));
            ui.label("=");
            let value = TextEdit::singleline(&mut write.value).hint_text("new value");
            ui.add(value.desired_width(100.0));
            if ui.button("Write").clicked() {
                let write = &self.write;
                let both = format!("{} + {}", write.to, write.value);
                *action = Some(Action::Write {
                    to: write.to.clone(),
                    kind: write.kind,
                    value: write.value.clone(),
                    names: self.names(shared, knowledge, &both),
                });
            }
            ui.separator();
            ui.label("Stop when it is");
            for (kind, text) in [
                (Watch::Write, "written"),
                (Watch::Read, "read"),
                (Watch::Both, "either"),
            ] {
                ui.selectable_value(&mut self.write.watch, kind, text);
            }
            let watch = ui.button("Watch").on_hover_text(
                "Stops as soon as the game touches this address. Not every emulator can do that.",
            );
            if watch.clicked() {
                let size = KINDS.iter().find(|k| k.0 == self.write.kind);
                let size = size.map_or(4, |k| k.1 as u64);
                match self.address_of(shared, knowledge, &self.write.to) {
                    Some(at) => *action = Some(Action::Watch(at, size, self.write.watch, true)),
                    None => self.error = Some("Watching needs a plain address or a symbol.".into()),
                }
            }
        });
        for (at, size, kind) in &state.watches {
            ui.horizontal(|ui| {
                if ui.small_button("Remove").clicked() {
                    *action = Some(Action::Watch(*at, *size, *kind, false));
                }
                ui.monospace(format!("{at:#x}, {size} bytes"));
            });
        }
    }

    /// Schaut alle Symbole nach, die in einem Ausdruck stehen.
    fn names(&self, shared: &Shared, knowledge: &Knowledge, text: &str) -> Names {
        let words = expression::words(text).into_iter();
        words
            .filter_map(|w| {
                let at = self.address_of(shared, knowledge, &w)?;
                Some((w, at))
            })
            .collect()
    }

    fn address_of(&self, shared: &Shared, knowledge: &Knowledge, text: &str) -> Option<u64> {
        let text = text.trim();
        if let Some(hex) = text.strip_prefix("0x") {
            return u64::from_str_radix(hex, 16).ok();
        }
        // nur der name vom modul meint seinen anfang
        if let Some(found) = self.modules.find(&format!("{text}+0x0")) {
            return self.modules.base(&found.module);
        }
        if let Some(found) = self.modules.find(text) {
            return Some(self.modules.base(&found.module)? + u64::from(found.offset));
        }
        let version = knowledge.find(&self.game_version(shared))?;
        let offset = version.offset_of(text)?;
        Some(self.modules.base(&Module::Game)? + u64::from(offset))
    }

    fn ftp_ui(&mut self, ui: &mut Ui, shared: &mut Shared, project: Option<&Mod>) {
        let ftp = &mut shared.settings.ftp;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Address");
            let host = TextEdit::singleline(&mut ftp.host).hint_text("192.168.…");
            changed |= ui.add(host.desired_width(140.0)).lost_focus();
            ui.label("Port");
            changed |= ui
                .add(eframe::egui::DragValue::new(&mut ftp.port))
                .lost_focus();
            ui.label("User");
            changed |= ui
                .add(TextEdit::singleline(&mut ftp.user).desired_width(100.0))
                .lost_focus();
            ui.label("Password");
            let field = TextEdit::singleline(&mut self.password).password(true);
            ui.add(field.desired_width(100.0));
        });
        let target = format!("/atmosphere/contents/{TITLE_ID}");
        ui.weak(format!(
            "Target: {target}. All mods share that folder, files with the same name are replaced. The password is not saved."
        ));
        let ftp = ftp.clone();
        if changed {
            shared.save();
        }
        if let Some(job) = &self.upload {
            let progress = job.control.progress();
            let bar = ProgressBar::new(progress.fraction.unwrap_or(0.0));
            ui.add(bar.text(progress.text));
            if ui.button("Cancel").clicked() {
                job.control.cancel();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        match &self.uploaded {
            Some(Ok(count)) => _ = ui.colored_label(GOOD, format!("{count} files copied.")),
            Some(Err(e)) => _ = ui.colored_label(BAD, e),
            None => {}
        }
        let ready = project.filter(|_| !ftp.host.trim().is_empty());
        ui.add_enabled_ui(ready.is_some(), |ui| {
            if ui.button("Copy built mod").clicked()
                && let Some(project) = ready
            {
                let (dist, password) = (project.dist(), self.password.clone());
                self.uploaded = None;
                self.upload = Some(Job::start(ui.ctx(), move |control| {
                    let login = Ftp::login(ftp.host.trim(), ftp.port, &ftp.user, &password);
                    let mut connection =
                        login.map_err(|e| format!("No connection to the Switch: {e}"))?;
                    connection.upload(&dist, &target, control)
                }));
            }
        });
    }

    fn log_ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        knowledge: &Knowledge,
    ) {
        ui.separator();
        let Some(follower) = &self.follower else {
            ui.weak("The emulator log appears here.");
            return;
        };
        let file = follower.path.file_name().unwrap_or_default();
        ui.horizontal(|ui| {
            if let Some(project) = project {
                ui.checkbox(&mut self.only_mod, format!("Only {}", project.name));
            }
            ui.add(TextEdit::singleline(&mut self.filter).hint_text("Filter"));
            ui.weak(file.to_string_lossy());
        });
        let state = (self.lines.len(), self.filter.clone(), self.only_mod);
        if self.filtered.as_ref() != Some(&state) {
            let name = project
                .filter(|_| self.only_mod)
                .map(|p| p.name.to_lowercase());
            let filter = self.filter.to_lowercase();
            let wanted = |l: &Line| {
                let text = l.text.to_lowercase();
                // adressen in eigenen code will man immer sehen
                let own = matches!(l.address, Some((Module::Mod, _)));
                text.contains(&filter) && name.as_ref().is_none_or(|n| own || text.contains(n))
            };
            let all = self.lines.iter().enumerate();
            self.shown = all.filter(|(_, l)| wanted(l)).map(|(i, _)| i).collect();
            self.filtered = Some(state);
        }
        let height = ui.text_style_height(&TextStyle::Monospace);
        let mut wanted = None;
        ScrollArea::both()
            .id_salt("log")
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(260.0))
            .stick_to_bottom(true)
            .show_rows(ui, height, self.shown.len(), |ui, range| {
                for i in &self.shown[range] {
                    let line = &self.lines[*i];
                    let text = RichText::new(line.text.replace('\t', "  ")).monospace();
                    if line.address.is_some() {
                        if clickable(ui, text.color(WARNING).underline()) {
                            wanted.clone_from(&line.address);
                        }
                    } else {
                        let color = if line.text.contains("|E|") {
                            Some(BAD)
                        } else {
                            None
                        };
                        let text = color.map_or(text.clone(), |c| text.color(c));
                        ui.add(Label::new(text).extend());
                    }
                }
            });
        if let Some((module, offset)) = wanted {
            self.resolve(ui.ctx(), shared, project, knowledge, &module, offset);
        }
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;
    use crate::live::Live;

    #[test]
    fn live_buttons_ask_for_the_right_things() {
        let live = Live {
            position: Some([1.0, 2.0, 3.0]),
            hour: Some(12.5),
            ..Live::default()
        };
        let state = Snapshot {
            live: Some(live),
            ..Snapshot::default()
        };
        let start = (Cheats::default(), Vec::new());
        let mut w = Harness::new_ui_state(
            move |ui, (cheats, all): &mut (Cheats, Vec<Wish>)| {
                all.extend(cheats.ui(ui, &state));
            },
            start,
        );
        for name in [
            "Take his place",
            "Teleport Link",
            "Spawn it",
            "Set hour",
            "Rain",
        ] {
            w.get_by_label(name).click();
            w.run();
        }
        let wanted = [
            Wish::Teleport([1.0, 2.0, 3.0]),
            Wish::Spawn("Item_Fruit_A".into(), 1.0),
            Wish::Hour(12.0),
            Wish::Weather(2),
        ];
        assert_eq!(w.state().1, wanted);
        assert!(w.query_by_label_contains("12:30").is_some());
    }
}
