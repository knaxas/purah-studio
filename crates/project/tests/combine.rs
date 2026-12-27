use std::path::{Path, PathBuf};

use formats::{byml::Byml, msbt::Msbt, sarc::Sarc, tags::Tags};
use project::{GamePath, Workspace, actor::NewActor, check::Change};

fn dump(version: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return None;
    };
    Some(Path::new(&root).join(format!("Dump_{version}/romfs")))
}

const LIFE: &str = "Pack/Actor/Enemy_Bokoblin_Junior.pack.zs//Life/LifeParameters/";

fn text(ws: &Workspace, path: &GamePath) -> String {
    Byml::parse(&ws.read(path).unwrap()).unwrap().to_text()
}

#[test]
fn two_mods_become_one() {
    let (Some(old), Some(new)) = (dump("1.0.0"), dump("1.2.1")) else {
        return;
    };
    let (a, b, c) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let open = |dump: &Path, own: &Path| Workspace::open(dump, Some(own.to_owned())).unwrap();
    let mine = open(&old, a.path());
    let other = open(&old, &b.path().join("0100F2C0115B6000/romfs"));
    let base = Workspace::open(&old, None).unwrap();

    let life = Change::Set("777".into());
    assert!(
        !mine
            .change_all(LIFE, "MaxLife", &life, true)
            .unwrap()
            .is_empty()
    );
    let speed = Change::Multiply(2.0);
    let preview = other
        .change_all(
            "PouchActorInfo.Product",
            "EquipmentPerformance",
            &speed,
            false,
        )
        .unwrap();
    assert!(preview.len() > 100 && !b.path().join("0100F2C0115B6000").exists());
    let actor = |name: &str| NewActor {
        from: "Item_Fruit_A".into(),
        name: name.into(),
        title: name.into(),
        caption: String::new(),
    };
    mine.create_actor(&actor("Purah_Eins")).unwrap();
    other.create_actor(&actor("Purah_Zwei")).unwrap();
    // unverändert mitkopiert, das macht fast jeder fertige mod
    let extra = "Pack/Actor/Item_Fruit_B.pack.zs";
    let target = other.overlay.as_ref().unwrap().join(extra);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(old.join(extra), &target).unwrap();

    let romfs = project::combine::find_romfs(b.path()).unwrap();
    let report = mine.take_over(&romfs, &base).unwrap();
    println!("{}", report.text());
    assert!(report.conflicts.is_empty() && report.errors.is_empty());
    assert_eq!(report.unneeded, [extra]);
    assert_eq!(mine.check().unwrap(), Vec::<String>::new());

    // und das ganze nochmal auf die neuere spielversion
    let ported = open(&new, c.path());
    let port = ported.take_over(a.path(), &base).unwrap();
    println!("{}", port.text());
    assert!(port.errors.is_empty());
    for (ws, version) in [(&mine, "100"), (&ported, "121")] {
        for name in ["Purah_Eins", "Purah_Zwei"] {
            let info = text(ws, &ws.table("ActorInfo").unwrap());
            assert!(
                info.contains(&format!("__RowId: {name}\n")),
                "{version} {name}"
            );
            let tags = Tags::read(&ws.read_byml(&ws.table("Tag").unwrap()).unwrap()).unwrap();
            assert!(tags.entries.keys().any(|k| k[1] == name));
            let mals = format!("Mals/EUde.Product.{version}.sarc.zs//ActorMsg/PouchContent.msbt");
            let msbt = Msbt::parse(&ws.read(&GamePath(mals)).unwrap()).unwrap();
            let label = format!("{name}_Name");
            assert!(
                msbt.messages
                    .iter()
                    .any(|m| m.label == label && m.text == name)
            );
        }
        let pack = GamePath(LIFE.split("//").next().unwrap().into());
        let pack = Sarc::parse(&ws.read(&pack).unwrap()).unwrap();
        let mut life = pack
            .files
            .iter()
            .filter(|f| f.name.starts_with("Life/LifeP"));
        assert!(life.any(|f| Byml::parse(&f.data).unwrap().to_text().contains("777")));
        let clean = Workspace::open(&ws.dump, None).unwrap();
        let count = |ws: &Workspace| match ws.read_byml(&ws.table("ActorInfo").unwrap()) {
            Ok(Byml {
                root: formats::byml::Node::Array(rows),
                ..
            }) => rows.len(),
            _ => 0,
        };
        assert_eq!(count(ws), count(&clean) + 2, "{version}: Actors verloren");
    }
}

#[test]
fn mistakes_are_found() {
    let Some(old) = dump("1.0.0") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&old, Some(dir.path().to_owned())).unwrap();
    let fruit = "Pack/Actor/Item_Fruit_A.pack.zs";
    let life = "Life/LifeParameters/Item_Fruit_A.game__life__LifeParameters.bgyml";
    ws.remove(&GamePath(format!("{fruit}//{life}"))).unwrap();
    ws.copy(
        &GamePath("Pack/Actor/Item_Fruit_B.pack.zs".into()),
        &GamePath("Pack/Actor/Unbekannt.pack.zs".into()),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("Pack/Actor/Item_Fruit_C.pack.zs"),
        b"Quatsch",
    )
    .unwrap();
    let found = ws.check().unwrap();
    println!("{found:#?}");
    for part in [
        "LifeParameters/Item_Fruit_A",
        "Unbekannt: the actor",
        "different kind",
    ] {
        assert!(found.iter().any(|f| f.contains(part)), "{part} fehlt");
    }
    assert!("*abc".parse::<Change>().is_err() && "/0".parse::<Change>().is_err());
}
