//! Karteneditor mit echten Dateien, sonst übersprungen
use std::{collections::HashSet, path::PathBuf};

use project::{
    GamePath, Workspace,
    map::{Ground, Id, Map},
};

fn workspace(overlay: &std::path::Path) -> Option<Workspace> {
    let root = PathBuf::from(std::env::var_os("PURAH_TEST_DUMPS")?);
    let dump = root.join("Dump_1.2.1/romfs");
    Some(Workspace::open(&dump, Some(overlay.join("romfs"))).unwrap())
}

fn section(name: &str) -> GamePath {
    GamePath(format!("Banc/MainField/{name}.bcett.byml.zs"))
}

#[test]
fn objects_can_be_moved_copied_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let mut map = Map::default();
    let paths = [section("G-5_Static"), section("G-5_Dynamic")];
    map.open(&ws, &paths).unwrap();
    let start = map.items();
    let fruit: Vec<Id> = start
        .iter()
        .filter(|i| i.name == "Item_Fruit_A" && !i.links.is_empty())
        .map(|i| i.id)
        .take(3)
        .collect();
    let find = |map: &Map, id: Id| map.items().into_iter().find(|i| i.id == id);

    map.move_by(&fruit, [10.0, 0.0, -5.0]);
    let before = start.iter().find(|i| i.id == fruit[0]).unwrap();
    let after = find(&map, fruit[0]).unwrap();
    assert!((after.position[0] - before.position[0] - 10.0).abs() < 0.01);
    assert!(map.undo() && map.items() == start);
    assert!(map.redo() && find(&map, fruit[0]).unwrap() == after);
    assert!(map.undo());

    // baum mit äpfeln dran: die kopierten äpfel sollen am kopierten baum hängen
    let tree = before.links[0].0;
    let tree = start.iter().find(|i| i.id.hash == tree).unwrap().id;
    let new = map.duplicate(&[fruit[0], tree], [1.0, 2.0, 3.0]);
    assert_eq!(find(&map, new[0]).unwrap().links[0].0, new[1].hash);
    assert!(map.text(new[0]).unwrap().contains(&new[0].hash.to_string()));
    assert!(!map.text(new[0]).unwrap().contains(&tree.hash.to_string()));

    map.delete(&[tree]);
    assert!(find(&map, tree).is_none());
    assert!(
        !map.items()
            .iter()
            .any(|i| i.links.iter().any(|l| l.0 == tree.hash))
    );
    assert!(find(&map, new[1]).is_some());
    let done = map.items();
    map.undo();
    map.undo();
    assert_eq!(map.items(), start);
    map.redo();
    map.redo();
    assert_eq!(map.items(), done);

    let added = map
        .add(1, "Enemy_Bokoblin_Junior", [1.0, 2.0, 3.0])
        .unwrap();
    let text = map.text(added).unwrap().replace("Junior", "Senior");
    map.set_text(added, &text).unwrap();
    assert!(map.set_text(added, "Hash: 5").is_err());
    map.link(added, new[1].hash, "BasicSig");
    let rail = map
        .rails()
        .into_iter()
        .find(|r| r.points.len() > 2)
        .unwrap();
    map.move_rail_point(rail.id, 1, [0.0, 5.0, 0.0]);

    let written = map.save(&ws).unwrap();
    assert!(written.len() >= 2 && !map.is_changed());
    let mut again = Map::default();
    again.open(&ws, &paths).unwrap();
    assert_eq!(again.items(), map.items());
    assert_eq!(again.rails(), map.rails());
    let hashes: HashSet<_> = again.items().iter().map(|i| i.id.hash).collect();
    assert_eq!(hashes.len(), again.items().len());
}

#[test]
fn copied_chests_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let mut map = Map::default();
    map.open(&ws, &[section("G-5_Static"), section("G-5_Dynamic")])
        .unwrap();
    let chests: Vec<Id> = map
        .items()
        .iter()
        .filter(|i| i.name.starts_with("TBox"))
        .map(|i| i.id)
        .collect();
    assert!(!chests.is_empty());
    let new = map.duplicate(&chests, [1.0; 3]);
    let written = map.save(&ws).unwrap();
    assert!(
        written.iter().any(|w| w.starts_with("GameData/")),
        "{written:?}"
    );
    let list = ws.read_byml(&GamePath(
        "GameData/GameDataList.Product.110.byml.zs".into(),
    ));
    let text = list.unwrap().to_text();
    assert!(new.iter().any(|id| text.contains(&id.hash.to_string())));
}

#[test]
fn the_ground_is_where_the_objects_are() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let ground = Ground::read(&ws, 'G').unwrap();
    let mut map = Map::default();
    map.open(&ws, &[section("G-5_Dynamic"), section("C-3_Dynamic")])
        .unwrap();
    let (mut near, mut all) = (0, 0);
    for item in map.items().iter().filter(|i| i.name.starts_with("Animal_")) {
        let [x, y, z] = item.position;
        let height = ground.at(x, z).unwrap();
        all += 1;
        near += usize::from((height - y).abs() < 15.0);
    }
    assert!(all > 20 && near * 10 > all * 8, "{near} von {all}");
    assert_eq!(ground.picture().len(), Ground::WIDTH * Ground::HEIGHT * 4);
}
