use std::{collections::BTreeMap, path::PathBuf};

use eframe::egui::{Context, Frame, Id, Modal, ProgressBar, RichText, ScrollArea, Ui};
use toolchain::{Detector, Found, Offer, State, Tool, ToolError, ToolId, install, look_up, verify};

use crate::{
    jobs::Job,
    shared::{BAD, GOOD, Shared, WARNING, title},
};

type Offers = Vec<(ToolId, Result<Offer, String>)>;
type Installed = Vec<(ToolId, Result<(), ToolError>)>;

enum Flow {
    Idle,
    LookingUp(Job<Offers>),
    Confirm { offers: Offers, accepted: bool },
    Installing(Job<Installed>),
}

struct Test {
    id: ToolId,
    signature: String,
    job: Job<Result<String, ToolError>>,
}

pub struct ToolsPage {
    found: Vec<Found>,
    scan: Option<Job<Vec<Found>>>,
    scanned: bool,
    flow: Flow,
    test: Option<Test>,
    waiting: Vec<ToolId>,
    fresh: Vec<ToolId>,
    messages: BTreeMap<ToolId, Result<String, String>>,
}

impl Default for ToolsPage {
    fn default() -> Self {
        Self {
            found: Vec::new(),
            scan: None,
            scanned: false,
            flow: Flow::Idle,
            test: None,
            waiting: Vec::new(),
            fresh: Vec::new(),
            messages: BTreeMap::new(),
        }
    }
}

impl ToolsPage {
    pub fn is_installing(&self) -> bool {
        matches!(self.flow, Flow::Installing(_))
    }

    pub fn rescan(&mut self, ctx: &Context, shared: &Shared) {
        let detector = Detector {
            folders: shared.folders.clone(),
            overrides: shared.settings.tool_paths.clone(),
            tested: shared.settings.tested_tools.clone(),
        };
        let tools = shared.tools.tools.clone();
        self.scan = Some(Job::start(ctx, move |_| detector.detect_all(&tools)));
        self.scanned = true;
    }

    /// Läuft in jedem Bild, damit Installationen auch auf anderen Seiten weitergehen.
    pub fn update(&mut self, ctx: &Context, shared: &mut Shared) {
        if let Some(result) = self.scan.as_ref().and_then(Job::poll) {
            self.scan = None;
            match result {
                Ok(found) => self.found = found,
                Err(_) => shared.notices.push("The tool search crashed.".into()),
            }
            self.after_install(ctx, shared);
            // der ghidra-test dauert nur ne sekunde, den muss keiner von hand starten
            let untested = self
                .found_for(shared, ToolId::Ghidra)
                .is_some_and(|f| f.state == State::Found);
            if untested
                && !self.messages.contains_key(&ToolId::Ghidra)
                && !self.waiting.contains(&ToolId::Ghidra)
            {
                self.waiting.push(ToolId::Ghidra);
            }
        }
        self.update_flow(ctx, shared);
        self.update_test(ctx, shared);
        let installing = matches!(self.flow, Flow::LookingUp(_) | Flow::Installing(_));
        if installing || self.test.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn after_install(&mut self, ctx: &Context, shared: &Shared) {
        let mut follow_up = Vec::new();
        for id in std::mem::take(&mut self.fresh) {
            let Some(found) = self.found_for(shared, id) else {
                continue;
            };
            match &found.state {
                State::Found if id.needs_real_test() => self.waiting.push(id),
                // frisch installiertes python hat noch keine pakete
                State::Incomplete(_) if id == ToolId::Python => follow_up.push(id),
                State::Ready | State::Found => {}
                _ => {
                    let text =
                        "Not found after installing. Please use “Check again” or choose the path.";
                    self.messages.insert(id, Err(text.into()));
                }
            }
        }
        if !follow_up.is_empty() && matches!(self.flow, Flow::Idle) {
            self.look_up(ctx, shared, &follow_up);
        }
    }

    fn update_flow(&mut self, ctx: &Context, shared: &Shared) {
        match &self.flow {
            Flow::LookingUp(job) => {
                if let Some(result) = job.poll() {
                    self.flow = match result {
                        Ok(offers) => Flow::Confirm {
                            offers,
                            accepted: false,
                        },
                        Err(_) => Flow::Idle,
                    };
                }
            }
            Flow::Installing(job) => {
                if let Some(result) = job.poll() {
                    self.flow = Flow::Idle;
                    for (id, result) in result.unwrap_or_default() {
                        match result {
                            Ok(()) => {
                                self.messages.insert(id, Ok("Installed".into()));
                                self.fresh.push(id);
                            }
                            Err(e) => _ = self.messages.insert(id, Err(e.to_string())),
                        }
                    }
                    self.rescan(ctx, shared);
                }
            }
            _ => {}
        }
    }

    fn update_test(&mut self, ctx: &Context, shared: &mut Shared) {
        if let Some(test) = &self.test
            && let Some(result) = test.job.poll()
        {
            let (id, signature) = (test.id, test.signature.clone());
            let result = match result {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(_) => Err("The test crashed".into()),
            };
            let tested = &mut shared.settings.tested_tools;
            if result.is_ok() {
                tested.insert(id.key().into(), signature);
            } else {
                tested.remove(id.key());
            }
            self.messages.insert(id, result);
            self.test = None;
            shared.save();
            self.rescan(ctx, shared);
        }
        if self.test.is_none()
            && self.scan.is_none()
            && let Some(id) = self.waiting.pop()
        {
            self.start_test(ctx, shared, id);
        }
    }

    fn start_test(&mut self, ctx: &Context, shared: &Shared, id: ToolId) {
        let Some(found) = self.found_for(shared, id) else {
            return;
        };
        let Some(path) = found.path.clone() else {
            return;
        };
        let signature = found.signature();
        let jdk = self
            .found_for(shared, ToolId::Jdk)
            .filter(|f| f.is_usable())
            .and_then(|f| f.path.clone());
        let template = shared.template();
        self.messages.remove(&id);
        self.test = Some(Test {
            id,
            signature,
            job: Job::start(ctx, move |control| {
                verify(id, &path, jdk.as_deref(), template.as_deref(), control)
            }),
        });
    }

    fn found_for(&self, shared: &Shared, id: ToolId) -> Option<&Found> {
        let index = shared.tools.tools.iter().position(|t| t.id == id)?;
        self.found.get(index)
    }

    fn look_up(&mut self, ctx: &Context, shared: &Shared, ids: &[ToolId]) {
        let work: Vec<(Tool, Found)> = shared
            .tools
            .tools
            .iter()
            .cloned()
            .zip(self.found.iter().cloned())
            .filter(|(t, _)| ids.contains(&t.id))
            .collect();
        for id in ids {
            self.messages.remove(id);
        }
        let folders = shared.folders.clone();
        self.flow = Flow::LookingUp(Job::start(ctx, move |control| {
            work.iter()
                .map(|(tool, found)| {
                    let offer = look_up(tool, found, &folders, control);
                    (tool.id, offer.map_err(|e| format!("{}: {e}", tool.name)))
                })
                .collect()
        }));
    }

    pub fn ui(&mut self, ui: &mut Ui, shared: &mut Shared) {
        if !self.scanned {
            self.rescan(ui.ctx(), shared);
        }
        title(ui, "Tools");
        ui.label("You only need devkitPro for C++ mods. If you only edit game files, you need nothing here.");
        ui.add_space(6.0);

        let idle = matches!(self.flow, Flow::Idle) && self.test.is_none() && self.scan.is_none();
        let missing: Vec<ToolId> = shared
            .tools
            .tools
            .iter()
            .zip(&self.found)
            .filter(|(t, f)| !t.optional && t.source.is_some() && is_missing(f))
            .map(|(t, _)| t.id)
            .collect();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(idle && !missing.is_empty(), |ui| {
                if ui.button("Install everything missing").clicked() {
                    self.look_up(ui.ctx(), shared, &missing);
                }
            });
            ui.add_enabled_ui(idle, |ui| {
                if ui.button("Check again").clicked() {
                    self.rescan(ui.ctx(), shared);
                }
            });
            if self.scan.is_some() {
                ui.spinner();
                ui.label("Searching for tools …");
            }
        });
        self.progress(ui);
        ui.add_space(6.0);

        let rows: Vec<(Tool, Found)> = shared
            .tools
            .tools
            .iter()
            .cloned()
            .zip(self.found.iter().cloned())
            .collect();
        ScrollArea::vertical().show(ui, |ui| {
            for (tool, found) in &rows {
                Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.row(ui, shared, tool, found, idle);
                });
            }
        });
        self.confirm(ui.ctx(), shared);
    }

    fn row(&mut self, ui: &mut Ui, shared: &mut Shared, tool: &Tool, found: &Found, idle: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&tool.name).strong().size(15.0));
            if let Some(version) = &found.version {
                ui.label(version);
            }
            let real_test = tool.id.needs_real_test();
            match &found.state {
                State::Ready => ui.colored_label(GOOD, "ready"),
                State::Found if real_test => ui.colored_label(WARNING, "found, not tested yet"),
                State::Found => ui.colored_label(GOOD, "found"),
                State::Missing if tool.optional => ui.weak("missing (optional)"),
                State::Missing => ui.colored_label(BAD, "missing"),
                State::Outdated { minimum } => {
                    ui.colored_label(WARNING, format!("outdated, at least {minimum}"))
                }
                State::Incomplete(what) => ui.colored_label(WARNING, what),
                State::Broken(what) => ui.colored_label(BAD, what),
            };
        });
        ui.weak(&tool.purpose);
        if let Some(path) = &found.path {
            ui.weak(RichText::new(path.display().to_string()).small());
        }
        ui.add_enabled_ui(idle, |ui| {
            ui.horizontal(|ui| {
                if tool.source.is_some() && is_missing(found) && ui.button("Install").clicked() {
                    self.look_up(ui.ctx(), shared, &[tool.id]);
                }
                if ui.button("Choose path …").clicked()
                    && let Some(path) = pick(tool)
                {
                    let key = tool.id.key().to_owned();
                    shared.settings.tool_paths.insert(key, path);
                    shared.save();
                    self.rescan(ui.ctx(), shared);
                }
                if shared.settings.tool_paths.contains_key(tool.id.key())
                    && ui.button("Search automatically").clicked()
                {
                    shared.settings.tool_paths.remove(tool.id.key());
                    shared.save();
                    self.rescan(ui.ctx(), shared);
                }
                if tool.id.needs_real_test() && found.is_usable() && ui.button("Test").clicked() {
                    self.waiting.push(tool.id);
                }
            });
        });
        match self.messages.get(&tool.id) {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
    }

    fn progress(&mut self, ui: &mut Ui) {
        let control = match (&self.flow, &self.test) {
            (Flow::LookingUp(job), _) => &job.control,
            (Flow::Installing(job), _) => &job.control,
            (_, Some(test)) => &test.job.control,
            _ => return,
        };
        let progress = control.progress();
        ui.horizontal(|ui| {
            match progress.fraction {
                Some(f) => _ = ui.add(ProgressBar::new(f).desired_width(240.0).show_percentage()),
                None => _ = ui.spinner(),
            }
            ui.label(&progress.text);
            if ui.button("Cancel").clicked() {
                control.cancel();
            }
        });
    }

    fn confirm(&mut self, ctx: &Context, shared: &Shared) {
        let Flow::Confirm { offers, accepted } = &mut self.flow else {
            return;
        };
        let mut start = false;
        let mut close = false;
        let any = offers.iter().any(|(_, o)| o.is_ok());
        Modal::new(Id::unique("confirm_install")).show(ctx, |ui| {
            ui.set_max_width(620.0);
            title(ui, "This will be downloaded");
            ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (_, offer) in offers.iter() {
                    match offer {
                        Ok(offer) => describe(ui, offer),
                        Err(e) => _ = ui.colored_label(BAD, e),
                    }
                    ui.separator();
                }
            });
            if any {
                ui.checkbox(accepted, "I accept the licenses of the programs listed");
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(any && *accepted, |ui| {
                    start = ui.button("Download and install").clicked();
                });
                close = ui.button("Close").clicked();
            });
        });
        if start {
            let offers: Vec<Offer> = std::mem::take(offers)
                .into_iter()
                .filter_map(|(_, o)| o.ok())
                .collect();
            let folders = shared.folders.clone();
            self.flow = Flow::Installing(Job::start(ctx, move |control| {
                offers
                    .iter()
                    .map(|offer| (offer.id, install(offer, &folders, control)))
                    .collect()
            }));
        } else if close {
            self.flow = Flow::Idle;
        }
    }
}

fn is_missing(found: &Found) -> bool {
    matches!(
        found.state,
        State::Missing | State::Outdated { .. } | State::Incomplete(_)
    )
}

fn pick(tool: &Tool) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_title(format!("Choose {}", tool.name));
    if tool.id.is_folder() {
        dialog.pick_folder()
    } else {
        dialog.add_filter("Program", &["exe"]).pick_file()
    }
}

fn describe(ui: &mut Ui, offer: &Offer) {
    ui.label(RichText::new(&offer.name).strong());
    ui.label(format!("Version: {}", offer.version));
    ui.label(format!("Source: {}", offer.url));
    ui.label(match offer.size {
        Some(bytes) if bytes < 1_000_000 => format!("Size: {} KB", bytes / 1000),
        Some(bytes) => format!("Size: {} MB", bytes / 1_000_000),
        None => "Size: not stated by the provider".into(),
    });
    ui.label(format!("Target: {}", offer.target));
    if let Some(license) = &offer.license {
        ui.label(format!("License: {license}"));
    }
    if offer.sha256.is_none() && offer.id != ToolId::Python {
        ui.colored_label(WARNING, "The provider does not publish a checksum.");
    }
    if let Some(hint) = &offer.hint {
        ui.label(hint);
    }
}
