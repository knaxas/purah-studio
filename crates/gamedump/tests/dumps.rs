use std::{fs, path::Path};

use gamedump::{DumpError, VersionList, inspect, suggest_exefs, suggest_romfs};

const ID_121: &str = "9B4E43650501A4D4489B4BBFDB740F26AF3CF850";

fn fake_dump(root: &Path, code: &str, romfs_id: &str, exefs_id: &str) {
    fs::create_dir_all(root.join("romfs/Pack")).unwrap();
    fs::create_dir_all(root.join("romfs/System")).unwrap();
    fs::create_dir_all(root.join("ExeFS")).unwrap();
    fs::write(
        root.join("romfs/Pack/ZsDic.pack.zs"),
        [0x28, 0xb5, 0x2f, 0xfd, 0],
    )
    .unwrap();
    let mask = format!("JPja\r\nNormal\r\n{code}\r\n{romfs_id}");
    fs::write(root.join("romfs/System/RegionLangMask.txt"), mask).unwrap();
    let mut main = vec![0; 0x100];
    main[..4].copy_from_slice(b"NSO0");
    for i in 0..20 {
        main[0x40 + i] = u8::from_str_radix(&exefs_id[i * 2..i * 2 + 2], 16).unwrap();
    }
    fs::write(root.join("ExeFS/main"), main).unwrap();
}

#[test]
fn recognises_version_and_accepts_parent_folder() {
    let dir = tempfile::Builder::new()
        .prefix("Dümp mit Leer")
        .tempdir()
        .unwrap();
    fake_dump(dir.path(), "121", &ID_121.to_lowercase(), ID_121);
    let dump = inspect(dir.path(), dir.path(), &VersionList::bundled()).unwrap();
    assert_eq!(dump.version, "1.2.1");
    assert!(dump.known);
    assert_eq!(suggest_exefs(&dump.romfs).unwrap(), dump.exefs);
    assert_eq!(suggest_romfs(&dump.exefs).unwrap(), dump.romfs);
}

#[test]
fn unknown_version_is_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let id = "AB".repeat(20);
    fake_dump(dir.path(), "150", &id, &id);
    let dump = inspect(dir.path(), dir.path(), &VersionList::bundled()).unwrap();
    assert_eq!((dump.version.as_str(), dump.known), ("1.5.0", false));
    assert_eq!(dump.build_id, id);
}

#[test]
fn broken_dumps_give_clear_errors() {
    let versions = VersionList::bundled();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(matches!(
        inspect(root, root, &versions),
        Err(DumpError::NoRomfs)
    ));
    fake_dump(
        root,
        "100",
        "082CE09B06E33A123CB1E2770F5F9147709033DB",
        ID_121,
    );
    let error = inspect(root, root, &versions).unwrap_err();
    assert!(
        matches!(&error, DumpError::Mismatch { romfs, exefs } if romfs == "1.0.0" && exefs == "1.2.1")
    );
    fs::write(root.join("ExeFS/main"), b"NSO0").unwrap();
    assert!(matches!(
        inspect(root, root, &versions),
        Err(DumpError::NotNso)
    ));
    fs::write(root.join("romfs/Pack/ZsDic.pack.zs"), b"").unwrap();
    assert!(matches!(
        inspect(root, root, &versions),
        Err(DumpError::BadDictionaries)
    ));
    fs::remove_file(root.join("ExeFS/main")).unwrap();
    assert!(matches!(
        inspect(root, root, &versions),
        Err(DumpError::NoExefs)
    ));
}

#[test]
fn real_dumps() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let versions = VersionList::bundled();
    let root = Path::new(&root);
    let (old, new) = (root.join("Dump_1.0.0"), root.join("Dump_1.2.1"));
    let stamp = |p: &Path| {
        let meta = |f: &str| {
            let m = fs::metadata(p.join(f)).unwrap();
            (m.len(), m.modified().unwrap())
        };
        [
            meta("ExeFS/main"),
            meta("romfs/Pack/ZsDic.pack.zs"),
            meta("romfs/System/RegionLangMask.txt"),
        ]
    };
    let before = [stamp(&old), stamp(&new)];
    assert_eq!(inspect(&old, &old, &versions).unwrap().version, "1.0.0");
    assert_eq!(inspect(&new, &new, &versions).unwrap().version, "1.2.1");
    assert!(matches!(
        inspect(&old, &new, &versions),
        Err(DumpError::Mismatch { .. })
    ));
    assert_eq!(before, [stamp(&old), stamp(&new)]);
}
