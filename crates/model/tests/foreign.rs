//! Fremde 3D-Dateien. Die Figur dafür wird hier gebaut, es braucht keine Spieldateien.
use std::path::{Path, PathBuf};

use model::{
    clip,
    figure::{self, Figure, Fit},
    math::{self, Vec3},
    rig,
};

struct Man {
    points: Vec<Vec3>,
    triangles: Vec<[usize; 3]>,
    /// Knochen je Punkt
    bones: Vec<usize>,
}

const BONES: [(&str, i32, Vec3); 16] = [
    ("Hips", -1, [0.0, 0.95, 0.0]),
    ("Spine", 0, [0.0, 1.1, 0.0]),
    ("Neck", 1, [0.0, 1.5, 0.0]),
    ("Head", 2, [0.0, 1.55, 0.0]),
    ("LeftArm", 1, [0.2, 1.4, 0.0]),
    ("LeftForeArm", 4, [0.45, 1.4, 0.0]),
    ("LeftHand", 5, [0.7, 1.4, 0.0]),
    ("RightArm", 1, [-0.2, 1.4, 0.0]),
    ("RightForeArm", 7, [-0.45, 1.4, 0.0]),
    ("RightHand", 8, [-0.7, 1.4, 0.0]),
    ("LeftUpLeg", 0, [0.1, 0.9, 0.0]),
    ("LeftLeg", 10, [0.1, 0.5, 0.0]),
    ("LeftFoot", 11, [0.1, 0.1, 0.0]),
    ("RightUpLeg", 0, [-0.1, 0.9, 0.0]),
    ("RightLeg", 13, [-0.1, 0.5, 0.0]),
    ("RightFoot", 14, [-0.1, 0.1, 0.0]),
];

/// Ein Klötzchenmännchen in T-Pose, schaut nach vorne (+Z)
fn man() -> Man {
    let mut man = Man {
        points: Vec::new(),
        triangles: Vec::new(),
        bones: Vec::new(),
    };
    let mut block = |low: Vec3, high: Vec3, bone: usize| {
        let first = man.points.len();
        for i in 0..8 {
            let pick = |k: usize| if i >> k & 1 == 0 { low[k] } else { high[k] };
            man.points.push([pick(0), pick(1), pick(2)]);
            man.bones.push(bone);
        }
        for [a, b, c, d] in [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ] {
            man.triangles
                .extend([[a, b, c], [a, c, d]].map(|t| t.map(|i| i + first)));
        }
    };
    block([-0.18, 0.88, -0.1], [0.18, 1.5, 0.1], 1);
    block([-0.05, 1.48, -0.05], [0.05, 1.58, 0.05], 2);
    block([-0.1, 1.56, -0.1], [0.1, 1.8, 0.12], 3);
    for (side, arm, leg) in [(1.0f32, 4, 10), (-1.0, 7, 13)] {
        let mut own = |a: f32, b: f32, y: [f32; 2], z: [f32; 2], bone| {
            let (a, b) = (a * side, b * side);
            block([a.min(b), y[0], z[0]], [a.max(b), y[1], z[1]], bone);
        };
        own(0.17, 0.46, [1.35, 1.45], [-0.05, 0.05], arm);
        own(0.44, 0.71, [1.36, 1.44], [-0.04, 0.04], arm + 1);
        own(0.69, 0.85, [1.37, 1.43], [-0.05, 0.05], arm + 2);
        own(0.03, 0.17, [0.48, 0.92], [-0.08, 0.08], leg);
        own(0.04, 0.16, [0.08, 0.52], [-0.06, 0.06], leg + 1);
        own(0.04, 0.16, [0.0, 0.1], [-0.07, 0.2], leg + 2);
    }
    man
}

fn obj(man: &Man, change: impl Fn(Vec3) -> Vec3) -> String {
    let points = man.points.iter().map(|p| {
        let [x, y, z] = change(*p);
        format!("v {x} {y} {z}\n")
    });
    let faces = man.triangles.iter().map(|t| {
        let [a, b, c] = t.map(|i| i + 1);
        format!("f {a} {b} {c}\n")
    });
    points.chain(faces).collect()
}

fn read(dir: &Path, name: &str, data: impl AsRef<[u8]>) -> Figure {
    let path: PathBuf = dir.join(name);
    std::fs::write(&path, data).unwrap();
    figure::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn bounds(figure: &Figure) -> [Vec3; 2] {
    let all = figure.parts.iter().flat_map(|p| &p.points);
    all.fold([[f32::MAX; 3], [f32::MIN; 3]], |[a, b], p| {
        [
            std::array::from_fn(|k| a[k].min(p[k])),
            std::array::from_fn(|k| b[k].max(p[k])),
        ]
    })
}

/// Größe, Dreiecke, und die Normalen müssen auf der richtigen Seite sein
fn check(name: &str, figure: &Figure, tall: f32) {
    let [a, b] = bounds(figure);
    let scale = tall / 1.8;
    for (own, wanted) in [(a, [-0.85, 0.0, -0.1]), (b, [0.85, 1.8, 0.2])] {
        for k in 0..3 {
            let wanted: f32 = wanted[k];
            assert!((own[k] - wanted * scale).abs() < 0.01, "{name} {a:?} {b:?}");
        }
    }
    assert_eq!(figure.triangles(), man().triangles.len(), "{name}");
    for part in &figure.parts {
        let normals = part.normals.as_ref().unwrap();
        for f in part.triangles.as_chunks::<3>().0 {
            let [a, b, c] = f.map(|i| part.points[i as usize]);
            let flat = math::cross(math::sub(b, a), math::sub(c, a));
            assert!(math::dot(flat, normals[f[0] as usize]) > 0.0, "{name}");
        }
    }
}

fn check_bones(name: &str, figure: &Figure, tall: f32) {
    assert_eq!(figure.joints.len(), BONES.len(), "{name}");
    for (joint, (own, parent, at)) in figure.joints.iter().zip(BONES) {
        assert_eq!(joint.name, own, "{name}");
        assert_eq!(joint.parent, usize::try_from(parent).ok(), "{name} {own}");
        let wanted = at.map(|v| v * tall / 1.8);
        assert!(math::distance(joint.at, wanted) < 0.01, "{name} {joint:?}");
    }
    for part in &figure.parts {
        for (p, list) in part.points.iter().zip(&part.weights) {
            assert_eq!(list.len(), 1, "{name}");
            let far = math::distance(*p, figure.joints[list[0].0].at);
            assert!(far < 0.8, "{name} {far}");
        }
    }
}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn floats(&mut self, list: &[f32]) {
        list.iter().for_each(|v| self.0.extend(v.to_le_bytes()));
    }
    fn u32(&mut self, v: usize) {
        self.0.extend((v as u32).to_le_bytes());
    }
    fn u16(&mut self, v: usize) {
        self.0.extend((v as u16).to_le_bytes());
    }
    fn padded(&mut self, text: &str, len: usize) {
        self.0.extend(text.as_bytes());
        self.0.extend(vec![0; len - text.len()]);
    }
    fn text(&mut self, text: &str) {
        self.u32(text.len());
        self.0.extend(text.as_bytes());
    }
}

const MMD: f32 = 0.08;

fn pmx(man: &Man) -> Vec<u8> {
    let mut out = Out(b"PMX ".to_vec());
    out.floats(&[2.0]);
    out.0.extend([8, 1, 0, 2, 1, 1, 1, 1, 1]);
    (0..4).for_each(|_| out.text(""));
    let turn = |p: Vec3| [p[0] / MMD, p[1] / MMD, -p[2] / MMD];
    out.u32(man.points.len());
    for (p, bone) in man.points.iter().zip(&man.bones) {
        out.floats(&turn(*p));
        out.floats(&[0.0; 5]);
        out.0.extend([0, *bone as u8]);
        out.floats(&[1.0]);
    }
    out.u32(man.triangles.len() * 3);
    for [a, b, c] in &man.triangles {
        [c, b, a].iter().for_each(|i| out.u16(**i));
    }
    out.u32(0);
    out.u32(1);
    (0..2).for_each(|_| out.text("skin"));
    out.floats(&[1.0, 0.5, 0.0, 1.0]);
    out.floats(&[0.0; 7]);
    out.0.push(1);
    out.floats(&[0.0; 5]);
    out.0.extend([255, 255, 0, 1, 0]);
    out.text("");
    out.u32(man.triangles.len() * 3);
    out.u32(BONES.len());
    for (name, parent, at) in BONES {
        (0..2).for_each(|_| out.text(name));
        out.floats(&turn(at));
        out.0.push(parent as i8 as u8);
        out.u32(0);
        out.u16(0);
        out.floats(&[0.0; 3]);
    }
    out.0
}

fn pmd(man: &Man) -> Vec<u8> {
    let mut out = Out(b"Pmd".to_vec());
    out.floats(&[1.0]);
    out.padded("", 276);
    let turn = |p: Vec3| [p[0] / MMD, p[1] / MMD, -p[2] / MMD];
    out.u32(man.points.len());
    for (p, bone) in man.points.iter().zip(&man.bones) {
        out.floats(&turn(*p));
        out.floats(&[0.0; 5]);
        out.u16(*bone);
        out.u16(0);
        out.0.extend([100, 0]);
    }
    out.u32(man.triangles.len() * 3);
    for [a, b, c] in &man.triangles {
        [c, b, a].iter().for_each(|i| out.u16(**i));
    }
    out.u32(1);
    out.floats(&[1.0, 0.5, 0.0, 1.0]);
    out.floats(&[0.0; 7]);
    out.u16(0);
    out.u32(man.triangles.len() * 3);
    out.padded("", 20);
    out.u16(BONES.len());
    for (name, parent, at) in BONES {
        out.padded(name, 20);
        out.u16(parent as u16 as usize);
        out.padded("", 5);
        out.floats(&turn(at));
    }
    out.0
}

fn psk(man: &Man) -> Vec<u8> {
    let turn = |p: Vec3| [p[0] * 100.0, -p[2] * 100.0, p[1] * 100.0];
    let mut out = Out::default();
    fn head(out: &mut Out, name: &str, size: usize, count: usize) {
        out.padded(name, 20);
        [0, size, count].iter().for_each(|v| out.u32(*v));
    }
    head(&mut out, "ACTRHEAD", 0, 0);
    head(&mut out, "PNTS0000", 12, man.points.len());
    man.points.iter().for_each(|p| out.floats(&turn(*p)));
    head(&mut out, "VTXW0000", 16, man.points.len());
    for i in 0..man.points.len() {
        out.u32(i);
        out.floats(&[0.0; 2]);
        out.u32(0);
    }
    head(&mut out, "FACE0000", 12, man.triangles.len());
    for [a, b, c] in &man.triangles {
        [c, b, a].iter().for_each(|i| out.u16(**i));
        out.u16(0);
        out.u32(1);
    }
    head(&mut out, "MATT0000", 88, 1);
    out.padded("skin", 88);
    head(&mut out, "REFSKELT", 120, BONES.len());
    for (name, parent, at) in BONES {
        out.padded(name, 64);
        out.u32(0);
        out.u32(0);
        out.u32(parent.max(0) as usize);
        out.floats(&[0.0, 0.0, 0.0, 1.0]);
        let above = usize::try_from(parent).map_or([0.0; 3], |p| BONES[p].2);
        out.floats(&turn(math::sub(at, above)));
        out.floats(&[0.0; 4]);
    }
    head(&mut out, "RAWWEIGHTS", 12, man.points.len());
    for (i, bone) in man.bones.iter().enumerate() {
        out.floats(&[1.0]);
        out.u32(i);
        out.u32(*bone);
    }
    out.0
}

fn stl(man: &Man) -> Vec<u8> {
    let mut out = Out::default();
    out.padded("COLOR=", 80);
    out.u32(man.triangles.len());
    for (i, t) in man.triangles.iter().enumerate() {
        out.floats(&[0.0; 3]);
        for p in t.map(|i| man.points[i]) {
            out.floats(&[p[0], -p[2], p[1]]);
        }
        out.u16(if i % 2 == 0 { 31 } else { 31 << 10 });
    }
    out.0
}

#[test]
fn every_kind_of_file() {
    let dir = tempfile::tempdir().unwrap();
    let man = man();
    let tall = 1.8;
    for (name, data) in [
        ("man.pmx", pmx(&man)),
        ("man.pmd", pmd(&man)),
        ("man.psk", psk(&man)),
    ] {
        let figure = read(dir.path(), name, data);
        check(name, &figure, tall);
        check_bones(name, &figure, tall);
    }
    let figure = read(dir.path(), "man.stl", stl(&man));
    check("stl", &figure, tall);
    let mut colors: Vec<[f32; 3]> = figure.parts.iter().map(|p| p.color).collect();
    colors.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(colors, [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]);
    check("obj", &read(dir.path(), "man.obj", obj(&man, |p| p)), tall);

    // kaputte dateien sagen bescheid, statt abzustürzen
    for (name, data) in [
        ("half.pmx", pmx(&man)),
        ("half.pmd", pmd(&man)),
        ("half.psk", psk(&man)),
        ("half.stl", stl(&man)),
    ] {
        for part in 1..40 {
            let path = dir.path().join(name);
            std::fs::write(&path, &data[..data.len() * part / 40]).unwrap();
            let _ = figure::read(&path);
        }
    }
}

#[test]
fn a_skeleton_out_of_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let man = man();
    let ways: [fn(Vec3) -> Vec3; 4] = [
        |p| p,
        |[x, y, z]| [-x * 50.0, y * 50.0, -z * 50.0],
        |[x, y, z]| [x, -z, y],
        |[x, y, z]| [z, y, -x],
    ];
    for (i, way) in ways.into_iter().enumerate() {
        let figure = read(dir.path(), "man.obj", obj(&man, way));
        let rig = rig::find(&figure, &Fit::OWN).unwrap();
        for (joint, wanted) in [
            (0, [0.0, 0.53, 0.0]),
            (7, [0.25, 0.78, 0.0]),
            (11, [-0.25, 0.78, 0.0]),
            (14, [0.055, 0.28, 0.0]),
            (20, [-0.055, 0.02, 0.07]),
        ] {
            let own = rig.joints[joint];
            let name = rig::JOINTS[joint].0;
            let far = math::distance(own, wanted);
            assert!(far < 0.06, "{i} {name} {own:?} {wanted:?}");
        }
        let own = figure.with_rig(&rig);
        for part in &own.parts {
            for (p, weights) in part.points.iter().zip(&part.weights) {
                let sum: f32 = weights.iter().map(|w| w.1).sum();
                assert!((sum - 1.0).abs() < 0.1, "{sum}");
                // links zieht nur links
                let wrong = |w: &&(usize, f32)| rig.joints[w.0][0] * p[0] < -0.02;
                assert_eq!(weights.iter().filter(wrong).count(), 0, "{p:?} {weights:?}");
            }
        }
    }
    let around = |p: Vec3| {
        let turned = [p[0].signum() * 0.2, 1.4 - (p[0].abs() - 0.2), p[2]];
        if p[1] > 1.3 && p[1] < 1.46 && p[0].abs() > 0.2 {
            turned
        } else {
            p
        }
    };
    let figure = read(dir.path(), "hang.obj", obj(&man, around));
    let error = rig::find(&figure, &Fit::OWN).unwrap_err();
    assert!(error.contains("T-pose"), "{error}");
}

#[test]
fn too_many_triangles_get_fewer() {
    let dir = tempfile::tempdir().unwrap();
    let side = 400;
    let mut text = String::new();
    for i in 0..=side {
        let up = std::f32::consts::PI * i as f32 / side as f32;
        for k in 0..side {
            let around = std::f32::consts::TAU * k as f32 / side as f32;
            let (r, y) = (up.sin(), up.cos());
            text += &format!("v {} {y} {}\n", r * around.cos(), r * around.sin());
        }
    }
    for i in 0..side {
        for k in 0..side {
            let at = |i: usize, k: usize| i * side + k % side + 1;
            let (a, b, c, d) = (at(i, k), at(i + 1, k), at(i + 1, k + 1), at(i, k + 1));
            text += &format!("f {a} {c} {b}\nf {a} {d} {c}\n");
        }
    }
    let figure = read(dir.path(), "ball.obj", text);
    let count = figure.triangles();
    assert!((30_000..=46_000).contains(&count), "{count}");
    assert!(figure.notes[0].contains("very detailed"));
    for p in figure.parts.iter().flat_map(|p| &p.points) {
        assert!((math::dot(*p, *p).sqrt() - 1.0).abs() < 0.01);
    }
}

/// Zwei Bilder: Arm unten und Arm oben, dabei läuft die Hüfte weg.
#[test]
fn movements_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let nodes = BONES.iter().enumerate().map(|(i, (name, parent, at))| {
        let above = usize::try_from(*parent).map_or([0.0; 3], |p| BONES[p].2);
        let kids = (0..BONES.len()).filter(|&k| BONES[k].1 == i as i32);
        let kids: Vec<String> = kids.map(|k| k.to_string()).collect();
        let kids = match kids.is_empty() {
            true => String::new(),
            false => format!(",\"children\":[{}]", kids.join(",")),
        };
        let at = math::sub(*at, above);
        format!("{{\"name\":\"{name}\",\"translation\":{at:?}{kids}}}")
    });
    let nodes: Vec<String> = nodes.collect();
    let mut out = Out::default();
    out.floats(&[0.0, 1.0]);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    out.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, half, half]);
    out.floats(&[0.0, 0.95, 0.0, 0.0, 0.95, 3.0]);
    std::fs::write(dir.path().join("data.bin"), &out.0).unwrap();
    let json = format!(
        "{{\"asset\":{{\"version\":\"2.0\"}},\"nodes\":[{}],\"buffers\":[{{\"uri\":\"data.bin\",\
         \"byteLength\":64}}],\"bufferViews\":[{{\"buffer\":0,\"byteLength\":8}},{{\"buffer\":0,\
         \"byteOffset\":8,\"byteLength\":32}},{{\"buffer\":0,\"byteOffset\":40,\"byteLength\":24}}],\
         \"accessors\":[{{\"bufferView\":0,\"componentType\":5126,\"count\":2,\"type\":\"SCALAR\"}},\
         {{\"bufferView\":1,\"componentType\":5126,\"count\":2,\"type\":\"VEC4\"}},{{\"bufferView\":2,\
         \"componentType\":5126,\"count\":2,\"type\":\"VEC3\"}}],\"animations\":[{{\"name\":\"Wave\",\
         \"channels\":[{{\"sampler\":0,\"target\":{{\"node\":4,\"path\":\"rotation\"}}}},{{\"sampler\":1,\
         \"target\":{{\"node\":0,\"path\":\"translation\"}}}}],\"samplers\":[{{\"input\":0,\"output\":1}},\
         {{\"input\":0,\"output\":2}}]}}]}}",
        nodes.join(",")
    );
    let path = dir.path().join("wave.gltf");
    std::fs::write(&path, json).unwrap();
    let clips = clip::read(&path).unwrap();
    assert_eq!(clips.len(), 1);
    let clip = &clips[0];
    assert_eq!((clip.name.as_str(), clip.frames.len()), ("Wave", 31));
    let hand = clip.frames[30][6];
    let at = [hand[0][3], hand[1][3], hand[2][3]];
    assert!(math::distance(at, [0.2, 1.9, 3.0]) < 0.01, "{at:?}");
}
