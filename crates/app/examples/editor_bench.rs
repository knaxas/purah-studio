use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, RawInput, Rect, pos2, vec2};
use purah_studio::editor::{CodeEditor, Language};

fn frame(ctx: &egui::Context, editor: &mut CodeEditor, events: Vec<Event>) -> Duration {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0))),
        events,
        ..Default::default()
    };
    let start = Instant::now();
    let out = ctx.run_ui(input, |ui| editor.ui(ui).request_focus());
    let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    start.elapsed()
}

fn report(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "{name:<22} median {:6.2} ms   p99 {:6.2} ms   max {:6.2} ms",
        ms(times[times.len() / 2]),
        ms(times[times.len() * 99 / 100]),
        ms(times[times.len() - 1])
    );
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("Aufruf: editor_bench <datei.cpp>");
    let text = std::fs::read_to_string(path).expect("Datei nicht lesbar");
    let ctx = egui::Context::default();
    let start = Instant::now();
    let mut editor = CodeEditor::new(&ctx, &text, Language::Cpp);
    let lines = editor.buffer.rope().len_lines();
    frame(&ctx, &mut editor, vec![]);
    println!("{lines} Zeilen, erstes Bild nach {:?}", start.elapsed());
    while !editor.is_highlighted() {
        std::thread::sleep(Duration::from_millis(1));
        frame(&ctx, &mut editor, vec![]);
    }
    println!("Hervorhebung fertig nach {:?}", start.elapsed());

    editor.go_to(lines / 2, 0);
    for _ in 0..5 {
        frame(&ctx, &mut editor, vec![]);
    }
    let typing = (0..1000)
        .map(|i| {
            let c = ["a", "{", " ", "}", "\"", "ü", ";", "("][i % 8];
            frame(&ctx, &mut editor, vec![Event::Text(c.to_owned())])
        })
        .collect();
    report("Tippen in der Mitte", typing);

    let start = Instant::now();
    while !editor.is_highlighted() {
        std::thread::sleep(Duration::from_millis(1));
        frame(&ctx, &mut editor, vec![]);
    }
    println!("Farben nach dem Tippen aktuell nach {:?}", start.elapsed());

    let key = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    editor.go_to(0, 0);
    let paging = (0..400)
        .map(|_| frame(&ctx, &mut editor, vec![key(Key::PageDown)]))
        .collect();
    report("Blättern", paging);
}
