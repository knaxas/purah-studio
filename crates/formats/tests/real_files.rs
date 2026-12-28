//! Einmal rein und wieder raus mit echten Spieldateien. Ohne PURAH_TEST_DUMPS passiert hier nix.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use formats::{
    aamp::Aamp,
    byml::Byml,
    edit::Codec,
    graph::{self, Edit, Graph},
    havok,
    msbt::Msbt,
    restbl::Restbl,
    sarc::Sarc,
    tags::Tags,
    terrain::{Heights, Paint, Water},
    tree::{TreeFile, TreeKind},
    xlink::XLink,
    zs,
};

#[derive(Default)]
struct Stats {
    good: usize,
    identical: usize,
    errors: Vec<String>,
}

type Table = Mutex<BTreeMap<&'static str, Stats>>;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            walk(&entry.path(), out);
        } else {
            out.push(entry.path());
        }
    }
}

fn check(name: &str, data: &[u8], table: &Table) {
    let (kind, result) = if data.starts_with(b"SARC") {
        ("SARC", sarc(data))
    } else if Byml::is_byml(data) {
        ("BYML", byml(data))
    } else if data.starts_with(b"MsgStdBn") {
        ("MSBT", msbt(data))
    } else if data.starts_with(b"AAMP") {
        ("AAMP", aamp(data))
    } else if data.starts_with(b"RESTBL") {
        ("RESTBL", restbl(data))
    } else if let Some(file) = TreeFile::detect(data) {
        match file.kind {
            TreeKind::Ainb => ("AINB", tree(data)),
            TreeKind::Evfl => ("BFEVFL", tree(data)),
            TreeKind::Asb => ("ASB", tree(data)),
            TreeKind::Baev => ("BAEV", tree(data)),
            TreeKind::Bfres => ("BFRES", tree(data)),
            TreeKind::Phive => ("Phive", tree(data)),
            TreeKind::Flyt => ("BFLYT", tree(data)),
            TreeKind::Flan => ("BFLAN", tree(data)),
            TreeKind::Cai => ("Bauplan", tree(data)),
            TreeKind::Star => ("Namensliste", tree(data)),
            TreeKind::Save => ("Spielstand", tree(data)),
            TreeKind::World(kind) => (kind.name(), tree(data)),
            TreeKind::Extra(kind) if !kind.is_editable() => (
                "Shader",
                file.to_text().map(|_| true).map_err(|e| e.to_string()),
            ),
            TreeKind::Extra(kind) => (kind.name(), tree(data)),
            TreeKind::Effect => ("Partikel", tree(data)),
            // ein original hat eine andere reihenfolge, der inhalt zählt
            TreeKind::Fcpx => ("BFCPX", same_text(data)),
        }
    } else {
        return;
    };
    if name.contains(".bphsc") {
        let new = formats::links::same_again(data).expect(name);
        assert!(new == data, "{name}: Objektliste anders");
    }
    {
        let mut table = table.lock().unwrap();
        let stats = table.entry(kind).or_default();
        match result {
            Ok(identical) => {
                stats.good += 1;
                stats.identical += usize::from(identical);
            }
            Err(e) => stats.errors.push(format!("{name}: {e}")),
        }
    }
    if kind == "SARC" {
        for file in Sarc::parse(data).unwrap().files {
            check(&format!("{name}//{}", file.name), &file.data, table);
        }
    }
}

fn sarc(data: &[u8]) -> Result<bool, String> {
    let a = Sarc::parse(data).map_err(|e| e.to_string())?;
    let out = a.write().map_err(|e| e.to_string())?;
    let b = Sarc::parse(&out).map_err(|e| e.to_string())?;
    let content = |s: &Sarc| -> BTreeMap<String, Vec<u8>> {
        s.files
            .iter()
            .map(|f| (f.name.clone(), f.data.clone()))
            .collect()
    };
    if content(&a) != content(&b) {
        return Err("Inhalt anders".into());
    }
    Ok(out == data)
}

fn byml(data: &[u8]) -> Result<bool, String> {
    let a = Byml::parse(data).map_err(|e| e.to_string())?;
    let out = a.write().map_err(|e| e.to_string())?;
    if Byml::parse(&out).map_err(|e| e.to_string())? != a {
        return Err("Inhalt anders".into());
    }
    if Tags::is_tags(&a) {
        let again = Tags::read(&a).map_err(|e| e.to_string())?.write(&a);
        if again != a {
            return Err("Tag-Tabelle anders".into());
        }
    }
    if data.len() < 4_000_000 {
        let text = a.to_text();
        let b = a.with_text(&text).map_err(|e| format!("Text: {e}"))?;
        if b != a {
            return Err("Text-Rundlauf anders".into());
        }
    }
    Ok(out == data)
}

fn msbt(data: &[u8]) -> Result<bool, String> {
    let mut file = Msbt::parse(data).map_err(|e| e.to_string())?;
    let out = file.write().map_err(|e| e.to_string())?;
    let changed = file
        .add(
            "Purah_Test",
            "Hallo {{color 1}} {{anim Think}} {{ruby 1 ab}}",
            None,
        )
        .and_then(|()| Msbt::parse(&file.write()?))
        .map_err(|e| e.to_string())?;
    if changed.messages != file.messages {
        return Err("neuer Eintrag geht verloren".into());
    }
    file.remove(file.messages.len() - 1)
        .map_err(|e| e.to_string())?;
    if file.write().map_err(|e| e.to_string())? != data {
        return Err("nach dem Entfernen nicht wie vorher".into());
    }
    if out == data {
        Ok(true)
    } else {
        Err("nicht bytegleich".into())
    }
}

fn aamp(data: &[u8]) -> Result<bool, String> {
    let a = Aamp::parse(data).map_err(|e| e.to_string())?;
    let out = a.write();
    if Aamp::parse(&out).map_err(|e| e.to_string())? != a {
        return Err("Inhalt anders".into());
    }
    if a.with_text(&a.to_text()).map_err(|e| e.to_string())? != a {
        return Err("Text-Rundlauf anders".into());
    }
    Ok(out == data)
}

fn same_text(data: &[u8]) -> Result<bool, String> {
    let (codec, text) = Codec::open(data).unwrap().map_err(|e| e.to_string())?;
    codec.check(&text).map_err(|e| e.to_string())?;
    Ok(codec.encode(&text).map_err(|e| e.to_string())? == data)
}

/// Ohne Änderung muss jedes Byte gleich sein. Danach einen Text und eine Zahl ändern:
/// alles andere im Text darf sich nicht rühren.
fn tree(data: &[u8]) -> Result<bool, String> {
    let (codec, text) = Codec::open(data).unwrap().map_err(|e| e.to_string())?;
    if codec.encode(&text).map_err(|e| e.to_string())? != data {
        return Err("nicht bytegleich".into());
    }
    if codec.name() == "BFRES" {
        return Ok(true);
    }
    if let Some(Ok(graph)) = graph::read(data) {
        nodes(data, &graph)?;
    }
    let mut tried = 0;
    for (from, to) in [
        ("\"", "Ein längerer neuer Text äöü\""),
        ("true", "false"),
        (".0", ".25"),
    ] {
        // verteilt über die datei, nicht jede stelle ist änderbar
        let lines: Vec<&str> = text.lines().collect();
        let places: Vec<usize> = (0..lines.len())
            .filter(|i| {
                // große kommazahlen können kein .25
                let value = lines[*i].rsplit(' ').next().unwrap_or_default();
                lines[*i].ends_with(from) && value != "\"\"" && (from != ".0" || value.len() < 7)
            })
            .collect();
        for i in places.iter().step_by(places.len().div_ceil(12).max(1)) {
            let mut new: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
            new[*i] = lines[*i].strip_suffix(from).unwrap().to_owned() + to;
            let new = new.join("\n") + "\n";
            let Ok(changed) = codec.encode(&new) else {
                continue;
            };
            tried += 1;
            let again = Codec::open(&changed).unwrap().map_err(|e| e.to_string())?;
            if again.1 != new {
                return Err(format!("Änderung in Zeile {} kommt anders zurück", i + 1));
            }
        }
    }
    CHANGES.fetch_add(tried, Ordering::Relaxed);
    Ok(true)
}

/// Knoten kopieren und wieder löschen, dazwischen muss alles lesbar bleiben.
fn nodes(data: &[u8], graph: &Graph) -> Result<(), String> {
    let count = graph.nodes.len();
    for node in (0..count).step_by(count.div_ceil(3).max(1)) {
        let copy = graph::apply(data, &Edit::Copy(node)).map_err(|e| format!("Kopie: {e}"))?;
        Codec::open(&copy.data)
            .unwrap()
            .map_err(|e| e.to_string())?;
        // manche dateien erlauben das löschen nicht
        if let Ok(back) = graph::apply(&copy.data, &Edit::Delete(copy.node.unwrap())) {
            let back = graph::read(&back.data)
                .unwrap()
                .map_err(|e| e.to_string())?;
            if back != *graph {
                return Err(format!("Knoten {node} hinterlässt Spuren"));
            }
        }
        if let Ok(less) = graph::apply(data, &Edit::Delete(node)) {
            Codec::open(&less.data)
                .unwrap()
                .map_err(|e| e.to_string())?;
        }
    }
    let link = graph.links.iter().find(|l| l.data.is_some());
    if let Some((link, (output, input))) = link.and_then(|l| Some((l, l.data?))) {
        let cut = graph::apply(data, &Edit::Remove(link.place)).map_err(|e| e.to_string())?;
        let ends = ((link.from, output), (link.to.unwrap(), input));
        // ein paar originale verbinden ausgänge, die es gar nicht gibt
        if let Ok(again) = graph::apply(&cut.data, &Edit::Connect(ends.0, ends.1)) {
            let again = graph::read(&again.data)
                .unwrap()
                .map_err(|e| e.to_string())?;
            if again.links.len() != graph.links.len() {
                return Err("Verbindung kommt nicht zurück".into());
            }
        }
    }
    Ok(())
}

static CHANGES: AtomicUsize = AtomicUsize::new(0);

fn restbl(data: &[u8]) -> Result<bool, String> {
    let out = Restbl::parse(data)
        .and_then(|r| r.write())
        .map_err(|e| e.to_string())?;
    if out == data {
        Ok(true)
    } else {
        Err("nicht bytegleich".into())
    }
}

fn round_trip(version: &str) {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let every: usize = std::env::var("PURAH_TEST_EVERY")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
    if !romfs.is_dir() {
        eprintln!("übersprungen: kein Dump von {version}");
        return;
    }
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    let mut files = Vec::new();
    walk(&romfs, &mut files);
    files.sort();
    let wanted = [
        ".byml.zs",
        ".pack.zs",
        ".sarc.zs",
        ".bgyml",
        ".rsizetable.zs",
        ".bphhb",
        ".ainb",
        ".bfevfl.zs",
        ".asb.zs",
        ".baev.zs",
        ".bphsh.zs",
        ".bphnm.zs",
        ".bphsc.zs",
        ".bfres.zs",
        ".blarc.zs",
        ".bfarc.zs",
        ".cai.zs",
        ".cai",
        ".bstar.zs",
    ];
    files.retain(|f| wanted.iter().any(|w| f.to_string_lossy().ends_with(w)));
    let rare = |f: &Path| {
        let f = f.to_string_lossy();
        f.contains("RSDB") || f.contains("Mals") || f.ends_with(".rsizetable.zs")
    };
    let files: Vec<_> = files
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            // physik ist riesig und braucht ewig
            let physics = f.to_string_lossy().contains(".bph");
            i % (every * if physics { 6 } else { 1 }) == 0 || rare(f)
        })
        .map(|(_, f)| f)
        .collect();
    let table = Table::default();
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = path.strip_prefix(&romfs).unwrap().display().to_string();
                    let mut data = fs::read(path).unwrap();
                    if zs::is_compressed(&data) {
                        let id = zs::dictionary_id(&data).unwrap();
                        let raw = dictionaries.decompress(&data).expect(&name);
                        if raw.len() < 2_000_000 {
                            let packed = dictionaries.compress(&raw, id).unwrap();
                            assert_eq!(zs::dictionary_id(&packed).unwrap(), id, "{name}");
                            assert!(dictionaries.decompress(&packed).unwrap() == raw, "{name}");
                        }
                        data = raw;
                    }
                    check(&name, &data, &table);
                }
            });
        }
    });
    println!(
        "{version}: {} Dateien in {:?}",
        files.len(),
        start.elapsed()
    );
    println!("  {} einzelne Änderungen", CHANGES.load(Ordering::Relaxed));
    let mut failed = 0;
    for (kind, stats) in table.into_inner().unwrap() {
        println!(
            "  {kind}: {} gut, davon {} bytegleich, {} Fehler",
            stats.good,
            stats.identical,
            stats.errors.len()
        );
        for e in stats.errors.iter().take(5) {
            println!("    {e}");
        }
        failed += stats.errors.len();
    }
    assert_eq!(failed, 0);
}

#[test]
fn round_trip_100() {
    round_trip("1.0.0");
}

#[test]
fn round_trip_110() {
    round_trip("1.1.0");
}

#[test]
fn round_trip_111() {
    round_trip("1.1.1");
}

#[test]
fn round_trip_120() {
    round_trip("1.2.0");
}

#[test]
fn round_trip_121() {
    round_trip("1.2.1");
}

/// Höhlenkästen, Gras, Gebiete, Bruchstücke, Sichtlisten und ferne Bäume
#[test]
fn world_files() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["1.0.0", "1.1.0", "1.1.1", "1.2.0", "1.2.1"] {
        let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
        if !romfs.is_dir() {
            continue;
        }
        let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
        let mut files = Vec::new();
        let folders = [
            "CaveBounding",
            "Cull",
            "Ecosystem/FieldMapArea",
            "Forest",
            "Game/DestructiblePiece",
            "GrassStats",
            "VolumeStats",
        ];
        folders
            .iter()
            .for_each(|f| walk(&romfs.join(f), &mut files));
        // gras gibts tausendfach, und die anderen versionen sind fast gleich
        let mut seen = 0;
        files.retain(|f| {
            let text = f.to_string_lossy();
            let rare = text.contains("context") || text.contains("Forest");
            seen += 1;
            let step = match () {
                () if text.contains("GrassStats") => 30,
                () if text.contains("VolumeStats") => 9,
                () => 1,
            };
            rare || seen % (step * if version == "1.1.1" { 1 } else { 9 }) == 0
        });
        let table = Table::default();
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let name = path.strip_prefix(&romfs).unwrap().display().to_string();
                        let data = dictionaries.decompress(&fs::read(path).unwrap()).unwrap();
                        // eine sichtliste ist leer bis auf eine -1
                        if data.len() > 4 {
                            assert!(TreeFile::detect(&data).is_some(), "{name} ist unbekannt");
                            check(&name, &data, &table);
                        }
                    }
                });
            }
        });
        println!("{version}: {} Dateien", files.len());
        for (kind, stats) in table.into_inner().unwrap() {
            println!("  {kind}: {} gut", stats.good);
            assert!(
                stats.errors.is_empty(),
                "{kind}: {:?}",
                &stats.errors[..stats.errors.len().min(5)]
            );
            assert_eq!(stats.good, stats.identical, "{kind}");
        }
    }
}

/// Effekt- und Tonverknüpfungen: unverändert gleich, und jeder zehnte Nutzer übersteht den Text.
#[test]
fn links_survive_as_text() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let romfs = Path::new(&root).join("Dump_1.2.1/romfs");
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    for name in [
        "ELink2/elink2.Product.110.belnk.zs",
        "SLink2/slink2.Product.110.bslnk.zs",
    ] {
        let data = dictionaries.decompress(&fs::read(romfs.join(name)).unwrap());
        let data = data.unwrap();
        let link = XLink::open(&data).unwrap();
        assert!(link.to_bytes().unwrap() == data, "{name}");
        let mut all = link.clone();
        let users: Vec<usize> = (0..link.users().len()).step_by(10).collect();
        for i in &users {
            all.set_text(*i, &link.to_text(*i).unwrap()).unwrap();
        }
        let again = XLink::open(&all.to_bytes().unwrap()).unwrap();
        for i in users {
            assert_eq!(
                again.to_text(i).unwrap(),
                link.to_text(i).unwrap(),
                "{name} {i}"
            );
        }
    }
}

#[test]
fn ground_tiles_are_written_exactly() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let romfs = Path::new(&root).join("Dump_1.2.1/romfs");
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    let mut files = Vec::new();
    walk(&romfs.join("TerrainArc"), &mut files);
    files.sort();
    let mut counts = [0; 3];
    for path in files.iter().step_by(41) {
        let data = fs::read(path).unwrap();
        if !zs::is_compressed(&data) {
            continue;
        }
        let Ok(archive) = Sarc::parse(&dictionaries.decompress(&data).unwrap()) else {
            continue;
        };
        for file in archive.files {
            let (kind, new) = if file.name.ends_with(".hght") {
                (0, Heights::read(&file.data).unwrap().write())
            } else if file.name.ends_with(".mate") {
                (1, Paint::read(&file.data).unwrap().write())
            } else if file.name.ends_with(".water.extm") {
                (2, Water::read(&file.data).unwrap().write())
            } else {
                continue;
            };
            assert!(new == file.data, "{}", file.name);
            counts[kind] += 1;
        }
    }
    assert!(counts.iter().all(|c| *c > 5), "{counts:?}");
}

/// Kaputte Dateien sollen meckern und nicht gleich alles abschießen.
#[test]
fn damaged_files_never_panic() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let romfs = Path::new(&root).join("Dump_1.2.1/romfs");
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    let mut files = Vec::new();
    walk(&romfs, &mut files);
    files.sort();
    let mut samples: BTreeMap<&str, Vec<Vec<u8>>> = BTreeMap::new();
    let wanted = [
        ".ainb",
        ".bfevfl.zs",
        ".asb.zs",
        ".baev.zs",
        ".bphsh.zs",
        ".bphnm.zs",
        ".anim.bfres.zs",
        ".byml.zs",
        ".bgyml",
        ".pack.zs",
        ".sarc.zs",
        ".rsizetable.zs",
        ".bfarc.zs",
        ".blarc.zs",
    ];
    for ending in wanted {
        let list = samples.entry(ending).or_default();
        let fitting: Vec<_> = files
            .iter()
            .filter(|f| f.to_string_lossy().ends_with(ending))
            .collect();
        for path in fitting.iter().step_by(fitting.len().div_ceil(40).max(1)) {
            let mut data = fs::read(path).unwrap();
            if zs::is_compressed(&data) {
                data = dictionaries.decompress(&data).unwrap();
            }
            let limit = if ending == ".rsizetable.zs" {
                5_000_000
            } else {
                300_000
            };
            if data.len() < limit {
                list.push(data.clone());
            }
            if let Ok(pack) = Sarc::parse(&data) {
                let inner = pack.files.iter().take(6).filter(|f| f.data.len() < 100_000);
                list.extend(inner.map(|f| f.data.to_vec()));
            }
        }
        list.truncate(60);
        assert!(!list.is_empty(), "{ending}");
    }
    let samples: Vec<Vec<u8>> = samples.into_values().flatten().collect();
    let next = AtomicUsize::new(0);
    let tried = AtomicUsize::new(0);
    let end = Instant::now() + std::time::Duration::from_secs(25);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(data) = samples.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut seed = data.len() as u64 | 1;
                    let mut random = |n: usize| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        (seed % n.max(1) as u64) as usize
                    };
                    for round in 0..40 {
                        if Instant::now() > end {
                            return;
                        }
                        let mut broken = data.clone();
                        if round % 4 == 0 {
                            broken.truncate(random(data.len()));
                        } else {
                            // die meisten adressen stehen vorne
                            let area = if round % 2 == 0 { 256 } else { data.len() };
                            for _ in 0..1 + random(4) {
                                let at = random(area.min(data.len()));
                                broken[at] = [0, 1, 0x7f, 0xff, random(256) as u8][random(5)];
                            }
                        }
                        let start = Instant::now();
                        if let Some(Ok((codec, text))) = Codec::open(&broken) {
                            let _ = codec.encode(&text);
                        }
                        if let Ok(mesh) = havok::collision(&broken) {
                            let _ = havok::with_collision(&broken, &mesh);
                        }
                        let _ = Sarc::parse(&broken).map(|s| s.write());
                        tried.fetch_add(1, Ordering::Relaxed);
                        assert!(start.elapsed().as_secs() < 10, "hängt");
                    }
                }
            });
        }
    });
    println!("{} beschädigte Fassungen probiert", tried.into_inner());
}

/// Stoff und Laufwege: Einträge verdoppeln, löschen und Texte verlängern. Nach dem Neulesen muss
/// genau das drinstehen, was vorher im Text stand.
#[test]
fn physics_lists_can_grow_and_shrink() {
    use formats::text::{Doc, Kind};

    fn spots(doc: &mut Doc, turn: &mut impl FnMut(&mut Doc)) {
        turn(doc);
        match &mut doc.kind {
            Kind::Scalar { .. } => {}
            Kind::List(items) => items.iter_mut().for_each(|d| spots(d, turn)),
            Kind::Map(items) => items.iter_mut().for_each(|d| spots(&mut d.1, turn)),
        }
    }
    // die adressen dürfen sich ändern, wenn was umgezogen ist
    fn tidy(text: &str) -> String {
        let mut doc = Doc::parse(text).unwrap();
        spots(&mut doc, &mut |d| {
            if let Kind::Scalar { text, .. } = &mut d.kind
                && text.starts_with("(see ")
            {
                "(see)".clone_into(text);
            }
            // hex-zeilen werden neu umgebrochen
            if let Kind::List(items) = &mut d.kind {
                let hex = |d: &Doc| match &d.kind {
                    Kind::Scalar { text, quoted } if *quoted && text.len() % 2 == 0 => text
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit())
                        .then(|| text.clone()),
                    _ => None,
                };
                if let Some(lines) = items.iter().map(hex).collect::<Option<Vec<_>>>() {
                    *items = vec![Doc::string(lines.concat())];
                }
            }
        });
        doc.to_text()
    }

    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let romfs = Path::new(&root).join("Dump_1.1.1/romfs");
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    let read = |path: &Path| {
        let data = fs::read(path).unwrap();
        dictionaries.decompress(&data).unwrap()
    };
    let mut samples = Vec::new();
    let list = |dir: &str| -> Vec<PathBuf> {
        let mut all = Vec::new();
        walk(&romfs.join(dir), &mut all);
        all.sort();
        all
    };
    let armor = list("Pack/Actor").into_iter();
    let armor = armor.filter(|p| p.to_string_lossy().contains("Armor_"));
    for path in armor.step_by(23) {
        let data = read(&path);
        let pack = Sarc::parse(&data).unwrap();
        let cloth = pack.files.iter().filter(|f| f.name.ends_with(".bphcl"));
        samples.extend(cloth.map(|f| f.data.to_vec()));
    }
    let cloth = samples.len();
    samples.extend(list("Phive/NavMesh").iter().step_by(11).map(|p| read(p)));
    let (mut grown, mut texts) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(data) = samples.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let same = formats::havok_edit::same_again(data).unwrap();
                    assert!(same.as_ref() == Some(data));
                    let (codec, text) = Codec::open(data).unwrap().unwrap();
                    assert!(codec.encode(&text).unwrap() == *data);
                    let mut count = 0;
                    spots(&mut Doc::parse(&text).unwrap(), &mut |_| count += 1);
                    for round in 0..24 {
                        let mut doc = Doc::parse(&text).unwrap();
                        let (mut at, mut kind) = (0, "");
                        let aim = count * (round * 7 % 24) / 24;
                        spots(&mut doc, &mut |d| {
                            at += 1;
                            if at < aim || !kind.is_empty() {
                                return;
                            }
                            match &mut d.kind {
                                Kind::List(items) if round % 3 == 0 && items.len() > 1 => {
                                    items.remove(items.len() / 2);
                                    kind = "weg";
                                }
                                Kind::List(items) if round % 3 == 1 => {
                                    let copy = items[items.len() / 2].clone();
                                    items.insert(items.len() / 2, copy);
                                    kind = "dazu";
                                }
                                Kind::Scalar { text, quoted } if round % 3 == 2 && *quoted => {
                                    text.push_str(" viel länger als vorher");
                                    kind = "text";
                                }
                                _ => {}
                            }
                        });
                        if kind.is_empty() {
                            continue;
                        }
                        let wanted = doc.to_text();
                        let new = match codec.encode(&wanted) {
                            Ok(new) => new,
                            // feste felder und hex-zeilen, da muss es meckern
                            Err(e) => {
                                let e = e.to_string();
                                let fair = ["not add", "characters", "only for", "Invalid hex"];
                                assert!(fair.iter().any(|f| e.contains(f)), "{kind} {e}");
                                continue;
                            }
                        };
                        let (codec, text) = Codec::open(&new).unwrap().unwrap();
                        let long = |t: &str| t.contains("entries)") || t.contains("bytes)");
                        let (own, wanted) = (tidy(&text), tidy(&wanted));
                        let other = own.lines().zip(wanted.lines()).find(|(a, b)| a != b);
                        assert!(own == wanted || long(&text), "{kind} {round} {other:?}");
                        assert!(codec.encode(&text).unwrap() == new);
                        let counter = if kind == "text" { &texts } else { &grown };
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let (grown, texts) = (*grown.get_mut(), *texts.get_mut());
    eprintln!(
        "{} Dateien ({cloth} Stoff), Listen {grown}, Texte {texts}",
        samples.len()
    );
    assert!(cloth > 3 && grown > cloth * 4 && texts > cloth);
}

/// Karten-Kollision: Objekte rein und raus, und der Boden lässt sich ersetzen.
#[test]
fn scenes_can_be_rebuilt() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let romfs = Path::new(&root).join("Dump_1.1.1/romfs");
    let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
    let mut files = Vec::new();
    walk(
        &romfs.join("Phive/StaticCompoundBody/MainField"),
        &mut files,
    );
    files.sort();
    let (mut objects, mut grounds) = (0, 0);
    for path in files.iter().step_by(files.len() / 8) {
        let data = dictionaries.decompress(&fs::read(path).unwrap()).unwrap();
        let (codec, text) = Codec::open(&data).unwrap().unwrap();
        assert!(codec.encode(&text).unwrap() == data);
        let old = formats::links::read(&data).unwrap();
        let first = text.find("  - {Hash: ");
        if let Some(at) = first.filter(|_| old.len() > 2) {
            let end = at + text[at..].find('\n').unwrap() + 1;
            let line = "  - {Hash: 0x1234567890abcdef, SRTHash: 77}\n";
            let changed = format!("{}{line}{}", &text[..at], &text[end..]);
            let new = codec.encode(&changed).unwrap();
            let list = formats::links::read(&new).unwrap();
            assert_eq!(list.len(), old.len());
            assert_eq!((list[0].hash, list[0].srt), (0x1234_5678_90ab_cdef, 77));
            assert_eq!(list[1..], old[1..]);
            let less = format!("{}{}", &text[..at], &text[end..]);
            let less = codec.encode(&less).unwrap();
            assert_eq!(formats::links::read(&less).unwrap(), old[1..]);
            let twice = format!("{}{}{}", &text[..end], &text[at..end], &text[end..]);
            assert!(codec.encode(&twice).is_err());
            assert_eq!(havok::meshes(&new).len(), havok::meshes(&data).len());
            objects += 1;
        }
        if let Ok(mut ground) = havok::collision(&data) {
            let count = ground.triangles.len();
            ground.triangles.truncate(count / 2 + 1);
            ground.surface.truncate(count / 2 + 1);
            let new = havok::with_collision(&data, &ground).unwrap();
            let again = havok::collision(&new).unwrap();
            assert_eq!(again.materials, ground.materials);
            assert!(again.triangles.len() <= count / 2 + 1 && again.triangles.len() > count / 3);
            assert_eq!(formats::links::read(&new).unwrap(), old);
            assert_eq!(havok::meshes(&new).len(), havok::meshes(&data).len());
            let (codec, text) = Codec::open(&new).unwrap().unwrap();
            assert!(codec.encode(&text).unwrap() == new);
            grounds += 1;
        }
    }
    eprintln!("Objekte {objects}, Böden {grounds}");
    assert!(objects > 2 && grounds > 4);
}

/// Feste Kollision ganz zerlegen und neu bauen, dabei darf nichts verloren gehen.
#[test]
fn scenes_survive_a_rebuild() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["1.0.0", "1.1.1", "1.2.1"] {
        let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
        if !romfs.is_dir() {
            continue;
        }
        let dictionaries = zs::Dictionaries::from_romfs(&romfs).unwrap();
        let mut files = Vec::new();
        walk(&romfs.join("Phive/StaticCompoundBody"), &mut files);
        // die anderen versionen sind fast gleich
        let step = if version == "1.1.1" { 1 } else { 12 };
        let files: Vec<_> = files.iter().step_by(step).collect();
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let data = dictionaries.decompress(&fs::read(path).unwrap()).unwrap();
                        let same = formats::scene::same_again(&data);
                        assert_eq!(same, Ok(vec![]), "{}", path.display());
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
        let done = done.into_inner();
        println!("{version}: {done} Kacheln");
        assert!(done > 100, "{version}");
    }
}
