//! Boden verformen mit echten Dateien, ohne die passiert hier nix
use std::path::PathBuf;

use project::{
    GamePath, Workspace,
    map::Map,
    terrain::{Brush, Field, Terrain, Tool},
};

const PLACE: (f32, f32) = (1875.0, 1250.0);

fn workspace(overlay: &std::path::Path) -> Option<Workspace> {
    let root = PathBuf::from(std::env::var_os("PURAH_TEST_DUMPS")?);
    let dump = root.join("Dump_1.2.1/romfs");
    Some(Workspace::open(&dump, Some(overlay.join("romfs"))).unwrap())
}

fn brush(tool: Tool, radius: f32) -> Brush {
    Brush {
        tool,
        x: PLACE.0,
        z: PLACE.1,
        radius,
        soft: 0.5,
    }
}

/// Höhe der Kollision direkt neben der Stelle
fn floor(ws: &Workspace) -> f32 {
    let path = "Phive/StaticCompoundBody/MainField/MainField_G-6_X3_Z1.Nin_NX_NVN.bphsc.zs";
    let data = ws.read(&GamePath(path.into())).unwrap();
    assert_eq!(
        formats::havok::boxes_ok(&data).1,
        0,
        "Kästchen passen nicht"
    );
    let meshes = formats::havok::meshes(&data);
    let far = |v: &&[f32; 3]| (v[0] - 125.0).hypot(v[2]);
    let points = meshes.iter().flat_map(|m| &m.vertices);
    points.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap()[1]
}

#[test]
fn the_ground_and_its_collision_move_together() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let look = || {
        let mut terrain = Terrain::open(&ws, "MainField").unwrap();
        terrain.look(PLACE.0, PLACE.1).unwrap()
    };
    let apply = |tool, radius| {
        let mut terrain = Terrain::open(&ws, "MainField").unwrap();
        terrain.apply(&brush(tool, radius)).unwrap()
    };
    let (start, solid) = (look(), floor(&ws));
    assert!((start.height - solid).abs() < 2.0, "{start:?} {solid}");

    let change = apply(Tool::Raise(20.0), 40.0);
    assert!(change.notes.is_empty(), "{:?}", change.notes);
    let levels = change.files.iter().filter(|f| f.contains(".hght."));
    assert!(levels.count() >= 8, "{:?}", change.files);
    assert!(change.files.iter().any(|f| f.contains("HeightMap")));
    assert!((look().height - start.height - 20.0).abs() < 0.05);
    assert!((floor(&ws) - solid - 20.0).abs() < 0.05);

    let flat = apply(Tool::Flatten(Some(300.0)), 30.0);
    assert!((look().height - 300.0).abs() < 0.05);
    apply(Tool::Smooth, 60.0);
    flat.undo(&ws).unwrap();
    assert!((look().height - start.height - 20.0).abs() < 0.05);

    apply(Tool::Paint(start.material ^ 1), 10.0);
    assert_eq!(look().material, start.material ^ 1);
}

#[test]
fn pictures_of_the_ground_survive() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    for field in ["MainField", "MinusField"] {
        let mut terrain = Terrain::open(&ws, field).unwrap();
        let mut relief = terrain.relief(PLACE.0, PLACE.1, 32.0, 129).unwrap();
        relief.heights.iter_mut().for_each(|h| *h += 5.0);
        let before = terrain.look(PLACE.0, PLACE.1).unwrap().height;
        let change = terrain.apply(&brush(Tool::Relief(relief), 32.0)).unwrap();
        assert!(change.notes.is_empty(), "{field}: {:?}", change.notes);
        let after = terrain.look(PLACE.0, PLACE.1).unwrap().height;
        assert!(
            (after - before - 5.0).abs() < 0.1,
            "{field}: {before} {after}"
        );
    }
}

/// Hinter der Nummer 59 steckt der Wüstensand, und der ist Bild 56.
#[test]
fn ground_numbers_lead_to_the_right_picture() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    for (name, count) in [("MainField", 126), ("MinusField", 123)] {
        let grounds = Field::read(&ws, name).unwrap().grounds;
        assert_eq!(grounds.len(), count);
        assert_eq!(grounds[59].layer, 56);
        assert!(grounds.iter().all(|g| g.layer < 121 && g.repeat > 0.0));
    }
}

/// Pflanzen wachsen auf dem Boden, auch im Untergrund.
#[test]
fn the_ground_has_the_right_height() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    for (field, plant) in [("MainField", "Obj_Plant_"), ("MinusField", "MinusObj_Tree")] {
        let mut map = Map::default();
        let path = format!("Banc/{field}/E-5_Dynamic.bcett.byml.zs");
        map.open(&ws, &[GamePath(path)]).unwrap();
        let items = map.items();
        let plants = items.iter().filter(|i| i.name.starts_with(plant));
        let mut terrain = Terrain::open(&ws, field).unwrap();
        let (mut near, mut all) = (0, 0);
        for plant in plants.take(60) {
            let [x, y, z] = plant.position;
            all += 1;
            near += usize::from((terrain.look(x, z).unwrap().height - y).abs() < 2.0);
        }
        assert!(all > 20 && near * 10 > all * 8, "{field}: {near} von {all}");
    }
}

/// Alles, was im Spiel in Truhen liegt, muss man auch auswählen können.
#[test]
fn everything_from_real_chests_can_be_picked() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let goods = project::create::Goods::read(&ws);
    assert_eq!(goods.names["BombFruit_Bundle_A"], "Bomb Flower x3");
    let mut count = 0;
    for folder in ["Banc/MinusField", "Banc/SmallDungeon"] {
        let files = ws.list(folder).unwrap().into_iter().map(|f| f.path);
        let files: Vec<_> = files.filter(|p| p.0.ends_with(".bcett.byml.zs")).collect();
        let mut map = project::map::Map::default();
        map.open(&ws, &files).unwrap();
        for item in map.items().iter().filter(|i| i.name.starts_with("TBox")) {
            count += 1;
            for (key, all) in [
                ("Drop__DropActor", &goods.items),
                ("Drop__DropActor_Attachment", &goods.parts),
            ] {
                if let Some(value) = map.dynamic(item.id, key) {
                    assert!(all.iter().any(|a| a == value), "{key}: {value}");
                }
            }
        }
    }
    assert!(count > 300, "nur {count} Truhen");
}

/// Steht in der Größentabelle zu wenig, lädt das Spiel den Boden nicht und hängt für immer.
#[test]
fn changed_ground_still_fits_into_memory() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let table = || {
        let name = "System/Resource/ResourceSizeTable.Product.121.rsizetable.zs";
        let data = ws.read(&GamePath(name.into())).unwrap();
        formats::restbl::Restbl::parse(&data).unwrap()
    };
    let room = |file: &std::path::Path| {
        let size = std::fs::metadata(file).unwrap().len();
        u32::try_from(size.next_multiple_of(32)).unwrap() + 256
    };
    let sizes = table();
    let folder = "TerrainArc/MainField";
    let root = PathBuf::from(std::env::var_os("PURAH_TEST_DUMPS").unwrap());
    for file in std::fs::read_dir(root.join("Dump_1.2.1/romfs").join(folder)).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap();
        let known = sizes.get(&format!("{folder}/{name}"));
        assert_eq!(known, Some(room(&file)), "{name}");
    }

    let mut terrain = Terrain::open(&ws, "MainField").unwrap();
    let mut grass = brush(Tool::Grass(0), 45.0);
    (grass.x, grass.z) = (-177.0, 90.0);
    let change = terrain.apply(&grass).unwrap();
    for file in change.files.iter().map(|f| GamePath(f.clone())) {
        let read = |data| formats::sarc::Sarc::parse(data).unwrap();
        let (old, new) = (ws.read_original(&file).unwrap(), ws.read(&file).unwrap());
        let (old, new) = (read(&old), read(&new));
        let pairs = old.files.iter().zip(&new.files);
        let cells = pairs.flat_map(|(a, b)| {
            a.data
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b.data.as_chunks::<4>().0)
        });
        let mut cut = 0;
        for (a, b) in cells {
            assert_eq!(a[..3], b[..3], "die Farbe soll bleiben");
            assert!(b[3] <= a[3]);
            cut += usize::from(b[3] < a[3]);
        }
        assert!(cut > 0, "{file:?}");
    }
    let grown = ws.update_sizes().unwrap();
    assert!(!grown.is_empty(), "hier wächst gar nichts");
    let sizes = table();
    for file in std::fs::read_dir(dir.path().join("romfs").join(folder)).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap();
        let known = sizes.get(&format!("{folder}/{name}")).unwrap();
        assert!(known >= room(&file), "{name}: {known}");
    }
}
