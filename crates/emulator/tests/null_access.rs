//! Baut eine Kopie der Vorlage mit einem Null-Zugriff und verfolgt die Adresse zur Quellzeile zurück.
use std::{fs, path::Path, process::Command};

use emulator::crash::{Module, Modules, source_lines};
use project::{ModKind, create_mod};
use toolchain::Control;

#[test]
fn null_access_leads_to_the_source_line() {
    let Some(template) = std::env::var_os("PURAH_TEST_TEMPLATE") else {
        eprintln!("übersprungen: PURAH_TEST_TEMPLATE ist nicht gesetzt");
        return;
    };
    let dir = tempfile::Builder::new().prefix("Möd ").tempdir().unwrap();
    let template = Path::new(&template);
    let project = create_mod(dir.path(), "Absturz", ModKind::Exefs, Some(template)).unwrap();
    let main = project.root.join("code/source/program/main.cpp");
    let text = fs::read_to_string(&main).unwrap();
    let text = text.replacen(
        "s_Frame++;",
        "s_Frame++;\n        *(volatile int*)nullptr = 0x1234;",
        1,
    );
    fs::write(&main, &text).unwrap();
    let line = text.lines().position(|l| l.contains("0x1234")).unwrap() + 1;
    let options = build::Options::default();
    build::build(&project, None, &options, &Control::default(), |_| {}).unwrap();

    // die adresse steht sonst im log, hier such ich den befehl im fertigen modul
    let devkitpro = Path::new("C:/devkitPro");
    let output = Command::new(devkitpro.join("devkitA64/bin/aarch64-none-elf-objdump.exe"))
        .args(["-d", "--no-show-raw-insn"])
        .arg(project.root.join("code/code.elf"))
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    let lines: Vec<&str> = listing.lines().collect();
    // gcc schreibt bei nem sicheren null-zugriff ne 0 und hängt direkt ein brk dahinter
    let trap = lines
        .iter()
        .position(|l| l.contains("brk\t#0x3e8"))
        .unwrap();
    let store = lines[trap - 1];
    assert!(store.contains("str\twzr"), "{store}");
    let offset = store.split(':').next().unwrap().trim();

    let mut modules = Modules::default();
    for name in ["rtld", "main", "subsdk0", "subsdk9", "sdk"] {
        modules.read(&format!("|I| Loader PrintRoSectionInfo: {name}:"));
    }
    let address = modules
        .find(&format!("   0x0d000000\tsubsdk1:0x{offset}"))
        .unwrap();
    assert_eq!(address.module, Module::Mod);
    let places = source_lines(devkitpro, &project.root, address.offset).unwrap();
    println!("{places:#?}");
    assert_eq!(places[0].file, main);
    assert_eq!(places[0].line, line);
}
