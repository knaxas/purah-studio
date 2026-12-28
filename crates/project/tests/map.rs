//! Karteneditor mit echten Dateien, ohne die passiert hier nix
use std::{collections::HashSet, path::PathBuf};

use formats::scene::{Part, Scene};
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

/// Ohne den Eintrag in der Physik läuft ein Gegner im Spiel nur auf der Stelle.
#[test]
fn new_objects_get_their_physics() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let physics = |part: &str| {
        let path = format!("Phive/StaticCompoundBody/MainField/MainField_{part}.Nin_NX_NVN.bphsc");
        formats::links::read(&ws.read(&GamePath(format!("{path}.zs"))).unwrap()).unwrap()
    };
    let has = |part: &str, id: Id| physics(part).iter().any(|l| l.hash == id.hash);
    let mut map = Map::default();
    map.open(&ws, &[section("E-5_Static"), section("E-5_Dynamic")])
        .unwrap();
    let old = Id {
        file: 0,
        hash: 7330740571001995883,
    };
    assert!(has("E-5_X3_Z0", old) && !has("E-5_X0_Z3", old));
    let new = map
        .add(1, "Enemy_Bokoblin_Junior", [-170.0, 124.0, 88.0])
        .unwrap();
    // ragt über den rand vom quadrat
    let edge = map
        .add(1, "Enemy_Bokoblin_Junior", [5.0, 124.0, -5.0])
        .unwrap();
    map.place(old, [-900.0, 124.0, 900.0], [0.0; 3], [1.0; 3]);
    let count = physics("E-5_X3_Z0").len();
    let written = map.save(&ws).unwrap();
    assert!(
        written.iter().any(|w| w.contains("(2 new objects)")),
        "{written:?}"
    );
    assert!(has("E-5_X3_Z0", new) && has("E-5_X3_Z0", edge) && has("E-5_X0_Z3", old));
    // zwei sind neu, das verschobene ist hier weg
    assert!(!has("E-5_X3_Z0", old));
    assert_eq!(physics("E-5_X3_Z0").len(), count + 1);
    let again = project::connect::connect_all(&ws).unwrap();
    assert!(again.is_empty(), "{again:?}");

    // mods aus alten versionen werden beim bauen repariert
    let path = "Phive/StaticCompoundBody/MainField/MainField_E-5_X3_Z0.Nin_NX_NVN.bphsc.zs";
    ws.reset(&GamePath(path.into())).unwrap();
    assert!(!has("E-5_X3_Z0", new));
    assert_eq!(project::connect::connect_all(&ws).unwrap().len(), 1);
    assert!(has("E-5_X3_Z0", new));
}

fn near(a: &[Part], b: &[Part], way: f32) {
    assert!(!a.is_empty() && a.len() == b.len());
    for (a, b) in a.iter().zip(b) {
        for k in 0..3 {
            let step = if k == 1 { way } else { 0.0 };
            assert!((a.position[k] + step - b.position[k]).abs() < 0.01);
        }
    }
}

/// Durch ein Haus ohne Formen läuft Link einfach durch.
#[test]
fn collision_follows_the_objects() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let tile = "Phive/StaticCompoundBody/MainField/MainField_E-5_X3_Z0.Nin_NX_NVN.bphsc.zs";
    let scene = || Scene::read(&ws.read(&GamePath(tile.into())).unwrap()).unwrap();
    let first = scene();
    let mut map = Map::default();
    map.open(&ws, &[section("E-5_Static"), section("E-5_Dynamic")])
        .unwrap();
    let items = map.items();
    let mut solid = items
        .iter()
        .filter(|i| i.merged.is_none() && !first.parts(i.id.hash).is_empty());
    let [up, gone, twice] = [(); 3].map(|()| solid.next().unwrap().id);

    map.move_by(&[up], [0.0, 3.0, 0.0]);
    map.delete(&[gone]);
    let copy = map.duplicate(&[twice], [0.0, 5.0, 0.0])[0];
    let wall = "DgnObj_Hrl_Box4x4x1Top_01";
    let wall = map.add(0, wall, [-170.0, 130.0, 90.0]).unwrap();
    map.save(&ws).unwrap();
    let now = scene();
    near(first.parts(up.hash), now.parts(up.hash), 3.0);
    assert!(first.has(gone.hash) && !now.has(gone.hash));
    near(first.parts(twice.hash), now.parts(copy.hash), 5.0);
    near(first.parts(twice.hash), now.parts(twice.hash), 0.0);
    assert!(!now.parts(wall.hash).is_empty());
    let again = project::connect::connect_all(&ws).unwrap();
    assert!(again.is_empty(), "{again:?}");

    while map.undo() {}
    map.save(&ws).unwrap();
    let now = scene();
    for hash in [up.hash, gone.hash, twice.hash] {
        near(first.parts(hash), now.parts(hash), 0.0);
    }
    assert!(!now.has(copy.hash) && !now.has(wall.hash));
}

/// Viele kleine Teile stecken zusammen in einer eigenen Datei und zählen vom Ganzen aus.
#[test]
fn collected_parts_move_with_the_whole() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let cave = "MainField/Cave/Cave_Akkala_0000_GroupSet_000";
    let tile = format!("Phive/StaticCompoundBody/{cave}.Nin_NX_NVN.bphsc.zs");
    let scene = || Scene::read(&ws.read(&GamePath(tile.clone())).unwrap()).unwrap();
    let first = scene();
    let mut map = Map::default();
    let files = ["Static", "Dynamic"].map(|k| GamePath(format!("Banc/{cave}_{k}.bcett.byml.zs")));
    map.open(&ws, &files).unwrap();
    let items = map.items();
    let mut groups = items.iter().filter(|i| i.merged.is_some());
    let (whole, part) = groups
        .find_map(|whole| {
            let file = map.open_parts(whole.id)?;
            let parts = map.items_in(file);
            let part = parts.iter().find(|p| !first.parts(p.id.hash).is_empty())?;
            Some((whole.id, part.clone()))
        })
        .expect("nichts zusammengefasstes mit kollision");
    let hash = part.id.hash;

    // auch wenn beides ausgewählt ist, geht das teil nur einmal mit
    map.move_by(&[whole, part.id], [0.0, 3.0, 0.0]);
    let moved = map.item(part.id).unwrap();
    assert!((moved.position[1] - part.position[1] - 3.0).abs() < 0.01);
    map.save(&ws).unwrap();
    near(first.parts(hash), scene().parts(hash), 3.0);

    map.move_by(&[part.id], [0.0, 2.0, 0.0]);
    map.save(&ws).unwrap();
    near(first.parts(hash), scene().parts(hash), 5.0);
    let again = project::connect::connect_all(&ws).unwrap();
    assert!(again.is_empty(), "{again:?}");

    let copy = map.duplicate(&[whole], [0.0, 1.0, 0.0])[0];
    let parts = map.open_parts(copy).unwrap();
    let parts = map.items_in(parts);
    map.save(&ws).unwrap();
    let now = scene();
    assert!(parts.iter().any(|p| !now.parts(p.id.hash).is_empty()));

    while map.undo() {}
    map.save(&ws).unwrap();
    let now = scene();
    near(first.parts(hash), now.parts(hash), 0.0);
    assert!(parts.iter().all(|p| !now.has(p.id.hash)));
}

#[test]
fn chests_get_new_content() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ws) = workspace(dir.path()) else {
        return;
    };
    let path = GamePath("Banc/SmallDungeon/Dungeon001_Dynamic.bcett.byml.zs".into());
    let mut map = Map::default();
    map.open(&ws, &[path]).unwrap();
    let items = map.items();
    let chest = items.iter().find(|i| i.name.starts_with("TBox")).unwrap();
    let (inside, part) = ("Drop__DropActor", "Drop__DropActor_Attachment");
    let old = map.dynamic(chest.id, inside).map(str::to_owned);
    assert!(old.is_some());

    map.set_dynamic(
        chest.id,
        &[(inside, "Weapon_Sword_001"), (part, "Item_Ore_A")],
    );
    assert_eq!(map.dynamic(chest.id, inside), Some("Weapon_Sword_001"));
    assert_eq!(map.dynamic(chest.id, part), Some("Item_Ore_A"));
    map.set_dynamic(chest.id, &[(inside, ""), (part, "")]);
    assert!(!map.text(chest.id).unwrap().contains("Dynamic"));
    assert!(map.undo() && map.undo());
    assert_eq!(map.dynamic(chest.id, inside), old.as_deref());
    assert_eq!(map.dynamic(chest.id, part), None);
    assert_eq!(map.items(), items);
}
