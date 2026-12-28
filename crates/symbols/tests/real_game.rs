use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use symbols::{Confidence, Nso, Porter, Version, offsets_in};

fn root() -> Option<PathBuf> {
    let root = std::env::var_os("PURAH_TEST_DUMPS").map(PathBuf::from);
    if root.is_none() {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
    }
    root
}

/// Der Mod unter PURAH_TEST_DUMPS, der diese Datei hat
fn mod_with(root: &Path, file: &str) -> Option<PathBuf> {
    let mods = fs::read_dir(root).unwrap().flatten().map(|e| e.path());
    let found = mods.into_iter().find(|p| p.join(file).is_file());
    if found.is_none() {
        eprintln!("übersprungen: kein Mod mit {file}");
    }
    found
}

#[test]
fn hover_shows_proc_calc() {
    let Some(root) = root() else { return };
    let Some(project) = mod_with(&root, "ghidra/decomp/100/functions.tsv") else {
        return;
    };
    let ghidra = project.join("ghidra");
    let v = Version::load(
        "1.0.0",
        Some(&ghidra.join("symbols/lotuskit_TOTK_100.tsv")),
        Some(&ghidra.join("decomp/100/functions.tsv")),
    )
    .unwrap();
    let line = "    FrameworkProcCalc::InstallAtOffset(0x009dcda4);";
    let (_, offset) = offsets_in(line)[0].clone();
    assert!(v.name_at(offset).unwrap().contains("Framework::procCalc_"));
    // der einstieg ist nur ein sprungbrett, dekompiliert ist die funktion dahinter
    assert!(v.source(offset).unwrap().starts_with("//// FUNC 9dcda8 "));
    assert!(!v.search("requestCreateActor", 10).is_empty());
}

/// Tabelle „Name = Adresse, // Kommentar“ aus den Headern eines Mods
fn table(path: PathBuf) -> BTreeMap<String, (u32, String)> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter_map(|l| {
            let (name, rest) = l.trim().strip_prefix('.')?.split_once('=')?;
            let (value, comment) = rest.split_once(',')?;
            let value = u32::from_str_radix(value.trim().strip_prefix("0x")?, 16).ok()?;
            (value > 0x10000).then(|| (name.trim().into(), (value, comment.trim().into())))
        })
        .collect()
}

#[test]
fn strict_offsets_are_ported() {
    let Some(root) = root() else { return };
    let from = Nso::load(&root.join("Dump_1.0.0/ExeFS/main")).unwrap();
    let to = Nso::load(&root.join("Dump_1.2.1/ExeFS/main")).unwrap();
    let functions = root.join("sample/ghidra/export/functions.txt");
    let v = Version::load("1.0.0", None, Some(&functions)).unwrap();
    let porter = Porter {
        from: &from,
        to: &to,
        functions: &v.functions,
    };
    let Some(project) = mod_with(&root, "code/source/program/offsets_121.h") else {
        return;
    };
    let program = project.join("code/source/program");
    let old = table(program.join("offsets_100.h"));
    let new = table(program.join("offsets_121.h"));
    let start = Instant::now();
    let (mut strict, mut wrong, mut safe_but_other) = (0, Vec::new(), Vec::new());
    for (name, (expected, comment)) in &new {
        let Some((offset, _)) = old.get(name) else {
            continue;
        };
        let is_strict = comment.trim_start_matches("// ").starts_with("strict");
        let port = porter.port(porter.kind_of(*offset), *offset);
        let matches = port.is_some_and(|p| p.offset == *expected);
        if is_strict {
            strict += 1;
            if !matches {
                wrong.push(format!("{name}: {port:x?}, erwartet {expected:#x}"));
            }
        } else if !matches && port.is_some_and(|p| p.confidence == Confidence::Safe) {
            safe_but_other.push(format!("{name}: {port:x?}, dort {expected:#x} ({comment})"));
        }
    }
    println!("{strict} strict-Einträge in {:?}", start.elapsed());
    println!("sicher, aber anders als im Header: {safe_but_other:#?}");
    assert!(strict > 20);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn elf_matches_the_reference() {
    let Some(root) = root() else { return };
    let nso = Nso::load(&root.join("Dump_1.0.0/ExeFS/main")).unwrap();
    let reference = fs::read(root.join("sample/ghidra/main_1.0.0.elf")).unwrap();
    assert!(nso.to_elf().unwrap() == reference, "ELF weicht ab");
}

/// Alle Zahlen aus der Vorlage gegen das echte Spiel. Was der Porter nicht findet, zählt nicht.
#[test]
fn template_fits_every_version() {
    let Some(root) = root() else { return };
    let text = include_str!("../../../template/code/source/program/totk.hpp");
    let rows: Vec<(&str, Vec<u32>)> = text
        .lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once("constexpr ByVersion ")?;
            let numbers = offsets_in(rest).into_iter().map(|(_, n)| n).collect();
            Some((line, numbers))
        })
        .filter(|(_, numbers): &(_, Vec<u32>)| numbers.len() == 5)
        .collect();
    // daran erkennt der mod die version
    let versions = [
        ("1.0.0", 0x2aa6a10),
        ("1.1.0", 0x2b1fcb0),
        ("1.1.1", 0x2b28050),
        ("1.2.0", 0x2b0aa40),
        ("1.2.1", 0x2b19a50),
    ];
    let games = versions.map(|(version, size)| {
        let main = root.join(format!("Dump_{version}/ExeFS/main"));
        if !main.is_file() {
            eprintln!("übersprungen: kein Dump von {version}");
            return None;
        }
        let nso = Nso::load(&main).unwrap();
        assert_eq!(nso.text.len() * 4, size, "{version}");
        assert!(text.contains(&format!("size >= {size:#x}")), "{version}");
        Some(nso)
    });
    let from = games[4].as_ref().unwrap();
    let functions = &[];
    std::thread::scope(|scope| {
        for (i, to) in games.iter().enumerate().take(4) {
            let Some(to) = to else { continue };
            let rows = &rows;
            scope.spawn(move || {
                let porter = Porter {
                    from,
                    to,
                    functions,
                };
                let mut found = 0;
                for (line, numbers) in rows {
                    let start = numbers[4];
                    if let Some(port) = porter.port(porter.kind_of(start), start) {
                        assert_eq!(port.offset, numbers[i], "{}: {line}", versions[i].0);
                        found += 1;
                    }
                }
                assert!(found > 30, "{}: {found}", versions[i].0);
            });
        }
    });
}
