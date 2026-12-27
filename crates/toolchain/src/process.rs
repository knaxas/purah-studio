use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use crate::ToolError;

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub text: String,
    pub fraction: Option<f32>,
}

#[derive(Clone, Default)]
pub struct Control {
    cancelled: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.check().is_err()
    }

    pub fn check(&self) -> Result<(), ToolError> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(ToolError::Cancelled);
        }
        Ok(())
    }

    pub fn report(&self, text: impl Into<String>, fraction: Option<f32>) {
        *self.progress.lock().unwrap() = Progress {
            text: text.into(),
            fraction,
        };
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }
}

pub struct Output {
    pub success: bool,
    pub text: String,
}

impl Output {
    pub fn tail(&self) -> String {
        let lines: Vec<&str> = self.text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(12)..].join("\n")
    }
}

pub fn hide_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub fn run(
    command: &mut Command,
    control: &Control,
    timeout: Duration,
) -> Result<Output, ToolError> {
    let mut text = String::new();
    let success = run_lines(command, control, timeout, |line| {
        text.push_str(line);
        text.push('\n');
    })?;
    Ok(Output { success, text })
}

/// Meldet jede Ausgabezeile sofort, damit man beim Bauen zuschauen kann.
pub fn run_lines(
    command: &mut Command,
    control: &Control,
    timeout: Duration,
    mut on_line: impl FnMut(&str),
) -> Result<bool, ToolError> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = hide_window(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ToolError::io(format!("{name} cannot be started")))?;
    let (sender, lines) = channel();
    let pipes: [Box<dyn Read + Send>; 2] = [
        Box::new(child.stdout.take().expect("stdout ist umgeleitet")),
        Box::new(child.stderr.take().expect("stderr ist umgeleitet")),
    ];
    for pipe in pipes {
        let sender = sender.clone();
        thread::spawn(move || {
            let mut pipe = BufReader::new(pipe);
            let mut line = Vec::new();
            while pipe.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line);
                if sender.send(text.trim_end().to_owned()).is_err() {
                    break;
                }
                line.clear();
            }
        });
    }
    drop(sender);

    let start = Instant::now();
    let mut exited = None;
    loop {
        match lines.recv_timeout(Duration::from_millis(15)) {
            Ok(line) => on_line(&line),
            // enkelprozesse können die pipe offen halten, darauf nicht ewig warten
            Err(RecvTimeoutError::Timeout) => {
                if let Some((success, at)) = exited
                    && Instant::now() > at + Duration::from_millis(500)
                {
                    return Ok(success);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some((success, _)) = exited {
                    return Ok(success);
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        if exited.is_none()
            && let Some(status) = child
                .try_wait()
                .map_err(ToolError::io(format!("{name} was interrupted")))?
        {
            exited = Some((status.success(), Instant::now()));
        }
        let stopped = control.check();
        if exited.is_none() && (stopped.is_err() || start.elapsed() > timeout) {
            kill_tree(&mut child);
            stopped?;
            return Err(ToolError::Failed(format!(
                "{name} did not answer within {} seconds",
                timeout.as_secs()
            )));
        }
    }
}

pub fn kill_tree(child: &mut Child) {
    // kill() trifft nur den direkten prozess, make und gcc laufen sonst weiter
    let pid = child.id().to_string();
    let _ = hide_window(Command::new("taskkill").args(["/T", "/F", "/PID", &pid]))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn cancel_and_timeout_stop_the_process() {
        let ping = || {
            let mut c = Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        };
        let start = Instant::now();
        let result = run(&mut ping(), &Control::default(), Duration::from_millis(200));
        assert!(matches!(result, Err(ToolError::Failed(_))));
        let control = Control::default();
        control.cancel();
        let result = run(&mut ping(), &control, Duration::from_secs(60));
        assert!(matches!(result, Err(ToolError::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
