use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use egui_kittest::{Harness, kittest::Queryable};
use project::{Settings, SetupStep};
use purah_studio::App;

type Window = Harness<'static, Option<App>>;

fn window(config: &Path) -> Window {
    let (config, data) = (config.to_owned(), config.join("data"));
    Harness::new_ui_state(
        move |ui, app: &mut Option<App>| {
            app.get_or_insert_with(|| App::new(ui.ctx(), config.clone(), data.clone(), None))
                .show(ui);
        },
        None,
    )
}

fn wait_for(window: &mut Window, text: &str) {
    let start = Instant::now();
    while window.query_by_label_contains(text).is_none() {
        assert!(start.elapsed() < Duration::from_secs(30), "„{text}“ fehlt");
        thread::sleep(Duration::from_millis(10));
        window.step();
    }
}

fn click(window: &mut Window, label: &str) {
    window.get_by_label(label).click();
    window.step();
    window.step();
}

fn fake_dump(root: &Path) {
    for dir in ["romfs/Pack", "romfs/System", "exefs"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(
        root.join("romfs/Pack/ZsDic.pack.zs"),
        [0x28, 0xb5, 0x2f, 0xfd],
    )
    .unwrap();
    let id = "9B4E43650501A4D4489B4BBFDB740F26AF3CF850";
    let mask = format!("JPja\nNormal\n121\n{id}");
    fs::write(root.join("romfs/System/RegionLangMask.txt"), mask).unwrap();
    let mut main = b"NSO0".to_vec();
    main.resize(0x40, 0);
    main.extend((0..20).map(|i| u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).unwrap()));
    fs::write(root.join("exefs/main"), main).unwrap();
}

fn run_setup(dump: &Path, version: &str) {
    let config = tempfile::tempdir().unwrap();
    let draft = Settings {
        draft_romfs: dump.join("romfs").display().to_string(),
        draft_exefs: dump.join("exefs").display().to_string(),
        ..Default::default()
    };
    draft.save(config.path()).unwrap();

    let mut w = window(config.path());
    wait_for(&mut w, &format!("Detected: version {version}"));
    click(&mut w, "Next");
    wait_for(&mut w, "step 2 of 3");
    drop(w);

    // nach nem abbruch gehts an derselben stelle weiter
    let mut w = window(config.path());
    wait_for(&mut w, "step 2 of 3");
    click(&mut w, "Previous");
    wait_for(&mut w, &format!("Detected: version {version}"));
    click(&mut w, "Next");
    click(&mut w, "Next");
    wait_for(&mut w, &format!("Tears of the Kingdom {version} is set up"));
    click(&mut w, "Let's go");
    wait_for(&mut w, "New mod");

    let (settings, notice) = Settings::load(config.path());
    assert_eq!(notice, None);
    assert_eq!(settings.setup, SetupStep::Done);
    assert_eq!(settings.games.len(), 1);
    assert_eq!(settings.game().unwrap().version, version);
}

#[test]
fn setup_with_generated_folders() {
    let dump = tempfile::Builder::new()
        .prefix("Dümp mit Leer ")
        .tempdir()
        .unwrap();
    fake_dump(dump.path());
    run_setup(dump.path(), "1.2.1");
}

#[test]
fn setup_with_real_dumps() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in project::easy::VERSIONS {
        let dump = Path::new(&root).join(format!("Dump_{version}"));
        if dump.is_dir() {
            run_setup(&dump, version);
        }
    }
}

#[test]
fn missing_folders_are_reported_after_setup() {
    let config = tempfile::tempdir().unwrap();
    let dump = tempfile::tempdir().unwrap();
    fake_dump(dump.path());
    let mut settings = Settings {
        setup: SetupStep::Done,
        ..Default::default()
    };
    settings.add_game(project::Game {
        version: "1.2.1".into(),
        build_id: "X".into(),
        romfs: dump.path().join("romfs"),
        exefs: dump.path().join("exefs"),
    });
    settings.save(config.path()).unwrap();
    drop(dump);
    let mut w = window(config.path());
    wait_for(&mut w, "are gone");
    click(&mut w, "Search again");
    wait_for(&mut w, "Game versions");
    wait_for(&mut w, "Apply");
}
