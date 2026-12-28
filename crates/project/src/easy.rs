//! Fertige Funktionen für alle, die noch nicht coden können. Die landen in einer easy.hpp neben der
//! main.cpp, jede in ihrem eigenen Block, und in der ersten Zeile davon stehen die Einstellungen.
use std::{fs, path::Path};

use crate::write_atomic;

pub const HEADER: &str = "code/source/program/easy.hpp";
pub const MAIN: &str = "code/source/program/main.cpp";
const WORLD: &str = "code/source/program/world.hpp";
/// Nur dafür stimmen die Adressen
pub const VERSIONS: [&str; 5] = ["1.0.0", "1.1.0", "1.1.1", "1.2.0", "1.2.1"];

const CALLS: &str = "// [calls]";
const CALLS_END: &str = "// [end calls]";

pub enum Kind {
    Number {
        min: f64,
        max: f64,
        step: f64,
        default: f64,
    },
    /// Taste halten + Taste drücken
    Buttons(&'static str),
    /// Anzeigename und Wert im Code
    Choice(&'static [(&'static str, &'static str)]),
    Text(&'static str),
}

pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Nur wichtig, wenn dieses andere Feld einen der Werte hat
    pub only: Option<(&'static str, &'static [&'static str])>,
}

impl Param {
    const fn only(self, key: &'static str, values: &'static [&'static str]) -> Self {
        Self {
            only: Some((key, values)),
            ..self
        }
    }
}

pub struct Recipe {
    pub id: &'static str,
    pub group: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub params: &'static [Param],
    code: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

pub struct Added {
    pub number: u32,
    pub recipe: Option<&'static Recipe>,
    pub values: Vec<Value>,
    /// Der Code im Block wurde von Hand geändert.
    pub edited: bool,
}

pub const BUTTONS: &[(&str, &str, &str)] = &[
    ("ZL + D-pad up", "ZL", "Up"),
    ("ZL + D-pad down", "ZL", "Down"),
    ("ZL + D-pad left", "ZL", "Left"),
    ("ZL + D-pad right", "ZL", "Right"),
    ("L3 + D-pad up", "StickL", "Up"),
    ("L3 + D-pad down", "StickL", "Down"),
    ("L3 + D-pad left", "StickL", "Left"),
    ("L3 + D-pad right", "StickL", "Right"),
];

const THINGS: &[(&str, &str)] = &[
    ("Bokoblin", "Enemy_Bokoblin_Junior"),
    ("Blue Bokoblin", "Enemy_Bokoblin_Middle"),
    ("Moblin", "Enemy_Moriblin_Junior"),
    ("Chuchu", "Enemy_Chuchu_Junior"),
    ("Gibdo", "Enemy_Zombie_Junior"),
    ("Lynel", "Enemy_Lynel_Junior"),
    ("Gloom Hands", "MiasmaSwarm"),
    ("Cucco", "Animal_Kokko_A"),
    ("Cow", "Animal_Cow_A"),
    ("Fairy", "Animal_Insect_F"),
    ("Apple", "Item_Fruit_A"),
    ("Diamond", "Item_Ore_A"),
    ("Explosive barrel", "BarrelBomb"),
    ("Lightning strike", "LightningStrike"),
];

const fn number(
    key: &'static str,
    label: &'static str,
    [min, max, step, default]: [f64; 4],
) -> Param {
    Param {
        key,
        label,
        kind: Kind::Number {
            min,
            max,
            step,
            default,
        },
        only: None,
    }
}

const fn buttons(key: &'static str, label: &'static str, default: &'static str) -> Param {
    Param {
        key,
        label,
        kind: Kind::Buttons(default),
        only: None,
    }
}

const WEATHER: &[(&str, &str)] = &[
    ("Clear", "0"),
    ("Cloudy", "1"),
    ("Rain", "2"),
    ("Heavy rain", "3"),
    ("Thunder", "6"),
    ("Thunder and rain", "7"),
];

const WHEN: &[(&str, &str)] = &[
    ("I press the buttons", "button"),
    ("Always", "always"),
    ("Link gets hurt", "hurt"),
    ("Hearts are below", "hearts"),
    ("Link is higher than", "high"),
    ("Link is lower than", "low"),
    ("Rupees are at least", "rich"),
    ("Rupees are below", "poor"),
    ("It is night", "night"),
    ("It is day", "day"),
];

const THEN: &[(&str, &str)] = &[
    ("Heal hearts", "heal"),
    ("Lose hearts", "hurt"),
    ("Fill the stamina", "stamina"),
    ("Spawn something", "spawn"),
    ("Push Link up", "push"),
    ("Give rupees", "give"),
    ("Take rupees", "take"),
    ("Change the time", "time"),
    ("Change the weather for 60 seconds", "weather"),
    ("Show a text", "text"),
];

const fn choice(
    key: &'static str,
    label: &'static str,
    all: &'static [(&'static str, &'static str)],
) -> Param {
    Param {
        key,
        label,
        kind: Kind::Choice(all),
        only: None,
    }
}

const EVERY: Param = number("seconds", "Every … seconds", [0.5, 600.0, 0.5, 10.0]);
const THING: Param = Param {
    key: "what",
    label: "What",
    kind: Kind::Choice(THINGS),
    only: None,
};
const SKY: Param = choice("weather", "Weather", WEATHER);
const COUNT: Param = number("count", "How many", [1.0, 10.0, 1.0, 1.0]);
const DISTANCE: Param = number("distance", "Meters in front of Link", [0.0, 30.0, 0.5, 5.0]);

pub const RECIPES: &[Recipe] = &[
    Recipe {
        id: "lose_hearts",
        group: "Hearts and stamina",
        name: "Lose hearts over time",
        about: "Link loses hearts every few seconds. He always keeps a quarter heart, so this alone never kills him.",
        params: &[
            EVERY,
            number("hearts", "Hearts lost", [0.25, 20.0, 0.25, 1.0]),
        ],
        code: "\
u64 s_Timer = 0;

void OnFrame(totk::ActorBase* link) {
    if (!Every(s_Timer, Seconds)) return;
    s32* life = Life(link); // counted in quarter hearts
    if (life == nullptr || *life <= 1) return;
    const s32 left = *life - static_cast<s32>(Hearts * 4);
    *life = left < 1 ? 1 : left;
}",
    },
    Recipe {
        id: "gain_hearts",
        group: "Hearts and stamina",
        name: "Regain hearts over time",
        about: "Link slowly heals by himself.",
        params: &[
            EVERY,
            number("hearts", "Hearts gained", [0.25, 20.0, 0.25, 1.0]),
        ],
        code: "\
u64 s_Timer = 0;

void OnFrame(totk::ActorBase* link) {
    if (!Every(s_Timer, Seconds)) return;
    s32* life = Life(link); // counted in quarter hearts
    const s32 full = FullLife(link);
    if (life == nullptr || *life < 1 || *life >= full) return;
    const s32 now = *life + static_cast<s32>(Hearts * 4);
    *life = now > full ? full : now;
}",
    },
    Recipe {
        id: "heal_button",
        group: "Hearts and stamina",
        name: "Heal with a button",
        about: "Fills all hearts when you press the buttons.",
        params: &[buttons("button", "Buttons", "ZL + D-pad up")],
        code: "\
volatile bool s_Go = false;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

void OnFrame(totk::ActorBase* link) {
    if (!s_Go) return;
    s_Go = false;
    s32* life = Life(link);
    const s32 full = FullLife(link);
    if (life != nullptr && *life > 0 && *life < full) *life = full;
}",
    },
    Recipe {
        id: "heart_limit",
        group: "Hearts and stamina",
        name: "Heart limit",
        about: "Link can never have more than this many hearts. Good for a challenge run.",
        params: &[number("hearts", "Most hearts", [0.25, 40.0, 0.25, 1.0])],
        code: "\
void OnFrame(totk::ActorBase* link) {
    s32* life = Life(link); // counted in quarter hearts
    const s32 most = static_cast<s32>(Hearts * 4);
    if (life != nullptr && *life > most) *life = most;
}",
    },
    Recipe {
        id: "endless_stamina",
        group: "Hearts and stamina",
        name: "Endless stamina",
        about: "Running, climbing and gliding no longer use up stamina.",
        params: &[],
        code: "\
void OnFrame(totk::ActorBase* link) {
    FillStamina(link);
}",
    },
    Recipe {
        id: "jump_up",
        group: "Moving around",
        name: "Shoot up into the air",
        about: "Puts Link high above his current place. Open the paraglider on the way down.",
        params: &[
            number("meters", "Meters up", [2.0, 500.0, 1.0, 30.0]),
            buttons("button", "Buttons", "ZL + D-pad up"),
        ],
        code: "\
volatile bool s_Go = false;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

void OnFrame(totk::ActorBase* link) {
    if (!s_Go) return;
    s_Go = false;
    totk::Vec3f pos = totk::ActorPos(link);
    pos.y += Meters;
    game::SetTransform(link, pos, totk::ActorRot(link));
}",
    },
    Recipe {
        id: "save_place",
        group: "Moving around",
        name: "Remember a place and return",
        about: "One button combination remembers where Link stands, the other one brings him back. The place is forgotten when you quit the game.",
        params: &[
            buttons("save", "Remember", "ZL + D-pad left"),
            buttons("back", "Return", "ZL + D-pad right"),
        ],
        code: "\
volatile bool s_Save = false;
volatile bool s_Back = false;
bool s_HasPlace = false;
totk::Vec3f s_Place{};

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, SaveHold, SavePress)) s_Save = true;
    if (Pressed(held, pressed, BackHold, BackPress)) s_Back = true;
}

void OnFrame(totk::ActorBase* link) {
    if (s_Save) {
        s_Place = totk::ActorPos(link);
        s_HasPlace = true;
    }
    if (s_Back && s_HasPlace) game::SetTransform(link, s_Place, totk::ActorRot(link));
    s_Save = false;
    s_Back = false;
}",
    },
    Recipe {
        id: "spawn_button",
        group: "Enemies and items",
        name: "Spawn something with a button",
        about: "Enemies, animals or items appear in front of Link.",
        params: &[
            THING,
            COUNT,
            DISTANCE,
            buttons("button", "Buttons", "ZL + D-pad down"),
        ],
        code: "\
volatile bool s_Go = false;
Spawner s_Spawner;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

void OnFrame(totk::ActorBase* link) {
    if (s_Go) s_Spawner.Start(static_cast<int>(Count));
    s_Go = false;
    s_Spawner.OnFrame(link, What, Distance);
}",
    },
    Recipe {
        id: "spawn_timer",
        group: "Enemies and items",
        name: "Spawn something over time",
        about: "Enemies, animals or items keep appearing in front of Link.",
        params: &[
            THING,
            COUNT,
            DISTANCE,
            number("seconds", "Every … seconds", [5.0, 600.0, 1.0, 30.0]),
        ],
        code: "\
u64 s_Timer = 0;
Spawner s_Spawner;

void OnFrame(totk::ActorBase* link) {
    if (Every(s_Timer, Seconds)) s_Spawner.Start(static_cast<int>(Count));
    s_Spawner.OnFrame(link, What, Distance);
}",
    },
    Recipe {
        id: "show_text",
        group: "Screen",
        name: "Show text on the screen",
        about: "The screen is 1280 wide and 720 high, 0 / 0 is the top left corner.",
        params: &[
            Param {
                key: "text",
                label: "Text",
                kind: Kind::Text("Hello Hyrule!"),
                only: None,
            },
            number("x", "From the left", [0.0, 1270.0, 5.0, 500.0]),
            number("y", "From the top", [0.0, 710.0, 5.0, 40.0]),
            number("size", "Size", [0.4, 4.0, 0.1, 1.2]),
        ],
        code: "\
void OnDraw(draw::Canvas& c) {
    c.Text(X, Y, Size, totk::Color4f{1, 1, 1, 1}, \"%s\", Text);
}",
    },
    Recipe {
        id: "show_hearts",
        group: "Screen",
        name: "Show hearts as a number",
        about: "Shows how many hearts Link has left, for example 4.75 / 12.",
        params: &[
            number("x", "From the left", [0.0, 1270.0, 5.0, 40.0]),
            number("y", "From the top", [0.0, 710.0, 5.0, 110.0]),
        ],
        code: "\
volatile float s_Now = 0;
volatile float s_Full = 0;

void OnFrame(totk::ActorBase* link) {
    const s32* life = Life(link);
    if (life != nullptr) s_Now = *life / 4.0f;
    s_Full = FullLife(link) / 4.0f;
}

void OnDraw(draw::Canvas& c) {
    const float now = s_Now, full = s_Full;
    c.Text(X, Y, 1.0f, totk::Color4f{1, 0.5f, 0.5f, 1}, \"%.2f / %.0f\", now, full);
}",
    },
    Recipe {
        id: "never_hurt",
        group: "Hearts and stamina",
        name: "Never lose hearts",
        about: "Every hit is healed again right away. A single hit that takes all hearts at once still counts.",
        params: &[],
        code: "\
s32 s_Last = 0;

void OnFrame(totk::ActorBase* link) {
    s32* life = Life(link);
    if (life == nullptr) return;
    if (*life > 0 && *life < s_Last) *life = s_Last;
    s_Last = *life;
}",
    },
    Recipe {
        id: "harder_hits",
        group: "Hearts and stamina",
        name: "Hits hurt more",
        about: "Whenever Link loses hearts, he loses this many times as much.",
        params: &[number("times", "Times as much", [1.5, 20.0, 0.5, 2.0])],
        code: "\
s32 s_Last = 0;

void OnFrame(totk::ActorBase* link) {
    s32* life = Life(link); // counted in quarter hearts
    if (life == nullptr) return;
    if (*life > 0 && *life < s_Last) {
        const s32 left = s_Last - static_cast<s32>((s_Last - *life) * Times);
        *life = left < 1 ? 1 : left;
    }
    s_Last = *life;
}",
    },
    Recipe {
        id: "push_up",
        group: "Moving around",
        name: "Extra jump",
        about: "Gives Link a push upwards, also in the middle of the air.",
        params: &[
            number("speed", "How strong", [2.0, 60.0, 1.0, 15.0]),
            buttons("button", "Buttons", "ZL + D-pad up"),
        ],
        code: "\
volatile int s_Push = 0;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Push = 4;
}

// the ground holds Link, so first lift him a bit and then push for three frames
void OnFrame(totk::ActorBase* link) {
    if (s_Push == 0) return;
    totk::Vec3f pos = totk::ActorPos(link);
    pos.y += 0.5f;
    if (s_Push == 4) game::SetTransform(link, pos, totk::ActorRot(link));
    else world::Push(link, totk::Vec3f{0, Speed, 0});
    s_Push = s_Push - 1;
}",
    },
    Recipe {
        id: "set_time",
        group: "Time and weather",
        name: "Change the time with a button",
        about: "Jumps to this hour of the day. 13.5 is half past one.",
        params: &[
            number("hour", "Hour", [0.0, 23.5, 0.5, 6.0]),
            buttons("button", "Buttons", "L3 + D-pad up"),
        ],
        code: "\
volatile bool s_Go = false;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

void OnFrame(totk::ActorBase*) {
    if (s_Go) world::SetHour(Hour);
    s_Go = false;
}",
    },
    Recipe {
        id: "keep_time",
        group: "Time and weather",
        name: "Always the same time",
        about: "The clock jumps back once it is an hour later than this.",
        params: &[number("hour", "Hour", [0.0, 23.0, 0.5, 21.0])],
        code: "\
void OnFrame(totk::ActorBase*) {
    const float now = world::Hour();
    if (now < 0) return;
    const float late = now < Hour ? now + 24 - Hour : now - Hour;
    if (late >= 1) world::SetHour(Hour);
}",
    },
    Recipe {
        id: "keep_weather",
        group: "Time and weather",
        name: "Always the same weather",
        about: "The whole world gets this weather.",
        params: &[SKY],
        code: "\
void OnFrame(totk::ActorBase*) {
    world::SetWeather(Weather);
}",
    },
    Recipe {
        id: "rupees",
        group: "Enemies and items",
        name: "Rupees with a button",
        about: "They really are in the save file afterwards.",
        params: &[
            number("count", "How many", [1.0, 10000.0, 1.0, 100.0]),
            buttons("button", "Buttons", "L3 + D-pad right"),
        ],
        code: "\
volatile bool s_Go = false;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

void OnFrame(totk::ActorBase*) {
    if (s_Go) world::AddRupees(static_cast<s32>(Count));
    s_Go = false;
}",
    },
    Recipe {
        id: "show_clock",
        group: "Screen",
        name: "Show the time",
        about: "The time in the game, for example 13:05. The buttons hide it, and the mod remembers that on the SD card.",
        params: &[
            number("x", "From the left", [0.0, 1270.0, 5.0, 40.0]),
            number("y", "From the top", [0.0, 710.0, 5.0, 140.0]),
            buttons("button", "Buttons", "L3 + D-pad left"),
        ],
        code: "\
volatile bool s_Switch = false;
volatile float s_Hour = -1;
bool s_Loaded = false;
bool s_On = true;

void OnButtons(u64 held, u64 pressed) {
    if (Pressed(held, pressed, ButtonHold, ButtonPress)) s_Switch = true;
}

void OnFrame(totk::ActorBase*) {
    if (!s_Loaded) s_On = settings::Get(\"clock\", 1) != 0;
    s_Loaded = true;
    if (s_Switch) {
        s_On = !s_On;
        settings::Set(\"clock\", s_On ? 1 : 0);
    }
    s_Switch = false;
    s_Hour = s_On ? world::Hour() : -1;
}

void OnDraw(draw::Canvas& c) {
    const float hour = s_Hour;
    if (hour < 0) return;
    const int minutes = static_cast<int>(hour * 60);
    c.Text(X, Y, 1.0f, totk::Color4f{1, 1, 1, 1}, \"%02d:%02d\", minutes / 60, minutes % 60);
}",
    },
    Recipe {
        id: "rule",
        group: "Your own rules",
        name: "When this happens, do that",
        about: "Choose what has to happen and what the mod does then. It happens once, and again when the first part stops being true and comes back.",
        params: &[
            choice("when", "When", WHEN),
            buttons("button", "Buttons", "L3 + D-pad down").only("when", &["I press the buttons"]),
            number("limit", "This many", [0.25, 5000.0, 0.25, 3.0]).only(
                "when",
                &[
                    "Hearts are below",
                    "Link is higher than",
                    "Link is lower than",
                    "Rupees are at least",
                    "Rupees are below",
                ],
            ),
            choice("then", "Then", THEN),
            number("amount", "How much", [0.25, 5000.0, 0.25, 1.0]).only(
                "then",
                &[
                    "Heal hearts",
                    "Lose hearts",
                    "Push Link up",
                    "Give rupees",
                    "Take rupees",
                ],
            ),
            choice("what", "What", THINGS).only("then", &["Spawn something"]),
            number("hour", "Hour", [0.0, 23.5, 0.5, 6.0]).only("then", &["Change the time"]),
            choice("weather", "Weather", WEATHER)
                .only("then", &["Change the weather for 60 seconds"]),
            Param {
                key: "text",
                label: "Text",
                kind: Kind::Text("Watch out!"),
                only: Some(("then", &["Show a text"])),
            },
            number(
                "repeat",
                "Again every … seconds (0 = only once)",
                [0.0, 600.0, 1.0, 0.0],
            ),
        ],
        code: "\
constexpr bool Is(const char* a, const char* b) {
    while (*a != 0 && *a == *b) a++, b++;
    return *a == *b;
}

volatile bool s_Go = false;
volatile int s_Show = 0;
int s_Push = 0;
int s_Sky = 0;
bool s_Was = false;
u64 s_Timer = 0;
s32 s_Last = 0;
Spawner s_Spawner;

void OnButtons(u64 held, u64 pressed) {
    if (Is(When, \"button\") && Pressed(held, pressed, ButtonHold, ButtonPress)) s_Go = true;
}

bool Check(totk::ActorBase* link) {
    const s32* life = Life(link); // counted in quarter hearts
    const s32 now = life != nullptr ? *life : 0;
    const bool hurt = now < s_Last;
    s_Last = now;
    const bool go = s_Go;
    s_Go = false;
    const float hour = world::Hour();
    const bool night = hour >= 21 || hour < 5;
    if (Is(When, \"button\")) return go;
    if (Is(When, \"hurt\")) return hurt;
    if (Is(When, \"hearts\")) return now > 0 && now < Limit * 4;
    if (Is(When, \"high\")) return totk::ActorPos(link).y > Limit;
    if (Is(When, \"low\")) return totk::ActorPos(link).y < Limit;
    if (Is(When, \"rich\")) return world::Rupees() >= Limit;
    if (Is(When, \"poor\")) return world::Rupees() >= 0 && world::Rupees() < Limit;
    if (Is(When, \"night\")) return hour >= 0 && night;
    if (Is(When, \"day\")) return hour >= 0 && !night;
    return true;
}

void Act(totk::ActorBase* link) {
    s32* life = Life(link);
    const s32 full = FullLife(link);
    const s32 quarters = static_cast<s32>(Amount * 4);
    if (Is(Then, \"heal\") && life != nullptr && *life > 0 && *life < full)
        *life = *life + quarters > full ? full : *life + quarters;
    if (Is(Then, \"hurt\") && life != nullptr && *life > 1)
        *life = *life - quarters < 1 ? 1 : *life - quarters;
    if (Is(Then, \"stamina\")) FillStamina(link);
    if (Is(Then, \"spawn\")) s_Spawner.Start(1);
    if (Is(Then, \"push\")) s_Push = 4;
    if (Is(Then, \"give\")) world::AddRupees(static_cast<s32>(Amount));
    if (Is(Then, \"take\")) world::AddRupees(-static_cast<s32>(Amount));
    if (Is(Then, \"time\")) world::SetHour(Hour);
    if (Is(Then, \"weather\")) s_Sky = 60 * 30;
    if (Is(Then, \"text\")) s_Show = 4 * 30;
}

void OnFrame(totk::ActorBase* link) {
    s_Spawner.OnFrame(link, What, 4);
    if (s_Show > 0) s_Show = s_Show - 1;
    // the ground holds Link, so first lift him a bit and then push for three frames
    if (s_Push > 0) {
        totk::Vec3f pos = totk::ActorPos(link);
        pos.y += 0.5f;
        if (s_Push == 4) game::SetTransform(link, pos, totk::ActorRot(link));
        else world::Push(link, totk::Vec3f{0, Amount, 0});
        s_Push--;
    }
    if (s_Sky > 0) {
        if (--s_Sky > 0) world::SetWeather(Weather);
        else world::ResetWeather();
    }
    const bool now = Check(link);
    const bool begins = now && !s_Was;
    s_Was = now;
    if (!now || begins) s_Timer = 0;
    if (begins || (now && Repeat > 0 && Every(s_Timer, Repeat))) Act(link);
}

void OnDraw(draw::Canvas& c) {
    if (s_Show > 0) c.Text(500, 600, 1.4f, totk::Color4f{1, 1, 1, 1}, \"%s\", Text);
}",
    },
];

const START: &str = r#"#pragma once
// Written by the Easy Mode of Purah Studio, for the game versions 1.0.0 to 1.2.1 (not 1.1.2).
// You can change the code here. The Easy Mode then leaves that function alone.
#include "totk.hpp"
#include "game.hpp"
#include "input.hpp"
#include "draw.hpp"
#include "world.hpp"
#include "settings.hpp"

namespace easy {

    // the first part is only helpers, your functions are further down

    // false while a menu is open, a cutscene is running or Link is not there
    inline volatile bool s_Active = false;

    // true once every few seconds, the game runs at 30 frames per second
    inline bool Every(u64& timer, float seconds) {
        if (++timer < static_cast<u64>(seconds * 30)) return false;
        timer = 0;
        return true;
    }

    // hold one button and press another, the game does not see the pressed one
    inline bool Pressed(u64 held, u64 pressed, u64 hold, u64 press) {
        if ((held & hold) != hold || (pressed & press) == 0) return false;
        input::Swallow(press);
        return true;
    }

    template<typename T> T* At(uintptr_t address) {
        auto* p = reinterpret_cast<T*>(address);
        return totk::IsReadable(p, sizeof(T)) ? p : nullptr;
    }

    inline uintptr_t Follow(uintptr_t address) {
        const auto* p = At<uintptr_t>(address);
        return p != nullptr ? *p : 0;
    }

    // hearts live in component 0x5f, counted in quarter hearts
    inline s32* LifeValue(totk::ActorBase* actor, uintptr_t field) {
        const uintptr_t life = world::Component(actor, 0x5f);
        const uintptr_t value = life != 0 ? Follow(life + field) : 0;
        return value != 0 ? At<s32>(value + 8) : nullptr;
    }

    inline s32* Life(totk::ActorBase* actor) { return LifeValue(actor, 0x1830); }

    // all heart containers without the ones broken by gloom
    inline s32 FullLife(totk::ActorBase* actor) {
        const s32* full = LifeValue(actor, 0x1838);
        const s32* gloom = LifeValue(actor, 0x1848);
        return (full != nullptr ? *full : 0) - (gloom != nullptr ? *gloom : 0);
    }

    // the stamina values sit inside Link's player component 0x75
    inline float* Stamina(totk::ActorBase* link, uintptr_t field) {
        const uintptr_t start = totk::Version() == totk::GameVersion::V100 ? 0x1358 : 0x1388;
        const uintptr_t player = world::Component(link, 0x75);
        return player != 0 ? At<float>(player + start + field) : nullptr;
    }

    // the most we have seen is the full bar
    inline void FillStamina(totk::ActorBase* link) {
        static float s_Best = 0;
        float* shown = Stamina(link, 0x5c);
        float* real = Stamina(link, 0x74);
        if (shown == nullptr || real == nullptr) return;
        if (*real > s_Best) s_Best = *real;
        *real = s_Best;
        *shown = s_Best;
    }

    // pause menu and inventory: the pause manager keeps a list of who wants a pause
    inline bool IsPaused() {
        const uintptr_t manager = Follow(totk::Resolve<uintptr_t>(totk::sym::PauseMgr_sInstance));
        const u32* count = manager != 0 ? At<u32>(manager) : nullptr;
        if (count == nullptr || *count > 512) return false;
        const uintptr_t list = Follow(manager + 8);
        for (u32 i = 0; i < *count; i++) {
            const u32* name = At<u32>(list + i * 0x20 + 0x08);
            const s32* wanted = At<s32>(list + i * 0x20 + 0x1c);
            if (name == nullptr || wanted == nullptr) return false;
            const bool menu = *name == 0xba597383 || *name == 0xb584333e;
            if (menu && *wanted > 0) return true;
        }
        return false;
    }

    // spawns things side by side in front of Link, a few frames apart
    struct Spawner {
        int left = 0;
        int count = 0;
        int wait = 0;

        void Start(int how_many) {
            if (left == 0) left = count = how_many;
        }

        void OnFrame(totk::ActorBase* link, const char* what, float distance) {
            if (left == 0 || ++wait < 5) return;
            wait = 0;
            left--;
            const totk::Mtx33f rot = totk::ActorRot(link);
            const float x = rot.m[0][2], z = rot.m[2][2]; // where Link looks
            const float side = (left - (count - 1) / 2.0f) * 1.5f;
            totk::Vec3f pos = totk::ActorPos(link);
            pos.x += x * distance - z * side;
            pos.y += 1;
            pos.z += z * distance + x * side;
            game::RequestSpawn(what, pos, rot);
        }
    };

    // [calls]
    // [end calls]
}
"#;

impl Recipe {
    pub fn find(id: &str) -> Option<&'static Recipe> {
        RECIPES.iter().find(|r| r.id == id)
    }

    pub fn defaults(&self) -> Vec<Value> {
        let default = |p: &Param| match &p.kind {
            Kind::Number { default, .. } => Value::Number(*default),
            Kind::Buttons(name) | Kind::Text(name) => Value::Text((*name).into()),
            Kind::Choice(all) => Value::Text(all[0].0.into()),
        };
        self.params.iter().map(default).collect()
    }

    /// Der ganze Block samt Kopfzeile
    fn block(&self, number: u32, values: &[Value]) -> Vec<String> {
        let mut table = toml::Table::new();
        let mut constants = Vec::new();
        for (param, value) in self.params.iter().zip(values) {
            let stored = match value {
                Value::Number(n) => toml::Value::Float(*n),
                Value::Text(t) => toml::Value::String(t.clone()),
            };
            table.insert(param.key.into(), stored);
            let mut name = param.key.to_owned();
            name[..1].make_ascii_uppercase();
            constants.extend(match (&param.kind, value) {
                (Kind::Number { .. }, Value::Number(n)) => {
                    vec![format!("constexpr float {name} = {:?}f;", *n as f32)]
                }
                (Kind::Buttons(_), Value::Text(t)) => {
                    let (_, hold, press) = BUTTONS.iter().find(|b| b.0 == t).unwrap_or(&BUTTONS[0]);
                    vec![
                        format!("constexpr u64 {name}Hold = input::{hold};"),
                        format!("constexpr u64 {name}Press = input::{press};"),
                    ]
                }
                (Kind::Choice(all), Value::Text(t)) => {
                    let (label, code) = all.iter().find(|c| c.0 == t).unwrap_or(&all[0]);
                    if code.parse::<u32>().is_ok() {
                        vec![format!("constexpr u32 {name} = {code}; // {label}")]
                    } else {
                        vec![format!(
                            "constexpr const char* {name} = \"{code}\"; // {label}"
                        )]
                    }
                }
                (_, Value::Text(t)) => {
                    let text = t.replace('\\', "\\\\").replace('"', "\\\"");
                    vec![format!("constexpr const char* {name} = \"{text}\";")]
                }
                _ => Vec::new(),
            });
        }
        let table = toml::Value::Table(table);
        let mut lines = vec![
            format!("    // [easy {number} {}] {table}", self.id),
            format!("    // {}", self.name),
            format!("    namespace easy{number} {{"),
        ];
        let mut inner = |line: &str| {
            lines.push(if line.is_empty() {
                String::new()
            } else {
                format!("        {line}")
            });
        };
        constants.iter().for_each(|c| inner(c));
        if !constants.is_empty() {
            inner("");
        }
        self.code.lines().for_each(&mut inner);
        lines.push("    }".into());
        lines.push(format!("    // [end {number}]"));
        lines
    }

    /// Biegt komische oder fehlende Werte so hin, dass sie erlaubt sind.
    fn clean(&self, table: &toml::Table) -> Vec<Value> {
        let values = self.params.iter().zip(self.defaults());
        values
            .map(|(param, default)| {
                let given = match table.get(param.key) {
                    Some(toml::Value::Float(n)) => Value::Number(*n),
                    Some(toml::Value::Integer(n)) => Value::Number(*n as f64),
                    Some(toml::Value::String(t)) => Value::Text(t.clone()),
                    _ => return default,
                };
                param.kind.fit(given).unwrap_or(default)
            })
            .collect()
    }
}

impl Kind {
    pub fn fit(&self, value: Value) -> Option<Value> {
        match (self, value) {
            (Self::Number { min, max, .. }, Value::Number(n)) if n.is_finite() => {
                Some(Value::Number(n.clamp(*min, *max)))
            }
            (Self::Buttons(_), Value::Text(t)) => {
                BUTTONS.iter().any(|b| b.0 == t).then_some(Value::Text(t))
            }
            (Self::Choice(all), Value::Text(t)) => {
                all.iter().any(|c| c.0 == t).then_some(Value::Text(t))
            }
            // die schrift im spiel kann nur ascii
            (Self::Text(_), Value::Text(t)) => {
                let shown = |c: &char| c.is_ascii_graphic() || *c == ' ';
                Some(Value::Text(t.chars().filter(shown).take(120).collect()))
            }
            _ => None,
        }
    }
}

struct Block {
    lines: std::ops::Range<usize>,
    added: Added,
}

fn blocks(lines: &[String]) -> Vec<Block> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let start = at;
        at += 1;
        let head = lines[start].trim().strip_prefix("// [easy ");
        let Some((head, table)) = head.and_then(|h| h.split_once(']')) else {
            continue;
        };
        let Some((number, id)) = head.split_once(' ') else {
            continue;
        };
        let Ok(number) = number.parse() else { continue };
        let end = format!("// [end {number}]");
        let Some(length) = lines[start..].iter().position(|l| l.trim() == end) else {
            continue;
        };
        at = start + length + 1;
        let recipe = Recipe::find(id);
        let table = toml::from_str::<toml::Table>(&format!("v = {table}"));
        let table = table.ok().and_then(|t| t["v"].as_table().cloned());
        let values = recipe.map(|r| r.clean(&table.unwrap_or_default()));
        let values = values.unwrap_or_default();
        let edited = recipe.is_none_or(|r| r.block(number, &values) != lines[start..at]);
        found.push(Block {
            lines: start..at,
            added: Added {
                number,
                recipe,
                values,
                edited,
            },
        });
    }
    found
}

/// Block rein, austauschen oder raus, danach werden die Aufrufe am Ende neu geschrieben.
fn change(
    text: &str,
    number: Option<u32>,
    new: Option<(&Recipe, &[Value])>,
) -> Result<String, String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let broken = "easy.hpp has lost its [calls] lines. Put them back or delete the file.";
    let known = blocks(&lines);
    let highest = known.iter().map(|b| b.added.number).max().unwrap_or(0);
    let old = number.map(|n| {
        let block = known.iter().find(|b| b.added.number == n);
        block.map(|b| b.lines.clone())
    });
    let id = number.unwrap_or(highest + 1);
    let new: Option<Vec<String>> = new.map(|(recipe, values)| recipe.block(id, values));
    match (old, new) {
        (Some(None), _) => return Err("This function is no longer in easy.hpp.".into()),
        (Some(Some(range)), Some(new)) => drop(lines.splice(range, new)),
        (Some(Some(mut range)), None) => {
            if lines.get(range.end).is_some_and(|l| l.trim().is_empty()) {
                range.end += 1;
            }
            lines.drain(range);
        }
        (None, Some(mut new)) => {
            let at = lines.iter().position(|l| l.trim() == CALLS);
            let at = at.ok_or(broken)?;
            new.push(String::new());
            lines.splice(at..at, new);
        }
        (None, None) => {}
    }

    let start = lines.iter().position(|l| l.trim() == CALLS).ok_or(broken)?;
    let end = lines.iter().position(|l| l.trim() == CALLS_END);
    let end = end.filter(|e| *e > start).ok_or(broken)?;
    let calls = |function: &str, arguments: &str| -> Vec<String> {
        let has = |b: &&Block| {
            let head = format!("void {function}(");
            lines[b.lines.clone()]
                .iter()
                .any(|l| l.trim().starts_with(&head))
        };
        let known = blocks(&lines);
        let users = known.iter().filter(has);
        users
            .map(|b| format!("        easy{}::{function}({arguments});", b.added.number))
            .collect()
    };
    let mut out = vec![
        "    inline void OnFrame([[maybe_unused]] totk::ActorBase* link) {".into(),
        "        s_Active = link != nullptr && !game::IsEventPlaying() && !IsPaused();".into(),
        "        if (!s_Active) return;".to_owned(),
    ];
    out.extend(calls("OnFrame", "link"));
    out.extend([
        "    }".into(),
        String::new(),
        "    inline void OnButtons([[maybe_unused]] u64 held, [[maybe_unused]] u64 pressed) {"
            .into(),
        "        if (!s_Active) return;".into(),
    ]);
    out.extend(calls("OnButtons", "held, pressed"));
    out.extend([
        "    }".into(),
        String::new(),
        "    inline void OnDraw([[maybe_unused]] draw::Canvas& c) {".into(),
    ]);
    out.extend(calls("OnDraw", "c"));
    out.push("    }".into());
    lines.splice(start + 1..end, out);
    Ok(join(&lines, text))
}

fn join(lines: &[String], like: &str) -> String {
    let newline = if like.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines.join(newline);
    if like.ends_with('\n') {
        out += newline;
    }
    out
}

const ON_CALC: &str = "void OnCalc() {";
const ON_INPUT: &str = "void OnInput(u64 held, u64 pressed) {";
const ON_DRAW: &str = "void OnDraw(draw::Canvas& c) {";

/// Stellen in der main.cpp, an die die Beispiele aus der Doku gehören
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Über OnCalc, für Variablen und eigene Funktionen
    Top,
    Calc,
    Input,
    Draw,
}

fn missing(what: &str) -> String {
    format!("main.cpp looks different from the template, “{what}” is missing.")
}

/// Vor dieser Zeile landet neuer Code in der Funktion, und so weit wird er eingerückt
fn spot(lines: &[String], place: Place) -> Result<(usize, String), String> {
    let head = match place {
        Place::Top | Place::Calc => ON_CALC,
        Place::Input => ON_INPUT,
        Place::Draw => ON_DRAW,
    };
    let start = lines.iter().position(|l| l.trim() == head);
    let start = start.ok_or_else(|| missing(head))?;
    let indent = lines[start][..lines[start].len() - lines[start].trim_start().len()].to_owned();
    match place {
        Place::Top => {
            let above = lines[..start].iter().rev();
            let comments = above.take_while(|l| l.trim().starts_with("//")).count();
            Ok((start - comments, indent))
        }
        Place::Calc => {
            let close = format!("{indent}}}");
            let end = lines[start..].iter().position(|l| l.trim_end() == close);
            let end = end.ok_or_else(|| missing(head))?;
            Ok((start + end, indent + "    "))
        }
        Place::Input | Place::Draw => Ok((start + 1, indent + "    ")),
    }
}

/// Packt Code an die richtige Stelle in der main.cpp. Zurück kommt auch die erste neue Zeile.
pub fn insert_code(text: &str, place: Place, code: &str) -> Result<(String, usize), String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let (at, indent) = spot(&lines, place)?;
    let mut new: Vec<String> = code
        .lines()
        .map(|l| match l.trim_end() {
            "" => String::new(),
            l => format!("{indent}{l}"),
        })
        .collect();
    if lines.windows(new.len()).any(|w| w == new) {
        return Err("This code is already in your main.cpp.".into());
    }
    if place == Place::Top {
        new.push(String::new());
    }
    lines.splice(at..at, new);
    Ok((join(&lines, text), at))
}

/// Trägt die drei Aufrufe in die main.cpp ein, falls sie noch fehlen.
fn connect(text: &str) -> Result<String, String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let has = |lines: &[String], what: &str| {
        let real = |l: &&String| !l.trim().starts_with("//");
        lines.iter().filter(real).any(|l| l.contains(what))
    };
    if !has(&lines, "#include \"easy.hpp\"") {
        let last = lines.iter().rposition(|l| l.starts_with("#include"));
        let last = last.ok_or_else(|| missing("#include"))?;
        lines.insert(last + 1, "#include \"easy.hpp\"".into());
    }
    if !has(&lines, "s_Player") {
        return Err(missing("s_Player"));
    }
    for (place, call) in [
        (Place::Calc, "easy::OnFrame(s_Player);"),
        (Place::Input, "easy::OnButtons(held, pressed);"),
        (Place::Draw, "easy::OnDraw(c);"),
    ] {
        if !has(&lines, call) {
            let (at, indent) = spot(&lines, place)?;
            lines.insert(at, indent + call);
        }
    }
    Ok(join(&lines, text))
}

pub fn read(root: &Path) -> Vec<Added> {
    let text = fs::read_to_string(root.join(HEADER)).unwrap_or_default();
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    blocks(&lines).into_iter().map(|b| b.added).collect()
}

/// Zeile, in der die eigenen Funktionen anfangen
pub fn first_line(root: &Path) -> usize {
    let text = fs::read_to_string(root.join(HEADER)).unwrap_or_default();
    let line = text.lines().position(|l| l.trim().starts_with("// [easy "));
    line.unwrap_or(0)
}

/// Alte Mods haben noch eine alte Vorlage, da laufen die Funktionen von heute nicht.
fn up_to_date(root: &Path, header: &str) -> Result<(), String> {
    if root.join(WORLD).is_file() && header.contains("FillStamina(") {
        return Ok(());
    }
    Err("This mod was made with an older template that lacks parts these functions need. Create a new mod and add them there, your old functions keep working.".into())
}

fn store(root: &Path, number: Option<u32>, new: Option<(&Recipe, &[Value])>) -> Result<(), String> {
    let (header, main) = (root.join(HEADER), root.join(MAIN));
    let error = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let old_main = fs::read_to_string(&main).map_err(|e| error(&main, e))?;
    let old = match fs::read_to_string(&header) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => START.to_owned(),
        Err(e) => return Err(error(&header, e)),
    };
    if new.is_some() {
        up_to_date(root, &old)?;
    }
    // erst alles ausrechnen, damit bei nem fehler keine datei halb fertig ist
    let new_header = change(&old, number, new)?;
    let new_main = connect(&old_main)?;
    write_atomic(&header, new_header.as_bytes()).map_err(|e| error(&header, e))?;
    if new_main != old_main {
        write_atomic(&main, new_main.as_bytes()).map_err(|e| error(&main, e))?;
    }
    Ok(())
}

pub fn add(root: &Path, recipe: &Recipe, values: &[Value]) -> Result<(), String> {
    store(root, None, Some((recipe, values)))
}

pub fn update(root: &Path, number: u32, recipe: &Recipe, values: &[Value]) -> Result<(), String> {
    if read(root).iter().any(|a| a.number == number && a.edited) {
        return Err("This function was just changed by hand in easy.hpp.".into());
    }
    store(root, Some(number), Some((recipe, values)))
}

pub fn remove(root: &Path, number: u32) -> Result<(), String> {
    store(root, Some(number), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN_CPP: &str = "#include \"lib.hpp\"\n#include \"draw.hpp\"\n\nnamespace {\n    void OnCalc() {\n        if (s_Player) {\n        }\n        // TODO\n    }\n\n    void OnInput(u64 held, u64 pressed) {\n    }\n\n    void OnDraw(draw::Canvas& c) {\n        if (!s_Overlay) return;\n    }\n}\n";

    #[test]
    fn functions_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("code/source/program")).unwrap();
        fs::write(root.join(MAIN), MAIN_CPP).unwrap();
        let first = &RECIPES[0];
        let old = add(root, first, &first.defaults());
        assert!(old.unwrap_err().contains("older template"));
        fs::write(root.join(WORLD), "").unwrap();
        for recipe in RECIPES {
            add(root, recipe, &recipe.defaults()).unwrap();
        }
        let all = read(root);
        assert_eq!(all.len(), RECIPES.len());
        for (added, recipe) in all.iter().zip(RECIPES) {
            assert_eq!(added.recipe.unwrap().id, recipe.id);
            assert_eq!(added.values, recipe.defaults());
            assert!(!added.edited, "{}", recipe.id);
        }

        let text = Recipe::find("show_text").unwrap();
        let number = all.iter().find(|a| a.recipe.unwrap().id == text.id);
        let number = number.unwrap().number;
        let mut values = text.defaults();
        values[0] = Value::Text(r#"a "b" \ ] = {1}"#.into());
        values[3] = Value::Number(2.5);
        update(root, number, text, &values).unwrap();
        let now = read(root);
        let now = now.iter().find(|a| a.number == number).unwrap();
        assert_eq!((now.values.clone(), now.edited), (values, false));
        let header = fs::read_to_string(root.join(HEADER)).unwrap();
        assert!(header.contains(r#"Text = "a \"b\" \\ ] = {1}";"#));

        // handarbeit wird erkannt und übersteht änderungen an anderen funktionen
        let mine = header.replacen("*life <= 1", "*life <= 2", 1);
        fs::write(root.join(HEADER), mine).unwrap();
        for added in read(root).iter().skip(1) {
            remove(root, added.number).unwrap();
        }
        let left = read(root);
        assert!(left.len() == 1 && left[0].edited);
        remove(root, left[0].number).unwrap();
        let header = fs::read_to_string(root.join(HEADER)).unwrap();
        assert_eq!(header, change(START, None, None).unwrap());
        assert!(remove(root, 99).is_err());

        let main = fs::read_to_string(root.join(MAIN)).unwrap();
        assert!(main.contains("#include \"draw.hpp\"\n#include \"easy.hpp\"\n"));
        assert!(main.contains("        // TODO\n        easy::OnFrame(s_Player);\n    }\n"));
        assert_eq!(main.matches("easy::").count(), 3);
        assert_eq!(connect(&main).unwrap(), main);
    }

    #[test]
    fn examples_land_in_the_right_function() {
        let (text, _) = insert_code(MAIN_CPP, Place::Top, "int a = 0;").unwrap();
        let (text, line) = insert_code(&text, Place::Calc, "if (b) {\n    a++;\n}").unwrap();
        assert_eq!(text.lines().nth(line), Some("        if (b) {"));
        assert!(text.contains("    int a = 0;\n\n    void OnCalc() {\n"));
        assert!(
            text.contains(
                "        // TODO\n        if (b) {\n            a++;\n        }\n    }\n"
            )
        );
        assert!(insert_code(&text, Place::Top, "int a = 0;").is_err());
        assert!(insert_code("int x;", Place::Draw, "y();").is_err());
    }

    #[test]
    fn unknown_main_stays_untouched() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("code/source/program")).unwrap();
        fs::write(dir.path().join(MAIN), "int main() {}\n").unwrap();
        fs::write(dir.path().join(WORLD), "").unwrap();
        let recipe = &RECIPES[0];
        assert!(add(dir.path(), recipe, &recipe.defaults()).is_err());
        assert!(!dir.path().join(HEADER).exists());
        let main = fs::read_to_string(dir.path().join(MAIN)).unwrap();
        assert_eq!(main, "int main() {}\n");
    }

    #[test]
    fn values_are_kept_in_range() {
        let table = "seconds = -5\nhearts = \"x\"".parse().unwrap();
        let values = RECIPES[0].clean(&table);
        assert_eq!(values, [Value::Number(0.5), Value::Number(1.0)]);
        let text = Kind::Text("").fit(Value::Text("ü a\n%s".into()));
        assert_eq!(text, Some(Value::Text(" a%s".into())));
    }
}
