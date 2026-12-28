//! Die Geometrie im Spiel ist mit einem eigenen Verfahren gepackt. Das Entpacken macht das
//! getrennte Programm `meshdec`, weil es unter einer anderen Lizenz steht.
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Mutex, OnceLock},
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

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Läuft weiter, weil das Starten viel länger dauert als das Entpacken.
struct Helper {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Helper {
    /// Alte Ausgaben kennen `--stream` nicht und würden ewig warten.
    fn is_possible(program: &Path) -> bool {
        static KNOWN: OnceLock<bool> = OnceLock::new();
        *KNOWN.get_or_init(|| {
            let mut command = command(program);
            command.arg("--version").stdin(Stdio::null());
            let output = command.output();
            output.is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"meshdec "))
        })
    }

    fn start(program: &Path) -> std::io::Result<Self> {
        let mut child = command(program)
            .arg("--stream")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().expect("stdin ist umgeleitet");
        let output = child.stdout.take().expect("stdout ist umgeleitet");
        Ok(Self {
            child,
            input,
            output,
        })
    }

    /// `None` heißt, die Daten sind kaputt.
    fn unpack(&mut self, section: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
        self.input
            .write_all(&(section.len() as u32).to_le_bytes())?;
        self.input.write_all(section)?;
        self.input.flush()?;
        let mut head = [0; 5];
        self.output.read_exact(&mut head)?;
        let size = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        let mut out = vec![0; size as usize];
        self.output.read_exact(&mut out)?;
        Ok((head[0] == 1).then_some(out))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fragt einen, der gerade nichts zu tun hat. `None`, wenn das nicht geklappt hat.
fn ask(program: &Path, section: &[u8]) -> Option<Vec<u8>> {
    static IDLE: Mutex<Vec<Helper>> = Mutex::new(Vec::new());
    if !Helper::is_possible(program) {
        return None;
    }
    let idle = IDLE.lock().unwrap_or_else(|e| e.into_inner()).pop();
    let mut helper = match idle {
        Some(helper) => helper,
        None => Helper::start(program).ok()?,
    };
    let out = helper.unpack(section).ok()?;
    IDLE.lock().unwrap_or_else(|e| e.into_inner()).push(helper);
    out
}

/// `section` geht ab `FMSH` bis zum Ende der Datei, oder es ist eine ganze `.chunk`-Datei.
pub fn geometry(section: &[u8]) -> Result<Vec<u8>> {
    let Some(program) = program() else {
        return fail(format!(
            "{NAME} is missing. It belongs in the same folder as the editor and unpacks models"
        ));
    };
    if let Some(out) = ask(&program, section) {
        return Ok(out);
    }
    // so kommt bei kaputten daten auch die fehlermeldung an
    let mut command = command(&program);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
