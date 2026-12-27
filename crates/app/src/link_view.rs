//! Effekt- und Tonverknüpfungen: links alle Nutzer, rechts der ausgewählte als Text
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{Button, Context, Panel, ScrollArea, TextEdit, Ui};
use formats::xlink::XLink;
use project::Workspace;

use crate::{
    editor::{CodeEditor, Language},
    shared::{BAD, GOOD},
};

struct Open {
    index: usize,
    editor: Box<CodeEditor>,
    /// Stand, der schon in der Datei steckt
    taken: u64,
    /// Stand, der schon geprüft ist, und was dabei rauskam
    checked: u64,
    error: Option<String>,
    touched: Instant,
}

impl Open {
    fn text(&self) -> String {
        self.editor.buffer.rope().to_string()
    }

    fn is_changed(&self) -> bool {
        self.editor.buffer.revision() != self.taken
    }
}

pub struct LinkView {
    link: XLink,
    names: HashMap<u32, String>,
    filter: String,
    /// Suchbegriff und Treffer
    found: Option<(String, Vec<usize>)>,
    open: Option<Open>,
    new_name: Option<String>,
    undo: Vec<XLink>,
    revision: u64,
    saved: u64,
    message: Option<Result<String, String>>,
    pub read_only: bool,
}

impl LinkView {
    pub fn new(data: &[u8], workspace: Option<&Workspace>) -> Result<Self, String> {
        let link = XLink::open(data).map_err(|e| e.to_string())?;
        // die datei kennt nur prüfsummen, meistens steckt der name vom actor dahinter
        let actors = workspace.and_then(|w| w.list("Pack/Actor").ok());
        let names = actors.into_iter().flatten().filter_map(|entry| {
            let name = entry.path.name().split('.').next()?.to_owned();
            Some((formats::xlink::hash(&name), name))
        });
        Ok(Self {
            link,
            names: names.collect(),
            filter: String::new(),
            found: None,
            open: None,
            new_name: None,
            undo: Vec::new(),
            revision: 0,
            saved: 0,
            message: None,
            read_only: false,
        })
    }

    pub fn change(&mut self, data: &[u8]) -> Result<(), String> {
        let link = XLink::open(data).map_err(|e| e.to_string())?;
        self.remember(link);
        self.open = None;
        Ok(())
    }

    fn remember(&mut self, link: XLink) {
        self.undo.push(std::mem::replace(&mut self.link, link));
        if self.undo.len() > 10 {
            self.undo.remove(0);
        }
        self.revision += 1;
        self.found = None;
    }

    fn typed(&self) -> u64 {
        let open = self.open.as_ref();
        open.map_or(0, |o| o.editor.buffer.revision() - o.taken)
    }

    pub fn revision(&self) -> u64 {
        self.revision << 32 | self.typed()
    }

    pub fn is_modified(&self) -> bool {
        self.revision() != self.saved
    }

    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }

    pub fn status(&self) -> String {
        format!("XLNK   {} entries", self.link.users().len())
    }

    /// Fertige Datei, der offene Text ist mit drin.
    pub fn data(&self) -> Result<Vec<u8>, String> {
        let text = |e: formats::Error| e.to_string();
        match self.open.as_ref().filter(|o| o.is_changed()) {
            None => self.link.to_bytes().map_err(text),
            Some(open) => {
                let mut link = self.link.clone();
                let name = self.name(open.index);
                link.set_text(open.index, &open.text())
                    .map_err(|e| format!("{name}: {e}"))?;
                link.to_bytes().map_err(text)
            }
        }
    }

    fn name(&self, index: usize) -> String {
        let Some(user) = self.link.users().get(index) else {
            return String::new();
        };
        match self.names.get(&user.hash) {
            Some(name) => name.clone(),
            None => format!("{:#010x}", user.hash),
        }
    }

    /// Übernimmt den offenen Text, false heißt da ist noch ein Fehler drin.
    fn take(&mut self) -> bool {
        let Some(open) = self.open.as_ref().filter(|o| o.is_changed()) else {
            return true;
        };
        let mut link = self.link.clone();
        match link.set_text(open.index, &open.text()) {
            Ok(()) => {
                let now = open.editor.buffer.revision();
                self.remember(link);
                if let Some(open) = &mut self.open {
                    open.taken = now;
                }
                true
            }
            Err(e) => {
                self.message = Some(Err(format!("Fix this first: {e}")));
                false
            }
        }
    }

    fn show(&mut self, ctx: &Context, index: usize) {
        if !self.take() {
            return;
        }
        self.message = None;
        match self.link.to_text(index) {
            Ok(text) => {
                let mut editor = Box::new(CodeEditor::new(ctx, &text, Language::Yaml));
                editor.read_only = self.read_only;
                let revision = editor.buffer.revision();
                self.open = Some(Open {
                    index,
                    editor,
                    taken: revision,
                    checked: revision,
                    error: None,
                    touched: Instant::now(),
                });
            }
            Err(e) => self.message = Some(Err(e.to_string())),
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        let label = ui.label("Filter by actor name");
        ui.add(TextEdit::singleline(&mut self.filter).desired_width(f32::INFINITY))
            .labelled_by(label.id);
        let filter = self.filter.trim().to_lowercase();
        if self.found.as_ref().is_none_or(|f| f.0 != filter) {
            // auch namen, die kein actor sind, kann man genau eintippen
            let exact = self.link.find(self.filter.trim());
            if let Some(index) = exact {
                let hash = self.link.users()[index].hash;
                let name = self.filter.trim().to_owned();
                self.names.entry(hash).or_insert(name);
            }
            let mut hits: Vec<(bool, String, usize)> = (0..self.link.users().len())
                .map(|i| (self.name(i), i))
                .filter(|(name, _)| name.to_lowercase().contains(&filter))
                .map(|(name, i)| (name.starts_with("0x"), name, i))
                .collect();
            hits.sort();
            self.found = Some((filter, hits.into_iter().map(|h| h.2).collect()));
        }
        let hits = self.found.as_ref().map(|f| f.1.clone()).unwrap_or_default();
        let height = ui.spacing().interact_size.y;
        let mut target = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, height, hits.len(), |ui, range| {
                for i in &hits[range] {
                    let selected = self.open.as_ref().is_some_and(|o| o.index == *i);
                    if ui.selectable_label(selected, self.name(*i)).clicked() {
                        target = Some(*i);
                    }
                }
            });
        if let Some(target) = target {
            self.show(ui.ctx(), target);
        }
    }

    fn tools(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            let index = self.open.as_ref().map(|o| o.index);
            if let Some(index) = index {
                ui.strong(self.name(index));
            }
            let can = index.is_some() && !self.read_only;
            let hint =
                "The copy starts with the same effects and sounds, for example for a new actor";
            let copy = ui.add_enabled(can, Button::new("Copy for another actor …"));
            if copy.on_hover_text(hint).clicked() {
                self.new_name = Some(String::new());
            }
            if ui.add_enabled(can, Button::new("Remove")).clicked()
                && let Some(index) = index
            {
                let mut link = self.link.clone();
                link.remove(index);
                self.remember(link);
                self.open = None;
            }
            let undo = ui.add_enabled(!self.undo.is_empty(), Button::new("Undo last step"));
            if undo.clicked()
                && let Some(old) = self.undo.pop()
            {
                self.link = old;
                self.revision += 1;
                self.found = None;
                let index = self.open.take().map(|o| o.index);
                if let Some(index) = index {
                    self.show(&ctx, index);
                }
            }
        });
        let Some(mut name) = self.new_name.take() else {
            return;
        };
        let (mut add, mut keep) = (false, true);
        ui.horizontal(|ui| {
            let label = ui.label("Name of the new actor");
            ui.add(TextEdit::singleline(&mut name).desired_width(240.0))
                .labelled_by(label.id);
            add = ui.button("Add").clicked();
            keep = !ui.button("Cancel").clicked();
        });
        if add
            && self.take()
            && let Some(like) = self.open.as_ref().map(|o| o.index)
        {
            let mut link = self.link.clone();
            match link.add(name.trim(), like) {
                Ok(index) => {
                    self.remember(link);
                    self.names
                        .insert(formats::xlink::hash(name.trim()), name.trim().to_owned());
                    self.open = None;
                    self.show(&ctx, index);
                    self.message = Some(Ok("Added".into()));
                    keep = false;
                }
                Err(e) => self.message = Some(Err(e.to_string())),
            }
        }
        self.new_name = keep.then_some(name);
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        Panel::left("nutzer")
            .resizable(true)
            .default_size(280.0)
            .show(ui, |ui| self.list(ui));
        self.tools(ui);
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
        let Some(open) = &mut self.open else {
            ui.weak("Choose an entry on the left.");
            return;
        };
        let now = open.editor.buffer.revision();
        if now != open.checked {
            const PAUSE: Duration = Duration::from_millis(400);
            if ui.input(|i| {
                i.events
                    .iter()
                    .any(|e| !matches!(e, eframe::egui::Event::PointerMoved(_)))
            }) {
                open.touched = Instant::now();
            }
            if open.touched.elapsed() >= PAUSE {
                let mut link = self.link.clone();
                let result = link.set_text(open.index, &open.text());
                open.error = result.err().map(|e| e.to_string());
                open.checked = now;
                if open.error.is_none() {
                    self.message = None;
                }
            } else {
                ui.ctx().request_repaint_after(PAUSE);
            }
        }
        if let Some(error) = &open.error {
            ui.colored_label(BAD, error);
        }
        open.editor.ui(ui);
    }
}
