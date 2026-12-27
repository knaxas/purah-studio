use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

include!(concat!(env!("OUT_DIR"), "/template.rs"));

const STAMP_FILE: &str = ".stamp";

/// Schrift und Shader der Debug-Anzeige. Im normalen Spiel fehlen sie, mitliefern dürfen wir sie nicht.
pub const TEXT_FILES: [&str; 6] = [
    "Lib/sead/nvn_font/nvn_font.ntx",
    "Lib/sead/nvn_font/nvn_font_jis1_mipmap.xtx",
    "Lib/sead/nvn_font/nvn_font_jis1_tbl.bin",
    "Lib/sead/nvn_font/nvn_font_shader.bin",
    "Lib/sead/nvn_font/nvn_font_shader_jis1_mipmap.bin",
    "Lib/sead/primitive_renderer/primitive_drawer_nvn_shader.bin",
];

/// Legt die eingebaute Vorlage in diesem Ordner ab, falls sie dort fehlt oder alt ist.
pub fn unpack_template(to: &Path) -> io::Result<()> {
    let stamp = to.join(STAMP_FILE);
    if fs::read_to_string(&stamp).is_ok_and(|s| s == STAMP) {
        return Ok(());
    }
    for (name, data) in FILES {
        let path = to.join(name);
        fs::create_dir_all(path.parent().unwrap_or(to))?;
        fs::write(path, data)?;
    }
    fs::write(stamp, STAMP)
}

pub fn has_text_files(romfs: &Path) -> bool {
    TEXT_FILES.iter().all(|f| romfs.join(f).is_file())
}

/// Sucht die Dateien im gewählten Ordner, auch wenn romfs oder Lib selbst gewählt wurde.
pub fn find_text_files(folder: &Path) -> Option<PathBuf> {
    let inside = [folder.to_owned(), folder.join("romfs")];
    let above = folder.ancestors().skip(1).take(3).map(Path::to_owned);
    inside.into_iter().chain(above).find(|p| has_text_files(p))
}

pub fn copy_text_files(from: &Path, romfs: &Path) -> io::Result<()> {
    for file in TEXT_FILES {
        let to = romfs.join(file);
        fs::create_dir_all(to.parent().unwrap_or(romfs))?;
        fs::copy(from.join(file), to)?;
    }
    // make merkt sonst nicht, dass draw.cpp jetzt anders gebaut werden muss
    let draw = romfs.with_file_name("code").join("source/program/draw.cpp");
    if draw.is_file() {
        let file = fs::File::options().append(true).open(draw)?;
        file.set_modified(SystemTime::now())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_unpacked_once() {
        let dir = tempfile::tempdir().unwrap();
        unpack_template(dir.path()).unwrap();
        let main = dir.path().join("code/source/program/main.cpp");
        assert!(main.is_file() && dir.path().join("build.ps1").is_file());
        assert!(FILES.iter().all(|(n, _)| !n.contains("Lib/sead")));
        fs::write(&main, "x").unwrap();
        unpack_template(dir.path()).unwrap();
        assert_eq!(fs::read_to_string(&main).unwrap(), "x");
        fs::write(dir.path().join(STAMP_FILE), "alt").unwrap();
        unpack_template(dir.path()).unwrap();
        assert_ne!(fs::read_to_string(&main).unwrap(), "x");
    }

    #[test]
    fn text_files_are_found_and_copied() {
        let dir = tempfile::tempdir().unwrap();
        let romfs = dir.path().join("other/romfs");
        for file in TEXT_FILES {
            assert!(find_text_files(&dir.path().join("other")).is_none());
            let path = romfs.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        for picked in ["other", "other/romfs", "other/romfs/Lib/sead/nvn_font"] {
            let found = find_text_files(&dir.path().join(picked));
            assert_eq!(found.as_deref(), Some(&*romfs), "{picked}");
        }
        let own = dir.path().join("mod/romfs");
        copy_text_files(&romfs, &own).unwrap();
        assert!(has_text_files(&own));
    }
}
