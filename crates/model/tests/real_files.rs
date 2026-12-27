//! Läuft nur mit echten Spieldateien: PURAH_TEST_DUMPS zeigt auf den Ordner mit den Dumps
use std::{fs, path::PathBuf};

use formats::havok;
use model::{Model, animation, collision, gltf, math};

fn folder() -> Option<PathBuf> {
    let dumps = std::env::var_os("PURAH_TEST_DUMPS")?;
    if model::unpack::program().is_none() {
        eprintln!("meshdec fehlt, Test übersprungen");
        return None;
    }
    Some(PathBuf::from(dumps).join("Dump_1.2.1/romfs/Model"))
}

fn files(end: &str, step: usize) -> Vec<PathBuf> {
    let Some(folder) = folder() else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|f| f.to_string_lossy().ends_with(end))
        .collect();
    files.sort();
    files.into_iter().step_by(step).collect()
}

fn nothing(_: &str) -> model::Result<Vec<u8>> {
    Err(model::Error("keine Dateien".into()))
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let way = math::sub(a, b);
    math::dot(way, way).sqrt()
}

/// Raus als glTF, wieder rein, neu packen, und dann muss alles noch da sein, wo es war.
#[test]
fn models_survive_a_round_trip() {
    let mut count = 0;
    for path in files(".bfres.mc", 97) {
        let data = fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        for model in Model::open(&data).unwrap_or_else(|e| panic!("{name}: {e}")) {
            if !model.has_mesh() {
                continue;
            }
            let glb = gltf::export(&model, &[], |_| None).unwrap();
            let scene = gltf::parse(&glb, nothing).unwrap();
            assert_eq!(scene.meshes.len(), model.shapes.len(), "{name}");
            let (packed, report) = model.replace_meshes(&scene.meshes).unwrap();
            assert_eq!(report.replaced.len(), model.shapes.len(), "{name}");
            let again = Model::open(&packed).unwrap_or_else(|e| panic!("{name}: {e}"));
            let again = again.iter().find(|m| m.name == model.name).unwrap();
            for (old, new) in model.shapes.iter().zip(&again.shapes) {
                let what = format!("{name} {}", old.name);
                assert_eq!(
                    model.triangles(old, 0).unwrap(),
                    again.triangles(new, 0).unwrap(),
                    "{what}"
                );
                let a = model.placed(old, "_p0", true).unwrap();
                let b = again.placed(new, "_p0", true).unwrap();
                let size = a.iter().flatten().fold(0.01f32, |m, v| m.max(v.abs()));
                for (a, b) in a.iter().zip(&b) {
                    assert!(distance(*a, *b) < size * 0.004, "{what}: {a:?} {b:?}");
                }
                for (a, b) in old.attributes.iter().zip(&new.attributes) {
                    assert_eq!(a, b, "{what}");
                    if a.name.starts_with("_u") || a.name.starts_with("_c0") {
                        assert_eq!(
                            model.values(old, a).unwrap(),
                            again.values(new, b).unwrap(),
                            "{what} {}",
                            a.name
                        );
                    }
                }
            }
            count += 1;
        }
    }
    eprintln!("{count} Modelle");
}

#[test]
fn animations_can_be_replaced() {
    let mut count = 0;
    let Some(folder) = folder() else { return };
    let dictionaries = formats::zs::Dictionaries::from_romfs(folder.parent().unwrap()).unwrap();
    for path in files(".anim.bfres.zs", 41) {
        let data = dictionaries.decompress(&fs::read(&path).unwrap()).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let all = animation::read(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        for old in all.iter().take(3) {
            let rest = animation::Pose {
                scale: [1.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                position: [0.0; 3],
            };
            let motions: Vec<_> = old
                .tracks
                .iter()
                .map(|track| animation::Motion {
                    bone: track.bone.clone(),
                    poses: (0..=old.frames)
                        .map(|f| track.pose(f as f32, old.euler, &rest))
                        .collect(),
                })
                .collect();
            if motions.is_empty() {
                continue;
            }
            let written = animation::replace(&data, &old.name, &motions).unwrap();
            let again = animation::read(&written).unwrap();
            assert_eq!(again.len(), all.len());
            let new = again.iter().find(|a| a.name == old.name).unwrap();
            assert_eq!((new.frames, new.looped), (old.frames, old.looped));
            for (track, motion) in new.tracks.iter().zip(&motions) {
                for (f, a) in motion.poses.iter().enumerate() {
                    let b = track.pose(f as f32, new.euler, &rest);
                    let what = format!("{name} {} {} {f}", old.name, track.bone);
                    let same: f32 = a.rotation.iter().zip(b.rotation).map(|(a, b)| a * b).sum();
                    assert!(same.abs() > 0.9999, "{what}: {a:?} {b:?}");
                    assert!(distance(a.position, b.position) < 0.001, "{what}");
                    assert!(distance(a.scale, b.scale) < 0.001, "{what}");
                }
            }
            count += 1;
        }
    }
    eprintln!("{count} Animationen");
}

#[test]
fn material_values_can_be_changed() {
    use model::material::{self, Kind, Names, Value};
    let Some(folder) = folder() else { return };
    let names = folder.parent().unwrap().join(material::NAMES);
    let names = Names::read(&fs::read(names).unwrap()).unwrap();
    let (mut unknown, mut all) = (0, 0);
    for path in files(".bfres.mc", 53) {
        let data = fs::read(&path).unwrap();
        let mut body = formats::mcpk::Package::parse(&data).unwrap().body;
        let models = material::read(&body, &names).unwrap();
        for entry in models.iter().flatten().flat_map(|s| &s.entries) {
            all += 1;
            unknown += usize::from(entry.name.starts_with("0x"));
        }
        let Some(sheet) = models.iter().flatten().find(|s| s.entries.len() > 3) else {
            continue;
        };
        let mut wanted = sheet.clone();
        for entry in &mut wanted.entries {
            entry.value = match &entry.value {
                Value::Text(_) if entry.kind == Kind::Texture => Value::Text("Ganz_Neu_Alb".into()),
                Value::Real(list) => Value::Real(list.iter().map(|v| v + 1.0).collect()),
                other => other.clone(),
            };
            if !matches!(entry.value, Value::Raw(_)) {
                material::set(&mut body, entry, &entry.value).unwrap();
            }
        }
        let packed = formats::mcpk::with_body(&data, &body).unwrap();
        let body = formats::mcpk::Package::parse(&packed).unwrap().body;
        let again = material::read(&body, &names).unwrap();
        let again = again
            .iter()
            .flatten()
            .find(|s| s.material == wanted.material);
        assert_eq!(again.unwrap(), &wanted, "{}", path.display());
        assert_eq!(
            Model::open(&packed).unwrap().len(),
            models.len(),
            "{}",
            path.display()
        );
    }
    eprintln!("{all} Werte, {unknown} ohne Namen");
    assert!(unknown * 20 <= all);
}

/// Kollision raus, wieder rein und neu gebaut: gleiche Dreiecke, gleiche Materialien.
#[test]
fn collisions_survive_a_round_trip() {
    let Some(dumps) = std::env::var_os("PURAH_TEST_DUMPS") else {
        return;
    };
    let folder = PathBuf::from(dumps).join("Dump_1.2.1/romfs");
    let words = formats::zs::Dictionaries::from_romfs(&folder).unwrap();
    let mut files: Vec<PathBuf> = fs::read_dir(folder.join("Phive/Shape/Dcc"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let mut count = 0;
    for path in files.iter().step_by(97) {
        let name = path.file_name().unwrap().to_string_lossy();
        let data = words.decompress(&fs::read(path).unwrap()).unwrap();
        assert_eq!(havok::same_again(&data).unwrap(), data, "{name}");
        let old = havok::collision(&data).unwrap();
        let glb = collision::export(&old);
        let scene = gltf::parse(&glb, nothing).unwrap();
        let new = collision::import(&scene.meshes, &old.materials).unwrap();
        let again = havok::collision(&havok::with_collision(&data, &new).unwrap()).unwrap();
        assert_eq!(again.materials, old.materials, "{name}");
        // die reihenfolge ist egal, die ecken liegen eh auf einem raster
        let sorted = |mesh: &havok::Collision| {
            let bits = |v: u32| mesh.vertices[v as usize].map(|x| (x * 512.0).round() as i64);
            let flat = |t: &[u32; 3]| t[0] == t[1] || t[1] == t[2] || t[0] == t[2];
            let mut all: Vec<_> = (mesh.triangles.iter().zip(&mesh.surface))
                .filter(|(t, _)| !flat(t))
                .map(|(t, s)| (t.map(bits), *s))
                .filter(|(t, _)| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(sorted(&again), sorted(&old), "{name}");
        count += 1;
    }
    assert!(count > 50);
}
