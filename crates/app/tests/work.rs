//! Ganze Abläufe über die Oberfläche: Tasten, Klicks, echte Dateien. Alles in Temp-Ordnern.
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{Key, Modifiers, accesskit::Role, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use project::{Game, GamePath, ModKind, Settings, SetupStep, Workspace, create_mod};
use purah_studio::App;

type Window = Harness<'static, Option<App>>;

fn window(config: &Path) -> Window {
    let (config, data) = (config.to_owned(), config.join("data"));
    Harness::builder()
        .with_size(vec2(1300.0, 900.0))
        // egui_dock gibt seinen trennleisten keine namen
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, app: &mut Option<App>| {
                app.get_or_insert_with(|| App::new(ui.ctx(), config.clone(), data.clone(), None))
                    .show(ui);
            },
            None,
        )
}

fn wait(w: &mut Window, what: &str, done: impl Fn(&Window) -> bool) {
    let start = Instant::now();
    while !done(w) {
        // gebaut wird immer nur ein mod gleichzeitig, bei vielen tests staut sich das
        assert!(
            start.elapsed() < Duration::from_secs(200),
            "„{what}“ kommt nicht"
        );
        thread::sleep(Duration::from_millis(10));
        w.step();
    }
    w.step();
    w.step();
}

fn wait_for(w: &mut Window, text: &str) {
    wait(w, text, |w| {
        w.query_all_by_label_contains(text).next().is_some()
    });
}

fn wait_idle(w: &mut Window) {
    w.step();
    w.step();
    wait(w, "fertig", |w| !w.state().as_ref().unwrap().is_busy());
}

fn click(w: &mut Window, label: &str) {
    w.get_by_label(label).click();
    w.step();
    w.step();
}

fn key(w: &mut Window, modifiers: Modifiers, key: Key) {
    w.key_press_modifiers(modifiers, key);
    w.step();
    w.step();
}

fn text(w: &mut Window, text: &str) {
    w.event(eframe::egui::Event::Text(text.into()));
    w.step();
}

fn open(w: &mut Window, path: &Path) {
    w.step();
    let ctx = w.ctx.clone();
    w.state_mut().as_mut().unwrap().open(&ctx, path);
    wait_idle(w);
}

fn dumps() -> Option<PathBuf> {
    let root = std::env::var_os("PURAH_TEST_DUMPS").map(PathBuf::from);
    if root.is_none() {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
    }
    root
}

fn configure(config: &Path, root: Option<(&Path, &str)>) {
    let mut settings = Settings {
        setup: SetupStep::Done,
        ..Default::default()
    };
    if let Some((root, version)) = root {
        settings.template = Some(root.join("sample"));
        settings.add_game(Game {
            version: version.into(),
            build_id: "x".into(),
            romfs: root.join(format!("Dump_{version}/romfs")),
            exefs: root.join(format!("Dump_{version}/ExeFS")),
        });
    }
    settings.save(config).unwrap();
}

const CTRL: Modifiers = Modifiers::CTRL;

#[test]
fn edit_find_replace_and_recover_after_a_crash() {
    let dir = tempfile::Builder::new().prefix("Möd ").tempdir().unwrap();
    configure(dir.path(), None);
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let file = project.root.join("notiz.cpp");
    fs::write(&file, "int a = 1;\r\nint b = a;\r\n").unwrap();

    let mut w = window(dir.path());
    open(&mut w, &project.root);
    open(&mut w, &file);
    key(&mut w, CTRL, Key::End);
    text(&mut w, "// ü");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "int a = 1;\r\nint b = a;\r\n// ü"
    );

    key(&mut w, CTRL, Key::F);
    text(&mut w, "int");
    w.step();
    wait_for(&mut w, "2 matches");
    key(&mut w, Modifiers::NONE, Key::Tab);
    for _ in 0..10 {
        if w.query_by_label("Replace all").is_some() {
            break;
        }
        w.step();
    }
    click(&mut w, "Replace all");
    wait_for(&mut w, "0 matches");
    // nicht gespeichert, dann stürzt das programm ab
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        thread::sleep(Duration::from_millis(50));
        w.step();
    }
    let saved = fs::read_to_string(&file).unwrap();
    assert!(
        saved.starts_with("int a"),
        "ohne Speichern bleibt die Datei"
    );
    drop(w);

    let mut w = window(dir.path());
    w.step();
    wait_for(&mut w, "are back");
    key(&mut w, CTRL | Modifiers::SHIFT, Key::S);
    wait_idle(&mut w);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        " a = 1;\r\n b = a;\r\n// ü"
    );
}

/// Mod anlegen, bauen und kopieren. APPDATA muss auf einen Testordner zeigen, sonst nicht mit mir.
#[test]
fn new_mod_typo_click_fix_and_deploy() {
    let Some(root) = dumps() else { return };
    let appdata = PathBuf::from(std::env::var_os("APPDATA").unwrap());
    if !appdata.join("purah-test").exists() {
        eprintln!("übersprungen: APPDATA zeigt nicht auf einen Testordner");
        return;
    }
    let mods = appdata.join("Ryujinx/mods/contents/0100f2c0115b6000");
    fs::create_dir_all(mods.join("Anderer")).unwrap();
    let dir = tempfile::Builder::new().prefix("Möd ").tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));

    let mut w = window(dir.path());
    w.step();
    click(&mut w, "New mod");
    w.get_by_label("Name").focus();
    w.step();
    text(&mut w, "Purah UI");
    w.get_by_label("Folder").focus();
    w.step();
    text(&mut w, &dir.path().display().to_string());
    click(&mut w, "Create");
    wait_idle(&mut w);
    let main = dir.path().join("Purah UI/code/source/program/main.cpp");
    assert!(main.is_file());

    key(&mut w, CTRL, Key::End);
    text(&mut w, "kaputt");
    key(&mut w, CTRL | Modifiers::SHIFT, Key::B);
    wait_idle(&mut w);
    wait_for(&mut w, "The build failed");
    assert!(fs::read_to_string(&main).unwrap().ends_with("kaputt"));
    // der editor steht schon am fehler, einmal weg und per klick wieder hin
    key(&mut w, CTRL, Key::Home);
    let line = w
        .query_all_by_label_contains("main.cpp, line")
        .next()
        .unwrap();
    line.click();
    w.step();
    w.step();
    w.step();
    let lines = fs::read_to_string(&main).unwrap().lines().count();
    wait_for(&mut w, &format!("Line {lines}, "));
    key(&mut w, CTRL, Key::End);
    for _ in 0..6 {
        key(&mut w, Modifiers::NONE, Key::Backspace);
    }
    key(&mut w, Modifiers::NONE, Key::F5);
    wait_idle(&mut w);
    wait_for(&mut w, "Done in");
    assert!(mods.join("Purah UI/exefs/subsdk9").is_file());
    assert!(mods.join("Anderer").is_dir());
}

#[test]
fn search_and_edit_game_files() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let dump = root.join("Dump_1.2.1/romfs");
    let inner = "Life/LifeParameters/Bokoblin_Junior.game__life__LifeParameters.bgyml";
    let life = format!("Pack/Actor/Enemy_Bokoblin_Junior.pack.zs//{inner}");
    let ctx = w.ctx.clone();
    w.state_mut().as_mut().unwrap().open_game(&ctx, &life);
    wait_idle(&mut w);
    wait_for(&mut w, "BYML");
    key(&mut w, CTRL, Key::H);
    text(&mut w, "MaxLife: 25");
    w.step();
    wait_for(&mut w, "1 matches");
    key(&mut w, Modifiers::NONE, Key::Enter);
    key(&mut w, Modifiers::NONE, Key::Escape);
    key(&mut w, Modifiers::NONE, Key::End);
    key(&mut w, Modifiers::NONE, Key::Backspace);
    text(&mut w, "x");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    // „2x“ ist ungültig und darf nicht gespeichert werden
    wait_for(&mut w, "Line 2");
    wait_for(&mut w, "Not saved: ");
    assert!(!project.root.join("romfs/Pack").exists());
    key(&mut w, Modifiers::NONE, Key::Backspace);
    text(&mut w, "7");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let ws = Workspace::open(&dump, Some(project.root.join("romfs"))).unwrap();
    let byml = formats::byml::Byml::parse(&ws.read(&GamePath(life.clone())).unwrap()).unwrap();
    assert!(
        byml.to_text().contains("MaxLife: 27\n"),
        "{}",
        byml.to_text()
    );

    let (indexing, search, found) = w
        .state_mut()
        .as_mut()
        .unwrap()
        .measure_search(&ctx, "bokoblin_junior pack");
    // ein pack aus der suche klappt auf statt hex zu zeigen
    let pack = "Pack/Actor/Enemy_Bokoblin_Junior.pack.zs";
    let arrow = |sign: &str| format!("{sign}   {pack}");
    click(&mut w, "Game files");
    let field = w.get_all_by_role(Role::TextInput).next().unwrap();
    field.focus();
    w.step();
    text(&mut w, pack);
    w.step();
    click(&mut w, &arrow("+"));
    w.get_by_label(&arrow("-"));
    wait_for(&mut w, ".bgyml");
    assert!(w.query_by_label_contains("00000000").is_none());
    click(&mut w, &arrow("-"));
    w.get_by_label(&arrow("+"));
    key(&mut w, CTRL, Key::P);
    text(&mut w, pack);
    w.step();
    key(&mut w, Modifiers::NONE, Key::Enter);
    wait_idle(&mut w);
    w.get_by_label(&arrow("-"));
    println!("Index {indexing:?}, Suche {search:?}, {found} Treffer");
    assert!(found > 0 && search < Duration::from_millis(100));
}

/// Vom leeren Programm bis zum gebauten Mod, ohne eine Zeile Code anzufassen
#[test]
fn easy_mode_from_nothing_to_a_built_mod() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::Builder::new().prefix("Möd ").tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));
    let mut w = window(dir.path());
    w.step();
    click(&mut w, "Easy mode");
    click(&mut w, "New mod for the Easy Mode");
    w.step();
    w.get_by_label("Name").focus();
    w.step();
    text(&mut w, "Ouch");
    w.get_by_label("Folder").focus();
    w.step();
    text(&mut w, &dir.path().display().to_string());
    click(&mut w, "Create");
    wait_idle(&mut w);
    // das erste plus ist der herzverlust
    w.get_all_by_label("+").next().unwrap().click();
    w.step();
    w.step();
    w.get_by_label("Remove");
    let program = dir.path().join("Ouch/code/source/program");
    let header = || fs::read_to_string(program.join("easy.hpp")).unwrap();
    assert!(header().contains("constexpr float Seconds = 10.0f;"));
    let slider = w.get_by_role_and_label(Role::Slider, "Every … seconds");
    slider.focus();
    w.step();
    key(&mut w, Modifiers::NONE, Key::ArrowRight);
    w.step();
    assert!(!header().contains("constexpr float Seconds = 10.0f;"));
    key(&mut w, CTRL | Modifiers::SHIFT, Key::B);
    wait_idle(&mut w);
    wait_for(&mut w, "Done in");
    assert!(dir.path().join("Ouch/dist/Ouch/exefs/subsdk9").is_file());

    click(&mut w, "Remove");
    assert!(w.query_by_label("Remove").is_none());
    assert!(!header().contains("LoseHearts") && !header().contains("easy1"));
}

/// Vorschläge, Hover-Daten, Hook-Assistent und falsche Offsets. Der Mod ist eine Kopie der Vorlage.
#[test]
fn code_help_symbols_and_hooks() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::Builder::new().prefix("Möd ").tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));
    let template = root.join("sample");
    let project = create_mod(dir.path(), "Help", ModKind::Exefs, Some(&template)).unwrap();
    let main = project.root.join("code/source/program/main.cpp");
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    open(&mut w, &main);

    key(&mut w, CTRL, Key::End);
    text(&mut w, "\nvoid Probe() { totk::Act");
    wait_for(&mut w, "ActorBase");
    key(&mut w, Modifiers::NONE, Key::Escape);
    for c in "orPos".chars() {
        text(&mut w, &c.to_string());
    }
    wait_for(&mut w, "ActorPos");
    key(&mut w, Modifiers::NONE, Key::Tab);
    text(&mut w, "(nullptr); }");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let saved = fs::read_to_string(&main).unwrap();
    assert!(
        saved.ends_with("totk::ActorPos(nullptr); }"),
        "{}",
        &saved[saved.len() - 80..]
    );

    key(&mut w, CTRL, Key::T);
    wait_for(&mut w, "symbols, ");
    w.get_by_role_and_label(Role::Button, "Mod").click();
    w.step();
    w.step();
    click(&mut w, "Create hook …");
    w.get_by_label("Name").focus();
    w.step();
    text(&mut w, "MeinHook");
    w.get_by_label("Offset in 1.0.0").focus();
    w.step();
    text(&mut w, "0x009dcda4");
    click(&mut w, "Insert into main.cpp");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let saved = fs::read_to_string(&main).unwrap();
    assert!(saved.contains("HOOK_DEFINE_TRAMPOLINE(MeinHook)"));
    let install =
        "MeinHook::InstallAtOffset(0x009dcda4); // engine::framework::Framework::procCalc_";
    assert!(saved.contains(install), "{saved}");
    build::build(
        &project,
        None,
        &build::Options::default(),
        &toolchain::Control::default(),
        |_| {},
    )
    .unwrap();
}

/// Aus einer Zeile im Log wird ein Klick auf den Code.
#[test]
fn log_lines_lead_to_the_code() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));
    let log = dir.path().join("Ryujinx_Test.log");
    let lines = [
        "00:00:00.388 |I| Loader PrintRoSectionInfo: rtld:",
        "00:00:00.548 |I| Loader PrintRoSectionInfo: main:",
        "00:00:06.626 |I| Loader Start: Application Loaded: The Legend of Zelda: Tears of the Kingdom v1.0.0 [0100f2c0115b6000]",
        "   0x00000000089e0da4\tmain:0x9dcda4\t",
    ];
    fs::write(&log, lines.join("\n") + "\n").unwrap();
    let mut w = window(dir.path());
    w.step();
    w.state_mut().as_mut().unwrap().follow_log(&log);
    wait_idle(&mut w);
    wait_for(&mut w, "main:0x9dcda4");
    let line = w
        .query_all_by_label_contains("main:0x9dcda4")
        .next()
        .unwrap();
    line.click();
    w.step();
    wait_for(&mut w, "Framework::procCalc_");
    let found = w
        .query_all_by_label_contains("Framework::procCalc_")
        .next()
        .unwrap();
    found.click();
    wait_for(&mut w, "procCalc_ (1.0.0).c");
}

/// Texturen, Ton und AINB-Dateien im Editor, samt Absturz mit ungespeichertem Bild
#[test]
fn pictures_sounds_and_ai_files() {
    use media::{image::Image, sound::Sound, texture::Textures};
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let dump = root.join("Dump_1.2.1/romfs");
    let own = project.root.join("romfs");
    let picture = "TexToGo/Armor_1076_Link_Head_Alb.txtg";
    let png = dir.path().join("neu.png");
    let image = Image {
        width: 128,
        height: 128,
        rgba: [200, 30, 60, 255].repeat(128 * 128),
    };
    fs::write(&png, image.to_png().unwrap()).unwrap();

    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let show = |w: &mut Window, path: &str| {
        let ctx = w.ctx.clone();
        w.state_mut().as_mut().unwrap().open_game(&ctx, path);
        wait_idle(w);
    };
    show(&mut w, picture);
    wait_for(&mut w, "128 x 128, ASTC 4x4");
    wait_idle(&mut w);
    let ctx = w.ctx.clone();
    assert!(w.state_mut().as_mut().unwrap().drop_file(&ctx, &png));
    wait_for(&mut w, "Replaced");
    assert!(!own.join(picture).exists());

    // absturz mit ungespeichertem bild
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        thread::sleep(Duration::from_millis(50));
        w.step();
    }
    drop(w);
    let mut w = window(dir.path());
    w.step();
    wait_idle(&mut w);
    wait_for(&mut w, "Unsaved changes from last time");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let saved = Textures::open(&fs::read(own.join(picture)).unwrap()).unwrap();
    assert_eq!(saved.image(0, 0, 0).unwrap(), image);
    assert_eq!(saved.image(0, 0, 3).unwrap().rgba[..4], [200, 30, 60, 255]);

    // ton
    let sound = "Sound/Resource/Stream/Amiibo_Hit.bwav";
    let original = Sound::open(&fs::read(dump.join(sound)).unwrap()).unwrap();
    let mut audio = original.decode().unwrap();
    audio.channels.iter_mut().for_each(|c| c.truncate(20_000));
    let wav = dir.path().join("kurz.wav");
    fs::write(&wav, audio.to_wav()).unwrap();
    show(&mut w, sound);
    wait_for(&mut w, "DSP-ADPCM");
    let ctx = w.ctx.clone();
    assert!(w.state_mut().as_mut().unwrap().drop_file(&ctx, &wav));
    wait_for(&mut w, "Replaced");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let saved = Sound::open(&fs::read(own.join(sound)).unwrap()).unwrap();
    assert_eq!(saved.samples, 20_000);

    show(&mut w, "Sound/Resource/Cmn_Chemical_Elec.bars.zs");
    wait_for(&mut w, "ElectricArrow_Shoot");
    show(&mut w, "Logic/A-1_10b4.logic.root.ainb");
    wait_for(&mut w, "AINB");
    show(&mut w, "Model/Animal_Sunazarashi_2_Animation.anim.bfres.zs");
    wait_for(&mut w, "only be viewed");
}

/// Jedes Kapitel einmal zeichnen, ein Beispiel einsetzen und speichern.
#[test]
fn documentation_puts_examples_into_the_mod() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Mod");
    let main = root.join("code/source/program/main.cpp");
    fs::create_dir_all(main.parent().unwrap()).unwrap();
    fs::create_dir_all(root.join("romfs")).unwrap();
    let before = "namespace {\n    void OnCalc() {\n    }\n\n    void OnInput(u64 held, u64 pressed) {\n    }\n\n    void OnDraw(draw::Canvas& c) {\n    }\n}\n";
    fs::write(&main, before).unwrap();
    let config = dir.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        setup: SetupStep::Done,
        ..Default::default()
    };
    settings.save(&config).unwrap();
    let mut w = window(&config);
    w.step();

    w.key_press(Key::F1);
    w.step();
    w.step();
    w.get_by_label("What is a mod?");
    for _ in 1..24 {
        let next = w.query_all_by_label_contains("Next: ").next();
        let next = next.expect("letztes Kapitel zu früh");
        next.click_accesskit();
        w.step();
        w.step();
        w.step();
    }
    assert!(w.query_all_by_label_contains("Next: ").next().is_none());

    // ohne mod gibts nur nen hinweis
    click(&mut w, "Your first own TotK code");
    let put = |w: &mut Window| {
        let button = w.query_all_by_label("Put into my main.cpp").next();
        button.unwrap().click_accesskit();
        w.step();
        w.step();
        w.step();
    };
    put(&mut w);
    wait_for(&mut w, "Open or create a mod first");

    let ctx = w.ctx.clone();
    w.state_mut().as_mut().unwrap().open(&ctx, &root);
    wait_idle(&mut w);
    w.key_press(Key::F1);
    w.step();
    w.step();
    put(&mut w);
    wait_idle(&mut w);
    assert_eq!(fs::read_to_string(&main).unwrap(), before);
    w.key_press_modifiers(Modifiers::CTRL, Key::S);
    wait_idle(&mut w);
    let after = fs::read_to_string(&main).unwrap();
    let line = "    void OnDraw(draw::Canvas& c) {\n        c.Text(500, 40, 1.2f, totk::Color4f{1.0f, 1.0f, 1.0f, 1}, \"Hello Hyrule!\");\n    }\n";
    assert!(after.contains(line), "{after}");

    w.key_press(Key::F1);
    w.step();
    w.step();
    click(&mut w, "All offsets we know");
    text_into(&mut w, "paraglider");
    let copy = w.query_all_by_label("0x01d0c8dc").next();
    copy.expect("Glide_enter fehlt in der Suche");
    assert!(w.query_all_by_label("0x01da88a4").next().is_none());
    click(&mut w, "Hooks: listening in on the game");
    w.get_by_label("Hook the paraglider").click_accesskit();
    wait_for(&mut w, "Insert into main.cpp");
}

/// Das zweite Eingabefeld, das erste ist die Suche in der Seitenleiste
fn text_into(w: &mut Window, value: &str) {
    let field = w.query_all_by_role(Role::TextInput).nth(1).unwrap();
    field.focus();
    w.step();
    text(w, value);
    w.step();
}
