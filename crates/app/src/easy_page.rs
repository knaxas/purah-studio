use std::path::PathBuf;

use eframe::egui::{
    CollapsingHeader, ComboBox, Frame, RichText, ScrollArea, Slider, SliderClamping, TextEdit, Ui,
};
use project::{
    Mod,
    easy::{self, Added, BUTTONS, Kind, Param, RECIPES, Recipe, Value},
};

use crate::{
    document::Source,
    panels::Command,
    shared::{BAD, GOOD, Shared, WARNING},
};

/// Einsteiger-Bereich: fertige Funktionen anklicken statt selbst schreiben
#[derive(Default)]
pub struct Easy {
    root: Option<PathBuf>,
    added: Vec<Added>,
    /// Werte in der Oberfläche, bis sie in der Datei stehen
    values: Vec<Vec<Value>>,
    remove: Option<u32>,
    error: String,
}

enum Action {
    Add(&'static Recipe),
    Remove(u32),
}

impl Easy {
    pub fn refresh(&mut self) {
        // noch nicht geschriebene werte nicht wegwerfen
        if !self.is_pending() {
            self.root = None;
        }
    }

    fn is_pending(&self) -> bool {
        self.added
            .iter()
            .zip(&self.values)
            .any(|(a, v)| a.values != *v)
    }

    fn read(&mut self, project: &Mod) {
        self.added = easy::read(&project.root);
        self.values = self.added.iter().map(|a| a.values.clone()).collect();
        self.root = Some(project.root.clone());
    }

    /// Schreibt geänderte Werte in die easy.hpp.
    pub fn flush(&mut self, project: &Mod, unsaved: Option<&str>) -> Result<(), String> {
        if self.root.as_ref() != Some(&project.root) || !self.is_pending() {
            return Ok(());
        }
        check(unsaved)?;
        for (added, values) in self.added.iter().zip(&self.values) {
            if let Some(recipe) = added.recipe
                && added.values != *values
            {
                easy::update(&project.root, added.number, recipe, values)?;
            }
        }
        self.read(project);
        Ok(())
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        unsaved: Option<&str>,
        commands: &mut Vec<Command>,
    ) {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.content(ui, shared, project, unsaved, commands)
            });
    }

    fn content(
        &mut self,
        ui: &mut Ui,
        shared: &Shared,
        project: Option<&Mod>,
        unsaved: Option<&str>,
        commands: &mut Vec<Command>,
    ) {
        let Some(project) = project.filter(|p| p.has_code()) else {
            ui.label("Pick ready-made functions, set the numbers, press F5. No C++ needed.");
            ui.add_space(6.0);
            ui.label(if project.is_some() {
                "The open mod only has game files. The Easy Mode needs a mod with code."
            } else {
                "Start with a new mod or open one that has code."
            });
            if ui.button("New mod for the Easy Mode").clicked() {
                commands.push(Command::NewEasyMod);
            }
            return;
        };
        if self.root.as_ref() != Some(&project.root) {
            self.read(project);
        }
        let active = shared.settings.game().map(|g| g.version.as_str());
        let targets = shared.targets(&project.root);
        let target = targets.as_ref().and_then(|t| t.first());
        let version = target.map(String::as_str).or(active);
        if version.is_some_and(|v| !easy::VERSIONS.contains(&v)) {
            let text = format!(
                "These functions only work with the game versions {}. Your mod is set to {}, you can change that in the Mod menu.",
                easy::VERSIONS.join(" and "),
                version.unwrap_or_default()
            );
            ui.colored_label(WARNING, text);
        }

        ui.horizontal_wrapped(|ui| {
            if ui.button("Build and copy (F5)").clicked() {
                commands.push(Command::Build);
            }
            let header = project.root.join(easy::HEADER);
            let has_code = header.is_file();
            if ui
                .add_enabled(has_code, eframe::egui::Button::new("Show the code"))
                .clicked()
            {
                let line = easy::first_line(&project.root);
                commands.push(Command::Open(Source::File(header), Some((line, 0))));
            }
            if ui.button("Open main.cpp").clicked() {
                let main = project.root.join(easy::MAIN);
                commands.push(Command::Open(Source::File(main), None));
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(BAD, &self.error);
        }

        let mut action = None;
        ui.add_space(6.0);
        ui.strong("In your mod");
        if self.added.is_empty() {
            ui.weak("Nothing yet. Add a function below, then press F5 and start the game.");
        }
        for (added, values) in self.added.iter().zip(&mut self.values) {
            let removing = self.remove == Some(added.number);
            if let Some(a) = card(ui, added, values, removing) {
                action = Some(a);
            }
        }

        ui.add_space(8.0);
        ui.strong("Add a function");
        let mut group = "";
        for recipe in RECIPES {
            if recipe.group != group {
                group = recipe.group;
                ui.add_space(4.0);
                ui.label(RichText::new(group).color(GOOD));
            }
            ui.horizontal(|ui| {
                if ui.button("+").on_hover_text("Add to the mod").clicked() {
                    action = Some(Action::Add(recipe));
                }
                ui.label(recipe.name).on_hover_text(recipe.about);
            });
        }

        ui.add_space(8.0);
        CollapsingHeader::new("Where is my code?").show(ui, |ui| {
            ui.label("Code lives in the folder code/source/program of your mod.");
            ui.label("easy.hpp holds the functions from this page. Read it to see how they work.");
            ui.label("main.cpp starts everything. OnCalc runs 30 times per second, OnInput when buttons change, OnDraw when the screen is drawn. Your own code goes there.");
            ui.label("If you change a function in easy.hpp yourself, this page leaves it alone.");
        });

        match action {
            Some(Action::Add(recipe)) => {
                let values = self.free_buttons(recipe);
                let result = self
                    .flush(project, unsaved)
                    .and_then(|()| check(unsaved))
                    .and_then(|()| easy::add(&project.root, recipe, &values));
                self.done(project, result);
            }
            Some(Action::Remove(number)) => {
                let edited = |a: &Added| a.number == number && a.edited;
                if self.added.iter().any(edited) && self.remove != Some(number) {
                    self.remove = Some(number);
                } else {
                    let result = self
                        .flush(project, unsaved)
                        .and_then(|()| check(unsaved))
                        .and_then(|()| easy::remove(&project.root, number));
                    self.done(project, result);
                }
            }
            // beim ziehen am regler nicht jedes bild schreiben
            None => {
                let busy = ui.input(|i| i.pointer.any_down());
                if !busy && self.is_pending() {
                    let result = self.flush(project, unsaved);
                    self.error = result.err().unwrap_or_default();
                }
            }
        }
    }

    fn done(&mut self, project: &Mod, result: Result<(), String>) {
        self.remove = None;
        match result {
            Ok(()) => {
                self.error.clear();
                self.read(project);
            }
            Err(e) => self.error = e,
        }
    }

    /// Startwerte, aber mit Tasten, die noch keine andere Funktion benutzt
    fn free_buttons(&self, recipe: &Recipe) -> Vec<Value> {
        let used: Vec<&Value> = self.values.iter().flatten().collect();
        let mut values = recipe.defaults();
        for (param, value) in recipe.params.iter().zip(&mut values) {
            if matches!(param.kind, Kind::Buttons(_)) && used.contains(&&*value) {
                let all = BUTTONS.iter().map(|b| Value::Text(b.0.into()));
                if let Some(free) = all.clone().find(|b| !used.contains(&b)) {
                    *value = free;
                }
            }
        }
        values
    }
}

fn check(unsaved: Option<&str>) -> Result<(), String> {
    match unsaved {
        Some(name) => Err(format!(
            "{name} has unsaved changes. Save it first (Ctrl+S)."
        )),
        None => Ok(()),
    }
}

fn card(ui: &mut Ui, added: &Added, values: &mut [Value], removing: bool) -> Option<Action> {
    let mut action = None;
    let shown = values.to_vec();
    Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let name = added.recipe.map_or("Unknown function", |r| r.name);
            ui.strong(name);
            if ui.small_button("Remove").clicked() {
                action = Some(Action::Remove(added.number));
            }
        });
        if removing {
            ui.colored_label(
                WARNING,
                "You changed this code yourself. Press Remove again to delete it.",
            );
        }
        let Some(recipe) = added.recipe else { return };
        ui.weak(recipe.about);
        if added.edited {
            ui.colored_label(WARNING, "Changed by hand, edit it in easy.hpp.");
            return;
        }
        let chosen = |key: &str, all: &[&str]| {
            let at = recipe.params.iter().position(|p| p.key == key);
            let value = at.and_then(|i| shown.get(i));
            matches!(value, Some(Value::Text(t)) if all.contains(&t.as_str()))
        };
        for (i, (param, value)) in recipe.params.iter().zip(values).enumerate() {
            if param.only.is_some_and(|(key, all)| !chosen(key, all)) {
                continue;
            }
            ui.push_id((added.number, i), |ui| edit(ui, param, value));
        }
    });
    action
}

fn edit(ui: &mut Ui, param: &Param, value: &mut Value) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(param.label);
        match (&param.kind, value) {
            (Kind::Number { min, max, step, .. }, Value::Number(n)) => {
                ui.add(
                    Slider::new(n, *min..=*max)
                        .step_by(*step)
                        .max_decimals(if *step < 1.0 { 2 } else { 0 })
                        .logarithmic(*max / min.max(1.0) > 50.0)
                        .clamping(SliderClamping::Always),
                )
                .labelled_by(label.id);
            }
            (Kind::Buttons(_), Value::Text(t)) => {
                choose(ui, t, BUTTONS.iter().map(|b| b.0));
            }
            (Kind::Choice(all), Value::Text(t)) => choose(ui, t, all.iter().map(|c| c.0)),
            (Kind::Text(_), Value::Text(t)) => {
                let field = TextEdit::singleline(t).desired_width(180.0);
                if ui.add(field).labelled_by(label.id).changed()
                    && let Some(Value::Text(fit)) = param.kind.fit(Value::Text(t.clone()))
                {
                    *t = fit;
                }
            }
            _ => {}
        }
    });
}

fn choose(ui: &mut Ui, current: &mut String, all: impl Iterator<Item = &'static str>) {
    ComboBox::from_id_salt("choice")
        .selected_text(current.as_str())
        .show_ui(ui, |ui| {
            for name in all {
                ui.selectable_value(current, name.to_owned(), name);
            }
        });
}
