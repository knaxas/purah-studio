use std::path::Path;

use formats::{
    byml::{Byml, Node},
    msbt::Msbt,
    sarc::Sarc,
    tags::{Tags, actor_path},
};
use project::{GamePath, Workspace, actor::NewActor};

fn dump(version: &str) -> Option<std::path::PathBuf> {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return None;
    };
    Some(Path::new(&root).join(format!("Dump_{version}/romfs")))
}

#[test]
fn copied_actors_are_registered_everywhere() {
    std::thread::scope(|s| {
        for version in project::easy::VERSIONS {
            s.spawn(move || copied_in(version));
        }
    });
}

fn copied_in(version: &str) {
    {
        let Some(dump) = dump(version).filter(|d| d.is_dir()) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
        for from in ["Weapon_Sword_070", "Enemy_Bokoblin_Junior", "Item_Fruit_A"] {
            let name = format!("{from}_Purah");
            let new = NewActor {
                from: from.into(),
                name: name.clone(),
                title: "Purahs Ding".into(),
                caption: String::new(),
            };
            let report = ws.create_actor(&new).unwrap();
            println!("{version} {name}: {report:#?}");
            assert!(ws.create_actor(&new).is_err(), "doppelt angelegt");

            let old = Sarc::parse(&ws.read(&project::actor::pack(from)).unwrap()).unwrap();
            let pack = Sarc::parse(&ws.read(&project::actor::pack(&name)).unwrap()).unwrap();
            assert!(pack.files.len() >= old.files.len());
            // was vorher im archiv lag, muss danach auch noch gefunden werden
            for file in pack.files.iter().filter(|f| f.name.ends_with(".bgyml")) {
                let text = Byml::parse(&file.data).unwrap().to_text();
                for part in text.split(['"', ' ', '\n']) {
                    let part = part.strip_prefix('?').or(part.strip_prefix("Work/"));
                    let Some(part) = part else { continue };
                    let part = part.replace(".gyml", ".bgyml");
                    if old.get(&part).is_some() && part != file.name {
                        assert!(pack.get(&part).is_some(), "{}: {part} fehlt", file.name);
                    }
                }
            }
            let main = format!("Actor/{name}.engine__actor__ActorParam.bgyml");
            assert!(pack.get(&main).is_some());

            let info = ws.read_byml(&ws.table("ActorInfo").unwrap()).unwrap();
            assert!(info.to_text().contains(&format!("ActorName: {name}\n")));
            let tags = ws.read_byml(&ws.table("Tag").unwrap()).unwrap();
            let tags = Tags::read(&tags).unwrap();
            assert_eq!(
                tags.entries.get(&actor_path(&name)),
                tags.entries.get(&actor_path(from))
            );
        }
        let find = |ws: &Workspace| {
            let mut files = ws.list("GameData").unwrap().into_iter().map(|e| e.path);
            ws.read_byml(&files.find(|p| p.0.ends_with(".byml.zs")).unwrap())
                .unwrap()
        };
        let clean = Workspace::open(&dump, None).unwrap();
        let sizes = |byml: &Byml| {
            let meta = byml.root.get("MetaData").unwrap();
            match meta.get("SaveDataSize").unwrap() {
                Node::Array(items) => match items[0] {
                    Node::S32(v) => v,
                    _ => panic!("andere Zahl"),
                },
                _ => panic!("keine Liste"),
            }
        };
        let (old, new) = (find(&clean), find(&ws));
        let flag = |byml: &Byml, name: &str| {
            let Some(Node::Array(items)) = byml.root.get("Data").unwrap().get("Bool") else {
                panic!("keine Merker");
            };
            let hash = Some(Node::U32(formats::gamedata::hash(name)));
            items.iter().any(|n| n.get("Hash").cloned() == hash)
        };
        assert!(!flag(&old, "IsGet.Item_Fruit_A_Purah"));
        assert!(flag(&new, "IsGet.Item_Fruit_A_Purah"));
        println!("Spielstand {} -> {}", sizes(&old), sizes(&new));
        assert!(sizes(&new) > sizes(&old) && sizes(&new) % 8 == sizes(&old) % 8);
        let texts = GamePath("Mals/EUde.Product.100.sarc.zs//ActorMsg/PouchContent.msbt".into());
        if let Ok(data) = ws.read(&texts) {
            let msbt = Msbt::parse(&data).unwrap();
            let own = |m: &&formats::msbt::Message| m.label == "Weapon_Sword_070_Purah_Name";
            assert_eq!(msbt.messages.iter().find(own).unwrap().text, "Purahs Ding");
        }
    }
}

#[test]
fn single_files_in_archives_can_be_reset() {
    let Some(dump) = dump("1.0.0") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    let pack = "Pack/Actor/Item_Fruit_A.pack.zs";
    let files = ws.list_archive(&GamePath(pack.into())).unwrap();
    ws.write(&files[0], b"eins".to_vec()).unwrap();
    ws.write(&files[1], b"zwei".to_vec()).unwrap();
    ws.reset(&files[0]).unwrap();
    assert_eq!(ws.read(&files[0]), ws.read_original(&files[0]));
    assert_eq!(ws.read(&files[1]).unwrap(), b"zwei");
    ws.reset(&files[1]).unwrap();
    assert!(
        !dir.path().join(pack).exists(),
        "unveränderte Kopie bleibt liegen"
    );
    assert!(ws.reset(&files[1]).is_err());

    let copy = GamePath("Pack/Actor/Purah_Apfel.pack.zs".into());
    ws.copy(&GamePath(pack.into()), &copy).unwrap();
    assert!(ws.reset(&copy).is_err());
    assert!(ws.delete_own(&GamePath(pack.into())).is_err());
    ws.delete_own(&copy).unwrap();
    assert!(ws.read(&copy).is_err());
}
