//! Macht echte Mods in clangd auf, ändert aber nix. Braucht PURAH_TEST_DUMPS und PURAH_TEST_CLANGD.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};

use lsp::{Client, Event, Position, Request, write_compile_commands};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else if ["cpp", "hpp", "h"]
            .iter()
            .any(|e| path.extension() == Some(e.as_ref()))
        {
            out.push(path);
        }
    }
}

fn start(name: &str, cache: &Path) -> Option<(Client, PathBuf)> {
    let (Some(root), Some(clangd)) = (
        std::env::var_os("PURAH_TEST_DUMPS"),
        std::env::var_os("PURAH_TEST_CLANGD"),
    ) else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS oder PURAH_TEST_CLANGD fehlt");
        return None;
    };
    // mit backslash wie im echten programm, sonst passen die pfade nicht zusammen
    let root = PathBuf::from(root.to_string_lossy().replace('/', "\\")).join(name);
    let count = write_compile_commands(&root, Path::new("C:/devkitPro"), cache).unwrap();
    assert!(count > 0);
    let client = Client::start(Path::new(&clangd), &root, cache, || {}).unwrap();
    Some((client, root))
}

/// Ändert nur im Speicher, die Dateien auf der Platte bleiben wie sie sind.
#[test]
fn renaming_formatting_and_fixes_work() {
    let cache = tempfile::tempdir().unwrap();
    let Some((mut client, root)) = start("sample", cache.path()) else {
        return;
    };
    let main = root.join("code/source/program/main.cpp");
    let main = PathBuf::from(main.to_string_lossy().replace('/', "\\"));
    let own = "\nstruct Kiste { int inhalt; };\nint   zaehle(int links, float rechts) {\n  Kiste k{links};\n  return k.inhalt }\nint nutze() { return zaehle(1, 2.0f); }\n";
    let text = fs::read_to_string(&main).unwrap().replace("\r\n", "\n");
    let first = text.lines().count();
    client.open(&main, &(text + own));
    let wait = |client: &mut Client, wanted: &dyn Fn(&Event) -> bool| {
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(60) {
            for event in client.poll() {
                if wanted(&event) {
                    return event;
                }
            }
            sleep(Duration::from_millis(20));
        }
        panic!("keine Antwort");
    };
    let broken = wait(
        &mut client,
        &|e| matches!(e, Event::Problems { problems, .. } if !problems.is_empty()),
    );
    let Event::Problems { problems, .. } = broken else {
        unreachable!()
    };
    let missing = problems
        .iter()
        .find(|p| p.message.to_lowercase().contains("expected ';'"));
    let missing = missing.unwrap_or_else(|| panic!("{problems:?}")).clone();
    client.fixes(&main, missing.range, std::slice::from_ref(&missing));
    let Event::Fixes(_, fixes) = wait(&mut client, &|e| matches!(e, Event::Fixes(..))) else {
        unreachable!()
    };
    assert!(!fixes.is_empty());
    let edits = client.apply(fixes[0].clone()).expect("fertige Änderung");
    assert_eq!(edits[0].0, main);
    assert_eq!(edits[0].1[0].text, ";");

    let call = own.lines().position(|l| l.contains("nutze")).unwrap() + first;
    let at = |column: usize| Position { line: call, column };
    client.request(Request::Signature, &main, at(31));
    let Event::Signature(_, Some(help)) = wait(&mut client, &|e| matches!(e, Event::Signature(..)))
    else {
        panic!("keine Parameterhilfe")
    };
    assert!(help.label.contains("float rechts"), "{help:?}");
    let (from, to) = help.active.unwrap();
    let active: String = help.label.chars().skip(from).take(to - from).collect();
    assert_eq!(active, "float rechts");

    client.rename(&main, at(23), "sammle");
    let Event::Edits(edits) = wait(&mut client, &|e| matches!(e, Event::Edits(_))) else {
        unreachable!()
    };
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].1.len(), 2, "{edits:?}");
    client.rename(&main, at(23), "geht nicht");
    wait(&mut client, &|e| matches!(e, Event::Failed(_)));

    client.format(&main, None);
    let Event::Edits(edits) = wait(&mut client, &|e| matches!(e, Event::Edits(_))) else {
        unreachable!()
    };
    assert!(!edits[0].1.is_empty());
}

fn no_false_errors(name: &str) {
    let cache = tempfile::tempdir().unwrap();
    let Some((mut client, root)) = start(name, cache.path()) else {
        return;
    };
    let mut all = Vec::new();
    files(&root.join("code/source/program"), &mut all);
    for file in &all {
        client.open(file, &fs::read_to_string(file).unwrap());
    }
    let begin = Instant::now();
    let mut seen = BTreeMap::new();
    while seen.len() < all.len() && begin.elapsed() < Duration::from_secs(150) {
        for event in client.poll() {
            match event {
                Event::Problems { path, problems } => _ = seen.insert(path, problems),
                Event::Stopped => panic!("clangd ist weg"),
                _ => {}
            }
        }
        sleep(Duration::from_millis(20));
    }
    println!(
        "{name}: {} von {} Dateien in {:?}",
        seen.len(),
        all.len(),
        begin.elapsed()
    );
    assert_eq!(seen.len(), all.len());
    let mut errors = 0;
    for (path, problems) in &seen {
        for p in problems.iter().filter(|p| p.is_error) {
            errors += 1;
            let line = p.range.start.line + 1;
            let first = p.message.lines().next().unwrap_or_default();
            println!(
                "{}:{line}: {first}",
                path.strip_prefix(&root).unwrap_or(path).display()
            );
        }
    }
    assert_eq!(errors, 0);
}

#[test]
fn sample_has_no_false_errors() {
    no_false_errors("sample");
}

#[test]
fn big_mod_has_no_false_errors() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    // der größte mod im ordner, erkennbar an seinen offset-tabellen
    let file = "code/source/program/offsets_121.h";
    let mut mods = fs::read_dir(root).unwrap().flatten();
    match mods.find(|e| e.path().join(file).is_file()) {
        Some(found) => no_false_errors(&found.file_name().to_string_lossy()),
        None => eprintln!("übersprungen: kein Mod mit {file}"),
    }
}

#[test]
fn real_mistakes_are_reported() {
    let cache = tempfile::tempdir().unwrap();
    let Some((mut client, root)) = start("sample", cache.path()) else {
        return;
    };
    // nur im speicher geändert, die datei selbst bleibt wie sie ist
    let main = root.join("code/source/program/main.cpp");
    let main = PathBuf::from(main.to_string_lossy().replace('/', "\\"));
    let text = fs::read_to_string(&main).unwrap() + "\nint kaputt = gibtsNicht;\n";
    client.open(&main, &text);
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(60) {
        for event in client.poll() {
            if let Event::Problems { path, problems } = event
                && path == main
            {
                let found = problems.iter().find(|p| p.message.contains("gibtsNicht"));
                assert_eq!(found.unwrap().range.start.line, text.lines().count() - 1);
                return;
            }
        }
        sleep(Duration::from_millis(20));
    }
    panic!("keine Antwort");
}

#[test]
fn completion_hover_and_definition_answer() {
    let cache = tempfile::tempdir().unwrap();
    let Some((mut client, root)) = start("sample", cache.path()) else {
        return;
    };
    let main = root.join("code/source/program/main.cpp");
    let text = fs::read_to_string(&main).unwrap();
    client.open(&main, &text);
    let (line, content) = text
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("::InstallAtOffset("))
        .unwrap();
    let byte = content.find("InstallAtOffset").unwrap() + 3;
    let at = Position {
        line,
        column: content[..byte].chars().count(),
    };
    let ids = [Request::Hover, Request::Definition, Request::Completion]
        .map(|kind| client.request(kind, &main, at));
    let (mut hover, mut place, mut items) = (None, Vec::new(), Vec::new());
    let begin = Instant::now();
    while (hover.is_none() || place.is_empty() || items.is_empty())
        && begin.elapsed() < Duration::from_secs(60)
    {
        for event in client.poll() {
            match event {
                Event::Hover(id, text) if id == ids[0] => hover = text,
                Event::Locations(id, found) if id == ids[1] => place = found,
                Event::Completions(id, found) if id == ids[2] => items = found,
                _ => {}
            }
        }
        sleep(Duration::from_millis(20));
    }
    assert!(hover.unwrap().contains("InstallAtOffset"));
    assert!(place[0].path.exists());
    assert!(
        items.iter().any(|i| i.insert.starts_with("InstallAt")),
        "{items:?}"
    );
}
