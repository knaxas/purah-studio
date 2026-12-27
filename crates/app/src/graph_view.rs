//! Knoten als Bild: anschauen, verbinden, kopieren, löschen
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
};

use eframe::egui::{
    self, Align2, Color32, FontId, Key, Modifiers, PointerButton, Pos2, Rect, ScrollArea, Sense,
    Stroke, TextEdit, Ui, Vec2, epaint::CubicBezierShape, pos2, vec2,
};
use formats::graph::{self, Edit, Graph, Link};

use crate::shared::{BAD, WARNING};

const WIDTH: f32 = 210.0;
const HEAD: f32 = 24.0;
const ROW: f32 = 16.0;

#[derive(Clone, Copy, PartialEq)]
enum Pull {
    /// Vom unteren Griff eines Knotens, also neuer Ablauf
    Flow(usize),
    Output(usize, usize),
}

#[derive(Default)]
enum Drag {
    #[default]
    Nothing,
    Node(usize),
    Pull(Pull),
}

pub struct GraphView {
    data: Arc<Vec<u8>>,
    graph: Graph,
    places: Vec<Pos2>,
    center: Pos2,
    zoom: f32,
    selected: Option<usize>,
    drag: Drag,
    query: String,
    case: String,
    start: String,
    error: String,
    old: Vec<Arc<Vec<u8>>>,
    new: Vec<Arc<Vec<u8>>>,
    fresh: bool,
}

/// Knoten für die Zwischenablage, geht auch zwischen zwei Dateien
#[derive(Clone)]
struct Copied(Arc<Vec<u8>>, usize);

fn size(node: &graph::GraphNode) -> Vec2 {
    let rows = node.inputs.len().max(node.outputs.len());
    let details = node.details.len().min(4);
    vec2(WIDTH, HEAD + (rows + details) as f32 * ROW + 8.0)
}

/// Spalten nach Abstand vom Start, innerhalb der Spalte bei dem, der einen aufruft
fn arrange(graph: &Graph) -> Vec<Pos2> {
    let count = graph.nodes.len();
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut needs: Vec<Vec<usize>> = vec![Vec::new(); count];
    for link in &graph.links {
        let Some(to) = link.to else { continue };
        if link.data.is_some() {
            needs[to].push(link.from);
        } else {
            next[link.from].push(to);
        }
    }
    let mut column: Vec<Option<i32>> = vec![None; count];
    let mut order = Vec::new();
    let starts: Vec<usize> = graph.starts.iter().filter_map(|s| s.1).collect();
    let roots = starts.into_iter().chain(0..count);
    // zwischen zwei schritten bleibt platz für die werte
    let step = if needs.iter().all(Vec::is_empty) {
        1
    } else {
        2
    };
    let mut lowest = 0.0f32;
    let mut places = vec![pos2(0.0, 0.0); count];
    for root in roots {
        if column[root].is_some() {
            continue;
        }
        // einzelne werte-knoten kommen später neben ihren abnehmer
        let is_value = next[root].is_empty()
            && graph
                .links
                .iter()
                .any(|l| l.data.is_some() && l.from == root);
        if is_value && !graph.starts.iter().any(|s| s.1 == Some(root)) {
            continue;
        }
        order.clear();
        let mut queue = VecDeque::from([root]);
        column[root] = Some(0);
        while let Some(node) = queue.pop_front() {
            order.push(node);
            let depth = column[node].unwrap_or(0);
            for to in &next[node] {
                if column[*to].is_none() {
                    column[*to] = Some(depth + step);
                    queue.push_back(*to);
                }
            }
            for from in &needs[node] {
                if column[*from].is_none() {
                    column[*from] = Some(depth - 1);
                    queue.push_back(*from);
                }
            }
        }
        let mut bottom: BTreeMap<i32, f32> = BTreeMap::new();
        let top = lowest;
        for node in &order {
            let depth = column[*node].unwrap_or(0);
            let y = bottom.entry(depth).or_insert(top);
            places[*node] = pos2(depth as f32 * (WIDTH + 40.0), *y);
            *y += size(&graph.nodes[*node]).y + 22.0;
            lowest = lowest.max(*y);
        }
        lowest += 60.0;
    }
    for node in 0..count {
        if column[node].is_none() {
            places[node] = pos2(0.0, lowest);
            lowest += size(&graph.nodes[node]).y + 22.0;
        }
    }
    places
}

fn color(kind: &str) -> Color32 {
    let hash = kind
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31) ^ u32::from(b));
    let hue = (hash % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.6, 0.12, 1.0).into()
}

impl GraphView {
    pub fn new(data: Vec<u8>) -> Self {
        let mut view = Self {
            data: Arc::default(),
            graph: Graph::default(),
            places: Vec::new(),
            center: pos2(0.0, 0.0),
            zoom: 0.8,
            selected: None,
            drag: Drag::Nothing,
            query: String::new(),
            case: String::new(),
            start: String::new(),
            error: String::new(),
            old: Vec::new(),
            new: Vec::new(),
            fresh: true,
        };
        view.show(Arc::new(data));
        view.places = arrange(&view.graph);
        let first = view.graph.starts.iter().find_map(|s| s.1).unwrap_or(0);
        view.center = view.places.get(first).copied().unwrap_or_default() + vec2(350.0, 200.0);
        view
    }

    /// Der Text wurde geändert, die Knoten bleiben wo sie sind.
    pub fn update(&mut self, data: Vec<u8>) {
        if *self.data != data {
            self.old.clear();
            self.new.clear();
            self.show(Arc::new(data));
        }
    }

    pub fn fail(&mut self, error: String) {
        self.error = error;
    }

    fn show(&mut self, data: Arc<Vec<u8>>) {
        self.data = data;
        self.error.clear();
        match graph::read(&self.data) {
            Some(Ok(graph)) => self.graph = graph,
            Some(Err(e)) => self.error = e.to_string(),
            None => self.error = "This file has no nodes".into(),
        }
        if self.places.len() > self.graph.nodes.len() {
            self.places = arrange(&self.graph);
        }
        while self.places.len() < self.graph.nodes.len() {
            self.places.push(self.center - vec2(WIDTH / 2.0, 40.0));
        }
        self.selected = self.selected.filter(|n| *n < self.graph.nodes.len());
    }

    fn apply(&mut self, edit: &Edit) -> bool {
        match graph::apply(&self.data, edit) {
            Ok(done) => {
                if let Edit::Delete(i) = edit {
                    self.places.remove(*i);
                    self.selected = None;
                }
                self.old
                    .push(std::mem::replace(&mut self.data, Arc::new(done.data)));
                self.new.clear();
                self.show(self.data.clone());
                if done.node.is_some() {
                    self.selected = done.node;
                }
                true
            }
            Err(e) => {
                self.error = e.to_string();
                false
            }
        }
    }

    fn step(&mut self, back: bool) -> bool {
        let (from, to) = if back {
            (&mut self.old, &mut self.new)
        } else {
            (&mut self.new, &mut self.old)
        };
        let Some(data) = from.pop() else { return false };
        to.push(self.data.clone());
        self.show(data);
        true
    }

    /// Gibt die neuen Bytes zurück, wenn etwas geändert wurde.
    pub fn ui(&mut self, ui: &mut Ui, read_only: bool) -> Option<Arc<Vec<u8>>> {
        let mut edits = Vec::new();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Find node");
            let find = ui
                .add(TextEdit::singleline(&mut self.query).desired_width(160.0))
                .labelled_by(label.id);
            if find.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.find();
            }
            let undo = ui.add_enabled(!self.old.is_empty(), egui::Button::new("Undo"));
            let redo = ui.add_enabled(!self.new.is_empty(), egui::Button::new("Redo"));
            if undo.clicked() {
                changed |= self.step(true);
            }
            if redo.clicked() {
                changed |= self.step(false);
            }
            if ui.button("Arrange").clicked() {
                self.places = arrange(&self.graph);
            }
            let copied: Option<Copied> = ui.data(|d| d.get_temp(egui::Id::unique("knoten")));
            if let Some(Copied(data, node)) = copied
                && !read_only
                && ui
                    .button("Paste node")
                    .on_hover_text("Also works with nodes from other files of the same kind")
                    .clicked()
            {
                edits.push(if Arc::ptr_eq(&data, &self.data) {
                    Edit::Copy(node)
                } else {
                    Edit::Paste(data.to_vec(), node)
                });
            }
            ui.weak(format!("{} nodes", self.graph.nodes.len()));
        });
        if !self.error.is_empty() {
            ui.colored_label(BAD, &self.error);
        }
        egui::Panel::right("knoten-angaben")
            .resizable(true)
            .default_size(270.0)
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.side(ui, read_only, &mut edits));
            });
        self.canvas(ui, read_only, &mut edits);
        for edit in &edits {
            changed |= self.apply(edit);
        }
        changed.then(|| self.data.clone())
    }

    fn find(&mut self) {
        let query = self.query.to_lowercase();
        let from = self.selected.map_or(0, |s| s + 1);
        let count = self.graph.nodes.len();
        let hit = (0..count).map(|i| (from + i) % count).find(|i| {
            let node = &self.graph.nodes[*i];
            i.to_string() == query
                || node.title.to_lowercase().contains(&query)
                || node
                    .details
                    .iter()
                    .any(|d| d.to_lowercase().contains(&query))
        });
        match hit {
            Some(i) => self.go_to(i),
            None => self.error = "Nothing found".into(),
        }
    }

    fn go_to(&mut self, node: usize) {
        self.error.clear();
        self.selected = Some(node);
        self.center = self.places[node] + size(&self.graph.nodes[node]) / 2.0;
        self.zoom = self.zoom.max(0.7);
    }

    fn side(&mut self, ui: &mut Ui, read_only: bool, edits: &mut Vec<Edit>) {
        let mut go = None;
        ui.strong("Starts");
        for (i, (name, node)) in self.graph.starts.iter().enumerate() {
            ui.horizontal(|ui| {
                let text = node.map_or("-".into(), |n| format!("{name}: #{n}"));
                if ui.link(text).clicked() {
                    go = *node;
                }
                if let Some(selected) = self.selected.filter(|_| !read_only)
                    && ui
                        .small_button("Start here")
                        .on_hover_text("Uses the selected node")
                        .clicked()
                {
                    edits.push(Edit::SetStart(i, selected));
                }
            });
        }
        if let Some(node) = self.selected.filter(|_| !read_only) {
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.start)
                        .hint_text("New start")
                        .desired_width(130.0),
                );
                let ready = !self.start.trim().is_empty();
                if ui.add_enabled(ready, egui::Button::new("Add")).clicked() {
                    edits.push(Edit::AddStart(self.start.trim().to_owned(), node));
                }
            });
        }
        ui.separator();
        let Some(i) = self.selected else {
            ui.weak("Click a node. Pull a line from its lower dot to another node to link them.");
            return;
        };
        let node = &self.graph.nodes[i];
        ui.strong(format!("#{i} {}", node.title));
        ui.weak(&node.kind);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy").on_hover_text("Ctrl+C").clicked() {
                self.copy(ui, i);
            }
            if !read_only {
                if ui.button("Duplicate").on_hover_text("Ctrl+D").clicked() {
                    edits.push(Edit::Copy(i));
                }
                if ui.button("Delete").on_hover_text("Del").clicked() {
                    edits.push(Edit::Delete(i));
                }
            }
        });
        for detail in &node.details {
            ui.label(detail);
        }
        ui.separator();
        ui.strong("Links");
        if let Some(case) = node.case.filter(|c| !c.is_empty() && !read_only) {
            ui.horizontal(|ui| {
                ui.label(format!("New: {case}"));
                ui.add(TextEdit::singleline(&mut self.case).desired_width(90.0));
            });
        }
        let mut line = |ui: &mut Ui, link: &Link, other: Option<usize>, arrow: &str| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} {arrow}", link.name));
                match other {
                    Some(n) => {
                        let title = &self.graph.nodes[n].title;
                        if ui.link(format!("#{n} {title}")).clicked() {
                            go = Some(n);
                        }
                    }
                    None => _ = ui.weak("nothing"),
                }
                if !read_only && ui.small_button("Remove").clicked() {
                    edits.push(Edit::Remove(link.place));
                }
            });
        };
        for link in self.graph.links.iter().filter(|l| l.from == i) {
            line(ui, link, link.to, "to");
        }
        for link in self.graph.links.iter().filter(|l| l.to == Some(i)) {
            line(ui, link, Some(link.from), "from");
        }
        if let Some(node) = go {
            self.go_to(node);
        }
    }

    fn copy(&self, ui: &Ui, node: usize) {
        let copied = Copied(self.data.clone(), node);
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("knoten"), copied));
    }

    fn canvas(&mut self, ui: &mut Ui, read_only: bool, edits: &mut Vec<Edit>) {
        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, Color32::from_gray(24));
        if std::mem::take(&mut self.fresh) {
            response.request_focus();
        }
        if let Some(mouse) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            if scroll != 0.0 {
                let way = mouse - area.center();
                let before = self.center + way / self.zoom;
                self.zoom = (self.zoom * (scroll * 0.004).exp()).clamp(0.05, 2.5);
                self.center = before - way / self.zoom;
            }
        }
        let (zoom, center) = (self.zoom, self.center);
        let screen = move |p: Pos2| area.center() + (p - center) * zoom;
        let world = move |p: Pos2| center + (p - area.center()) / zoom;
        let rects: Vec<Rect> = self
            .graph
            .nodes
            .iter()
            .zip(&self.places)
            .map(|(n, p)| Rect::from_min_size(*p, size(n)))
            .collect();
        let row = |node: usize, i: usize| rects[node].top() + HEAD + (i as f32 + 0.5) * ROW;
        let input = |node: usize, i: usize| pos2(rects[node].left(), row(node, i));
        let output = |node: usize, i: usize| pos2(rects[node].right(), row(node, i));

        let mouse = response.interact_pointer_pos().or(response.hover_pos());
        let mouse = mouse.map(world);
        let mut hit = None;
        let mut pull = None;
        if let Some(mouse) = mouse {
            hit = (0..rects.len()).rev().find(|i| rects[*i].contains(mouse));
            let close = |p: Pos2| p.distance(mouse) * zoom < 8.0;
            for (i, node) in self.graph.nodes.iter().enumerate() {
                if !rects[i].expand(10.0).contains(mouse) {
                    continue;
                }
                if node.case.is_some() && close(rects[i].center_bottom()) {
                    pull = Some(Pull::Flow(i));
                }
                if let Some(o) = (0..node.outputs.len()).find(|o| close(output(i, *o))) {
                    pull = Some(Pull::Output(i, o));
                }
            }
        }
        if response.drag_started_by(PointerButton::Primary) {
            self.drag = match (pull, hit) {
                (Some(pull), _) if !read_only => Drag::Pull(pull),
                (_, Some(node)) => Drag::Node(node),
                _ => Drag::Nothing,
            };
        }
        if response.dragged() {
            let way = response.drag_delta() / zoom;
            match self.drag {
                Drag::Node(i) if response.dragged_by(PointerButton::Primary) => {
                    self.places[i] += way
                }
                Drag::Pull(_) => {}
                _ => self.center -= way,
            }
        }
        if response.clicked() {
            self.selected = hit;
            response.request_focus();
        }

        let visible = Rect::from_min_max(world(area.min), world(area.max));
        self.lines(&painter, &rects, visible, &screen);
        for (i, node) in self.graph.nodes.iter().enumerate() {
            let rect = rects[i];
            if !visible.intersects(rect) {
                continue;
            }
            let shown = Rect::from_min_max(screen(rect.min), screen(rect.max));
            painter.rect_filled(shown, 4.0, Color32::from_gray(46));
            let head = Rect::from_min_size(shown.min, vec2(shown.width(), HEAD * zoom));
            painter.rect_filled(head, 4.0, color(&node.kind));
            let edge = match self.selected == Some(i) {
                true => Stroke::new(2.0, Color32::WHITE),
                false => Stroke::new(1.0, Color32::from_gray(80)),
            };
            painter.rect_stroke(shown, 4.0, edge, egui::StrokeKind::Outside);
            if zoom < 0.25 {
                continue;
            }
            let text =
                |at: Pos2, align: Align2, text: String, width: f32, size: f32, color: Color32| {
                    let room = ((width / size / 0.5) as usize).max(4);
                    let mut short: String = text.chars().take(room).collect();
                    if short.len() < text.len() {
                        short.push('…');
                    }
                    painter.text(
                        screen(at),
                        align,
                        short,
                        FontId::proportional(size * zoom),
                        color,
                    );
                };
            let left = rect.left() + 7.0;
            text(
                pos2(left, rect.top() + HEAD / 2.0),
                Align2::LEFT_CENTER,
                format!("#{i} {}", node.title),
                WIDTH - 24.0,
                13.0,
                Color32::WHITE,
            );
            let gray = Color32::from_gray(200);
            for (k, port) in node.inputs.iter().enumerate() {
                painter.circle_filled(
                    screen(input(i, k)),
                    3.5 * zoom,
                    color(&port.kind).gamma_multiply(4.0),
                );
                text(
                    input(i, k) + vec2(7.0, 0.0),
                    Align2::LEFT_CENTER,
                    port.name.clone(),
                    95.0,
                    11.0,
                    gray,
                );
            }
            for (k, port) in node.outputs.iter().enumerate() {
                painter.circle_filled(
                    screen(output(i, k)),
                    3.5 * zoom,
                    color(&port.kind).gamma_multiply(4.0),
                );
                text(
                    output(i, k) - vec2(7.0, 0.0),
                    Align2::RIGHT_CENTER,
                    port.name.clone(),
                    95.0,
                    11.0,
                    gray,
                );
            }
            let rows = node.inputs.len().max(node.outputs.len());
            for (k, detail) in node.details.iter().take(4).enumerate() {
                let at = pos2(left, row(i, rows + k));
                text(
                    at,
                    Align2::LEFT_CENTER,
                    detail.clone(),
                    WIDTH - 20.0,
                    11.0,
                    Color32::from_gray(150),
                );
            }
            if node.case.is_some() {
                painter.circle_filled(
                    screen(rect.center_bottom()),
                    4.5 * zoom,
                    Color32::from_gray(210),
                );
            }
        }
        if let (Drag::Pull(pull), Some(mouse)) = (&self.drag, mouse) {
            let from = match *pull {
                Pull::Flow(node) => rects[node].center_bottom(),
                Pull::Output(node, o) => output(node, o),
            };
            painter.line_segment([screen(from), screen(mouse)], (2.0, WARNING));
        }
        if response.drag_stopped() {
            if let (Drag::Pull(pull), Some(to), Some(mouse)) = (&self.drag, hit, mouse) {
                match *pull {
                    Pull::Flow(node) => edits.push(Edit::Add {
                        node,
                        case: self.case.clone(),
                        to,
                    }),
                    Pull::Output(node, o) => {
                        // der eingang, der am nächsten liegt
                        let count = self.graph.nodes[to].inputs.len();
                        let gap = |i: &usize| (input(to, *i).y - mouse.y).abs();
                        let near = (0..count).min_by(|a, b| gap(a).total_cmp(&gap(b)));
                        if let Some(i) = near {
                            edits.push(Edit::Connect((node, o), (to, i)));
                        }
                    }
                }
            }
            self.drag = Drag::Nothing;
        }
        if response.has_focus() {
            self.keys(ui, read_only, edits);
        }
    }

    fn keys(&mut self, ui: &Ui, read_only: bool, edits: &mut Vec<Edit>) {
        let copies = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        let Some(node) = self.selected else { return };
        if copies {
            self.copy(ui, node);
        }
        if read_only {
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
            edits.push(Edit::Delete(node));
        } else if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::D)) {
            edits.push(Edit::Copy(node));
        }
    }

    fn lines(
        &self,
        painter: &egui::Painter,
        rects: &[Rect],
        visible: Rect,
        screen: &impl Fn(Pos2) -> Pos2,
    ) {
        let mut numbers: HashMap<usize, usize> = HashMap::new();
        for link in &self.graph.links {
            let Some(to) = link.to else { continue };
            let (a, b, bend) = if let Some((o, i)) = link.data {
                let y = |node: usize, i: usize| rects[node].top() + HEAD + (i as f32 + 0.5) * ROW;
                let a = pos2(rects[link.from].right(), y(link.from, o));
                let b = pos2(rects[to].left(), y(to, i));
                (
                    a,
                    b,
                    vec2(((b.x - a.x).abs() / 2.0).clamp(30.0, 200.0), 0.0),
                )
            } else {
                let a = rects[link.from].center_bottom();
                let b = pos2(rects[to].left(), rects[to].top() + HEAD / 2.0);
                (a, b, vec2(60.0, 0.0))
            };
            if !visible.intersects(Rect::from_two_pos(a, b).expand(60.0)) {
                continue;
            }
            let own = self.selected.is_some_and(|s| s == link.from || s == to);
            let color = match (own, link.data.is_some()) {
                (true, _) => Color32::from_rgb(255, 205, 100),
                (_, true) => Color32::from_rgb(90, 140, 190),
                _ => Color32::from_gray(150),
            };
            let down = if link.data.is_some() {
                bend
            } else {
                vec2(0.0, 40.0)
            };
            let points = [a, a + down, b - bend, b].map(screen);
            let stroke = Stroke::new(if own { 2.0 } else { 1.2 }, color);
            painter.add(CubicBezierShape::from_points_stroke(
                points,
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
            if link.data.is_none() && self.zoom > 0.4 && !link.name.is_empty() {
                let n = numbers.entry(to).or_default();
                let at = screen(b - vec2(8.0, 9.0 + *n as f32 * 12.0));
                *n += 1;
                let font = FontId::proportional(10.0 * self.zoom);
                painter.text(at, Align2::RIGHT_CENTER, &link.name, font, color);
            }
        }
    }
}
