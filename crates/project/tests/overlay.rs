use std::{fs, path::Path};

use formats::{byml::Byml, msbt::Msbt, restbl::Restbl};
use project::{GamePath, ModKind, Workspace, create_mod};

#[test]
fn romfs_mod_is_created_and_names_are_checked() {
    let dir = tempfile::Builder::new()
        .prefix("Möds mit Leer")
        .tempdir()
        .unwrap();
    let m = create_mod(dir.path(), "Mein Mod", ModKind::Romfs, None).unwrap();
    assert_eq!((m.name.as_str(), m.kind), ("Mein Mod", ModKind::Romfs));
    assert!(create_mod(dir.path(), "Mein Mod", ModKind::Romfs, None).is_err());
    for bad in ["", "../x", "a\"b", " x"] {
        assert!(create_mod(dir.path(), bad, ModKind::Romfs, None).is_err());
    }
}

/// Wert in einem Actor-Pack und einen deutschen Text ändern
#[test]
fn edit_real_pack_and_text() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["100", "121"] {
        let dotted = version
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join(".");
        let dump = Path::new(&root).join(format!("Dump_{dotted}/romfs"));
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
        let outer = "Pack/Actor/Enemy_Bokoblin_Junior.pack.zs";
        let before = fs::metadata(dump.join(outer)).unwrap().modified().unwrap();

        let pack = GamePath(outer.into());
        let mut life = ws.list_archive(&pack).unwrap().into_iter();
        let life = life
            .find(|p| p.0.contains("//Life/LifeParameters/"))
            .unwrap();
        let byml = Byml::parse(&ws.read(&life).unwrap()).unwrap();
        let text = byml.to_text();
        println!("{text}");
        let line = text.lines().find(|l| l.contains("MaxLife")).unwrap();
        let long = "x".repeat(3000);
        let changed = text.replace(
            line,
            &format!(
                "{}: 777\nPurahTest: {long}",
                line.split(':').next().unwrap()
            ),
        );
        let new = byml.with_text(&changed).unwrap().write().unwrap();
        ws.write(&life, new.clone()).unwrap();
        assert_eq!(ws.read(&life).unwrap(), new);
        assert_ne!(ws.read_original(&life).unwrap(), new);
        assert!(ws.is_modified(&life));

        let mals = GamePath(format!(
            "Mals/EUde.Product.{version}.sarc.zs//LayoutMsg/Title_00.msbt"
        ));
        let mut msbt = Msbt::parse(&ws.read(&mals).unwrap()).unwrap();
        msbt.messages[0].text = "Grüße \\{ {{0.3 0100}}".into();
        ws.write(&mals, msbt.write().unwrap()).unwrap();
        let again = Msbt::parse(&ws.read(&mals).unwrap()).unwrap();
        assert_eq!(again.messages[0].text, "Grüße \\{ {{color 1}}");
        assert_eq!(again.messages[1..], msbt.messages[1..]);

        let sizes = ws.update_sizes().unwrap();
        println!("{version}: {sizes:#?}");
        assert!(sizes.iter().any(|s| s.contains("LifeParameters")));
        assert!(
            ws.update_sizes().unwrap().is_empty(),
            "zweites Bauen ändert nichts mehr"
        );
        let table = format!("System/Resource/ResourceSizeTable.Product.{version}.rsizetable.zs");
        let table = GamePath(table);
        let key = life.0.split("//").nth(1).unwrap();
        let get = |d: Vec<u8>| Restbl::parse(&d).unwrap().get(key).unwrap();
        assert!(get(ws.read(&table).unwrap()) > get(ws.read_original(&table).unwrap()));
        assert_eq!(
            before,
            fs::metadata(dump.join(outer)).unwrap().modified().unwrap()
        );

        ws.reset(&life).unwrap();
        assert!(!ws.is_modified(&life));
        assert!(ws.write(&GamePath("../böse.txt".into()), vec![]).is_err());
    }
}

#[test]
fn bigger_models_get_a_bigger_size_entry() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let dump = Path::new(&root).join("Dump_1.0.0/romfs");
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    let path = GamePath("Model/Animal_Bass.Bass.bfres.mc".into());
    let model = formats::mcpk::Package::parse(&ws.read(&path).unwrap()).unwrap();
    assert!(model.body.starts_with(b"FRES"));
    let big = formats::mcpk::pack(&model.body, &[], &[2; 950_000]).unwrap();
    ws.write(&path, big).unwrap();
    let sizes = ws.update_sizes().unwrap();
    assert_eq!(sizes.len(), 1);
    assert!(
        sizes[0].starts_with("Model/Animal_Bass.Bass.bfres: "),
        "{sizes:?}"
    );
}
