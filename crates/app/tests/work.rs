//! Ganze Abläufe über die Oberfläche: Tasten, Klicks, echte Dateien. Alles in Temp-Ordnern.
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{Event, Key, Modifiers, PointerButton, accesskit::Role, vec2};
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
    // rutscht das layout noch, trifft der klick den nachbarn, und der macht vielleicht einen dialog auf
    let mut old = w.get_by_label(label).rect();
    for _ in 0..100 {
        w.step();
        w.step();
        let now = w.get_by_label(label).rect();
        if std::mem::replace(&mut old, now) == now {
            break;
        }
    }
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
    let template = dir.path().join("Vorlage");
    project::unpack_template(&template).unwrap();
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

    let code = |w: &mut Window| {
        key(w, CTRL, Key::S);
        wait_idle(w);
        fs::read_to_string(&main).unwrap()
    };
    key(&mut w, CTRL, Key::End);
    text(&mut w, "\nvoid  Rufe() {   Probe(");
    wait_for(&mut w, "Probe()");
    text(&mut w, "); Probe(); Probe();}");
    for _ in 0..4 {
        key(&mut w, Modifiers::NONE, Key::ArrowLeft);
    }
    key(&mut w, Modifiers::NONE, Key::F2);
    w.get_by_label("New name for Probe").focus();
    w.step();
    key(&mut w, CTRL, Key::A);
    text(&mut w, "Neuling");
    click(&mut w, "Rename");
    wait_for(&mut w, "Changed 4 places in 1 files");
    let new = code(&mut w);
    assert_eq!(new.matches("Neuling").count(), 4);
    assert!(!new.contains("Probe("), "{new}");
    key(&mut w, Modifiers::ALT | Modifiers::SHIFT, Key::F);
    wait(&mut w, "formatiert", |w| {
        let old = "Changed 4 places in 1 files";
        w.query_by_label_contains("Changed ").is_some() && w.query_by_label(old).is_none()
    });
    assert!(!code(&mut w).contains("void  Rufe"));
    key(&mut w, CTRL, Key::Z);
    assert!(code(&mut w).contains("void  Rufe"));
    key(&mut w, CTRL, Key::End);
    text(&mut w, "\nint Kaputt() { return 1 }");
    key(&mut w, Modifiers::NONE, Key::ArrowLeft);
    // bis clangd den fehler kennt, dauert es kurz
    let start = Instant::now();
    while w.query_by_label_contains("insert ';'").is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "keine Korrektur");
        key(&mut w, CTRL, Key::Period);
        for _ in 0..30 {
            thread::sleep(Duration::from_millis(10));
            w.step();
        }
    }
    w.get_by_label_contains("insert ';'").click();
    wait_for(&mut w, "Changed 1 places in 1 files");
    assert!(code(&mut w).contains("return 1;"));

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
    wait_for(&mut w, "Changed");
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
    wait_for(&mut w, "Changed");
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

/// Zwei Materialfelder direkt hintereinander ändern, und eine neue Textur taucht von selbst auf
#[test]
fn material_fields_keep_the_focus_and_new_textures_show_up() {
    use egui_kittest::kittest::NodeT;
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    let path = "Model/Weapon_Sword_163.Weapon_Sword_163.bfres.mc";
    w.state_mut().as_mut().unwrap().open_game(&ctx, path);
    wait_for(&mut w, "Shader parameters");
    let value = |w: &Window, value: &str| {
        let mut all = w.query_all_by_role(Role::TextInput);
        let node = all.find(|n| n.accesskit_node().value().as_deref() == Some(value));
        node.map(|n| (n.rect().center(), n.is_focused()))
    };
    let press = |w: &mut Window, old: &str| {
        let (at, _) = value(w, old).unwrap();
        w.hover_at(at);
        w.step();
        w.drag_at(at);
        w.step();
        w.drop_at(at);
        w.step();
    };
    press(&mut w, "Weapon_Sword_163_Alb");
    text(&mut w, "_Purah");
    press(&mut w, "Weapon_Sword_163_Nrm");
    for _ in 0..50 {
        w.step();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        value(&w, "Weapon_Sword_163_Alb_Purah").is_some(),
        "Änderung ist weg"
    );
    let (_, focused) = value(&w, "Weapon_Sword_163_Nrm").unwrap();
    assert!(focused, "der Klick ins nächste Feld ging verloren");

    wait_for(&mut w, "Textures not found");
    let ws = Workspace::open(
        &root.join("Dump_1.2.1/romfs"),
        Some(project.root.join("romfs")),
    )
    .unwrap();
    let file = |name: &str| GamePath(format!("TexToGo/{name}.txtg"));
    ws.copy(
        &file("Weapon_Sword_163_Alb"),
        &file("Weapon_Sword_163_Alb_Purah"),
    )
    .unwrap();
    wait(&mut w, "die neue Textur", |w| {
        w.query_by_label_contains("Textures not found").is_none()
    });
}

/// Modell ansehen, Netze aus einer glTF-Datei einsetzen und speichern
#[test]
fn models_can_be_viewed_and_replaced() {
    use model::{Model, gltf};
    let Some(root) = dumps() else { return };
    if model::unpack::program().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let path = "Model/Animal_Bass.Bass.bfres.mc";
    let data = fs::read(root.join("Dump_1.2.1/romfs").join(path)).unwrap();
    let old = Model::open(&data).unwrap().remove(0);
    let glb = dir.path().join("fisch.glb");
    fs::write(&glb, gltf::export(&old, &[], |_| None).unwrap()).unwrap();

    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    w.state_mut().as_mut().unwrap().open_game(&ctx, path);
    wait_idle(&mut w);
    wait_for(&mut w, "Shader parameters");
    wait_for(&mut w, "p_const_color0");
    assert!(w.state_mut().as_mut().unwrap().drop_file(&ctx, &glb));
    wait_for(&mut w, "Replaced");
    wait_idle(&mut w);
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let new = fs::read(project.root.join("romfs").join(path)).unwrap();
    let new = Model::open(&new).unwrap().remove(0);
    for (a, b) in old.shapes.iter().zip(&new.shapes) {
        assert_eq!(old.triangles(a, 0).unwrap(), new.triangles(b, 0).unwrap());
    }
}

/// Kartenteil laden, Objekt suchen, kopieren, in 3D ansehen und speichern
#[test]
fn the_map_can_be_edited() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    let path = "Banc/MainField/G-5_Dynamic.bcett.byml.zs";
    w.state_mut().as_mut().unwrap().open_map(&ctx, path);
    wait_idle(&mut w);
    wait_for(&mut w, "2652 objects");
    w.get_by_role_and_label(Role::TextInput, "Find").focus();
    w.step();
    text(&mut w, "Animal_Bull_A");
    key(&mut w, Modifiers::NONE, Key::Enter);
    wait_for(&mut w, "Rotation °");
    click(&mut w, "Duplicate");
    wait_for(&mut w, "2653 objects");
    click(&mut w, "Save map");
    wait_for(&mut w, "files saved");
    assert!(project.root.join("romfs").join(path).is_file());

    click(&mut w, "Shape the ground");
    let press = |w: &mut Window| {
        let pos = w.ctx.content_rect().center();
        w.event(Event::PointerMoved(pos));
        w.step();
        for pressed in [true, false] {
            w.event(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            w.step();
        }
    };
    press(&mut w);
    wait_for(&mut w, "Height ");
    w.get_by_role_and_label(Role::ComboBox, "Tool").click();
    w.step();
    wait_for(&mut w, "Raise or lower");
    click(&mut w, "Raise or lower");
    press(&mut w);
    wait_for(&mut w, "files changed");
    let tiles = project.root.join("romfs/TerrainArc/MainField");
    assert!(fs::read_dir(&tiles).unwrap().count() >= 8);
    wait_idle(&mut w);
    click(&mut w, "Take back");
    wait_for(&mut w, "Taken back");
    assert_eq!(fs::read_dir(&tiles).unwrap().count(), 0);
}

/// Schrein in 3D laden, eine Kiste mit der Maus ziehen, verdoppeln, löschen, speichern.
#[test]
fn the_world_can_be_edited_in_3d() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    click(&mut w, "View");
    click(&mut w, "3D map");
    w.step();
    let area = |w: &Window, name: &str| {
        let boxes = w.get_all_by_role(Role::ComboBox);
        let mut hit = boxes.filter(|b| b.value().is_some_and(|v| v.contains(name)));
        hit.next().unwrap().click();
    };
    area(&w, "All of Hyrule");
    w.step();
    // die namen kommen aus den texten vom spiel
    wait_for(&mut w, "Jochi-iu Shrine");
    let filter = "Filter shrines and dungeons";
    w.get_by(|n| n.placeholder() == Some(filter)).focus();
    w.step();
    text(&mut w, "jochi");
    w.step();
    click(&mut w, "Jochi-iu Shrine (Dungeon001)");
    click(&mut w, "Load in 3D");
    let count = |w: &Window| -> Option<usize> {
        let label = w.query_all_by_label_contains(" objects").next()?;
        label.value()?.split(' ').next()?.parse().ok()
    };
    wait(&mut w, "objekte", |w| count(w).is_some_and(|c| c >= 60));
    w.get_by_role_and_label(Role::TextInput, "Find").focus();
    w.step();
    let name = "DgnObj_Small_BoxIron_B_03";
    text(&mut w, name);
    wait(&mut w, name, |w| w.query_by_label(name).is_some());
    click(&mut w, name);
    wait_for(&mut w, "Rotation °");
    wait(&mut w, "modelle", |w| {
        w.query_all_by_label_contains("loading").next().is_none()
    });
    let before = count(&w);

    let middle = w.get_by_label("3D view").rect().center();
    let mouse = |w: &mut Window, pos, pressed| {
        w.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        w.step();
    };
    w.event(Event::PointerMoved(middle));
    w.step();
    mouse(&mut w, middle, true);
    for i in 1..8 {
        w.event(Event::PointerMoved(middle + vec2(i as f32 * 10.0, 0.0)));
        w.step();
    }
    mouse(&mut w, middle + vec2(70.0, 0.0), false);
    click(&mut w, "Duplicate");
    wait(&mut w, "kopie", |w| count(w) == before.map(|c| c + 1));
    click(&mut w, "Delete");
    wait(&mut w, "löschen", |w| count(w) == before);

    let retype = |w: &mut Window, label: &str, new: &str| {
        w.get_by_role_and_label(Role::TextInput, label).focus();
        w.step();
        key(w, Modifiers::COMMAND, Key::A);
        text(w, new);
    };
    let chest = "TBox_Dungeon_Iron";
    retype(&mut w, "Find", chest);
    wait(&mut w, chest, |w| w.query_by_label(chest).is_some());
    click(&mut w, chest);
    wait_for(&mut w, "Inside");
    // der name aus dem spiel reicht
    retype(&mut w, "Inside", "Diamond");
    wait_for(&mut w, "Diamond  (Item_Ore_A)");
    // lädt nebenbei was fertig, rutscht die liste, und ein mausklick trifft das diadem daneben
    w.get_by_label("Diamond  (Item_Ore_A)").click_accesskit();
    w.step();
    w.step();
    click(&mut w, "Save map");
    wait_for(&mut w, "files saved");

    let banc = "Banc/SmallDungeon/Dungeon001_Static.bcett.byml.zs";
    let game = root.join("Dump_1.2.1/romfs");
    let place = |overlay: Option<PathBuf>| {
        let ws = project::Workspace::open(&game, overlay).unwrap();
        let mut map = project::map::Map::default();
        map.open(&ws, &[project::GamePath(banc.into())]).unwrap();
        let mut hits = map.items().into_iter().filter(|i| i.name == name);
        let hit = hits.next().unwrap().position;
        assert!(hits.next().is_none());
        hit
    };
    let (old, new) = (place(None), place(Some(project.root.join("romfs"))));
    assert!(old != new, "die Kiste steht noch bei {old:?}");
    let own = project::Workspace::open(&game, Some(project.root.join("romfs"))).unwrap();
    let mut map = project::map::Map::default();
    let dynamic = project::GamePath(banc.replace("_Static", "_Dynamic"));
    map.open(&own, &[project::GamePath(banc.into()), dynamic])
        .unwrap();
    let mut items = map.items().into_iter();
    let id = items.find(|i| i.name == chest).unwrap().id;
    assert_eq!(map.dynamic(id, "Drop__DropActor"), Some("Item_Ore_A"));
    let far = (old[0] - new[0]).hypot(old[2] - new[2]);
    assert!(far < 60.0, "von {old:?} nach {new:?}");
}

/// Knoten verdoppeln, der Text muss mitziehen, und gespeichert wird die neue Datei.
#[test]
fn nodes_can_be_edited() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    // namen aus dem spiel können japanisch sein, und systemschriften gibt es im test nicht
    ctx.set_missing_glyph_policy(eframe::egui::epaint::text::MissingGlyphPolicy::Tofu);
    let path =
        "Pack/Actor/Enemy_Bokoblin_Junior.pack.zs//AI/EnemyBase_FrozenInIce.actionseq.root.ainb";
    w.state_mut().as_mut().unwrap().open_game(&ctx, path);
    wait_idle(&mut w);
    wait_for(&mut w, "Nodes");
    click(&mut w, "Nodes");
    let count = |w: &Window| -> usize {
        let shown = |n: &usize| w.query_by_label(&format!("{n} nodes")).is_some();
        (0..2000).find(shown).unwrap()
    };
    let before = count(&w);
    w.get_by_role_and_label(Role::TextInput, "Find node")
        .focus();
    w.step();
    text(&mut w, "0");
    key(&mut w, Modifiers::NONE, Key::Enter);
    wait_for(&mut w, "Duplicate");
    click(&mut w, "Duplicate");
    w.step();
    assert_eq!(count(&w), before + 1);
    key(&mut w, Modifiers::CTRL, Key::S);
    wait_idle(&mut w);
    let pack = project
        .root
        .join("romfs/Pack/Actor/Enemy_Bokoblin_Junior.pack.zs");
    assert!(pack.is_file());
}

/// Kollision, Effektliste und Schriften: ansehen, ändern, speichern
#[test]
fn collisions_links_and_fonts() {
    use formats::xlink::XLink;
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    ctx.set_missing_glyph_policy(eframe::egui::epaint::text::MissingGlyphPolicy::Tofu);
    let show = |w: &mut Window, path: &str| {
        w.state_mut().as_mut().unwrap().open_game(&ctx, path);
        wait_idle(w);
    };
    let shapes = root.join("Dump_1.2.1/romfs/Phive/Shape/Dcc");
    let mut shapes: Vec<_> = fs::read_dir(shapes).unwrap().flatten().collect();
    shapes.sort_by_key(|e| e.file_name());
    let shape = shapes[0].file_name().into_string().unwrap();
    show(&mut w, &format!("Phive/Shape/Dcc/{shape}"));
    wait_for(&mut w, "3D view");
    click(&mut w, "3D view");
    wait_for(&mut w, "Replace …");

    show(&mut w, "ELink2/elink2.Product.110.belnk.zs");
    wait_for(&mut w, "Choose an entry on the left.");
    w.get_by_role_and_label(Role::TextInput, "Filter by actor name")
        .focus();
    w.step();
    text(&mut w, "Accessory_Battery");
    wait_for(&mut w, "Accessory_Battery");
    click(&mut w, "Accessory_Battery");
    wait_for(&mut w, "Copy for another actor …");
    click(&mut w, "Copy for another actor …");
    fill(&mut w, "Name of the new actor", "Ganz_Neuer_Actor");
    click(&mut w, "Add");
    wait_for(&mut w, "Added");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let file = project
        .root
        .join("romfs/ELink2/elink2.Product.110.belnk.zs");
    let game = project::Workspace::open(&root.join("Dump_1.2.1/romfs"), None).unwrap();
    let data = game.dictionaries.decompress(&fs::read(file).unwrap());
    let data = data.unwrap();
    let link = XLink::open(&data).unwrap();
    let (new, old) = (
        link.find("Ganz_Neuer_Actor").unwrap(),
        link.find("Accessory_Battery").unwrap(),
    );
    assert_eq!(link.to_text(new).unwrap(), link.to_text(old).unwrap());
}

/// Die Weltdateien gehen als Text oder 3D auf, und eine Änderung landet im Mod.
#[test]
fn caves_and_world_files() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.1.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let ctx = w.ctx.clone();
    let show = |w: &mut Window, path: &str, text: &str| {
        w.state_mut().as_mut().unwrap().open_game(&ctx, path);
        wait_idle(w);
        wait_for(w, text);
    };
    if model::unpack::program().is_some() {
        let cave = "Cave/cave017/Cave_Akkala_0000";
        show(&mut w, &format!("{cave}/C.crbin"), "88197 triangles");
        let part = format!("{cave}/C.crbin.b0d61890/000006.chunk");
        show(&mut w, &part, "2805 triangles");
    }
    let depths = "Cave/cave017/MinusField/Full/C.crbin";
    show(&mut w, depths, "The Depths can only be viewed");
    let tile = format!("{depths}.517a15eb/000000.quad");
    show(&mut w, &tile, "8192 triangles");
    let sky = "Env/GameScene.Nin_NX_NVN.genvb.zs//res/master_cdungeon.skybin";
    show(&mut w, sky, "Sky colors");
    show(&mut w, "Cull/Cave/Cave_Akkala_0000.bcul.zs", "Culling");
    show(&mut w, "Ecosystem/FieldMapArea/Sky.beco.zs", "Area map");

    let trees = "Forest/MainField/TreeInfo.blwp.zs";
    show(&mut w, trees, "Distant trees");
    key(&mut w, CTRL, Key::F);
    text(&mut w, "FldObj_AncientStoneTower_A_01");
    wait_for(&mut w, "1 match");
    text_into(&mut w, "Ganz_Anderer_Turm");
    click(&mut w, "Replace all");
    wait_for(&mut w, "0 matches");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let game = project::Workspace::open(&root.join("Dump_1.1.1/romfs"), None).unwrap();
    let data = fs::read(project.root.join("romfs").join(trees)).unwrap();
    let data = game.dictionaries.decompress(&data).unwrap();
    assert!(data.windows(17).any(|w| w == b"Ganz_Anderer_Turm"));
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
    for _ in 1..26 {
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

fn fill(w: &mut Window, label: &str, value: &str) {
    w.get_by_role_and_label(Role::TextInput, label).focus();
    w.step();
    key(w, CTRL, Key::A);
    text(w, value);
    w.step();
}

/// Neuer Actor, Wert im Formular ändern, Massenänderung und Prüfung
#[test]
fn workshop_creates_and_changes_actors() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.2.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    click(&mut w, "Workshop");
    wait_for(&mut w, "Your actors (0)");
    click(&mut w, "Create something new");
    for _ in 0..30 {
        w.step();
    }
    // gefunden wird auch über den namen im spiel
    fill(&mut w, "Copy of", "apple");
    click(&mut w, "Item");
    wait_for(&mut w, "Apple  (Item_Fruit_A)");
    click(&mut w, "Apple  (Item_Fruit_A)");
    wait_for(&mut w, "Heals");
    fill(&mut w, "New name", "Purah_Apfel");
    fill(&mut w, "Shown name", "Purahs Apfel");
    click(&mut w, "Put it on the map");
    click(&mut w, "Create");
    wait_idle(&mut w);
    wait_for(&mut w, "Create: done");
    wait_for(&mut w, "Your actors (1)");
    wait_for(
        &mut w,
        "Purahs Apfel, Anything else, on the map at -178, -91",
    );
    let dump = root.join("Dump_1.2.1/romfs");
    let ws = Workspace::open(&dump, Some(project.root.join("romfs"))).unwrap();
    let info = ws.read_byml(&ws.table("ActorInfo").unwrap()).unwrap();
    assert!(info.to_text().contains("ActorName: Purah_Apfel\n"));
    assert!(info.to_text().contains("ModelProjectName: Purah_Apfel\n"));
    let map = GamePath("Banc/MainField/E-5_Dynamic.bcett.byml.zs".into());
    let map = ws.read_byml(&map).unwrap().to_text();
    assert!(map.contains("Gyaml: Purah_Apfel\n"));

    // die neuen dateien findet jetzt auch die suche
    key(&mut w, CTRL, Key::P);
    text(&mut w, "model/purah_apfel");
    wait_for(&mut w, "Model/Purah_Apfel.Obj_Fruit_Apple_A_01.bfres.mc");
    key(&mut w, Modifiers::NONE, Key::Escape);

    click(&mut w, "Show values");
    wait_idle(&mut w);
    wait_for(&mut w, "Table PouchActorInfo");
    fill(&mut w, "Filter", "buyingprice");
    w.get_by_role_and_label(Role::SpinButton, "BuyingPrice")
        .click();
    w.step();
    w.step();
    key(&mut w, CTRL, Key::A);
    text(&mut w, "777");
    key(&mut w, Modifiers::NONE, Key::Enter);
    click(&mut w, "Save values");
    wait_idle(&mut w);
    let pouch = ws.read_byml(&ws.table("PouchActorInfo").unwrap()).unwrap();
    assert!(pouch.to_text().contains("BuyingPrice: 777\n"));
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());

    // mitten im dorf verschwinden gegner wieder
    let project = create_mod(dir.path(), "Test2", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    click(&mut w, "Workshop");
    wait_for(&mut w, "Your actors (0)");
    click(&mut w, "Create something new");
    for _ in 0..30 {
        w.step();
    }
    fill(&mut w, "Copy of", "Enemy_Bokoblin_Junior");
    click(&mut w, "Enemy");
    wait_for(&mut w, "Own model and textures");
    // die liste darüber lädt noch und schiebt, ein mausklick geht da manchmal daneben
    w.get_by_label("Put it on the map").click_accesskit();
    for _ in 0..200 {
        w.step();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(w.query_by_label_contains("Enemies vanish").is_none());
    for (label, value) in [("East", "-254"), ("North", "67")] {
        w.get_by_role_and_label(Role::SpinButton, label).click();
        w.step();
        w.step();
        key(&mut w, CTRL, Key::A);
        text(&mut w, value);
        key(&mut w, Modifiers::NONE, Key::Enter);
    }
    wait_for(&mut w, "Enemies vanish here");
}

/// Ein Modell von irgendwo aus dem Netz: aussuchen, ansehen, bauen
#[test]
fn workshop_takes_foreign_models() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.1.1")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    click(&mut w, "Workshop");
    wait_for(&mut w, "Your actors (0)");
    click(&mut w, "Create something new");
    for _ in 0..30 {
        w.step();
    }
    fill(&mut w, "Copy of", "Enemy_Bokoblin_Junior");
    click(&mut w, "Enemy");
    wait_for(&mut w, "Own model and textures");
    let file = dir.path().join("kasten.obj");
    let points = "v -1 0 0\nv 1 0 0\nv 0 3 0\nv 0 0 1\nf 1 2 3\nf 1 4 2\nf 2 4 3\nf 3 4 1\n";
    std::fs::write(&file, points).unwrap();
    fill(&mut w, "3D model", &file.display().to_string());
    wait_for(&mut w, "T-pose");
    wait_for(&mut w, "Turn Y");
    fill(&mut w, "New name", "Enemy_Kasten");
    // das bild schiebt den knopf nach unten raus
    w.get_by_label("Create").scroll_to_me();
    for _ in 0..30 {
        w.step();
    }
    click(&mut w, "Create");
    wait_idle(&mut w);
    wait_for(&mut w, "Create: done");
    let romfs = project.root.join("romfs");
    assert!(romfs.join("TexToGo/Enemy_Kasten_a0.txtg").is_file());
    assert!(
        romfs
            .join("Model/Enemy_Kasten.Bokoblin_Red.bfres.mc")
            .is_file()
    );
}

/// Patches und Cheats landen im fertigen Mod, und in ein Menü kommt ein neues Bild.
#[test]
fn patches_cheats_and_new_pictures() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    w.get_by_role_and_label(Role::Button, "Mod").click();
    w.step();
    w.step();
    click(&mut w, "Cheats …");
    wait_idle(&mut w);
    w.get_by_role_and_label(Role::Button, "Mod").click();
    w.step();
    w.step();
    click(&mut w, "Patches …");
    wait_idle(&mut w);
    key(&mut w, CTRL, Key::End);
    text(&mut w, "\n009D1D2C nop\n");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);

    let archive = "UI/LayoutArchive/Boot.Product.100.Nin_NX_NVN.blarc.zs";
    let ctx = w.ctx.clone();
    let pictures = format!("{archive}//timg/__Combined.bntx");
    w.state_mut().as_mut().unwrap().open_game(&ctx, &pictures);
    wait_idle(&mut w);
    wait_for(&mut w, "Add copy");
    fill(&mut w, "New name", "Mine_00^s");
    click(&mut w, "Add copy");
    wait_for(&mut w, "Changed");
    wait_idle(&mut w);
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    let game = Workspace::open(
        &root.join("Dump_1.0.0/romfs"),
        Some(project.root.join("romfs")),
    )
    .unwrap();
    let data = game.read(&GamePath(pictures)).unwrap();
    let names = media::texture::Textures::open(&data).unwrap().list;
    assert_eq!(names.last().unwrap().name, "Mine_00^s");

    key(&mut w, CTRL | Modifiers::SHIFT, Key::B);
    wait_idle(&mut w);
    wait_for(&mut w, "Done in");
    let dist = project.dist();
    let ids: Vec<_> = project::index(&dist).unwrap();
    assert!(
        ids.contains(&"cheats/082CE09B06E33A12.txt".into()),
        "{ids:?}"
    );
    let patch = "exefs/9B4E43650501A4D4489B4BBFDB740F26AF3CF850.ips";
    let patch = fs::read(dist.join(patch)).unwrap();
    assert_eq!(
        patch[5..15],
        [0, 0x9d, 0x1e, 0x2c, 0, 4, 0x1f, 0x20, 3, 0xd5]
    );
}

/// Nur angeschaute Dateien teilen sich einen Reiter, und Treffer führen zur Datei.
#[test]
fn tabs_do_not_pile_up_and_results_are_links() {
    let Some(root) = dumps() else { return };
    let dir = tempfile::tempdir().unwrap();
    configure(dir.path(), Some((&root, "1.0.0")));
    let project = create_mod(dir.path(), "Test", ModKind::Romfs, None).unwrap();
    let mut w = window(dir.path());
    open(&mut w, &project.root);
    let files = ["eins.txt", "zwei.txt", "drei.txt", "vier.txt"].map(|n| project.root.join(n));
    for file in &files {
        fs::write(file, "hallo\n").unwrap();
    }
    let has = |w: &Window, name: &str| w.query_by_role_and_label(Role::Tab, name).is_some();
    open(&mut w, &files[0]);
    open(&mut w, &files[1]);
    assert!(!has(&w, "eins.txt") && has(&w, "zwei.txt"));
    // bearbeitet bleibt, auch nach dem speichern
    key(&mut w, CTRL, Key::End);
    text(&mut w, "x");
    key(&mut w, CTRL, Key::S);
    wait_idle(&mut w);
    open(&mut w, &files[2]);
    w.get_by_role_and_label(Role::Tab, "drei.txt")
        .click_secondary();
    w.step();
    w.step();
    click(&mut w, "Pin");
    open(&mut w, &files[3]);
    open(&mut w, &files[0]);
    assert!(has(&w, "zwei.txt") && has(&w, "• drei.txt") && has(&w, "eins.txt"));
    assert!(!has(&w, "vier.txt"));

    click(&mut w, "Workshop");
    w.get_by_label("Where is it used?").click_accesskit();
    for _ in 0..30 {
        w.step();
    }
    fill(&mut w, "Name", "Weapon_Sword_002");
    fill(&mut w, "Only in", "Pack/Actor/Weapon_Sword_002.pack");
    click(&mut w, "Find uses");
    wait_idle(&mut w);
    wait_for(&mut w, "Uses: done");
    w.step();
    let tab = w.get_by_role_and_label(Role::Tab, "Uses").rect();
    // erste zeile ist die anzahl, die zweite leer, die dritte der erste treffer
    let at = tab.left_bottom() + vec2(120.0, 45.0);
    // unter windows sind beim strg-drücken immer beide gesetzt
    let held = CTRL | Modifiers::COMMAND;
    w.event(Event::ModifiersChanged(held));
    w.event(Event::PointerMoved(at));
    w.step();
    for pressed in [true, false] {
        w.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: held,
        });
        w.step();
    }
    w.event(Event::ModifiersChanged(Modifiers::NONE));
    w.step();
    w.step();
    wait_idle(&mut w);
    assert!(has(&w, "Uses"), "Trefferliste weg");
    assert!(!has(&w, "eins.txt"), "Klick kam nicht an");
    let mut tabs = w.query_all_by(|n| {
        let label = n.label().unwrap_or_default();
        n.role() == Role::Tab && label.ends_with(".bgyml")
    });
    assert!(tabs.next().is_some() && tabs.next().is_none());
}
