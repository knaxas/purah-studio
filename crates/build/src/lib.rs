pub mod asm;
pub mod patch;

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use project::{
    Mod, Workspace,
    info::{self, Info},
};
use toolchain::{Control, ToolError, build_lock, remove_subst, run_lines};

pub const TITLE_ID: &str = "0100F2C0115B6000";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub severity: Severity,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub diagnostic: Option<Diagnostic>,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub clean: bool,
    pub ryujinx: bool,
    /// Mod-Ordner von anderen Emulatoren, da kopiert der Editor selbst rein
    pub copy_to: Vec<PathBuf>,
}

pub fn ryujinx_mods() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?).join("Ryujinx");
    let mods = format!("mods/contents/{}", TITLE_ID.to_lowercase());
    base.is_dir().then(|| base.join(mods))
}

pub fn eden_mods() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?).join("eden");
    base.is_dir().then(|| base.join("load").join(TITLE_ID))
}

pub fn build(
    project: &Mod,
    workspace: Option<&Workspace>,
    options: &Options,
    control: &Control,
    mut on_line: impl FnMut(Line),
) -> Result<(), ToolError> {
    let mut say = |text: String| {
        on_line(Line {
            text,
            diagnostic: None,
        });
    };
    if let Some(workspace) = workspace {
        for change in project::connect::connect_all(workspace).map_err(ToolError::Failed)? {
            say(format!("Map: {change}"));
        }
        for path in workspace.repair_models().map_err(ToolError::Failed)? {
            say(format!(
                "Repaired a model that could crash the game: {path}"
            ));
        }
        for change in workspace.update_sizes().map_err(ToolError::Failed)? {
            say(format!("Size table: {change}"));
        }
    }
    let extras = patch::collect(project).map_err(ToolError::Failed)?;
    let mut targets = options.copy_to.clone();
    if project.has_code() {
        run_script(project, options, control, &mut on_line)?;
    } else {
        assemble_romfs(project).map_err(ToolError::io("dist"))?;
    }
    if options.ryujinx {
        targets.extend(ryujinx_mods());
    }
    for (name, data) in extras {
        let path = project.dist().join(name);
        let folder = path.parent().map_or(Ok(()), fs::create_dir_all);
        folder
            .and_then(|()| fs::write(&path, data))
            .map_err(ToolError::io(path.display().to_string()))?;
    }
    for target in targets {
        control.check()?;
        deploy(&project.dist(), &target, &project.name)
            .map_err(ToolError::io(target.display().to_string()))?;
        on_line(Line {
            text: format!("Copied to {}", target.join(&project.name).display()),
            diagnostic: None,
        });
    }
    Ok(())
}

fn run_script(
    project: &Mod,
    options: &Options,
    control: &Control,
    on_line: &mut impl FnMut(Line),
) -> Result<(), ToolError> {
    let _lock = build_lock(control)?;
    let mut command = Command::new("powershell");
    // -File gibt umlaute in der codepage der konsole aus, deswegen utf-8 erzwingen
    let mut script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; & '{}'",
        project
            .root
            .join("build.ps1")
            .display()
            .to_string()
            .replace('\'', "''")
    );
    if options.clean {
        script += " -Clean";
    }
    command
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .current_dir(&project.root);
    let mut errors = 0;
    let result = run_lines(&mut command, control, Duration::from_secs(3600), |text| {
        let diagnostic = parse_diagnostic(text, &project.root);
        if diagnostic
            .as_ref()
            .is_some_and(|d| d.severity == Severity::Error)
        {
            errors += 1;
        }
        on_line(Line {
            text: text.to_owned(),
            diagnostic,
        });
    });
    if result.is_err() {
        remove_subst(&project.root);
    }
    if result? && errors == 0 {
        return Ok(());
    }
    Err(ToolError::Failed(match errors {
        0 => "The build failed, see Output.".into(),
        1 => "The build failed: 1 error.".into(),
        n => format!("The build failed: {n} errors."),
    }))
}

/// make packt keine leerzeichen im pfad, deswegen kommen die fehler vom subst-laufwerk
fn real_path(text: &str, root: &Path) -> Option<PathBuf> {
    let text = text.replace('\\', "/");
    // „X:/code“ aus windows oder „/x/code“ aus der msys-shell
    let drive =
        text.get(1..3) == Some(":/") || text.starts_with('/') && text.get(2..3) == Some("/");
    let relative = if drive {
        text[3..].to_owned()
    } else {
        format!("code/build/{text}")
    };
    let mut path = root.to_owned();
    for part in relative.split('/') {
        match part {
            "." | "" => {}
            ".." => _ = path.pop(),
            part => path.push(part),
        }
    }
    if path.starts_with(root) && path.is_file() {
        return Some(path);
    }
    let direct = PathBuf::from(&text);
    direct.is_file().then_some(direct)
}

pub fn parse_diagnostic(text: &str, root: &Path) -> Option<Diagnostic> {
    let skip = if text.get(1..2) == Some(":") { 2 } else { 0 };
    let end = skip + text.get(skip..)?.find(':')?;
    let (file, mut rest) = (&text[..end], &text[end + 1..]);
    let mut number = || -> Option<usize> {
        let (digits, after) = rest.split_once(':')?;
        let value = digits.parse().ok()?;
        rest = after;
        Some(value)
    };
    let line = number()?;
    let column = number().unwrap_or(1);
    let rest = rest.trim();
    let kinds = [
        ("fatal error: ", Severity::Error),
        ("error: ", Severity::Error),
        ("warning: ", Severity::Warning),
        ("note: ", Severity::Note),
    ];
    let (severity, message) = kinds
        .iter()
        .find_map(|(prefix, s)| Some((*s, rest.strip_prefix(prefix)?)))
        .or_else(|| {
            rest.contains("undefined reference")
                .then_some((Severity::Error, rest))
        })?;
    Some(Diagnostic {
        file: real_path(file, root)?,
        line,
        column,
        severity,
        message: message.to_owned(),
    })
}

fn assemble_romfs(project: &Mod) -> io::Result<()> {
    let dist = project.dist();
    if dist.exists() {
        fs::remove_dir_all(&dist)?;
    }
    copy_dir(&project.romfs(), &dist.join("romfs"))
}

pub fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Tauscht nur den Ordner von diesem Mod aus, die anderen fass ich nicht an.
pub fn deploy(dist: &Path, mods: &Path, name: &str) -> io::Result<()> {
    let target = mods.join(name);
    if name.is_empty() || target.parent() != Some(mods) {
        return Err(io::Error::other("Invalid mod name"));
    }
    fs::create_dir_all(mods)?;
    let new = mods.join(format!(".{name}.neu"));
    let old = mods.join(format!(".{name}.alt"));
    for leftover in [&new, &old] {
        if leftover.exists() {
            fs::remove_dir_all(leftover)?;
        }
    }
    copy_dir(dist, &new)?;
    if target.exists() {
        fs::rename(&target, &old)?;
    }
    if let Err(e) = fs::rename(&new, &target) {
        let _ = fs::rename(&old, &target);
        return Err(e);
    }
    if old.exists() {
        fs::remove_dir_all(old)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Zum Entpacken auf die SD-Karte
    Atmosphere,
    /// Zum Entpacken in den Mod-Ordner von Ryujinx, Eden und anderen
    Emulator,
    /// Projektordner für TKMM, kann man dort aufmachen und weitergeben
    Tkmm,
}

/// ZIP zum Weitergeben. Extras zum Aussuchen liegen als eigene Ordner daneben.
pub fn export_zip(project: &Mod, format: Format, target: &Path) -> io::Result<()> {
    let dist = project.dist();
    if !dist.is_dir() {
        return Err(io::Error::other("Please build the mod first."));
    }
    let info = Info::load(project).map_err(io::Error::other)?;
    let name: String = info
        .name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let choices = info::choices(project);
    let mut folders = vec![(
        dist,
        match format {
            Format::Atmosphere => format!("atmosphere/contents/{TITLE_ID}/"),
            Format::Emulator => format!("{name}/"),
            Format::Tkmm => String::new(),
        },
    )];
    folders.extend(choices.iter().map(|c| {
        let place = match format {
            Format::Atmosphere => format!(
                "Optional/{} - {}/atmosphere/contents/{TITLE_ID}/",
                c.group, c.name
            ),
            Format::Emulator => format!("Optional/{name} - {} - {}/", c.group, c.name),
            Format::Tkmm => format!("options/{}/{}/", c.group, c.name),
        };
        (c.folder.clone(), place)
    }));

    let temp = target.with_extension("zip.tmp");
    let mut zip = zip::ZipWriter::new(fs::File::create(&temp)?);
    let plain = zip::write::SimpleFileOptions::default();
    for (folder, place) in folders {
        for file in project::index(&folder)? {
            let patch = file.starts_with("exefs/") && file.ends_with(".ips");
            let inside = match file.strip_prefix("exefs/") {
                // die konsole sucht patches ganz woanders als der emulator
                Some(file) if patch && format == Format::Atmosphere => {
                    format!("atmosphere/exefs_patches/{name}/{file}")
                }
                _ => format!("{place}{file}"),
            };
            zip.start_file(inside, plain)?;
            io::copy(&mut fs::File::open(folder.join(&file))?, &mut zip)?;
        }
    }
    let picture = info::picture(project);
    if format == Format::Tkmm {
        let mut data = serde_json::json!({
            "Name": info.name,
            "Description": info.description,
            "Version": info.version,
            "Author": info.author,
        });
        if picture.is_some() {
            data["Thumbnail"] = serde_json::json!({ "ThumbnailPath": ".thumbnail" });
        }
        zip.start_file(".tkproj", plain)?;
        let text = serde_json::to_string_pretty(&serde_json::json!({ "Mod": data, "Flags": {} }));
        io::Write::write_all(&mut zip, text?.as_bytes())?;
    } else {
        zip.start_file("README.txt", plain)?;
        let text = format!(
            "{} {}\r\nby {}\r\n\r\n{}\r\n",
            info.name, info.version, info.author, info.description
        );
        io::Write::write_all(&mut zip, text.as_bytes())?;
    }
    if let Some(picture) = picture {
        let own = picture.file_name().unwrap_or_default().to_string_lossy();
        let place = if format == Format::Tkmm {
            ".thumbnail"
        } else {
            &own
        };
        zip.start_file(place, plain)?;
        io::copy(&mut fs::File::open(&picture)?, &mut zip)?;
    }
    zip.finish()?.sync_all()?;
    fs::rename(temp, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::ModKind;

    #[test]
    fn diagnostics_point_to_the_real_file() {
        let dir = tempfile::Builder::new()
            .prefix("Mein Möd ")
            .tempdir()
            .unwrap();
        let file = dir.path().join("code/source/program/main.cpp");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::create_dir_all(dir.path().join("code/build")).unwrap();
        fs::write(&file, "").unwrap();
        for text in [
            "X:/code/source/program/main.cpp:12:5: error: 'x' was not declared",
            "/x/code/source/program/main.cpp:12:5: error: 'x' was not declared",
            "../source/program/main.cpp:12:5: error: 'x' was not declared",
        ] {
            let d = parse_diagnostic(text, dir.path()).unwrap();
            assert_eq!((d.line, d.column, d.severity), (12, 5, Severity::Error));
            assert_eq!(d.file, file);
            assert_eq!(d.message, "'x' was not declared");
        }
        assert!(parse_diagnostic("main.cpp", dir.path()).is_none());
        assert!(parse_diagnostic("make: *** [x] Error 1", dir.path()).is_none());
    }

    #[test]
    fn deploy_only_touches_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        fs::create_dir_all(mods.join("Fremd")).unwrap();
        fs::write(mods.join("Fremd/x"), "fremd").unwrap();
        let root = dir.path().join("Mein Mod");
        fs::create_dir_all(root.join("romfs/A")).unwrap();
        fs::write(root.join("romfs/A/b"), "1").unwrap();
        let project = Mod::open(&root).unwrap();
        assert_eq!(project.kind, ModKind::Romfs);
        let options = Options {
            copy_to: vec![mods.clone()],
            ..Default::default()
        };
        build(&project, None, &options, &Control::default(), |_| {}).unwrap();
        fs::remove_file(root.join("romfs/A/b")).unwrap();
        fs::write(root.join("romfs/A/c"), "2").unwrap();
        build(&project, None, &options, &Control::default(), |_| {}).unwrap();
        assert!(!mods.join("Mein Mod/romfs/A/b").exists());
        assert!(mods.join("Mein Mod/romfs/A/c").exists());
        assert_eq!(fs::read(mods.join("Fremd/x")).unwrap(), b"fremd");
        assert_eq!(fs::read_dir(&mods).unwrap().count(), 2);
        let extra = info::add_choice(&project, "Stufe", "Schwer").unwrap();
        fs::write(extra.join("romfs/d"), "3").unwrap();
        fs::write(root.join("thumbnail.png"), "bild").unwrap();
        let details = Info {
            name: "Mein: Mod".into(),
            author: "Purah".into(),
            ..Info::load(&project).unwrap()
        };
        details.save(&project).unwrap();
        for (format, own, other) in [
            (
                Format::Atmosphere,
                format!("atmosphere/contents/{TITLE_ID}/romfs/A/c"),
                format!("Optional/Stufe - Schwer/atmosphere/contents/{TITLE_ID}/romfs/d"),
            ),
            (
                Format::Emulator,
                "Mein_ Mod/romfs/A/c".into(),
                "Optional/Mein_ Mod - Stufe - Schwer/romfs/d".into(),
            ),
            (
                Format::Tkmm,
                "romfs/A/c".into(),
                "options/Stufe/Schwer/romfs/d".into(),
            ),
        ] {
            let zip = dir.path().join("x.zip");
            export_zip(&project, format, &zip).unwrap();
            let mut zip = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
            assert!(zip.by_name(&own).is_ok(), "{own}");
            assert!(zip.by_name(&other).is_ok(), "{other}");
            if format == Format::Tkmm {
                let text = io::read_to_string(zip.by_name(".tkproj").unwrap()).unwrap();
                let json: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(json["Mod"]["Name"], "Mein: Mod");
                assert!(zip.by_name(".thumbnail").is_ok());
            }
        }
        assert!(deploy(&root, &mods, "../weg").is_err());
    }

    /// Neuer Mod mit Tippfehler: der Fehler zeigt auf die Zeile, und ohne Tippfehler baut er
    #[test]
    fn new_mod_with_typo_is_built() {
        let Some(template) = std::env::var_os("PURAH_TEST_TEMPLATE") else {
            eprintln!("übersprungen: PURAH_TEST_TEMPLATE ist nicht gesetzt");
            return;
        };
        let dir = tempfile::Builder::new()
            .prefix("Möd Test ")
            .tempdir()
            .unwrap();
        let project = project::create_mod(
            dir.path(),
            "Purah Test",
            ModKind::Both,
            Some(Path::new(&template)),
        )
        .unwrap();
        assert_eq!(project.name, "Purah Test");
        let main = project.root.join("code/source/program/main.cpp");
        let good = fs::read_to_string(&main).unwrap();
        let line = good.lines().position(|l| l.contains("s_Frame++;")).unwrap() + 1;
        fs::write(&main, good.replace("s_Frame++;", "s_Frme++;")).unwrap();
        let mods = dir.path().join("mods");
        let options = Options {
            copy_to: vec![mods.clone()],
            ..Default::default()
        };
        let mut found = Vec::new();
        let result = build(&project, None, &options, &Control::default(), |l| {
            found.extend(l.diagnostic);
        });
        assert!(result.is_err());
        let error = found
            .iter()
            .find(|d| d.severity == Severity::Error)
            .unwrap();
        assert_eq!((error.file.clone(), error.line), (main.clone(), line));
        fs::write(&main, good).unwrap();
        build(&project, None, &options, &Control::default(), |_| {}).unwrap();
        assert!(mods.join("Purah Test/exefs/subsdk9").is_file());
    }

    /// Die eingebaute Vorlage muss alleine reichen, mit und ohne Schrift für OnDraw.
    #[test]
    fn built_in_template_builds() {
        if !Path::new("C:/devkitPro/msys2").is_dir() {
            eprintln!("übersprungen: devkitPro fehlt");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let template = dir.path().join("Vorlage");
        project::unpack_template(&template).unwrap();
        let project =
            project::create_mod(dir.path(), "Pur", ModKind::Both, Some(&template)).unwrap();
        assert!(!project.root.join(".stamp").exists());
        let module = |options: &Options| {
            build(&project, None, options, &Control::default(), |_| {}).unwrap();
            fs::read(project.root.join("code/code.elf")).unwrap()
        };
        let has = |data: &[u8], text: &[u8]| data.windows(text.len()).any(|w| w == text);
        let off = b"OnDraw stays off";
        assert!(has(&module(&Options::default()), off));

        // der inhalt ist beim bauen egal, es zählt nur, ob es alle sechs gibt
        let fonts = dir.path().join("fonts");
        for file in project::TEXT_FILES {
            let path = fonts.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        project::copy_text_files(&fonts, &project.romfs()).unwrap();
        assert!(!has(&module(&Options::default()), off));
    }

    /// Alle Funktionen aus dem Easy Mode auf einmal, und das muss mit der echten Vorlage bauen.
    #[test]
    fn easy_functions_compile() {
        let Some(template) = std::env::var_os("PURAH_TEST_TEMPLATE") else {
            eprintln!("übersprungen: PURAH_TEST_TEMPLATE ist nicht gesetzt");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let template = Path::new(&template);
        let project =
            project::create_mod(dir.path(), "Easy", ModKind::Exefs, Some(template)).unwrap();
        for recipe in project::easy::RECIPES {
            // doppelt, damit sich gleiche funktionen nicht beißen
            for _ in 0..2 {
                project::easy::add(&project.root, recipe, &recipe.defaults()).unwrap();
            }
        }
        let mut found = Vec::new();
        let result = build(
            &project,
            None,
            &Options::default(),
            &Control::default(),
            |l| found.extend(l.diagnostic),
        );
        let ours = |d: &&Diagnostic| d.file.ends_with("easy.hpp");
        assert_eq!(found.iter().filter(ours).count(), 0, "{found:?}");
        result.unwrap();
        assert!(project.dist().join("exefs/subsdk9").is_file());
    }
}
