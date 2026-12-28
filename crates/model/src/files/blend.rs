//! `.blend` kann nur Blender selbst richtig lesen, also macht der daraus schnell eine `.glb`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::{Error, Result, fail, figure::Figure, gltf};

const WAIT: Duration = Duration::from_secs(180);

/// `sys.argv` hat hinter `--` den Zielpfad
const SCRIPT: &str = "import bpy, sys; bpy.ops.export_scene.gltf(filepath=sys.argv[-1], \
                      export_format='GLB', export_apply=True, export_animations=False)";

fn program() -> Option<PathBuf> {
    if let Some(own) = std::env::var_os("PURAH_BLENDER").map(PathBuf::from) {
        return own.is_file().then_some(own);
    }
    let name = if cfg!(windows) {
        "blender.exe"
    } else {
        "blender"
    };
    let folders = std::env::var_os("PATH").unwrap_or_default();
    let mut all: Vec<PathBuf> = std::env::split_paths(&folders).collect();
    for base in ["ProgramFiles", "ProgramFiles(x86)"] {
        let Some(base) = std::env::var_os(base).map(PathBuf::from) else {
            continue;
        };
        all.push(base.join("Steam/steamapps/common/Blender"));
        let versions = std::fs::read_dir(base.join("Blender Foundation"));
        let mut own: Vec<PathBuf> = versions
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        // die neuste zuerst, alte können neue dateien nicht lesen
        own.sort();
        all.extend(own.into_iter().rev());
    }
    all.push("/Applications/Blender.app/Contents/MacOS".into());
    let mut all = all.into_iter().map(|f| f.join(name));
    all.find(|p| p.is_file())
}

pub fn read(path: &Path) -> Result<Figure> {
    let Some(program) = program() else {
        return fail(
            "“.blend” files need Blender on this computer. Install it from blender.org, or \
             export the model there as .glb",
        );
    };
    let error = |e: std::io::Error| Error(format!("Blender did not run: {e}"));
    let folder = tempfile::tempdir().map_err(error)?;
    let to = folder.path().join("model.glb");
    let mut command = Command::new(&program);
    // skripte aus der datei selbst haben hier nichts zu suchen
    command
        .args(["--background", "--disable-autoexec"])
        .arg(path)
        .args(["--python-expr", SCRIPT, "--"])
        .arg(&to)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = command.spawn().map_err(error)?;
    let start = Instant::now();
    while child.try_wait().map_err(error)?.is_none() {
        if start.elapsed() > WAIT {
            _ = child.kill();
            _ = child.wait();
            return fail("Blender took too long. Export the model there as .glb");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !to.is_file() {
        return fail("Blender could not export this file. Try to export it there as .glb");
    }
    gltf::figure(&to)
}
