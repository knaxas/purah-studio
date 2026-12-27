use std::{
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::Duration,
};

use eframe::egui::Context;
use emulator::gdb::{Gdb, Registers};

#[derive(Clone, Debug)]
pub enum Action {
    Pause,
    Resume,
    Step,
    Thread(String),
    Breakpoint(u64, bool),
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub is_connected: bool,
    pub is_running: bool,
    pub threads: Vec<String>,
    pub thread: String,
    pub registers: Option<Registers>,
    pub backtrace: Vec<u64>,
    pub breakpoints: Vec<u64>,
    /// Modul-Liste vom Stub, noch nicht ausgewertet
    pub modules: String,
    pub error: Option<String>,
    pub ended: bool,
}

/// Der Stub kann sekundenlang auf sich warten lassen, deshalb läuft das in einem eigenen Thread.
pub struct Debugger {
    actions: Sender<Action>,
    state: Arc<Mutex<Snapshot>>,
}

impl Debugger {
    pub fn connect(ctx: &Context, port: u16) -> Self {
        let (actions, inbox) = channel();
        let state = Arc::new(Mutex::new(Snapshot::default()));
        let (shared, ctx) = (state.clone(), ctx.clone());
        thread::spawn(move || {
            let result = session(port, &inbox, &shared, &ctx);
            if let Ok(mut state) = shared.lock() {
                state.ended = true;
                state.is_connected = false;
                state.error = result.err().map(|e| e.to_string());
            }
            ctx.request_repaint();
        });
        Self { actions, state }
    }

    pub fn send(&self, action: Action) {
        let _ = self.actions.send(action);
    }

    pub fn state(&self) -> Snapshot {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

fn look(gdb: &mut Gdb, state: &Mutex<Snapshot>) -> std::io::Result<()> {
    let threads = gdb.threads()?;
    let mut thread = state.lock().map(|s| s.thread.clone()).unwrap_or_default();
    if !threads.contains(&thread) {
        thread = threads.first().cloned().unwrap_or_default();
    }
    if !thread.is_empty() {
        gdb.select_thread(&thread)?;
    }
    let registers = gdb.registers()?;
    let backtrace = gdb.backtrace(&registers)?;
    if let Ok(mut state) = state.lock() {
        state.threads = threads;
        state.thread = thread;
        state.registers = Some(registers);
        state.backtrace = backtrace;
    }
    Ok(())
}

fn session(
    port: u16,
    inbox: &Receiver<Action>,
    state: &Mutex<Snapshot>,
    ctx: &Context,
) -> std::io::Result<()> {
    let mut gdb = Gdb::connect(port)?;
    let modules = gdb.module_info().unwrap_or_default();
    if let Ok(mut state) = state.lock() {
        state.is_connected = true;
        state.modules = modules;
    }
    look(&mut gdb, state)?;
    loop {
        if let Ok(mut state) = state.lock() {
            state.is_running = gdb.is_running;
        }
        ctx.request_repaint();
        let action = loop {
            match inbox.recv_timeout(Duration::from_millis(30)) {
                Ok(action) => break Some(action),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    if gdb.poll_stop()? {
                        break None;
                    }
                }
            }
        };
        let was_running = gdb.is_running;
        match action {
            None => {}
            Some(Action::Pause) if was_running => gdb.pause()?,
            Some(Action::Resume) if !was_running => gdb.resume()?,
            Some(Action::Step) if !was_running => gdb.step()?,
            Some(Action::Thread(id)) => {
                if let Ok(mut state) = state.lock() {
                    state.thread = id;
                }
            }
            Some(Action::Breakpoint(address, on)) => {
                // haltepunkte gehen nur, wenn das spiel steht
                if was_running {
                    gdb.pause()?;
                }
                let result = gdb.set_breakpoint(address, on);
                if let Ok(mut state) = state.lock() {
                    state.error = result.as_ref().err().map(ToString::to_string);
                    state.breakpoints.retain(|b| *b != address);
                    if on && result.is_ok() {
                        state.breakpoints.push(address);
                    }
                }
                if was_running {
                    gdb.resume()?;
                }
            }
            _ => {}
        }
        if !gdb.is_running {
            look(&mut gdb, state)?;
        }
    }
}
