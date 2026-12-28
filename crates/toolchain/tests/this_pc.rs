//! Läuft nur mit PURAH_TEST_TOOLS=1, weil dafür alles echt installiert sein muss.
use std::{collections::BTreeMap, path::PathBuf, thread};

use toolchain::{Control, Detector, Folders, State, ToolId, ToolList, look_up, verify};

fn enabled() -> bool {
    let on = std::env::var_os("PURAH_TEST_TOOLS").is_some();
    if !on {
        eprintln!("übersprungen: PURAH_TEST_TOOLS ist nicht gesetzt");
    }
    on
}

fn detector(data: PathBuf) -> Detector {
    Detector {
        folders: Folders { data },
        overrides: BTreeMap::new(),
        tested: BTreeMap::new(),
    }
}

#[test]
fn finds_and_tests_installed_tools() {
    if !enabled() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let list = ToolList::bundled();
    let start = std::time::Instant::now();
    let found = detector(dir.path().into()).detect_all(&list.tools);
    println!("Suche: {:?}", start.elapsed());
    for (tool, f) in list.tools.iter().zip(&found) {
        println!(
            "{:<11} {:?} {:?} {:?}",
            tool.name, f.state, f.version, f.path
        );
    }
    let path = |id| {
        let i = list.tools.iter().position(|t| t.id == id).unwrap();
        found[i].path.clone()
    };
    let template = std::env::var_os("PURAH_TEST_TEMPLATE").map(PathBuf::from);
    let jdk = path(ToolId::Jdk);
    thread::scope(|s| {
        for (id, template) in [
            (ToolId::Devkitpro, template.as_deref()),
            (ToolId::Devkitpro, None),
            (ToolId::Ghidra, None),
        ] {
            let (path, jdk) = (path(id).expect("not found"), jdk.as_deref());
            s.spawn(move || {
                let start = std::time::Instant::now();
                let result = verify(id, &path, jdk, template, &Control::default());
                println!("{id:?}: {result:?} nach {:?}", start.elapsed());
                result.unwrap();
            });
        }
    });
}

#[test]
fn offers_are_complete() {
    if !enabled() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let list = ToolList::bundled();
    let d = detector(dir.path().into());
    let found = d.detect_all(&list.tools);
    thread::scope(|s| {
        for (tool, found) in list.tools.iter().zip(&found) {
            if tool.source.is_none() {
                continue;
            }
            let folders = &d.folders;
            s.spawn(move || {
                let offer = look_up(tool, found, folders, &Control::default()).unwrap();
                println!("{offer:?}");
                assert!(offer.url.starts_with("https://"));
                assert!(offer.size.is_some_and(|s| s > 10_000), "{}", offer.name);
            });
        }
    });
    let python = list
        .tools
        .iter()
        .position(|t| t.id == ToolId::Python)
        .unwrap();
    assert!(matches!(found[python].state, State::Incomplete(_)));
}

/// Einmal komplett durch mit einem kleinen ELF. PURAH_TEST_ELF ist zum Beispiel eine code.elf.
#[test]
fn ghidra_exports_functions_and_code() {
    let Some(elf) = std::env::var_os("PURAH_TEST_ELF").map(PathBuf::from) else {
        eprintln!("übersprungen: PURAH_TEST_ELF ist nicht gesetzt");
        return;
    };
    let ghidra = std::env::var_os("PURAH_TEST_GHIDRA")
        .map(PathBuf::from)
        .unwrap();
    let dir = tempfile::Builder::new()
        .prefix("Analyse ü ")
        .tempdir()
        .unwrap();
    let mut job = toolchain::Analysis {
        ghidra: &ghidra,
        jdk: None,
        elf: &elf,
        symbols: None,
        folder: dir.path(),
        limit: Some(1),
    };
    let index = toolchain::analyze(&job, &Control::default()).unwrap();
    let functions = std::fs::read_to_string(&index).unwrap();
    println!("{} Funktionen", functions.lines().count());
    assert!(functions.lines().count() > 10);
    let part = index.with_file_name("shard_00000.c");
    assert!(
        std::fs::read_to_string(&part)
            .unwrap()
            .starts_with("//// FUNC ")
    );
    // zweiter lauf macht nur noch, was fehlt
    std::fs::remove_file(&part).unwrap();
    job.limit = Some(1);
    toolchain::analyze(&job, &Control::default()).unwrap();
    assert!(part.is_file());
}
