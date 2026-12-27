use std::collections::{HashMap, HashSet};

use eframe::egui::{Color32, Label, Response, RichText, ScrollArea, Sense, Ui};

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub is_container: bool,
    pub color: Option<Color32>,
}

/// Dateibaum, der Ordner erst beim Aufklappen liest und nur sichtbare Zeilen zeichnet
#[derive(Default)]
pub struct Tree {
    expanded: HashSet<String>,
    children: HashMap<String, Result<Vec<Item>, String>>,
    rows: Vec<(usize, Item)>,
    is_built: bool,
}

impl Tree {
    pub fn refresh(&mut self) {
        self.children.clear();
        self.is_built = false;
    }

    pub fn expand(&mut self, id: &str) {
        self.expanded.insert(id.to_owned());
        self.is_built = false;
    }

    fn add_rows(
        &mut self,
        id: &str,
        depth: usize,
        load: &mut impl FnMut(&str) -> Result<Vec<Item>, String>,
    ) {
        if !self.children.contains_key(id) {
            self.children.insert(id.to_owned(), load(id));
        }
        let items = match &self.children[id] {
            Ok(items) => items.clone(),
            Err(e) => vec![Item {
                id: String::new(),
                name: e.clone(),
                is_container: false,
                color: Some(crate::shared::BAD),
            }],
        };
        for item in items {
            let open = item.is_container && self.expanded.contains(&item.id);
            let id = item.id.clone();
            self.rows.push((depth, item));
            if open {
                self.add_rows(&id, depth + 1, load);
            }
        }
    }

    /// Gibt die angeklickte Datei zurück.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        mut load: impl FnMut(&str) -> Result<Vec<Item>, String>,
        mut menu: impl FnMut(&Response, &Item),
    ) -> Option<Item> {
        if !self.is_built {
            self.rows.clear();
            self.add_rows("", 0, &mut load);
            self.is_built = true;
        }
        let mut clicked = None;
        let height = ui.text_style_height(&eframe::egui::TextStyle::Body);
        ScrollArea::both().auto_shrink([false, false]).show_rows(
            ui,
            height,
            self.rows.len(),
            |ui, range| {
                for (depth, item) in &self.rows[range] {
                    ui.horizontal(|ui| {
                        ui.add_space(*depth as f32 * 14.0);
                        let arrow = match (item.is_container, self.expanded.contains(&item.id)) {
                            (false, _) => "    ",
                            (true, false) => "+  ",
                            (true, true) => "-  ",
                        };
                        let mut text = RichText::new(format!("{arrow} {}", item.name));
                        if let Some(color) = item.color {
                            text = text.color(color);
                        }
                        let response = ui.add(
                            Label::new(text)
                                .selectable(false)
                                .extend()
                                .sense(Sense::click()),
                        );
                        if response.clicked() && !item.id.is_empty() {
                            clicked = Some(item.clone());
                        }
                        menu(&response, item);
                    });
                }
            },
        );
        let item = clicked?;
        if !item.is_container {
            return Some(item);
        }
        if !self.expanded.remove(&item.id) {
            self.expanded.insert(item.id);
        }
        self.is_built = false;
        None
    }
}
