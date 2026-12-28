use std::path::{Path, PathBuf};

use formats::byml::Node;
use model::{Model, figure::Fit};
use project::{
    GamePath, Workspace,
    actor::NewActor,
    create::{Effect, Facts, Field, Kind, Special, Spot, Wish, shown_names},
    shell::{Move, Shell},
};

fn dump(version: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return None;
    };
    let dump = Path::new(&root).join(format!("Dump_{version}/romfs"));
    dump.is_dir().then_some(dump)
}

fn wish(from: &str, name: &str) -> Wish {
    Wish {
        actor: NewActor {
            from: from.into(),
            name: name.into(),
            title: "Purahs Ding".into(),
            caption: String::new(),
        },
        ..Default::default()
    }
}

fn row(ws: &Workspace, table: &str, name: &str) -> Node {
    let byml = ws.read_byml(&ws.table(table).unwrap()).unwrap();
    let Node::Array(rows) = byml.root else {
        panic!("keine Tabelle")
    };
    let is_it = |r: &Node| r.get("__RowId").and_then(Node::text) == Some(name);
    rows.into_iter().find(is_it).unwrap()
}

#[test]
fn every_kind_can_be_created() {
    std::thread::scope(|s| {
        for (i, version) in project::easy::VERSIONS.into_iter().enumerate() {
            s.spawn(move || created_in(version, i));
        }
    });
}

/// Alles in jeder Version dauert zu lange, also bekommt jede Version einen Teil.
fn created_in(version: &str, turn: usize) {
    let Some(dump) = dump(version) else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    let kinds = [
        "Weapon_Sword_070",
        "Weapon_Lsword_001",
        "Weapon_Spear_001",
        "Weapon_Bow_001",
        "Weapon_Shield_001",
        "Armor_001_Head",
        "TBox_Field_Iron",
        "Enemy_Bokoblin_Junior",
        "Item_Fruit_A",
        "Animal_Bear_A",
    ];
    let mine = kinds.iter().enumerate().filter(|(k, _)| k % 4 == turn % 4);
    let mut placed = 0;
    for (_, &from) in mine {
        let Facts {
            kind,
            values,
            special,
            has_model,
            ..
        } = ws.facts(from).unwrap();
        println!("{version} {from}: {kind:?} {values:?} {special:?} {has_model}");
        assert!(has_model, "{from}");
        let name = format!("{from}_Purah");
        let mut wish = wish(from, &name);
        wish.values = values.iter().map(|(f, v)| (*f, v + 7)).collect();
        wish.plain = true;
        wish.look = Some(from.into());
        wish.spot = Some(Spot {
            x: -254.0,
            z: -67.0,
            height: None,
        });
        if kind == Kind::Chest {
            wish.content = "Weapon_Sword_070".into();
        }
        let report = ws.create(&wish).unwrap_or_else(|e| panic!("{from}: {e}"));
        println!("{}", report.join("\n"));
        placed += 1;

        let new = ws.facts(&name).unwrap();
        for (field, value) in &wish.values {
            // beim master-schwert hängt der preis an einer liste, die weg muss
            if let Some((_, now)) = new.values.iter().find(|v| v.0 == *field) {
                assert_eq!(now, value, "{from} {field:?}");
            }
        }
        assert_eq!(new.special, Vec::<Special>::new());
        assert!(new.has_model);
        assert!(report.iter().any(|r| r.contains("own texture")), "{from}");
        let info = row(&ws, "ActorInfo", &name);
        assert_eq!(
            info.get("ModelProjectName").and_then(Node::text),
            Some(name.as_str())
        );
        // farbvarianten und gefärbtes wechseln nur noch zwischen eigenen texturen
        let moving = GamePath(format!("Model/{name}.anim.bfres.zs"));
        if let Ok(data) = ws.read(&moving) {
            let file = |n: &str| GamePath(format!("TexToGo/{n}.txtg"));
            let names = model::animation::names(&data);
            let old = names.iter().filter(|n| ws.read(&file(&n.1)).is_ok());
            // bei rüstung bleiben die beiden anderen teile, wie sie sind
            let limit = if kind == Kind::Armor { 32 } else { 0 };
            assert_eq!(old.count(), limit, "{from}");
            let own = format!("{name}_");
            let mut own = data.windows(own.len()).filter(|w| *w == own.as_bytes());
            assert_eq!(
                own.nth(3).is_some(),
                limit > 0 || kind == Kind::Enemy,
                "{from}"
            );
        }
        // das original bleibt, wie es war
        let old = Workspace::open(&dump, None).unwrap();
        let pack = project::actor::pack(from);
        assert_eq!(ws.read(&pack), old.read(&pack));
        // im spiel liegt in jedem archiv alles auf 8 bytes
        let new = ws.read(&project::actor::pack(&name)).unwrap();
        let new = formats::sarc::Sarc::parse(&new).unwrap();
        assert!(new.files.iter().all(|f| f.align >= 8), "{from}");
        assert_eq!(row(&ws, "ActorInfo", from), row(&old, "ActorInfo", from));
    }
    let map = ws
        .read_byml(&GamePath("Banc/MainField/E-4_Dynamic.bcett.byml.zs".into()))
        .unwrap()
        .to_text();
    assert_eq!(map.matches("_Purah").count(), placed);
    let own = project::create::own_actors(&ws).unwrap();
    assert_eq!(own.len(), placed);
    assert!(own.iter().all(|o| o.places == [[-254, 67]]));
    let chest =
        map.contains("Drop__DropActor: Weapon_Sword_070}\n    Gyaml: TBox_Field_Iron_Purah");
    assert_eq!(chest, turn % 4 == 2, "{map}");
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());
}

/// Am Südeingang war im Spiel keiner zu sehen, auf der Wiese davor standen alle drei.
#[test]
fn enemies_vanish_near_villages() {
    let Some(dump) = dump("1.1.1") else { return };
    let ws = Workspace::open(&dump, None).unwrap();
    for (x, z, gone) in [
        (-254.0, -67.0, true),
        (-250.0, -58.0, true),
        (-171.1, 85.6, false),
        (-178.1, 91.4, false),
        (-185.0, 97.1, false),
        (-619.7, -240.3, false),
    ] {
        let found = project::create::enemies_vanish(&ws, x, z).unwrap();
        assert_eq!(found, gone, "{x} {z}");
    }
}

/// Yiga löschen sich selbst, wenn sie beim Laden niemanden sehen. Das muss man vorher wissen.
#[test]
fn yiga_come_with_a_warning() {
    let Some(dump) = dump("1.1.1") else { return };
    for (from, warned) in [
        ("Enemy_Assassin_Junior", true),
        ("Enemy_Bokoblin_Junior", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
        let mut wish = wish(from, "Enemy_Purah");
        wish.spot = Some(Spot {
            x: -173.0,
            z: 97.5,
            height: None,
        });
        let report = ws.create(&wish).unwrap();
        let found = report.iter().any(|r| r.contains("vanishes right away"));
        assert_eq!(found, warned, "{from}: {report:?}");
    }
}

/// Mit einem größeren Modell muss auch der Speicher mitwachsen.
#[test]
fn a_bigger_look_gets_more_memory() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    let mut wish = wish("Enemy_Keese", "Enemy_Purah");
    wish.look = Some("Enemy_Octarock".into());
    ws.create(&wish).unwrap();
    let get = |name: &str, key: &str| row(&ws, "ActorInfo", name).get(key).cloned().unwrap();
    for (key, like) in [
        ("PreActorRenderInfoHeapSize", "Enemy_Octarock"),
        ("InstanceHeapSize", "Enemy_Octarock"),
    ] {
        assert_eq!(get("Enemy_Purah", key), get(like, key), "{key}");
    }
}

/// Was die Werte im Archiv sagen, muss auch in den Tabellen stehen.
#[test]
fn values_match_the_tables() {
    let Some(dump) = dump("1.1.1") else { return };
    let ws = Workspace::open(&dump, None).unwrap();
    for (field, table, key, actors) in [
        (
            Field::Power,
            "PouchActorInfo",
            "EquipmentPerformance",
            &[
                "Weapon_Sword_001",
                "Weapon_Bow_003",
                "Weapon_Shield_003",
                "Armor_005_Upper",
            ][..],
        ),
        (
            Field::Life,
            "GameActorInfo",
            "MaxLife",
            &[
                "Weapon_Sword_001",
                "Weapon_Bow_003",
                "Enemy_Lizalfos_Junior",
            ][..],
        ),
        (
            Field::Selling,
            "PouchActorInfo",
            "SellingPrice",
            &["Item_Fruit_B", "Armor_005_Upper"][..],
        ),
        (
            Field::Heal,
            "PouchActorInfo",
            "HitPointRecover",
            &["Item_Fruit_A", "Item_Fruit_B"][..],
        ),
    ] {
        for actor in actors {
            let facts = ws.facts(actor).unwrap();
            let value = facts.values.iter().find(|v| v.0 == field).unwrap().1;
            let table = row(&ws, table, actor).get(key).cloned();
            assert_eq!(table, Some(Node::S32(value)), "{actor} {field:?}");
        }
    }
    let names = shown_names(&ws);
    assert_eq!(names["Weapon_Sword_070"], "Master Sword");
    println!(
        "{} Namen, {:?}",
        names.len(),
        names.get("Enemy_Bokoblin_Junior")
    );
}

/// Mitten drin geht was schief, dann darf nichts Halbes liegen bleiben.
#[test]
fn a_failed_wish_leaves_nothing_behind() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    ws.create(&wish("Item_Fruit_A", "Purah_Apfel")).unwrap();
    let state = |ws: &Workspace| {
        let files = project::index(dir.path()).unwrap();
        let read = |f: &String| ws.read(&GamePath(f.clone())).unwrap();
        files
            .iter()
            .map(|f| (f.clone(), read(f)))
            .collect::<Vec<_>>()
    };
    let before = state(&ws);
    let mut bad = wish("Weapon_Sword_001", "Purah_Schwert");
    bad.look = Some("Armor_001_Head".into());
    assert!(ws.create(&bad).unwrap_err().contains("too different"));
    assert!(state(&ws) == before);
    bad.look = None;
    bad.spot = Some(Spot {
        x: 90_000.0,
        ..Default::default()
    });
    assert!(ws.create(&bad).unwrap_err().contains("not on the map"));
    assert!(state(&ws) == before);
    bad.spot = None;
    bad.content = "Item_Fruit_A".into();
    assert!(ws.create(&bad).unwrap_err().contains("chest"));
    assert!(state(&ws) == before);
}

const BOX: &str = "mtllib box.mtl\nv -1 0 -1\nv 1 0 -1\nv 1 0 1\nv -1 0 1\nv -1 6 -1\nv 1 6 -1\n\
v 1 6 1\nv -1 6 1\nvt 0 0\nvt 3 0\nvt 3 1\nvt 0 1\nusemtl rot\nf 1/1 2/2 3/3 4/4\nf 5/1 8/2 7/3 6/4\n\
usemtl blau\nf 1/1 5/2 6/3 2/4\nf 2/1 6/2 7/3 3/4\nf 3/1 7/2 8/3 4/4\nf 4/1 8/2 5/3 1/4\n";

fn dressed(ws: &Workspace, name: &str, model: &str) -> Model {
    let file = GamePath(format!("Model/{name}.{model}.bfres.mc"));
    let mut all = Model::open(&ws.read(&file).unwrap()).unwrap();
    let model = all.remove(0);
    // das sucht das spiel, sonst sieht man wieder die alte farbe
    let main = model.shapes.iter().max_by_key(|s| s.vertices).unwrap();
    let textures = &model.materials[main.material].textures;
    assert_eq!(textures[0], ("_a0".into(), format!("{name}_a0")));
    for (_, texture) in textures {
        assert!(
            ws.read(&GamePath(format!("TexToGo/{texture}.txtg")))
                .is_ok()
        );
    }
    for shape in model.shapes.iter().filter(|s| s.name != main.name) {
        assert_eq!(shape.vertices, 3, "{}", shape.name);
    }
    model
}

/// Eine Datei aus dem Netz ohne Knochen: gleich groß, gleiche Stelle, eigene Farben
#[test]
fn a_foreign_model_can_be_worn() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().join("romfs"))).unwrap();
    let file = dir.path().join("Kiste.OBJ");
    std::fs::write(&file, BOX).unwrap();
    let colors = "newmtl rot\nKd 1 0 0\nnewmtl blau\nKd 0 0 1\n";
    std::fs::write(dir.path().join("box.mtl"), colors).unwrap();
    let shell = |file: &Path| Shell {
        file: file.to_owned(),
        ..Default::default()
    };
    let preview = ws.shell_preview("Enemy_Bokoblin_Junior", &shell(&file));
    let preview = preview.unwrap();
    assert!(!preview.rigged);
    for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
        assert!(preview.picture.rgba.as_chunks::<4>().0.contains(&color));
    }

    let mut wish = wish("Enemy_Bokoblin_Junior", "Enemy_Kiste");
    wish.shell = Some(shell(&file));
    ws.create(&wish).unwrap();
    let old = GamePath("Model/Enemy_Bokoblin.Bokoblin_Red.bfres.mc".into());
    let old = Model::open(&ws.read(&old).unwrap()).unwrap().remove(0);
    let height = |model: &Model| {
        let all = model.shapes.iter();
        let all = all.flat_map(|s| model.placed(s, "_p0", true).unwrap());
        all.fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])))
    };
    let new = dressed(&ws, "Enemy_Kiste", "Bokoblin_Red");
    let (a, b) = (height(&old), height(&new));
    assert!(
        (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02,
        "{a:?} {b:?}"
    );
    let bones = |m: &Model| m.bones.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bones(&old), bones(&new));
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());

    let bad = dir.path().join("Skin.max");
    std::fs::write(&bad, "nix").unwrap();
    let error = ws.shell_preview("Enemy_Bokoblin_Junior", &shell(&bad));
    assert!(error.err().unwrap().contains(".fbx"));
}

/// Das Horn hängt nicht am Modell, sondern an einem Baustein vom Gegner. Im Spiel geprüft.
#[test]
fn horns_can_be_removed() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    for from in ["Enemy_Bokoblin_Middle", "Enemy_Moriblin_Junior"] {
        assert!(ws.facts(from).unwrap().horns, "{from}");
        let name = format!("{from}_Purah");
        let mut wish = wish(from, &name);
        wish.no_horns = true;
        ws.create(&wish).unwrap();
        assert!(!ws.facts(&name).unwrap().horns, "{from}");
    }
    assert!(!ws.facts("Enemy_Assassin_Junior").unwrap().horns);
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());
}

/// Ganondorf hat ganz andere Knochen. Früher tauchte so ein Bokoblin im Spiel gar nicht auf.
#[test]
fn another_skeleton_is_fitted() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().to_owned())).unwrap();
    let mut wish = wish("Enemy_Bokoblin_Junior", "Enemy_Fake_Ganon");
    wish.look = Some("Enemy_Ganondorf".into());
    ws.create(&wish).unwrap();
    let model = dressed(&ws, "Enemy_Fake_Ganon", "Bokoblin_Red");
    assert!(model.bones.iter().any(|b| b.name == "Material_Pod"));
    let main = model.shapes.iter().max_by_key(|s| s.vertices).unwrap();
    let points = model.placed(main, "_p0", true).unwrap();
    let weights = model.weights(main).unwrap();
    for name in ["Wrist_L", "Wrist_R", "Head", "Ankle_L", "Ankle_R"] {
        let bone = model.bones.iter().position(|b| b.name == name).unwrap();
        let at = model.bones[bone].world;
        let own = std::iter::zip(&points, &weights);
        let own = own.filter(|(_, w)| w.iter().any(|w| w.0 == bone && w.1 > 0.9));
        let far = own.map(|(p, _)| (0..3).map(|k| (p[k] - at[k][3]).powi(2)).sum::<f32>());
        let far: Vec<f32> = far.map(f32::sqrt).collect();
        assert!(far.len() > 20, "{name}");
        let near = far.iter().copied().fold(f32::MAX, f32::min);
        assert!(near < 0.25, "{name} {near}");
    }
    let info = row(&ws, "ActorInfo", "Enemy_Fake_Ganon");
    assert!(info.get("ModelVariationFmabName").is_none());
    let model = info.get("ModelProjectName").and_then(Node::text);
    assert_eq!(model, Some("Enemy_Fake_Ganon"));
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());
}

/// Klötzchenfigur mit drei Knochen Haar auf dem Kopf, das in „Swing“ hin und her schwingt
fn long_hair(dir: &Path) -> PathBuf {
    let bones: [(&str, i32, [f32; 3], [f32; 6]); 19] = [
        ("Hips", -1, [0.0, 0.95, 0.0], [0.0; 6]),
        (
            "Spine",
            0,
            [0.0, 1.1, 0.0],
            [-0.18, 0.88, -0.1, 0.18, 1.5, 0.1],
        ),
        (
            "Neck",
            1,
            [0.0, 1.5, 0.0],
            [-0.05, 1.48, -0.05, 0.05, 1.58, 0.05],
        ),
        (
            "Head",
            2,
            [0.0, 1.55, 0.0],
            [-0.1, 1.56, -0.1, 0.1, 1.8, 0.12],
        ),
        (
            "LeftArm",
            1,
            [0.2, 1.4, 0.0],
            [0.17, 1.35, -0.05, 0.46, 1.45, 0.05],
        ),
        (
            "LeftForeArm",
            4,
            [0.45, 1.4, 0.0],
            [0.44, 1.36, -0.04, 0.71, 1.44, 0.04],
        ),
        (
            "LeftHand",
            5,
            [0.7, 1.4, 0.0],
            [0.69, 1.37, -0.05, 0.85, 1.43, 0.05],
        ),
        (
            "RightArm",
            1,
            [-0.2, 1.4, 0.0],
            [-0.46, 1.35, -0.05, -0.17, 1.45, 0.05],
        ),
        (
            "RightForeArm",
            7,
            [-0.45, 1.4, 0.0],
            [-0.71, 1.36, -0.04, -0.44, 1.44, 0.04],
        ),
        (
            "RightHand",
            8,
            [-0.7, 1.4, 0.0],
            [-0.85, 1.37, -0.05, -0.69, 1.43, 0.05],
        ),
        (
            "LeftUpLeg",
            0,
            [0.1, 0.9, 0.0],
            [0.03, 0.48, -0.08, 0.17, 0.92, 0.08],
        ),
        (
            "LeftLeg",
            10,
            [0.1, 0.5, 0.0],
            [0.04, 0.08, -0.06, 0.16, 0.52, 0.06],
        ),
        (
            "LeftFoot",
            11,
            [0.1, 0.1, 0.0],
            [0.04, 0.0, -0.07, 0.16, 0.1, 0.2],
        ),
        (
            "RightUpLeg",
            0,
            [-0.1, 0.9, 0.0],
            [-0.17, 0.48, -0.08, -0.03, 0.92, 0.08],
        ),
        (
            "RightLeg",
            13,
            [-0.1, 0.5, 0.0],
            [-0.16, 0.08, -0.06, -0.04, 0.52, 0.06],
        ),
        (
            "RightFoot",
            14,
            [-0.1, 0.1, 0.0],
            [-0.16, 0.0, -0.07, -0.04, 0.1, 0.2],
        ),
        (
            "Hair 1",
            3,
            [0.0, 1.8, 0.0],
            [-0.06, 1.79, -0.06, 0.06, 2.1, 0.06],
        ),
        (
            "Hair 2",
            16,
            [0.0, 2.1, 0.0],
            [-0.06, 2.1, -0.06, 0.06, 2.4, 0.06],
        ),
        (
            "Hair 3",
            17,
            [0.0, 2.4, 0.0],
            [-0.06, 2.4, -0.06, 0.06, 2.7, 0.06],
        ),
    ];
    let mut parts: [Vec<f32>; 6] = Default::default();
    let [points, weights, joints, corners, inverse, turns] = &mut parts;
    for (i, (_, _, at, b)) in bones.iter().enumerate() {
        inverse.extend([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        inverse.extend([-at[0], -at[1], -at[2], 1.0]);
        if *b == [0.0; 6] {
            continue;
        }
        let first = points.len() as f32 / 3.0;
        for k in 0..8 {
            points.extend((0..3).map(|a| b[a + if k >> a & 1 == 0 { 0 } else { 3 }]));
            weights.extend([1.0, 0.0, 0.0, 0.0]);
            joints.extend([i as f32, 0.0, 0.0, 0.0]);
        }
        for [a, b, c, d] in [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ] {
            corners.extend([a, b, c, a, c, d].map(|v| v as f32 + first));
        }
    }
    let count = points.len() / 3;
    let times = [0.0f32, 0.5, 1.0, 1.5, 2.0];
    for way in [0.0f32, 1.0, 0.0, -1.0, 0.0] {
        let half = way * 0.35;
        turns.extend([0.0, 0.0, half.sin(), half.cos()]);
    }
    let bytes = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let words =
        |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|v| (*v as u16).to_le_bytes()).collect() };
    let (mut data, mut views, mut all) = (Vec::new(), Vec::new(), Vec::new());
    for (raw, count, kind, number) in [
        (bytes(points), count, "VEC3", 5126),
        (bytes(weights), count, "VEC4", 5126),
        (words(joints), count, "VEC4", 5123),
        (words(corners), corners.len(), "SCALAR", 5123),
        (bytes(inverse), bones.len(), "MAT4", 5126),
        (bytes(&times), times.len(), "SCALAR", 5126),
        (bytes(turns), times.len(), "VEC4", 5126),
    ] {
        let (at, len) = (data.len(), raw.len());
        all.push(format!(
            r#"{{"bufferView":{},"componentType":{number},"count":{count},"type":"{kind}"}}"#,
            views.len()
        ));
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{at},"byteLength":{len}}}"#
        ));
        data.extend(raw);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let mut nodes: Vec<String> = Vec::new();
    for (i, (name, parent, at, _)) in bones.iter().enumerate() {
        let above = usize::try_from(*parent).map_or([0.0; 3], |p| bones[p].2);
        let at: Vec<f32> = (0..3).map(|k| at[k] - above[k]).collect();
        let kids = (0..bones.len()).filter(|&k| bones[k].1 == i as i32);
        let kids: Vec<usize> = kids.collect();
        let kids = match kids.is_empty() {
            true => String::new(),
            false => format!(r#","children":{kids:?}"#),
        };
        nodes.push(format!(r#"{{"name":"{name}","translation":{at:?}{kids}}}"#));
    }
    nodes.push(r#"{"name":"Body","mesh":0,"skin":0}"#.into());
    let swings = [16, 17, 18]
        .map(|n| format!(r#"{{"sampler":0,"target":{{"node":{n},"path":"rotation"}}}}"#));
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0,19]}}],"nodes":[{}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"WEIGHTS_0":1,"JOINTS_0":2}},"indices":3}}]}}],
"skins":[{{"joints":{:?},"inverseBindMatrices":4}}],"buffers":[{{"uri":"hair.bin","byteLength":{}}}],
"bufferViews":[{}],"accessors":[{}],"animations":[{{"name":"Swing","channels":[{}],
"samplers":[{{"input":5,"output":6}}]}}]}}"#,
        nodes.join(","),
        (0..bones.len()).collect::<Vec<_>>(),
        data.len(),
        views.join(","),
        all.join(","),
        swings.join(","),
    );
    std::fs::write(dir.join("hair.bin"), data).unwrap();
    let path = dir.join("hair.gltf");
    std::fs::write(&path, json).unwrap();
    path
}

/// Haare bekommen eigene Knochen, und die eigene Bewegung nimmt sie mit.
#[test]
fn own_bones_move_along() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::open(&dump, Some(dir.path().join("romfs"))).unwrap();
    let mut shell = Shell {
        file: long_hair(dir.path()),
        fit: Fit::OWN,
        moves: Vec::new(),
    };
    let own = |bones: &[model::Bone]| bones.iter().filter(|b| b.name.starts_with("Own_")).count();
    let preview = ws.shell_preview("Enemy_Bokoblin_Junior", &shell).unwrap();
    assert!(preview.rigged);
    assert_eq!((own(&preview.bones), preview.clips.len()), (0, 1));
    let instead = preview.motions.iter().find(|m| m.name.contains("Wait"));
    let instead = instead.unwrap().name.clone();
    shell.moves.push(Move {
        file: PathBuf::new(),
        clip: "Swing".into(),
        instead: instead.clone(),
    });
    let mut wish = wish("Enemy_Bokoblin_Junior", "Enemy_Haar");
    wish.shell = Some(shell.clone());
    ws.create(&wish).unwrap();
    let new = dressed(&ws, "Enemy_Haar", "Bokoblin_Red");
    assert_eq!(own(&new.bones), 3);
    let names: Vec<&str> = new.bones.iter().map(|b| b.name.as_str()).collect();
    let [first, second, third] = ["Own_Hair_1", "Own_Hair_2", "Own_Hair_3"]
        .map(|name| names.iter().position(|n| *n == name).unwrap());
    assert_eq!(new.bones[third].parent, Some(second));
    let main = new.shapes.iter().max_by_key(|s| s.vertices).unwrap();
    let weights = new.weights(main).unwrap();
    for bone in [first, second, third] {
        assert!(weights.iter().any(|w| w.len() == 1 && w[0].0 == bone));
    }
    let file = GamePath("Model/Enemy_Haar_Animation.anim.bfres.zs".into());
    let all = model::animation::read(&ws.read(&file).unwrap()).unwrap();
    let swing = all.iter().find(|a| a.name == instead).unwrap();
    let place = |frame: f32| {
        let m = swing.world(&new.bones, frame)[third];
        [m[0][3], m[1][3], m[2][3]]
    };
    let (rest, left, right) = (place(0.0), place(15.0), place(45.0));
    assert!(
        (left[0] - rest[0]) * (right[0] - rest[0]) < -0.01,
        "{rest:?} {left:?} {right:?}"
    );
    assert!((left[1] - right[1]).abs() < 0.02 && left[1] < rest[1]);
    // in den anderen bewegungen steht das haar einfach still
    let other = all.iter().find(|a| a.name != instead).unwrap();
    assert!(other.tracks.iter().all(|t| !t.bone.starts_with("Own_")));
    assert_eq!(ws.check().unwrap(), Vec::<String>::new());
}

/// Der Effekt steht in der Waffe und in der Tabelle, beides muss passen.
#[test]
fn special_effects_can_be_chosen() {
    let Some(dump) = dump("1.1.1") else { return };
    let dir = std::env::temp_dir().join("purah-effekt");
    let _ = std::fs::remove_dir_all(&dir);
    let ws = Workspace::open(&dump, Some(dir.clone())).unwrap();
    assert_eq!(ws.facts("Weapon_Bow_001").unwrap().effect, None);
    for (from, before, wanted, table) in [
        (
            "Weapon_Sword_070",
            Effect::None,
            Effect::Boomerang,
            Some("Boomerang"),
        ),
        ("Weapon_Sword_047", Effect::AlmostBroken, Effect::None, None),
        (
            "Weapon_Sword_059",
            Effect::Boomerang,
            Effect::Sneak,
            Some("StealthAttackUp"),
        ),
        (
            "Weapon_Sword_161",
            Effect::None,
            Effect::Wet,
            Some("WaterDamageUp,Blunt"),
        ),
    ] {
        assert_eq!(ws.facts(from).unwrap().effect, Some(before), "{from}");
        let name = format!("{from}_Neu");
        let wish = Wish {
            effect: Some(wanted),
            plain: true,
            ..wish(from, &name)
        };
        ws.create(&wish).unwrap();
        assert_eq!(ws.facts(&name).unwrap().effect, Some(wanted), "{name}");
        let row = row(&ws, "PouchActorInfo", &name);
        assert_eq!(row.get("WeaponSubType").and_then(Node::text), table);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
