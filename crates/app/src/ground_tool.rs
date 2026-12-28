//! Pinsel für den Boden im Karteneditor
use std::sync::Arc;

use eframe::egui::{
    Button, Color32, ComboBox, Context, DragValue, Painter, Pos2, Slider, Stroke, Ui,
};
use media::image::{gray_from_png, gray_to_png};
use project::{
    Workspace,
    terrain::{Brush, Change, Relief, Spot, Terrain, Tool},
};

use crate::{
    jobs::Job,
    shared::{BAD, GOOD},
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Look,
    Raise,
    Flatten,
    Smooth,
    Paint,
    Water,
    Grass,
}

const KINDS: [(Kind, &str); 7] = [
    (Kind::Look, "Look and pick up"),
    (Kind::Raise, "Raise or lower"),
    (Kind::Flatten, "Flatten"),
    (Kind::Smooth, "Smooth"),
    (Kind::Paint, "Paint material"),
    (Kind::Water, "Water level"),
    (Kind::Grass, "Grass height"),
];

enum Done {
    Spot(Spot),
    Changed(Change),
    Undone,
    Saved,
}

pub struct Shaper {
    pub active: bool,
    kind: Kind,
    radius: f32,
    soft: f32,
    raise: f32,
    /// Höhe für Ebnen, sonst zählt die Mitte
    level: Option<f32>,
    material: u8,
    water: f32,
    grass: u8,
    job: Option<Job<Result<Done, String>>>,
    message: Option<Result<String, String>>,
    undo: Vec<Arc<Change>>,
}

impl Default for Shaper {
    fn default() -> Self {
        Self {
            active: false,
            kind: Kind::Look,
            radius: 20.0,
            soft: 0.5,
            raise: 5.0,
            level: None,
            material: 0,
            water: 100.0,
            grass: 0,
            job: None,
            message: None,
            undo: Vec::new(),
        }
    }
}

impl Shaper {
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// `true`, wenn sich Dateien geändert haben
    pub fn poll(&mut self) -> bool {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.job = None;
        let result = result.unwrap_or(Err("Something crashed while changing the ground".into()));
        let (message, wrote) = match result {
            Ok(Done::Spot(spot)) => {
                self.material = spot.material;
                self.level = Some(spot.height);
                let mut text = format!("Height {:.2}, material {}", spot.height, spot.material);
                if let Some(water) = spot.water {
                    self.water = water;
                    text += &format!(", water level {water:.2}");
                }
                (Ok(text), false)
            }
            Ok(Done::Changed(change)) => {
                let mut text = format!("{} files changed", change.files.len());
                for note in &change.notes {
                    text += &format!("\n{note}");
                }
                self.undo.push(Arc::new(change));
                if self.undo.len() > 20 {
                    self.undo.remove(0);
                }
                (Ok(text), true)
            }
            Ok(Done::Undone) => {
                self.undo.pop();
                (Ok("Taken back".into()), true)
            }
            Ok(Done::Saved) => (Ok("Picture saved".into()), false),
            Err(e) => (Err(e), false),
        };
        self.message = Some(message);
        wrote
    }

    fn start(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        work: impl FnOnce(&Workspace) -> Result<Done, String> + Send + 'static,
    ) {
        if self.job.is_none() {
            let workspace = workspace.clone();
            self.message = None;
            self.job = Some(Job::start(ctx, move |_| work(&workspace)));
        }
    }

    pub fn click(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        field: &'static str,
        [x, z]: [f32; 2],
    ) {
        let tool = match self.kind {
            Kind::Look => {
                self.start(ctx, workspace, move |ws| {
                    Terrain::open(ws, field)?.look(x, z).map(Done::Spot)
                });
                return;
            }
            Kind::Raise => Tool::Raise(self.raise),
            Kind::Flatten => Tool::Flatten(self.level),
            Kind::Smooth => Tool::Smooth,
            Kind::Paint => Tool::Paint(self.material),
            Kind::Water => Tool::Water(self.water),
            Kind::Grass => Tool::Grass(self.grass),
        };
        if workspace.overlay.is_none() {
            self.message = Some(Err("Open a mod to make changes.".into()));
            return;
        }
        let brush = Brush {
            tool,
            x,
            z,
            radius: self.radius,
            soft: self.soft,
        };
        self.start(ctx, workspace, move |ws| {
            Terrain::open(ws, field)?.apply(&brush).map(Done::Changed)
        });
    }

    pub fn draw(&self, painter: &Painter, mouse: Pos2, zoom: f32) {
        if self.kind == Kind::Look {
            return;
        }
        let radius = self.radius * zoom;
        painter.circle_stroke(mouse, radius, Stroke::new(1.5, Color32::WHITE));
        let inner = radius * (1.0 - self.soft);
        painter.circle_stroke(mouse, inner, Stroke::new(1.0, Color32::GRAY));
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        workspace: &Arc<Workspace>,
        field: &'static str,
        center: [f32; 2],
    ) {
        ui.checkbox(&mut self.active, "Shape the ground")
            .on_hover_text("Click on the map from above. Every click is written into the mod.");
        if !self.active {
            return;
        }
        let name = KINDS.iter().find(|k| k.0 == self.kind).map_or("", |k| k.1);
        ComboBox::new("bodenwerkzeug", "Tool")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (kind, name) in KINDS {
                    ui.selectable_value(&mut self.kind, kind, name);
                }
            });
        ui.horizontal(|ui| {
            ui.label("Radius");
            let radius = DragValue::new(&mut self.radius).range(1.0..=1000.0);
            ui.add(radius.suffix(" m"));
            ui.label("Soft edge");
            ui.add(Slider::new(&mut self.soft, 0.0..=1.0).show_value(false));
        });
        match self.kind {
            Kind::Look => _ = ui.weak("Shows a place and takes its values for the other tools."),
            Kind::Raise => {
                let value = DragValue::new(&mut self.raise).range(-500.0..=500.0);
                ui.add(value.speed(0.1).suffix(" m"));
            }
            Kind::Flatten => {
                let mut fixed = self.level.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut fixed, "To this height").changed() {
                        self.level = fixed.then_some(100.0);
                    }
                    match &mut self.level {
                        Some(level) => _ = ui.add(DragValue::new(level).speed(0.1).suffix(" m")),
                        None => _ = ui.weak("height of the middle"),
                    }
                });
            }
            Kind::Smooth => {}
            Kind::Paint => {
                ui.horizontal(|ui| {
                    ui.label("Material");
                    ui.add(DragValue::new(&mut self.material));
                });
                ui.weak("Pick up a material you like from somewhere else first.");
            }
            Kind::Water => {
                ui.add(DragValue::new(&mut self.water).speed(0.1).suffix(" m"));
                ui.weak("Only where the game already has water data nearby. Changes the look, swimming areas are separate.");
            }
            Kind::Grass => {
                ui.add(DragValue::new(&mut self.grass));
                ui.weak("0 removes the grass, 255 is fully grown.");
            }
        }
        let free = self.job.is_none();
        let can_write = workspace.overlay.is_some();
        ui.horizontal_wrapped(|ui| {
            let undo = ui.add_enabled(free && !self.undo.is_empty(), Button::new("Take back"));
            if undo.clicked()
                && let Some(change) = self.undo.last().cloned()
            {
                self.start(ui.ctx(), workspace, move |ws| {
                    change.undo(ws).map(|()| Done::Undone)
                });
            }
            let export = ui
                .add_enabled(free, Button::new("Save heights …"))
                .on_hover_text("The square around the middle of the view as a 16 bit picture");
            if export.clicked() {
                self.export(ui.ctx(), workspace, field, center);
            }
            let import = ui
                .add_enabled(free && can_write, Button::new("Load heights …"))
                .on_hover_text("Shapes the square around the middle of the view like the picture");
            if import.clicked() {
                self.import(ui.ctx(), workspace, field, center);
            }
        });
        if !free {
            ui.weak("One moment …");
        }
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None => {}
        }
    }

    fn export(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        field: &'static str,
        [x, z]: [f32; 2],
    ) {
        let name = format!("{field} {x:.0} {z:.0} {:.0}.png", self.radius);
        let dialog = rfd::FileDialog::new().add_filter("PNG", &["png"]);
        let Some(path) = dialog.set_file_name(name).save_file() else {
            return;
        };
        let radius = self.radius;
        self.start(ctx, workspace, move |ws| {
            let mut terrain = Terrain::open(ws, field)?;
            let side = (radius * 8.0).clamp(16.0, 2048.0) as usize + 1;
            let relief = terrain.relief(x, z, radius, side)?;
            let png = gray_to_png(side, side, &relief.to_gray(terrain.range()));
            let png = png.map_err(|e| e.to_string())?;
            std::fs::write(path, png).map_err(|e| e.to_string())?;
            Ok(Done::Saved)
        });
    }

    fn import(
        &mut self,
        ctx: &Context,
        workspace: &Arc<Workspace>,
        field: &'static str,
        [x, z]: [f32; 2],
    ) {
        let dialog = rfd::FileDialog::new().add_filter("PNG", &["png"]);
        let Some(path) = dialog.pick_file() else {
            return;
        };
        let (radius, soft) = (self.radius, self.soft);
        self.start(ctx, workspace, move |ws| {
            let mut terrain = Terrain::open(ws, field)?;
            let data = std::fs::read(path).map_err(|e| e.to_string())?;
            let (side, _, values) = gray_from_png(&data).map_err(|e| e.to_string())?;
            let relief = Relief::from_gray(side, &values, terrain.range())?;
            let brush = Brush {
                tool: Tool::Relief(relief),
                x,
                z,
                radius,
                soft,
            };
            terrain.apply(&brush).map(Done::Changed)
        });
    }
}
