use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread::available_parallelism,
    time::Duration,
};

use crate::{Control, ToolError, run_lines};

const SCRIPT: &str = include_str!("../../../data/ghidra/PurahExport.java");

pub struct Analysis<'a> {
    pub ghidra: &'a Path,
    pub jdk: Option<&'a Path>,
    pub elf: &'a Path,
    pub symbols: Option<&'a Path>,
    /// Hier landet alles von Ghidra: Projekt, Funktionsliste und C-Code
    pub folder: &'a Path,
    /// Zum Testen: nur so viele Teile dekompilieren
    pub limit: Option<usize>,
}

/// Lässt Ghidra im Hintergrund laufen. Bricht man ab, geht es später mit dem Rest weiter.
pub fn analyze(job: &Analysis<'_>, control: &Control) -> Result<PathBuf, ToolError> {
    let error = |e: std::io::Error| ToolError::io("Folder for the analysis")(e);
    let scripts = job.folder.join("scripts");
    let output = job.folder.join("code");
    fs::create_dir_all(&scripts).map_err(error)?;
    fs::write(scripts.join("PurahExport.java"), SCRIPT).map_err(error)?;
    let name = job.elf.file_name().unwrap_or_default();
    let done = job.folder.join("analysiert");
    let threads = available_parallelism().map_or(4, |n| n.get().saturating_sub(2).max(1));

    let mut command = Command::new(job.ghidra.join("support/analyzeHeadless.bat"));
    command.arg(job.folder).arg("spiel");
    if done.exists() {
        command.arg("-process").arg(name).arg("-noanalysis");
    } else {
        command.arg("-import").arg(job.elf).arg("-overwrite");
    }
    command
        .args(["-max-cpu", &threads.to_string()])
        .arg("-scriptPath")
        .arg(&scripts)
        .args(["-postScript", "PurahExport.java"])
        .arg(&output)
        .arg(threads.to_string());
    match job.symbols {
        Some(table) => command.arg(table),
        None => command.arg("-"),
    };
    if let Some(limit) = job.limit {
        command.arg(limit.to_string());
    }
    command.env("GHIDRA_HEADLESS_MAXMEM", "8G");
    if let Some(jdk) = job.jdk {
        command.env("JAVA_HOME", jdk);
    }
    control.report("Ghidra is reading the game, this takes a while", None);
    let mut tail = Vec::new();
    let mut finished = false;
    let day = Duration::from_secs(24 * 3600);
    run_lines(&mut command, control, day, |line| {
        if let Some((_, progress)) = line.split_once("PURAH ") {
            let progress = progress.split_whitespace().next().unwrap_or_default();
            if let Some((a, b)) = progress.split_once('/')
                && let (Ok(a), Ok(b)) = (a.parse::<f32>(), b.parse::<f32>())
            {
                finished = a == b;
                control.report(format!("Translating code, part {a} of {b}"), Some(a / b));
            }
        }
        if line.contains("REPORT: Analysis succeeded") {
            control.report("Analysis finished, translating code", None);
        }
        tail.push(line.to_owned());
        if tail.len() > 200 {
            tail.drain(..100);
        }
    })?;
    if tail
        .iter()
        .any(|l| l.contains("Import succeeded") || l.contains("Save succeeded"))
        || finished
    {
        fs::write(&done, "").map_err(error)?;
    }
    let index = output.join("functions.tsv");
    if finished && index.is_file() {
        return Ok(index);
    }
    let last = tail.iter().rev().filter(|l| !l.trim().is_empty()).take(8);
    let last: Vec<&str> = last.map(String::as_str).collect();
    let last: Vec<&str> = last.into_iter().rev().collect();
    Err(ToolError::Failed(format!(
        "Ghidra did not finish:\n{}",
        last.join("\n")
    )))
}
