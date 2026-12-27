//! Boden verformen mit echten Dateien, sonst übersprungen
use std::path::PathBuf;

use project::{
    GamePath, Workspace,
    terrain::{Brush, Terrain, Tool},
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
