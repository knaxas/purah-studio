//! Die Geometrie im Spiel ist mit einem eigenen Verfahren gepackt. Das Entpacken macht das
//! getrennte Programm `meshdec`, weil es unter einer anderen Lizenz steht.
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

use crate::{Result, fail};

const NAME: &str = if cfg!(windows) {
    "meshdec.exe"
} else {
    "meshdec"
};

pub fn program() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PURAH_MESHDEC") {
        return Some(path.into());
    }
    let beside = std::env::current_exe().ok()?.parent()?.join(NAME);
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../meshdec/target/release");
    [beside, PathBuf::from(source).join(NAME)]
        .into_iter()
        .find(|path| path.is_file())
}

/// `section` geht ab `FMSH` bis zum Ende der Datei, oder es ist eine ganze `.chunk`-Datei.
pub fn geometry(section: &[u8]) -> Result<Vec<u8>> {
    let Some(program) = program() else {
        return fail(format!(
            "{NAME} is missing. It belongs in the same folder as the editor and unpacks models"
        ));
    };
    let mut command = Command::new(&program);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut run = || {
        let mut child = command.spawn()?;
        let mut input = child.stdin.take().expect("stdin ist umgeleitet");
        // liest erst alles und schreibt dann, da kann sich nichts verhaken
        let sent = input.write_all(section);
        drop(input);
        let output = child.wait_with_output()?;
        if output.status.success() {
            sent?;
        }
        std::io::Result::Ok(output)
    };
    let output = match run() {
        Ok(output) => output,
        Err(e) => return fail(format!("{} did not run: {e}", program.display())),
    };
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        return fail(format!("The mesh cannot be unpacked: {}", text.trim()));
    }
    Ok(output.stdout)
}
