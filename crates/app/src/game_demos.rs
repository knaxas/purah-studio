//! Die Spielereien für die TotK-Kapitel
use eframe::egui::{
    Align2, Button, Color32, FontId, Label, Rect, RichText, Sense, Slider, Stroke, StrokeKind, Ui,
    vec2,
};

use crate::{
    demos::{heart, show_code, tick},
    docs::{ACCENT, CPP, TOTK, code_frame},
    shared::{BAD, GOOD},
};

const DARK: Color32 = Color32::from_rgb(0x1b, 0x1f, 0x23);
const RED: Color32 = Color32::from_rgb(0xe8, 0x4a, 0x55);
const TEMPLATE: Color32 = Color32::from_rgb(0xe5, 0xc0, 0x4b);
const YOURS: Color32 = Color32::from_rgb(0xd8, 0x9a, 0xe8);

#[derive(Clone, Copy, PartialEq)]
enum From {
    Cpp,
    Totk,
    Template,
    Yours,
}

impl From {
    const ALL: [Self; 4] = [Self::Cpp, Self::Totk, Self::Template, Self::Yours];

    fn color(self) -> Color32 {
        match self {
            Self::Cpp => CPP,
            Self::Totk => TOTK,
            Self::Template => TEMPLATE,
            Self::Yours => YOURS,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Cpp => "C++",
            Self::Totk => "TotK",
            Self::Template => "our template",
            Self::Yours => "you made it up",
        }
    }
}

type Word = (&'static str, From, &'static str);

const XRAY: &[&[Word]] = &[
    &[
        (
            "if",
            From::Cpp,
            "Only do the next part when the question in the brackets is true.",
        ),
        ("(", From::Cpp, "Brackets around the question."),
        (
            "s_Player",
            From::Template,
            "This is Link. The template looks for him and puts him into this variable.",
        ),
        ("!=", From::Cpp, "Is not the same as."),
        (
            "nullptr",
            From::Cpp,
            "Nothing. So the question is: do we have a Link?",
        ),
        (
            ") {",
            From::Cpp,
            "Everything up to the closing } belongs to the if.",
        ),
    ],
    &[
        (
            "    totk::Vec3f",
            From::Template,
            "Three numbers for a place: x, y and z. The game stores places the same way.",
        ),
        ("pos", From::Yours, "Just a name. You could call it banana."),
        ("=", From::Cpp, "Put the right side into the left side."),
        (
            "totk::ActorPos",
            From::Template,
            "A helper that reads where an actor is.",
        ),
        (
            "(s_Player);",
            From::Template,
            "Link again. We want his place.",
        ),
    ],
    &[
        (
            "    pos.y",
            From::Yours,
            "The height of your place. In TotK, y is up.",
        ),
        ("+=", From::Cpp, "Add to what's already there."),
        (
            "5;",
            From::Cpp,
            "A number. That it means five meters is TotK knowledge, for C++ it's only a 5.",
        ),
    ],
    &[
        (
            "    game::RequestSpawn",
            From::Template,
            "A helper that asks the game for a new actor.",
        ),
        ("(", From::Cpp, "What the function needs comes in here."),
        (
            "\"Animal_Kokko_A\"",
            From::Totk,
            "The internal name of a Cucco. No C++ book can tell you that, you find it in the actor finder.",
        ),
        (", pos,", From::Yours, "Your place from above."),
        (
            "totk::ActorRot(s_Player)",
            From::Template,
            "It looks where Link looks.",
        ),
        (
            ");",
            From::Cpp,
            "The end of the line. Never forget the semicolon.",
        ),
    ],
    &[("}", From::Cpp, "The end of the if.")],
];

/// Was die Actors laut ihren Spieldateien wirklich dabeihaben
const THINGS: &[(&str, &str, &[usize])] = &[
    ("Link", "Player", &[0, 1, 2, 3, 4, 5, 6, 7]),
    ("Bokoblin", "Enemy_Bokoblin_Junior", &[0, 1, 2, 3, 4, 5, 6]),
    ("Master Sword", "Weapon_Sword_070", &[0, 1, 2, 3, 4, 5, 8]),
    ("Apple", "Item_Fruit_A", &[0, 1, 2, 3, 4]),
    ("Arrow", "NormalArrow", &[0, 1, 2, 4, 9]),
];

const COMPONENTS: &[(&str, &str, &str)] = &[
    ("Model", "0x01", "It can be seen. Shape, colors and bones."),
    (
        "Physics",
        "0x0a",
        "It falls down, rolls and bumps into things.",
    ),
    (
        "Chemistry",
        "0x30",
        "It can burn, freeze, get wet or be hit by lightning.",
    ),
    (
        "Life",
        "0x5f",
        "It has hearts. Yes, even an apple can break.",
    ),
    ("Death", "0x39", "It can be gone for good, and knows why."),
    ("Animations", "0x08", "It moves its body."),
    ("Equipment", "0x46", "It has hands for weapons."),
    (
        "Player",
        "0x75",
        "Only Link has this. Stamina, swimming, last safe place.",
    ),
    ("Weapon", "0x41", "It can be held, drawn and put away."),
    ("Shootable", "0x88", "It flies and gets stuck in things."),
];

struct Goal {
    name: &'static str,
    /// Welcher Offset, und wo man danach steht
    steps: &'static [(&'static str, &'static str)],
    value: &'static str,
    code: &'static str,
}

const GOALS: &[Goal] = &[
    Goal {
        name: "Hearts",
        steps: &[
            ("0x220", "Link's component list"),
            ("0x5f * 8", "his life component"),
            ("0x1830", "a small box for the hearts"),
            ("0x8", "the number itself"),
        ],
        value: "12, that's 3 hearts in quarters",
        code: "components = Follow(link + 0x220);\nlife = Follow(components + 0x5f * 8);\nbox = Follow(life + 0x1830);\nhearts = box + 8;",
    },
    Goal {
        name: "Stamina",
        steps: &[
            ("0x220", "Link's component list"),
            ("0x75 * 8", "his player component"),
            ("0x13cc", "the number itself"),
        ],
        value: "1000.0, or wherever his wheel is",
        code: "components = Follow(link + 0x220);\nplayer = Follow(components + 0x75 * 8);\nstamina = player + 0x13cc;",
    },
    Goal {
        name: "Position",
        steps: &[("0x2ac", "the three numbers x, y and z")],
        value: "right inside Link, no note to follow",
        code: "position = link + 0x2ac;",
    },
];

const HOOKS: &[(&str, &str)] = &[
    ("No hook", "// the game does its thing"),
    ("Only watch", "Logging.Log(\"Ouch!\");\nOrig(link, damage);"),
    ("Half damage", "Orig(link, damage / 2);"),
    ("Never call Orig", "// nothing here, so nothing happens"),
];

const HOUSES: [&str; 5] = ["0x100", "0x104", "0x108", "0x10c", "0x110"];

pub struct GameDemos {
    word: (usize, usize),
    thing: usize,
    component: usize,
    goal: usize,
    walked: usize,
    starts: u64,
    offset: usize,
    hour: f32,
    hook: usize,
    life: i32,
    flash: f32,
    log: Vec<&'static str>,
    houses: [i32; 5],
    note: usize,
}

impl Default for GameDemos {
    fn default() -> Self {
        Self {
            word: (3, 2),
            thing: 0,
            component: 0,
            goal: 0,
            walked: 0,
            starts: 1,
            offset: 0,
            hour: 21.0,
            hook: 0,
            life: 20,
            flash: 0.0,
            log: Vec::new(),
            houses: [3, 7, 12, 0, 5],
            note: 2,
        }
    }
}

impl GameDemos {
    pub fn ui(&mut self, ui: &mut Ui, name: &str) {
        match name {
            "xray" => self.xray(ui),
            "pointer" => self.pointer(ui),
            "actor" => self.actor(ui),
            "path" => self.path(ui),
            "base" => self.base(ui),
            "clock" => self.clock(ui),
            _ => self.hook(ui),
        }
    }

    fn xray(&mut self, ui: &mut Ui) {
        code_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (y, line) in XRAY.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (x, (word, from, _)) in line.iter().enumerate() {
                        let trimmed = word.trim_start();
                        if trimmed.len() < word.len() {
                            ui.add_space(24.0);
                        }
                        let mut text = RichText::new(trimmed)
                            .monospace()
                            .size(14.0)
                            .color(from.color());
                        if self.word == (y, x) {
                            text = text.background_color(Color32::from_gray(70));
                        }
                        let label = Label::new(text).sense(Sense::click()).selectable(false);
                        if ui.add(label).clicked() {
                            self.word = (y, x);
                        }
                    }
                });
            }
        });
        let (word, from, about) = XRAY[self.word.0][self.word.1];
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(word.trim())
                    .monospace()
                    .size(15.0)
                    .color(from.color()),
            );
            ui.label(RichText::new(from.name()).color(from.color()));
        });
        ui.label(RichText::new(about).size(14.5));
        ui.horizontal_wrapped(|ui| {
            for from in From::ALL {
                ui.label(RichText::new(from.name()).size(12.5).color(from.color()));
                ui.add_space(6.0);
            }
        });
    }

    fn pointer(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
        let width = rect.width() / HOUSES.len() as f32;
        for (i, address) in HOUSES.iter().enumerate() {
            let min = rect.min + vec2(i as f32 * width + 4.0, 20.0);
            let cell = Rect::from_min_size(min, vec2(width - 8.0, 60.0));
            let on = i == self.note;
            let color = if on { ACCENT } else { Color32::from_gray(70) };
            let painter = ui.painter();
            painter.rect(cell, 6.0, DARK, Stroke::new(2.0, color), StrokeKind::Inside);
            let center = Align2::CENTER_CENTER;
            let value = self.houses[i].to_string();
            let font = FontId::proportional(22.0);
            painter.text(cell.center(), center, value, font, Color32::WHITE);
            let below = cell.center_bottom() + vec2(0.0, 12.0);
            let font = FontId::monospace(13.0);
            painter.text(below, center, address, font, Color32::from_gray(170));
            if on {
                let above = cell.center_top() - vec2(0.0, 10.0);
                painter.text(above, center, "note", FontId::monospace(13.0), ACCENT);
            }
            let response = ui.interact(cell, ui.scope_id().with(("house", i)), Sense::click());
            if response.clicked() {
                self.note = i;
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Next house").clicked() {
                self.note = (self.note + 1) % HOUSES.len();
            }
            if ui.button("*note = 9").clicked() {
                self.houses[self.note] = 9;
            }
        });
        let (at, value) = (HOUSES[self.note], self.houses[self.note]);
        show_code(
            ui,
            &format!("note    // {at}, the address\n*note   // {value}, what lives there"),
        );
        ui.weak("Click a house to write its address on the note.");
    }

    fn actor(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, (name, ..)) in THINGS.iter().enumerate() {
                if ui.selectable_label(self.thing == i, *name).clicked() {
                    self.thing = i;
                    self.component = 0;
                }
            }
        });
        let (_, id, has) = THINGS[self.thing];
        ui.label(RichText::new(id).monospace().size(16.0).color(TOTK));
        ui.horizontal_wrapped(|ui| {
            for (i, (name, ..)) in COMPONENTS.iter().enumerate() {
                let on = has.contains(&i);
                let color = if on {
                    Color32::WHITE
                } else {
                    Color32::from_gray(90)
                };
                let button = Button::new(RichText::new(*name).color(color))
                    .fill(if on {
                        Color32::from_rgb(0x26, 0x5a, 0x48)
                    } else {
                        DARK
                    })
                    .min_size(vec2(96.0, 30.0));
                if ui.add(button).clicked() {
                    self.component = i;
                }
            }
        });
        let (name, number, about) = COMPONENTS[self.component];
        let owns = has.contains(&self.component);
        ui.label(RichText::new(format!("{name}, component {number}")).color(ACCENT));
        ui.label(RichText::new(about).size(14.5));
        if !owns {
            ui.colored_label(
                BAD,
                "This one doesn't have it. The place in its list is empty.",
            );
        }
    }

    fn path(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (i, goal) in GOALS.iter().enumerate() {
                if ui.selectable_label(self.goal == i, goal.name).clicked() {
                    self.goal = i;
                    self.walked = 0;
                }
            }
        });
        let goal = &GOALS[self.goal];
        let row = |ui: &mut Ui, left: &str, text: &str, on: bool, last: bool| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let painter = ui.painter_at(rect);
            let color = match (on, last) {
                (false, _) => Color32::from_gray(90),
                (true, false) => Color32::WHITE,
                (true, true) => GOOD,
            };
            painter.rect_filled(rect, 6.0, DARK);
            let font = FontId::monospace(14.0);
            let at = rect.left_center() + vec2(12.0, 0.0);
            painter.text(
                at,
                Align2::LEFT_CENTER,
                left,
                font,
                if on { TOTK } else { color },
            );
            let at = rect.left_center() + vec2(130.0, 0.0);
            let font = FontId::proportional(14.5);
            painter.text(at, Align2::LEFT_CENTER, text, font, color);
        };
        row(ui, "s_Player", "Link, you start here", true, false);
        for (i, (offset, text)) in goal.steps.iter().enumerate() {
            let on = i < self.walked;
            let text = if on { text } else { "?" };
            row(
                ui,
                &format!("+ {offset}"),
                text,
                on,
                i + 1 == goal.steps.len(),
            );
        }
        let done = self.walked == goal.steps.len();
        ui.horizontal(|ui| {
            let next = Button::new("Take the next step");
            if ui.add_enabled(!done, next).clicked() {
                self.walked += 1;
            }
            if ui.button("Start again").clicked() {
                self.walked = 0;
            }
        });
        if done {
            ui.label(RichText::new(goal.value).size(15.0).color(GOOD));
        }
        let lines: Vec<&str> = goal.code.lines().take(self.walked).collect();
        if !lines.is_empty() {
            show_code(ui, &lines.join("\n"));
            ui.weak("Shortened. The real code is below.");
        }
    }

    fn base(&mut self, ui: &mut Ui) {
        const KNOWN: [(&str, u64); 3] = [
            ("teleport", 0x0069_a18c),
            ("weather", 0x01da_88a4),
            ("camera", 0x00c7_de88),
        ];
        ui.horizontal(|ui| {
            for (i, (name, _)) in KNOWN.iter().enumerate() {
                ui.selectable_value(&mut self.offset, i, *name);
            }
        });
        // nur damit es jedes mal anders aussieht
        let base = 0x80_0000_0000 + (self.starts.wrapping_mul(0x9e37_79b9) & 0x7fff_f000);
        let offset = KNOWN[self.offset].1;
        for (left, value, right, color) in [
            (
                "start of the game",
                base,
                "new every time",
                Color32::from_gray(200),
            ),
            ("+ offset", offset, "always the same", TOTK),
            (
                "= real address",
                base + offset,
                "what Resolve gives you",
                ACCENT,
            ),
        ] {
            ui.horizontal(|ui| {
                ui.add_sized([150.0, 20.0], Label::new(left));
                let text = RichText::new(format!("{value:#014x}")).monospace();
                ui.label(text.size(16.0).color(color));
                ui.weak(right);
            });
        }
        if ui.button("Start the game again").clicked() {
            self.starts += 1;
        }
    }

    fn clock(&mut self, ui: &mut Ui) {
        ui.add(
            Slider::new(&mut self.hour, 0.0..=23.5)
                .step_by(0.5)
                .text("hour"),
        );
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
        let light = (1.0 - (self.hour - 12.0).abs() / 7.0).clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| (a + (b - a) * light) as u8;
        let sky = Color32::from_rgb(mix(14.0, 110.0), mix(18.0, 180.0), mix(48.0, 235.0));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, sky);
        let day = (5.0..19.0).contains(&self.hour);
        let part = if day {
            (self.hour - 5.0) / 14.0
        } else {
            (self.hour + 5.0) % 24.0 / 10.0
        };
        let up = (part * std::f32::consts::PI).sin();
        let at = rect.left_bottom() + vec2(part * rect.width(), -10.0 - up * 56.0);
        let color = if day {
            Color32::from_rgb(0xff, 0xd8, 0x5a)
        } else {
            Color32::from_gray(225)
        };
        painter.circle_filled(at, 11.0, color);
        let (hour, minute) = (self.hour as u32, (self.hour.fract() * 60.0) as u32);
        painter.text(
            rect.right_top() + vec2(-12.0, 10.0),
            Align2::RIGHT_TOP,
            format!("{hour}:{minute:02}"),
            FontId::proportional(18.0),
            Color32::WHITE,
        );
        let seconds = self.hour * 3600.0;
        show_code(
            ui,
            &format!(
                "wanted seconds = {seconds}; // {} hours x 3600\nwanted day     = -1;    // same day\nflags          = flags | 2;",
                self.hour
            ),
        );
        ui.weak("Shortened. The game sees the flag in the next frame and sets its clock.");
    }

    fn hook(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, (name, _)) in HOOKS.iter().enumerate() {
                ui.selectable_value(&mut self.hook, i, *name);
            }
        });
        if self.flash > 0.0 {
            self.flash -= tick(ui);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let painter = ui.painter_at(rect);
        let hit = Color32::from_rgb(0x5a, 0x22, 0x26);
        painter.rect_filled(rect, 6.0, if self.flash > 0.0 { hit } else { DARK });
        for i in 0..5 {
            let center = rect.left_center() + vec2(28.0 + i as f32 * 36.0, 0.0);
            heart(&painter, center, 13.0, Color32::from_gray(60));
            let full = ((self.life - i * 4) as f32 / 4.0).clamp(0.0, 1.0);
            let left = center.x - 14.0;
            let part = Rect::from_x_y_ranges(left..=left + 28.0 * full, rect.y_range());
            heart(&painter.with_clip_rect(part), center, 13.0, RED);
        }
        ui.horizontal(|ui| {
            if ui.button("A Bokoblin hits Link").clicked() {
                let (damage, line) = match self.hook {
                    0 => (4, "The game took one heart."),
                    1 => (
                        4,
                        "Your code wrote \"Ouch!\", then the game took one heart.",
                    ),
                    2 => (
                        2,
                        "Your code cut the damage in half, the game took half a heart.",
                    ),
                    _ => (
                        0,
                        "Your code ran, the game's function never did. Link is invincible.",
                    ),
                };
                self.life = (self.life - damage).max(0);
                self.flash = if damage > 0 { 0.25 } else { 0.0 };
                self.log.push(line);
                if self.log.len() > 3 {
                    self.log.remove(0);
                }
            }
            if ui.button("Heal").clicked() {
                self.life = 20;
                self.log.clear();
            }
        });
        for line in &self.log {
            ui.label(*line);
        }
        show_code(ui, HOOKS[self.hook].1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_data_fits_together() {
        for (name, _, has) in THINGS {
            assert!(has.iter().all(|i| *i < COMPONENTS.len()), "{name}");
        }
        for goal in GOALS {
            assert_eq!(goal.steps.len(), goal.code.lines().count(), "{}", goal.name);
        }
        let (y, x) = GameDemos::default().word;
        assert_eq!(XRAY[y][x].1.name(), "TotK");
    }
}
