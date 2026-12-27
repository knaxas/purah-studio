//! Kleine Spielereien für die Doku. Läuft alles nur hier im Fenster, an Mods wird nichts geändert.
use std::time::Duration;

use eframe::egui::{
    Align2, Button, Color32, CornerRadius, FontId, Frame, Grid, Label, Margin, Painter, Pos2, Rect,
    RichText, Sense, Shape, Slider, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};
use project::easy::Place;

use crate::{
    docs::{ACCENT, Action, code_frame},
    editor::colorize,
    game_demos::GameDemos,
    shared::{BAD, GOOD, WARNING},
};

const DARK: Color32 = Color32::from_rgb(0x1b, 0x1f, 0x23);
const RED: Color32 = Color32::from_rgb(0xe8, 0x4a, 0x55);
const HEARTS: f32 = 5.0;

struct Question {
    lines: &'static [&'static str],
    wrong: usize,
    answer: &'static str,
}

const QUIZ: &[Question] = &[
    Question {
        lines: &[
            "void OnCalc() {",
            "    s_Count++",
            "    if (s_Count > 5) s_Count = 0;",
            "}",
        ],
        wrong: 1,
        answer: "The semicolon at the end is missing. The compiler says: expected ';' before 'if'.",
    },
    Question {
        lines: &[
            "void OnCalc() {",
            "    s_Count++;",
            "    if (s_Count = 5) {",
            "        s_Count = 0;",
            "    }",
            "}",
        ],
        wrong: 2,
        answer: "One equal sign puts 5 into the box. To compare you need two: s_Count == 5.",
    },
    Question {
        lines: &["int s_Count = 0;", "void OnCalc() {", "    s_Cuont++;", "}"],
        wrong: 2,
        answer: "A typo. The compiler says: 's_Cuont' was not declared in this scope; did you mean 's_Count'?",
    },
    Question {
        lines: &[
            "void OnDraw(draw::Canvas& c) {",
            "    if (!s_Overlay) return;",
            "    c.Text(500, 40, 1.0f, white, \"Hello);",
            "}",
        ],
        wrong: 2,
        answer: "The quotation mark after Hello is missing, so the text never ends.",
    },
    Question {
        lines: &[
            "void OnCalc() {",
            "    s_Frame++;",
            "    totk::Vec3f pos = totk::ActorPos(s_Player);",
            "    pos.y += 30;",
            "}",
        ],
        wrong: 2,
        answer: "Mean one: this builds without an error, but the game crashes on the title screen. There is no Link yet, so ask s_Player != nullptr first.",
    },
];

pub struct Demos {
    hearts: f32,
    seconds: f32,
    amount: f32,
    /// Sekunden seit dem letzten Abzug
    waited: f32,

    step: usize,
    step_time: f32,
    frame: u32,
    running: bool,
    speed: f32,

    count: i64,
    last_line: &'static str,

    health: i32,

    question: usize,
    picked: Option<usize>,

    text: String,
    at: Pos2,
    size: f32,
    color: [f32; 3],

    down: [bool; 2],
    before: [bool; 2],
    frames: Vec<([bool; 2], [bool; 2])>,

    place: [i32; 3],
    game: GameDemos,
}

impl Default for Demos {
    fn default() -> Self {
        Self {
            hearts: HEARTS,
            seconds: 3.0,
            amount: 0.25,
            waited: 0.0,
            step: 0,
            step_time: 0.0,
            frame: 1,
            running: true,
            speed: 1.0,
            count: 0,
            last_line: "int s_Count = 0;",
            health: 5,
            question: 0,
            picked: None,
            text: "Hello Hyrule!".into(),
            at: pos2(500.0, 40.0),
            size: 1.2,
            color: [1.0, 1.0, 1.0],
            down: [false; 2],
            before: [false; 2],
            frames: Vec::new(),
            place: [0, 3, 0],
            game: GameDemos::default(),
        }
    }
}

pub fn show_code(ui: &mut Ui, code: &str) {
    code_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let job = colorize(code, FontId::monospace(14.0));
        ui.add(Label::new(job).wrap().selectable(true));
    });
}

/// Zeit seit dem letzten Bild, und gleich das nächste bestellen. Außer Sicht steht alles still.
pub fn tick(ui: &Ui) -> f32 {
    if !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, vec2(10.0, 200.0))) {
        return 0.0;
    }
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    ui.input(|i| i.stable_dt).min(0.1)
}

pub fn heart(painter: &Painter, center: Pos2, r: f32, color: Color32) {
    let side = vec2(r * 0.48, 0.0);
    let top = center - vec2(0.0, r * 0.3);
    painter.circle_filled(top - side, r * 0.55, color);
    painter.circle_filled(top + side, r * 0.55, color);
    let points = vec![
        center + vec2(-r * 0.97, -r * 0.05),
        center + vec2(0.0, -r * 0.45),
        center + vec2(r * 0.97, -r * 0.05),
        center + vec2(0.0, r),
    ];
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

fn number(value: f32) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0');
    let zero = if text.ends_with('.') { "0" } else { "" };
    format!("{text}{zero}f")
}

impl Demos {
    pub const NAMES: &[&str] = &[
        "hearts", "loop", "variable", "if", "quiz", "screen", "buttons", "place", "xray",
        "pointer", "actor", "path", "base", "clock", "hook",
    ];

    pub fn ui(&mut self, ui: &mut Ui, name: &str) -> Option<Action> {
        let mut action = None;
        Frame::new()
            .fill(Color32::from_rgb(0x20, 0x2c, 0x33))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x35, 0x5b, 0x6a)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Try it").size(12.5).color(ACCENT));
                match name {
                    "hearts" => self.hearts(ui),
                    "loop" => self.game_loop(ui),
                    "variable" => self.variable(ui),
                    "if" => self.condition(ui),
                    "quiz" => self.quiz(ui),
                    "screen" => action = self.screen(ui),
                    "buttons" => self.buttons(ui),
                    "place" => self.position(ui),
                    _ => self.game.ui(ui, name),
                }
            });
        action
    }

    fn hearts(&mut self, ui: &mut Ui) {
        self.waited += tick(ui);
        if self.waited >= self.seconds {
            self.waited = 0.0;
            // wie im echten rezept: das letzte viertel bleibt
            self.hearts = (self.hearts - self.amount).max(0.25);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, DARK);
        for i in 0..HEARTS as usize {
            let center = rect.left_center() + vec2(28.0 + i as f32 * 36.0, 0.0);
            heart(&painter, center, 13.0, Color32::from_gray(60));
            let full = (self.hearts - i as f32).clamp(0.0, 1.0);
            let left = center.x - 14.0;
            let part = Rect::from_x_y_ranges(left..=left + 28.0 * full, rect.y_range());
            heart(&painter.with_clip_rect(part), center, 13.0, RED);
        }
        let left = (self.seconds - self.waited).ceil();
        painter.text(
            rect.right_center() - vec2(14.0, 0.0),
            Align2::RIGHT_CENTER,
            format!("{:.2} hearts, next hit in {left}", self.hearts),
            FontId::proportional(14.0),
            Color32::from_gray(200),
        );
        ui.add(
            Slider::new(&mut self.seconds, 1.0..=10.0)
                .step_by(1.0)
                .text("seconds"),
        );
        ui.add(
            Slider::new(&mut self.amount, 0.25..=2.0)
                .step_by(0.25)
                .text("hearts lost"),
        );
        if ui.button("Heal Link").clicked() {
            self.hearts = HEARTS;
        }
        let frames = self.seconds as u32 * 30;
        let code = format!(
            "// {} seconds x 30 frames = {frames}\nif (s_Frame % {frames} == 0) {{\n    hearts = hearts - {};\n}}",
            self.seconds,
            number(self.amount)
        );
        show_code(ui, &code);
        ui.weak("The numbers in the code follow the sliders. The code is shortened a little here.");
    }

    fn game_loop(&mut self, ui: &mut Ui) {
        let dt = tick(ui);
        if self.running {
            self.step_time += dt * self.speed;
        }
        if self.step_time >= 1.0 {
            self.step_time = 0.0;
            self.next_step();
        }
        let steps = [
            ("OnInput", "Is a button pressed?"),
            ("OnCalc", "Link moves one step"),
            ("OnDraw", "The picture is drawn"),
        ];
        let gap = 10.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        let width = (rect.width() - 2.0 * gap) / 3.0;
        for (i, (name, what)) in steps.iter().enumerate() {
            let min = rect.min + vec2(i as f32 * (width + gap), 0.0);
            let cell = Rect::from_min_size(min, vec2(width, rect.height()));
            let on = i == self.step;
            let fill = if on {
                Color32::from_rgb(0x2a, 0x7a, 0x99)
            } else {
                DARK
            };
            let painter = ui.painter_at(cell);
            painter.rect_filled(cell, 6.0, fill);
            let color = Color32::from_gray(if on { 255 } else { 170 });
            let (top, below) = (
                cell.center() - vec2(0.0, 12.0),
                cell.center() + vec2(0.0, 12.0),
            );
            let center = Align2::CENTER_CENTER;
            painter.text(top, center, name, FontId::monospace(16.0), color);
            painter.text(below, center, what, FontId::proportional(13.0), color);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, Color32::from_rgb(0x2f, 0x48, 0x35));
        // gemalt wird erst in OnDraw, vorher steht noch das alte bild da
        let drawn = if self.step == 2 {
            self.frame
        } else {
            self.frame - 1
        };
        let x = 24.0 + (drawn % 20) as f32 * (rect.width() - 48.0) / 19.0;
        let link = rect.left_center() + vec2(x, 0.0);
        painter.circle_filled(link, 9.0, Color32::from_rgb(0x7c, 0xd6, 0x8a));
        ui.label(format!("Frame {}", self.frame));
        ui.horizontal(|ui| {
            let text = if self.running { "Pause" } else { "Run" };
            if ui.button(text).clicked() {
                self.running = !self.running;
            }
            if ui.button("One step").clicked() {
                self.running = false;
                self.next_step();
            }
            ui.add(
                Slider::new(&mut self.speed, 0.5..=20.0)
                    .logarithmic(true)
                    .show_value(false)
                    .text("speed"),
            );
        });
        ui.weak("The real game does the whole round about 30 times in one second.");
    }

    fn next_step(&mut self) {
        self.step = (self.step + 1) % 3;
        if self.step == 0 {
            self.frame += 1;
        }
    }

    fn variable(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(180.0, 96.0), Sense::hover());
        let painter = ui.painter_at(rect);
        let inside = Rect::from_min_max(rect.min + vec2(0.0, 26.0), rect.max);
        painter.rect_filled(inside, 6.0, DARK);
        painter.rect_stroke(inside, 6.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
        let center = Align2::CENTER_CENTER;
        let label = pos2(rect.center().x, rect.top() + 12.0);
        painter.text(label, center, "s_Count", FontId::monospace(15.0), ACCENT);
        let big = FontId::proportional(32.0);
        painter.text(inside.center(), center, self.count, big, Color32::WHITE);
        ui.horizontal_wrapped(|ui| {
            for (name, line) in [
                ("Put 5 in", "s_Count = 5;"),
                ("One more", "s_Count = s_Count + 1;"),
                ("Double it", "s_Count = s_Count * 2;"),
                ("Take 3 away", "s_Count = s_Count - 3;"),
                ("Empty it", "s_Count = 0;"),
            ] {
                if ui.button(name).clicked() {
                    self.last_line = line;
                    let old = self.count;
                    self.count = match name {
                        "Put 5 in" => 5,
                        "One more" => old + 1,
                        "Double it" => old * 2,
                        "Take 3 away" => old - 3,
                        _ => 0,
                    }
                    .clamp(-1_000_000, 1_000_000);
                }
            }
        });
        ui.label("This is how you write what just happened:");
        show_code(ui, self.last_line);
        ui.weak(match self.last_line {
            "s_Count = 5;" => "The old value is gone, now there's a 5 in the box.",
            "s_Count = s_Count + 1;" => {
                "Read it from right to left: take what's in the box, add 1, put it back."
            }
            "s_Count = s_Count * 2;" => {
                "Take what's in the box, times 2, put it back. The star means times."
            }
            "s_Count = s_Count - 3;" => {
                "Take what's in the box, minus 3, put it back. It can go below zero."
            }
            "s_Count = 0;" => "A number box is never really empty, so we put a 0 in.",
            _ => "This makes the box. “int” means a whole number goes in, and it starts with 0.",
        });
    }

    fn condition(&mut self, ui: &mut Ui) {
        ui.add(Slider::new(&mut self.health, 0..=10).text("hearts"));
        let low = self.health < 3;
        let lines = [
            ("if (hearts < 3) {", None),
            ("    ShowText(\"Eat something!\");", Some(true)),
            ("} else {", None),
            ("    ShowText(\"All good\");", Some(false)),
            ("}", None),
        ];
        code_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            for (line, when) in lines {
                let runs = when == Some(low);
                let fill = if runs {
                    Color32::from_rgb(0x24, 0x50, 0x3a)
                } else {
                    Color32::TRANSPARENT
                };
                Frame::new().fill(fill).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut job = colorize(line, FontId::monospace(14.0));
                    if when == Some(!low) {
                        for section in &mut job.sections {
                            section.format.color = Color32::from_gray(95);
                        }
                    }
                    ui.label(job);
                });
            }
        });
        let answer = if low { "yes" } else { "no" };
        ui.label(format!("Is {} smaller than 3? {answer}.", self.health));
        let (text, color) = if low {
            ("Eat something!", WARNING)
        } else {
            ("All good", GOOD)
        };
        ui.label(RichText::new(text).size(20.0).color(color));
        ui.weak("“else” means otherwise. You can leave it out if nothing should happen then.");
    }

    fn quiz(&mut self, ui: &mut Ui) {
        let question = &QUIZ[self.question];
        ui.label(format!("Puzzle {} of {}", self.question + 1, QUIZ.len()));
        code_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, line) in question.lines.iter().enumerate() {
                let job = colorize(line, FontId::monospace(14.0));
                let row = Button::selectable(self.picked == Some(i), job);
                if ui.add(row).clicked() {
                    self.picked = Some(i);
                }
            }
        });
        match self.picked {
            None => _ = ui.label("Which line is wrong? Click it."),
            Some(line) if line == question.wrong => {
                ui.colored_label(GOOD, "Yes, that's the one.");
                ui.label(question.answer);
                let last = self.question + 1 == QUIZ.len();
                let text = if last { "Start over" } else { "Next puzzle" };
                if ui.button(text).clicked() {
                    self.question = (self.question + 1) % QUIZ.len();
                    self.picked = None;
                }
            }
            Some(_) => _ = ui.colored_label(BAD, "This line is fine. Try another one."),
        }
    }

    fn screen(&mut self, ui: &mut Ui) -> Option<Action> {
        let width = ui.available_width().min(640.0);
        let scale = width / 1280.0;
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, 720.0 * scale), Sense::click_and_drag());
        self.at += response.drag_delta() / scale;
        self.at = self.at.clamp(Pos2::ZERO, pos2(1270.0, 700.0)).round();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_rgb(0x5d, 0x8f, 0xb8));
        let ground = Rect::from_min_max(
            rect.left_center() + vec2(0.0, rect.height() * 0.2),
            rect.max,
        );
        painter.rect_filled(ground, 4.0, Color32::from_rgb(0x4e, 0x7d, 0x4a));
        let peak = rect.center() + Vec2::new(rect.width() * 0.2, -rect.height() * 0.1);
        let hill = vec![
            pos2(peak.x - rect.width() * 0.22, ground.top()),
            peak,
            pos2(peak.x + rect.width() * 0.2, ground.top()),
        ];
        let brown = Color32::from_rgb(0x6b, 0x62, 0x5a);
        painter.add(Shape::convex_polygon(hill, brown, Stroke::NONE));
        for i in 0..5 {
            let center = rect.min + vec2(18.0 + i as f32 * 18.0, 18.0);
            heart(&painter, center, 7.0, RED);
        }
        let [r, g, b] = self.color.map(|c| (c * 255.0).round() as u8);
        let font = FontId::proportional((24.0 * self.size * scale).max(5.0));
        let at = rect.min + self.at.to_vec2() * scale;
        let shadow = Color32::from_black_alpha(200);
        painter.text(
            at + vec2(1.0, 1.0),
            Align2::LEFT_TOP,
            &self.text,
            font.clone(),
            shadow,
        );
        painter.text(
            at,
            Align2::LEFT_TOP,
            &self.text,
            font,
            Color32::from_rgb(r, g, b),
        );

        ui.horizontal(|ui| {
            ui.label("Text");
            ui.add(
                TextEdit::singleline(&mut self.text)
                    .char_limit(60)
                    .desired_width(220.0),
            );
            ui.label("Color");
            ui.color_edit_button_rgb(&mut self.color);
        });
        ui.horizontal(|ui| {
            ui.add(
                Slider::new(&mut self.at.x, 0.0..=1270.0)
                    .step_by(1.0)
                    .text("from the left"),
            );
        });
        ui.add(
            Slider::new(&mut self.at.y, 0.0..=700.0)
                .step_by(1.0)
                .text("from the top"),
        );
        ui.add(
            Slider::new(&mut self.size, 0.5..=3.0)
                .step_by(0.1)
                .text("size"),
        );
        let code = self.text_code();
        show_code(ui, &code);
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.small_button("Copy").clicked() {
                ui.copy_text(code.clone());
            }
            if ui.small_button("Put into my main.cpp").clicked() {
                action = Some(Action::Insert(Place::Draw, code.clone()));
            }
        });
        ui.weak("The game uses its own font, so it looks a little different there.");
        action
    }

    fn text_code(&self) -> String {
        // % ist für c.Text n platzhalter, einzeln muss es doppelt da stehen
        let text = self.text.replace('\\', "\\\\").replace('"', "\\\"");
        let text = text.replace('%', "%%");
        let [r, g, b] = self.color.map(number);
        format!(
            "c.Text({}, {}, {}, totk::Color4f{{{r}, {g}, {b}, 1}}, \"{text}\");",
            self.at.x,
            self.at.y,
            number(self.size)
        )
    }

    fn buttons(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (down, name) in self.down.iter_mut().zip(["Hold ZL", "Hold Up"]) {
                let fill = if *down {
                    Color32::from_rgb(0x2a, 0x7a, 0x99)
                } else {
                    Color32::from_gray(60)
                };
                if ui.add(Button::new(name).fill(fill)).clicked() {
                    *down = !*down;
                }
            }
            if ui.button("Next frame").clicked() {
                let mut new = self.down;
                for (new, old) in new.iter_mut().zip(self.before) {
                    *new &= !old;
                }
                self.frames.push((self.down, new));
                self.before = self.down;
            }
            if ui.button("Clear").clicked() {
                self.frames.clear();
                self.before = [false; 2];
            }
        });
        let names = |b: [bool; 2]| match b {
            [true, true] => "ZL + Up",
            [true, false] => "ZL",
            [false, true] => "Up",
            _ => "nothing",
        };
        if self.frames.is_empty() {
            ui.weak("Switch on “Hold ZL”, then click “Next frame”. Then the same with “Hold Up”.");
        }
        let first = self.frames.len().saturating_sub(6);
        Grid::new("frames").spacing([28.0, 6.0]).show(ui, |ui| {
            for head in ["Frame", "held", "pressed", "Link jumps?"] {
                ui.label(RichText::new(head).color(ACCENT));
            }
            ui.end_row();
            for (i, (held, new)) in self.frames.iter().enumerate().skip(first) {
                ui.label((i + 1).to_string());
                ui.monospace(names(*held));
                ui.monospace(names(*new));
                if held[0] && new[1] {
                    ui.colored_label(GOOD, "yes!");
                } else {
                    ui.weak("no");
                }
                ui.end_row();
            }
        });
    }

    fn position(&mut self, ui: &mut Ui) {
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 220.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, DARK);
        let origin = rect.center() + vec2(0.0, 25.0);
        let project =
            |x: f32, y: f32, z: f32| origin + vec2((x - z) * 17.0, (x + z) * 8.0 - y * 13.0);
        let line = Stroke::new(1.0, Color32::from_rgb(0x3c, 0x5c, 0x44));
        for i in -5..=5 {
            let i = i as f32;
            painter.line_segment([project(i, 0.0, -5.0), project(i, 0.0, 5.0)], line);
            painter.line_segment([project(-5.0, 0.0, i), project(5.0, 0.0, i)], line);
        }
        let colors = [RED, GOOD, Color32::from_rgb(0x5a, 0x9c, 0xf0)];
        let ends = [
            project(6.0, 0.0, 0.0),
            project(0.0, 9.0, 0.0),
            project(0.0, 0.0, 6.0),
        ];
        for ((end, color), name) in ends.into_iter().zip(colors).zip(["x", "y", "z"]) {
            painter.line_segment([project(0.0, 0.0, 0.0), end], Stroke::new(2.0, color));
            let font = FontId::monospace(15.0);
            painter.text(
                end + vec2(0.0, -10.0),
                Align2::CENTER_CENTER,
                name,
                font,
                color,
            );
        }
        let [x, y, z] = self.place.map(|v| v as f32);
        let (ground, link) = (project(x, 0.0, z), project(x, y, z));
        painter.circle_filled(ground, 5.0, Color32::from_black_alpha(160));
        painter.line_segment([ground, link], Stroke::new(1.0, Color32::from_gray(130)));
        painter.circle_filled(link, 8.0, Color32::from_rgb(0x7c, 0xd6, 0x8a));
        for (value, (name, range)) in
            self.place
                .iter_mut()
                .zip([("x", -5..=5), ("y, up", 0..=8), ("z", -5..=5)])
        {
            ui.add(Slider::new(value, range).text(name));
        }
        let mut code = String::from("totk::Vec3f pos = totk::ActorPos(s_Player);");
        for (value, name) in self.place.iter().zip(["x", "y", "z"]) {
            match value {
                0 => {}
                1.. => code += &format!("\npos.{name} += {value};"),
                _ => code += &format!("\npos.{name} -= {};", -value),
            }
        }
        show_code(ui, &code);
        ui.weak("The black dot is the spot on the ground. One step is about one meter.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_becomes_safe_code() {
        let demo = Demos {
            text: "100% \"wow\" \\".into(),
            color: [1.0, 0.5, 0.0],
            ..Default::default()
        };
        assert_eq!(
            demo.text_code(),
            r#"c.Text(500, 40, 1.2f, totk::Color4f{1.0f, 0.5f, 0.0f, 1}, "100%% \"wow\" \\");"#
        );
    }
}
