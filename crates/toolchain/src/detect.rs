use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::{Control, Folders, Tool, ToolId, process::run, version_at_least};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Missing,
    Outdated {
        minimum: String,
    },
    Incomplete(String),
    Broken(String),
    /// Gefunden, aber noch nicht wirklich ausprobiert
    Found,
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub state: State,
}

impl Found {
    pub fn is_usable(&self) -> bool {
        matches!(self.state, State::Found | State::Ready)
    }

    /// Ist der Pfad oder die Version anders, zählt der alte Test nicht mehr.
    pub fn signature(&self) -> String {
        let path = self.path.as_deref().unwrap_or(Path::new(""));
        format!(
            "{}|{}",
            path.display(),
            self.version.as_deref().unwrap_or_default()
        )
    }
}

pub struct Detector {
    pub folders: Folders,
    pub overrides: BTreeMap<String, PathBuf>,
    pub tested: BTreeMap<String, String>,
}

impl Detector {
    pub fn detect_all(&self, tools: &[Tool]) -> Vec<Found> {
        std::thread::scope(|scope| {
            let handles: Vec<_> = tools
                .iter()
                .map(|tool| scope.spawn(|| self.detect(tool)))
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| Found {
                        path: None,
                        version: None,
                        state: State::Broken("The check crashed".into()),
                    })
                })
                .collect()
        })
    }

    pub fn detect(&self, tool: &Tool) -> Found {
        let chosen = self.overrides.get(tool.id.key());
        let candidates = match chosen {
            Some(path) => vec![path.clone()],
            None => self.candidates(tool.id),
        };
        let mut best: Option<(PathBuf, Option<String>)> = None;
        for path in candidates {
            let Some(path) = normalize(tool.id, &path) else {
                continue;
            };
            let version = read_version(tool.id, &path);
            let better = match (&best, &version) {
                (None, _) | (Some((_, None)), Some(_)) => true,
                (Some((_, Some(old))), Some(new)) => !version_at_least(old, new),
                _ => false,
            };
            if better {
                best = Some((path, version));
            }
        }
        let Some((path, version)) = best else {
            return match chosen {
                Some(path) => Found {
                    state: State::Broken("The tool was not found at the chosen place".into()),
                    path: Some(path.clone()),
                    version: None,
                },
                None => Found {
                    path: None,
                    version: None,
                    state: State::Missing,
                },
            };
        };
        let mut found = Found {
            path: Some(path.clone()),
            version,
            state: State::Found,
        };
        found.state = self.judge(tool, &path, &found);
        found
    }

    fn judge(&self, tool: &Tool, path: &Path, found: &Found) -> State {
        let runs_itself = !matches!(tool.id, ToolId::Ryujinx | ToolId::Eden);
        let Some(version) = &found.version else {
            return if runs_itself {
                State::Broken("The program does not answer".into())
            } else {
                State::Found
            };
        };
        if let Some(minimum) = &tool.min_version
            && !version_at_least(version, minimum)
        {
            return State::Outdated {
                minimum: minimum.clone(),
            };
        }
        if tool.id == ToolId::Devkitpro {
            for (file, what) in [
                ("libnx/include/switch.h", "libnx"),
                ("tools/bin/elf2nso.exe", "switch-tools"),
                ("msys2/usr/bin/bash.exe", "msys2"),
            ] {
                if !path.join(file).is_file() {
                    return State::Incomplete(format!("{what} is missing"));
                }
            }
        }
        if !tool.packages.is_empty() && !self.packages_ready(tool) {
            return State::Incomplete("Packages are missing".into());
        }
        if tool.id.needs_real_test() && self.tested.get(tool.id.key()) != Some(&found.signature()) {
            return State::Found;
        }
        State::Ready
    }

    fn packages_ready(&self, tool: &Tool) -> bool {
        let python = self.folders.venv_python();
        if !python.is_file() {
            return false;
        }
        let code =
            "import sys; from importlib.metadata import version\nfor p in sys.argv[1:]: version(p)";
        let mut command = Command::new(python);
        command.args(["-I", "-c", code]).args(&tool.packages);
        run(&mut command, &Control::default(), Duration::from_secs(20)).is_ok_and(|o| o.success)
    }

    fn candidates(&self, id: ToolId) -> Vec<PathBuf> {
        let own = self.folders.tools();
        let program_files = dirs_from_env(&["ProgramFiles", "ProgramFiles(x86)"]);
        let local = dirs_from_env(&["LOCALAPPDATA"]);
        let mut out = Vec::new();
        match id {
            ToolId::Devkitpro => {
                out.extend(dirs_from_env(&["DEVKITPRO"]));
                out.push("C:/devkitPro".into());
            }
            ToolId::Clangd => {
                out.extend(on_path("clangd.exe"));
                for dir in &local {
                    out.push(dir.join("Microsoft/WinGet/Links/clangd.exe"));
                    let packages = dir.join("Microsoft/WinGet/Packages");
                    for package in children(&packages, "LLVM.clangd") {
                        search(&package, "clangd.exe", 3, &mut out);
                    }
                }
                out.extend(program_files.iter().map(|d| d.join("LLVM/bin/clangd.exe")));
            }
            ToolId::Jdk => {
                out.extend(dirs_from_env(&["JAVA_HOME"]));
                for dir in &program_files {
                    for vendor in ["Eclipse Adoptium", "Java", "Microsoft", "Zulu"] {
                        out.extend(children(&dir.join(vendor), ""));
                    }
                }
            }
            ToolId::Ghidra => {
                out.extend(dirs_from_env(&["GHIDRA_INSTALL_DIR"]));
                let mut roots = user_dirs();
                roots.extend(program_files);
                roots.extend([own, "C:/".into()]);
                for root in roots {
                    for dir in children(&root, "ghidra") {
                        search(&dir, "ghidraRun.bat", 2, &mut out);
                    }
                }
            }
            ToolId::Python => {
                out.extend(on_path("python.exe"));
                for dir in &local {
                    let root = dir.join("Programs/Python");
                    out.extend(
                        children(&root, "Python3")
                            .iter()
                            .map(|d| d.join("python.exe")),
                    );
                }
                for root in program_files.into_iter().chain(["C:/".into()]) {
                    out.extend(
                        children(&root, "Python3")
                            .iter()
                            .map(|d| d.join("python.exe")),
                    );
                }
            }
            ToolId::Git => {
                out.extend(on_path("git.exe"));
                out.extend(program_files.iter().map(|d| d.join("Git/cmd/git.exe")));
            }
            ToolId::Ryujinx | ToolId::Eden => {
                let exe = format!("{}.exe", id.key());
                let mut roots = user_dirs();
                roots.extend(program_files);
                roots.extend(local.iter().map(|d| d.join("Programs")));
                for root in roots {
                    search(&root, &exe, 3, &mut out);
                }
                // neueste zuerst, viele haben noch ne alte kopie rumliegen
                out.sort_by_key(|p| {
                    std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok())
                });
            }
        }
        let mut seen = BTreeSet::new();
        out.retain(|p| seen.insert(p.to_string_lossy().replace('/', "\\").to_lowercase()));
        out
    }
}

fn normalize(id: ToolId, path: &Path) -> Option<PathBuf> {
    // die python.exe in WindowsApps öffnet nur den store
    if path.components().any(|c| c.as_os_str() == "WindowsApps") {
        return None;
    }
    let marker = match id {
        ToolId::Devkitpro => "devkitA64/bin/aarch64-none-elf-g++.exe",
        ToolId::Jdk => "bin/javac.exe",
        ToolId::Ghidra => "support/analyzeHeadless.bat",
        _ => return path.is_file().then(|| path.to_owned()),
    };
    let dir = if path.is_file() { path.parent()? } else { path };
    // im zip von ghidra steckt der ordner doppelt, und manche wählen support oder bin aus
    if let Some(hit) = dir.ancestors().take(3).find(|d| d.join(marker).is_file()) {
        return Some(hit.to_owned());
    }
    let mut below = children(dir, "");
    let deeper: Vec<_> = below.iter().flat_map(|d| children(d, "")).collect();
    below.extend(deeper);
    below.into_iter().find(|d| d.join(marker).is_file())
}

fn read_version(id: ToolId, path: &Path) -> Option<String> {
    let (program, arg) = match id {
        ToolId::Devkitpro => (
            path.join("devkitA64/bin/aarch64-none-elf-g++.exe"),
            "-dumpfullversion",
        ),
        ToolId::Jdk => (path.join("bin/javac.exe"), "-version"),
        ToolId::Ghidra => {
            return property(path, "application.version");
        }
        ToolId::Ryujinx | ToolId::Eden => return None,
        ToolId::Clangd | ToolId::Python | ToolId::Git => (path.to_owned(), "--version"),
    };
    let output = run(
        Command::new(program).arg(arg),
        &Control::default(),
        Duration::from_secs(15),
    )
    .ok()?;
    output.success.then(|| first_version(&output.text))?
}

pub(crate) fn property(ghidra: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(ghidra.join("Ghidra/application.properties")).ok()?;
    let value = text
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?
        .trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn first_version(text: &str) -> Option<String> {
    let word = text
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.'))?;
    let end = word
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(word.len());
    Some(word[..end].trim_end_matches('.').to_owned())
}

fn dirs_from_env(names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .collect()
}

fn user_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in dirs_from_env(&["USERPROFILE", "OneDrive"]) {
        out.extend(["Documents", "Downloads", "Desktop"].map(|d| base.join(d)));
        out.push(base);
    }
    out
}

fn on_path(exe: &str) -> Vec<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|d| d.join(exe))
        .filter(|p| p.is_file())
        .collect()
}

fn children(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.starts_with(&prefix.to_lowercase())
        })
        .map(|e| e.path())
        .collect()
}

fn search(dir: &Path, file: &str, depth: usize, out: &mut Vec<PathBuf>) {
    let hit = dir.join(file);
    if hit.is_file() {
        out.push(hit);
        return;
    }
    if depth == 0 {
        return;
    }
    for child in children(dir, "") {
        let skip = child.file_name().is_some_and(|n| {
            let n = n.to_string_lossy();
            n.starts_with('.') || n == "node_modules" || n == "target" || n == "AppData"
        });
        if !skip {
            search(&child, file, depth - 1, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_version_numbers() {
        for (text, expected) in [
            ("clangd version 23.1.0 (https://github.com/llvm)", "23.1.0"),
            ("git version 2.53.0.windows.1", "2.53.0"),
            ("javac 25.0.5.1", "25.0.5.1"),
            ("16.1.0\r\n", "16.1.0"),
        ] {
            assert_eq!(first_version(text).as_deref(), Some(expected));
        }
        assert_eq!(first_version("kein Treffer"), None);
    }

    #[test]
    fn ghidra_is_found_from_neighbouring_folders() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("ghidra_12_20261016").join("ghidra_12");
        fs::create_dir_all(real.join("support")).unwrap();
        fs::write(real.join("support/analyzeHeadless.bat"), "").unwrap();
        for chosen in [
            real.clone(),
            real.join("support"),
            dir.path().join("ghidra_12_20261016"),
        ] {
            assert_eq!(normalize(ToolId::Ghidra, &chosen).as_ref(), Some(&real));
        }
    }

    #[test]
    fn wrong_manual_path_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let detector = Detector {
            folders: Folders {
                data: dir.path().into(),
            },
            overrides: [("ghidra".to_owned(), dir.path().to_owned())].into(),
            tested: BTreeMap::new(),
        };
        let list = crate::ToolList::bundled();
        let found = detector.detect(list.get(ToolId::Ghidra).unwrap());
        assert!(matches!(found.state, State::Broken(_)));
    }
}
