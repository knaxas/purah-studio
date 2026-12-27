use std::{
    fs, io,
    path::{Path, PathBuf},
};

const SETTING: &str = "code/source/program/setting.hpp";
const DEFINE: &str = "#define EXL_MODULE_NAME \"";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModKind {
    Exefs,
    Romfs,
    Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mod {
    pub root: PathBuf,
    pub name: String,
    pub kind: ModKind,
}

impl Mod {
    pub fn open(root: &Path) -> Result<Self, String> {
        let has_code = root.join("build.ps1").is_file() && root.join(SETTING).is_file();
        let has_romfs = root.join("romfs").is_dir();
        let kind = match (has_code, has_romfs) {
            (true, true) => ModKind::Both,
            (true, false) => ModKind::Exefs,
            (false, true) => ModKind::Romfs,
            (false, false) => {
                return Err(format!(
                    "{} is not a mod project: a romfs folder or a build.ps1 with {SETTING} is missing.",
                    root.display()
                ));
            }
        };
        let folder = root.file_name().unwrap_or_default().to_string_lossy();
        let name = if has_code {
            let text = fs::read_to_string(root.join(SETTING))
                .map_err(|e| format!("{SETTING} cannot be read: {e}"))?;
            module_name(&text).ok_or(format!("EXL_MODULE_NAME is missing in {SETTING}"))?
        } else {
            folder.into_owned()
        };
        Ok(Self {
            root: root.to_owned(),
            name,
            kind,
        })
    }

    pub fn has_code(&self) -> bool {
        self.kind != ModKind::Romfs
    }

    pub fn romfs(&self) -> PathBuf {
        self.root.join("romfs")
    }

    /// Der fertige Mod-Ordner nach dem Bauen
    pub fn dist(&self) -> PathBuf {
        self.root.join("dist").join(&self.name)
    }
}

fn module_name(text: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix(DEFINE))?;
    Some(line.split_once('"')?.0.to_owned())
}

pub fn check_name(name: &str) -> Result<(), String> {
    let valid = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_- ".contains(c));
    if name.is_empty() || name.len() > 64 || !valid || name.trim() != name {
        return Err("The name may only contain plain letters, digits, spaces, - and _.".into());
    }
    Ok(())
}

pub fn create_mod(
    parent: &Path,
    name: &str,
    kind: ModKind,
    template: Option<&Path>,
) -> Result<Mod, String> {
    check_name(name)?;
    let root = parent.join(name);
    if root.exists() {
        return Err(format!("{} already exists.", root.display()));
    }
    let error = |e: io::Error| format!("The mod could not be created: {e}");
    if kind == ModKind::Romfs {
        fs::create_dir_all(root.join("romfs")).map_err(error)?;
        return Mod::open(&root);
    }
    let template = template.ok_or("C++ mods need the template, see Settings.")?;
    // erst fertig kopieren, dann umbenennen, sonst bleibt bei nem fehler halber kram liegen
    let temp = parent.join(format!(".{name}.neu"));
    let result = (|| {
        copy_template(template, &temp).map_err(error)?;
        let path = temp.join(SETTING);
        let text = fs::read_to_string(&path).map_err(error)?;
        let old = module_name(&text).ok_or("EXL_MODULE_NAME is missing in the template")?;
        let text = text.replacen(&format!("{DEFINE}{old}\""), &format!("{DEFINE}{name}\""), 1);
        fs::write(path, text).map_err(error)?;
        if kind == ModKind::Both {
            fs::create_dir_all(temp.join("romfs")).map_err(error)?;
        }
        fs::rename(&temp, &root).map_err(error)
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&temp);
        return Err(e);
    }
    Mod::open(&root)
}

pub fn copy_template(from: &Path, to: &Path) -> io::Result<()> {
    copy(from, to, "")
}

fn copy(from: &Path, to: &Path, relative: &str) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = format!("{relative}/{name}");
        let generated = matches!(
            relative.as_str(),
            "/.git" | "/.venv" | "/ghidra" | "/dist" | "/code/build" | "/code/deploy"
        ) || (relative.starts_with("/code/code.")
            && relative.matches('/').count() == 2)
            || name == "__pycache__"
            || relative == "/.stamp";
        if generated {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to.join(&name), &relative)?;
        } else {
            fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}
