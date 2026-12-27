use std::{env, fs, io, path::Path, process::Command, time::Duration};

use crate::{
    Control, ToolError, ToolId,
    process::{hide_window, run},
};

const TEST_CODE: &str =
    "#include <switch.h>\nextern \"C\" int purah_test() { return MAKEHOSVERSION(1, 0, 0); }\n";
/// Probiert ein Werkzeug wirklich aus. `template` ist ein Mod-Gerüst mit `build.ps1`.
pub fn verify(
    id: ToolId,
    path: &Path,
    jdk: Option<&Path>,
    template: Option<&Path>,
    control: &Control,
) -> Result<String, ToolError> {
    match (id, template) {
        (ToolId::Devkitpro, Some(template)) => trial_build(path, template, control),
        (ToolId::Devkitpro, None) => compile_snippet(path, control),
        (ToolId::Ghidra, _) => start_ghidra(path, jdk, control),
        _ => Ok("Answers".into()),
    }
}

fn trial_build(devkitpro: &Path, template: &Path, control: &Control) -> Result<String, ToolError> {
    let script = template.join("build.ps1");
    if !script.is_file() {
        return Err(ToolError::Failed(format!(
            "The template has no build.ps1: {}",
            template.display()
        )));
    }
    let temp = tempfile::Builder::new()
        .prefix("purah-probebau-")
        .tempdir()
        .map_err(ToolError::io("Temp folder"))?;
    let copy = temp.path().join("mod");
    control.report("Copying template", None);
    project::copy_template(template, &copy).map_err(ToolError::io("Template"))?;
    let _lock = build_lock(control)?;
    control.report("Test build running", None);
    let mut command = Command::new("powershell");
    command
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(copy.join("build.ps1"))
        .env("DEVKITPRO", devkitpro)
        .current_dir(&copy);
    let result = run(&mut command, control, Duration::from_secs(600));
    if result.is_err() {
        remove_subst(&copy);
    }
    let output = result?;
    if !output.success || !copy.join("code/deploy/subsdk9").is_file() {
        return Err(ToolError::Failed(format!(
            "The test build failed:\n{}",
            output.tail()
        )));
    }
    Ok("Test build of the template succeeded".into())
}

/// Lässt immer nur einen Bau laufen, auch bei zwei offenen Fenstern. Sonst greifen sich zwei
/// build.ps1 denselben Laufwerksbuchstaben und bauen im falschen Mod.
pub fn build_lock(control: &Control) -> Result<fs::File, ToolError> {
    let path = std::env::temp_dir().join("purah-studio-build.lock");
    let file = fs::File::create(path).map_err(ToolError::io("Temp folder"))?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) => {
                control.report("Waiting for another build to finish", None);
                control.check()?;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(fs::TryLockError::Error(e)) => return Err(ToolError::io("Temp folder")(e)),
        }
    }
}

/// build.ps1 räumt ihr subst selbst auf, aber nicht wenn sie abgeschossen wird
pub fn remove_subst(folder: &Path) {
    let Ok(output) = hide_window(&mut Command::new("subst")).output() else {
        return;
    };
    let folder = folder.to_string_lossy().to_lowercase();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some((drive, target)) = line.split_once("=>")
            && target.trim().to_lowercase() == folder
        {
            let letter: String = drive.chars().take(2).collect();
            let _ = hide_window(Command::new("subst").args([&letter, "/d"])).status();
        }
    }
}

fn compile_snippet(devkitpro: &Path, control: &Control) -> Result<String, ToolError> {
    control.report("Compiling test file", None);
    let temp = tempfile::tempdir().map_err(ToolError::io("Temp folder"))?;
    let source = temp.path().join("test.cpp");
    fs::write(&source, TEST_CODE).map_err(ToolError::io("Test file"))?;
    let elf = temp.path().join("test.elf");
    let mut gcc = Command::new(devkitpro.join("devkitA64/bin/aarch64-none-elf-g++.exe"));
    gcc.args(["-std=gnu++23", "-march=armv8-a+crc+crypto", "-D__SWITCH__"])
        .args(["-fPIE", "-nostdlib", "-Wl,-e,purah_test"])
        .arg("-I")
        .arg(devkitpro.join("libnx/include"))
        .arg(&source)
        .arg("-o")
        .arg(&elf);
    let output = run(&mut gcc, control, Duration::from_secs(60))?;
    if !output.success {
        return Err(ToolError::Failed(format!(
            "The compiler reports an error:\n{}",
            output.tail()
        )));
    }
    Ok("Test file compiled (choose a template for a real test build)".into())
}

fn start_ghidra(ghidra: &Path, jdk: Option<&Path>, control: &Control) -> Result<String, ToolError> {
    control.report("Starting Ghidra", None);
    let Some(jdk) = jdk else {
        return Err(ToolError::Failed(
            "Ghidra needs a JDK. Please install Java first.".into(),
        ));
    };
    let mut path = jdk.join("bin").into_os_string();
    path.push(";");
    path.push(env::var_os("PATH").unwrap_or_default());
    let mut command = Command::new(ghidra.join("support/analyzeHeadless.bat"));
    command.env("JAVA_HOME", jdk).env("PATH", path);
    // ohne argumente zeigt er nur die hilfe, mehr brauchts nicht als beweis
    let output = run(&mut command, control, Duration::from_secs(90))?;
    if output.text.contains("project_location") {
        return Ok("Starts".into());
    }
    let error = io::Error::other(output.tail());
    Err(ToolError::io("Ghidra does not start")(error))
}
