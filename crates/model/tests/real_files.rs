//! Läuft nur mit echten Spieldateien: PURAH_TEST_DUMPS zeigt auf den Ordner mit den Dumps
use std::{
    fs,
    path::{Path, PathBuf},
};

use formats::havok;
use model::{
    Model, animation,
    cave::Cave,
    collision,
    figure::{Figure, Fit},
    gltf, math, unpack,
};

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
                let corners = again.triangles(new, 0).unwrap().len();
                for lod in &new.lods {
                    let drawn: usize = lod.parts.iter().map(|part| part.1).sum();
                    assert_eq!(drawn, corners, "{what}: so viel malt das Spiel");
                }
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
                let typed = match &entry.value {
                    Value::Text(name) => Value::Text(format!("{name} ")),
                    other => other.clone(),
                };
                material::set(&mut body, entry, &typed).unwrap();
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

/// Jede Höhle lässt sich lesen, und die Netze liegen genau da, wo ihre Kästen sind.
#[test]
fn caves_fit_into_their_boxes() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["1.0.0", "1.1.1", "1.2.1"] {
        let folder = Path::new(&root).join(format!("Dump_{version}/romfs/Cave/cave017"));
        let Ok(list) = fs::read_dir(&folder) else {
            continue;
        };
        let mut names: Vec<_> = list.flatten().map(|e| e.path()).collect();
        names.sort();
        let (mut count, mut drawn) = (0, 0);
        for path in names {
            let file = path.join("C.crbin");
            let Ok(data) = fs::read(&file) else {
                continue;
            };
            let name = path.display();
            let cave = Cave::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            count += 1;
            if count % if version == "1.1.1" { 12 } else { 80 } != 0 || unpack::program().is_none()
            {
                continue;
            }
            let folder = path.join(format!("C.crbin.{:08x}", cave.id));
            let load = |i: usize| Ok(fs::read(folder.join(format!("{i:06}.chunk"))).unwrap());
            let meshes = cave
                .meshes(load, None, false)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let (low, high) = cave.bounds();
            let points: Vec<_> = meshes.iter().flat_map(|m| &m.points).collect();
            assert!(!points.is_empty(), "{name}");
            for k in 0..3 {
                let min = points.iter().map(|p| p[k]).fold(f32::MAX, f32::min);
                let max = points.iter().map(|p| p[k]).fold(f32::MIN, f32::max);
                assert!((min - low[k]).abs() < 0.5, "{name}: {min} statt {}", low[k]);
                assert!(
                    (max - high[k]).abs() < 0.5,
                    "{name}: {max} statt {}",
                    high[k]
                );
            }
            let part = cave.meshes(load, Some(cave.chunks - 1), false).unwrap();
            assert!(!part.is_empty(), "{name}");
            drawn += 1;
        }
        println!("{version}: {count} Höhlen, {drawn} davon mit Netz");
    }
}

/// Alles aus dem Untergrund liegt in den Kästen, die das Spiel dafür hat.
#[test]
fn the_depths_fit_into_their_boxes() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["1.0.0", "1.1.1", "1.2.1"] {
        let folder = Path::new(&root).join(format!("Dump_{version}/romfs/Cave/cave017"));
        let folder = folder.join("MinusField/Full");
        let Ok(data) = fs::read(folder.join("C.crbin")) else {
            continue;
        };
        let cave = Cave::parse(&data).unwrap();
        assert!(cave.is_depths());
        let files = folder.join(format!("C.crbin.{:08x}", cave.id));
        let load = |i: usize| Ok(fs::read(files.join(format!("{i:06}.quad"))).unwrap());
        let (low, high) = cave.bounds();
        let inside = |meshes: &[model::Mesh]| {
            let mut points = meshes.iter().flat_map(|m| &m.points);
            points.all(|p| (0..3).all(|k| p[k] > low[k] - 1.0 && p[k] < high[k] + 1.0))
        };
        let count =
            |meshes: &[model::Mesh]| meshes.iter().map(|m| m.triangles.len() / 3).sum::<usize>();
        let rough = cave.meshes(load, None, false).unwrap();
        assert!(inside(&rough) && count(&rough) > 100_000);
        for number in (0..cave.chunks).step_by(97) {
            let one = cave.meshes(load, Some(number), false).unwrap();
            assert!(inside(&one));
            // manche vierecke stehen in zwei teilen, aber keins fehlt
            let each = if number < 303 { 2 } else { 32 };
            assert!(count(&one) >= 4000 * each, "{number}: {}", count(&one));
        }
        println!("{version}: {} Dreiecke grob", count(&rough));
    }
}

/// Raus als glTF, eine Beule rein, zurück: Alles andere bleibt genau gleich, auch wenn jemand
/// in Blender alles zu einem Netz verbunden hat.
#[test]
fn caves_can_be_replaced() {
    let Some(folder) = folder() else { return };
    let caves = folder.parent().unwrap().join("Cave/cave017");
    for (name, joined) in [("Well_0004", false), ("Cave_Akkala_0003", true)] {
        let path = caves.join(name);
        let table = fs::read(path.join("C.crbin")).unwrap();
        let cave = Cave::parse(&table).unwrap();
        let file = |i: usize| path.join(format!("C.crbin.{:08x}/{i:06}.chunk", cave.id));
        let load = |i: usize| Ok(fs::read(file(i)).unwrap());
        let old = cave.meshes(load, None, true).unwrap();
        let mut new = gltf::parse(&gltf::simple(&old), nothing).unwrap().meshes;
        assert!(
            cave.replace(&table, load, &new).is_err(),
            "{name}: nichts geändert"
        );
        let middle = new[new.len() / 2].points[0];
        for p in new.iter_mut().flat_map(|m| &mut m.points) {
            p[1] += (1.0 - distance(*p, middle) / 6.0).max(0.0) * 2.0;
        }
        let count = |m: &[model::Mesh]| m.iter().map(|m| m.triangles.len() / 3).sum::<usize>();
        let wanted = count(&new);
        let spots = |meshes: &[model::Mesh]| {
            let corners = meshes
                .iter()
                .flat_map(|m| m.triangles.iter().map(|i| m.points[*i as usize]));
            let mut all: Vec<_> = corners
                .map(|p| p.map(|v| (v * 10.0).round() as i32))
                .collect();
            all.sort_unstable();
            all
        };
        let goal = spots(&new);
        if joined {
            let mut all = model::Mesh::default();
            for mesh in &new {
                let first = all.points.len() as u32;
                all.points.extend(&mesh.points);
                all.triangles
                    .extend(mesh.triangles.iter().map(|i| i + first));
            }
            new = vec![all];
        }
        let changed = cave.replace(&table, load, &new).unwrap();
        assert!(changed.cells < 9, "{name}: {} Zellen", changed.cells);
        let again = Cave::parse(&changed.table).unwrap();
        let load = |i: usize| match changed.chunks.iter().find(|c| c.0 == i) {
            Some((_, data)) => Ok(data.clone()),
            None => load(i),
        };
        let back = again.meshes(load, None, true).unwrap();
        assert!(
            count(&back) + 10 > wanted && count(&back) <= wanted,
            "{name}"
        );
        let back = spots(&back);
        let wrong = goal.iter().filter(|p| {
            let near = |k: i32| [p[0] + k / 9 - 1, p[1] + k / 3 % 3 - 1, p[2] + k % 3 - 1];
            !(0..27).any(|k| back.binary_search(&near(k)).is_ok())
        });
        assert_eq!(wrong.count(), 0, "{name}");
    }
}

/// Eine Figur mit eigenen Längen steckt genau in ihren Knochen, nichts wird gestreckt.
#[test]
fn own_shape_keeps_the_lengths() {
    let Some(folder) = folder() else { return };
    let open = |name: &str| {
        let data = fs::read(folder.join(name)).unwrap();
        Model::open(&data).unwrap().remove(0)
    };
    let own = open("Npc_Ganondorf_Human.Npc_Ganondorf_Human_Battle.bfres.mc");
    let template = open("Enemy_Bokoblin.Bokoblin_Red.bfres.mc");
    let figure = Figure::of(&own, |_| None).unwrap();
    let model = figure.stretch_bones(&template).unwrap().unwrap();
    let long = |m: &Model, a: &str, b: &str| {
        let at = |name: &str| {
            let bone = m.bones.iter().find(|b| b.name == name).unwrap();
            [0, 1, 2].map(|k| bone.world[k][3])
        };
        distance(at(a), at(b))
    };
    for side in ["L", "R"] {
        let ratio = |m: &Model| {
            let [leg, knee, foot] = ["Leg_1", "Leg_2", "Ankle"].map(|n| format!("{n}_{side}"));
            let [arm, elbow, hand] = ["Arm_1", "Arm_2", "Wrist"].map(|n| format!("{n}_{side}"));
            let legs = long(m, &leg, &knee) + long(m, &knee, &foot);
            (long(m, &arm, &elbow) + long(m, &elbow, &hand)) / legs
        };
        let (a, b, c) = (ratio(&own), ratio(&model), ratio(&template));
        assert!((a - b).abs() < 0.01 && (a - c).abs() > 0.1, "{a} {b} {c}");
    }
    let fitted = figure.fit(&model, &Fit::OWN).unwrap();
    assert!(fitted.rigged && !fitted.long_arms);
}

/// Knochen unverändert zurückschreiben darf nichts ändern, sonst stimmt eine Stelle nicht.
#[test]
fn bones_can_be_written_back() {
    let mut count = 0;
    for file in files(".bfres.mc", 40) {
        let Ok(models) = Model::open(&fs::read(&file).unwrap()) else {
            continue;
        };
        let Some(mut model) = models.into_iter().next().filter(|m| !m.bones.is_empty()) else {
            continue;
        };
        let old = model.body().to_vec();
        model.write_bones().unwrap();
        let floats = |data: &[u8]| -> Vec<f32> {
            let all = data.as_chunks::<4>().0.iter();
            all.map(|raw| f32::from_le_bytes(*raw)).collect()
        };
        for (a, b) in floats(&old).into_iter().zip(floats(model.body())) {
            let same = a.to_bits() == b.to_bits() || (a - b).abs() < 2e-3 * a.abs().max(1.0);
            assert!(same, "{}: {a} wird {b}", file.display());
        }
        count += 1;
    }
    println!("{count} Skelette");
}

/// Spielanimation als glTF raus und über den Weg für fremde Dateien wieder rein: Jeder Knochen
/// muss in jedem Bild am selben Platz stehen.
#[test]
fn foreign_animations_match_by_bone_name() {
    let Some(folder) = folder() else { return };
    let dictionaries = formats::zs::Dictionaries::from_romfs(folder.parent().unwrap()).unwrap();
    let mut count = 0;
    for (name, own) in [
        ("Enemy_Bokoblin", "Bokoblin_Red"),
        ("Enemy_Bokoblin_Boss", "Enemy_Bokoblin_Boss"),
    ] {
        let data = fs::read(folder.join(format!("{name}.{own}.bfres.mc"))).unwrap();
        let moves = fs::read(folder.join(format!("{name}_Animation.anim.bfres.zs"))).unwrap();
        let moves = dictionaries.decompress(&moves).unwrap();
        let models = Model::open(&data).unwrap();
        let model = &models[0];
        let all = animation::read(&moves).unwrap();
        let walk = all.iter().find(|a| a.name.contains("Walk")).unwrap();
        let file = std::env::temp_dir().join(format!("purah-{name}-{}.vrm", std::process::id()));
        let glb = gltf::export(model, std::slice::from_ref(walk), |_| None).unwrap();
        std::fs::write(&file, glb).unwrap();
        let known = [walk.name.as_str()];
        let new = model::scene::motions_for(&file, &known, None, Some(model));
        let meshes = model::scene::meshes_for(&file, model);
        std::fs::remove_file(&file).unwrap();
        let new = new.unwrap();
        let data = animation::replace(&moves, &new[0].0, &new[0].1).unwrap();
        let again = animation::read(&data).unwrap();
        let again = again.iter().find(|a| a.name == walk.name).unwrap();
        for frame in 0..walk.frames {
            let old = walk.world(&model.bones, frame as f32);
            let new = again.world(&model.bones, frame as f32);
            for (i, (a, b)) in old.iter().zip(&new).enumerate() {
                let far = distance([a[0][3], a[1][3], a[2][3]], [b[0][3], b[1][3], b[2][3]]);
                assert!(far < 0.02, "{name} {}: {far}", model.bones[i].name);
            }
        }
        // und die netze passen auch ohne den genauen weg
        let (_, report) = model.replace_meshes(&meshes.unwrap()).unwrap();
        assert_eq!(report.replaced.len(), model.shapes.len(), "{name}");
        count += 1;
    }
    assert!(count > 0, "Kein Modell gefunden");
}
