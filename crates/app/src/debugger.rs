use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::Duration,
};

use eframe::egui::Context;
use emulator::{
    expression::{self, World},
    gdb::{Gdb, Registers, Watch},
};

use crate::live::{self, Live, Wish};

/// Adressen von Symbolen, die in Ausdrücken vorkommen
pub type Names = HashMap<String, u64>;

#[derive(Clone, Debug)]
pub enum Action {
    Pause,
    Resume,
    Step,
    /// Funktionen, die hier aufgerufen werden, laufen am Stück durch
    Over,
    /// Bis die Funktion fertig ist
    Out,
    Thread(String),
    Breakpoint(Breakpoint, bool),
    Watch(u64, u64, Watch, bool),
    /// Ausdrücke, die nach jedem Halt ausgerechnet werden
    Values(Vec<String>, Names),
    /// Ab hier Speicher zeigen, die Adresse ist ein Ausdruck
    Memory(String, Names),
    /// Wunsch ans laufende Spiel, die Zahl ist der Anfang vom Hauptmodul
    Live(u64, Wish),
    Write {
        to: String,
        kind: &'static str,
        value: String,
        names: Names,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Breakpoint {
    pub address: u64,
    /// Leer heißt immer anhalten
    pub condition: String,
    pub names: Names,
    pub hits: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub is_connected: bool,
    pub is_running: bool,
    pub threads: Vec<String>,
    pub thread: String,
    pub registers: Option<Registers>,
    pub backtrace: Vec<u64>,
    pub breakpoints: Vec<Breakpoint>,
    pub watches: Vec<(u64, u64, Watch)>,
    pub values: Vec<(String, Result<String, String>)>,
    pub memory: Option<(u64, Vec<u8>)>,
    /// Modul-Liste vom Stub, noch nicht ausgewertet
    pub modules: String,
    pub live: Option<Live>,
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
            let result = Session::start(port, &shared, &ctx).and_then(|mut s| s.run(&inbox));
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

struct Place<'a> {
    gdb: &'a mut Gdb,
    registers: Registers,
    names: &'a Names,
}

impl World for Place<'_> {
    fn read(&mut self, address: u64, len: usize) -> Result<Vec<u8>, String> {
        let data = self.gdb.read_memory(address, len);
        data.map_err(|_| format!("{address:#x} cannot be read"))
    }

    fn registers(&self) -> &Registers {
        &self.registers
    }

    fn name(&self, name: &str) -> Option<u64> {
        self.names.get(name).copied()
    }
}

struct Session<'a> {
    gdb: Gdb,
    state: &'a Mutex<Snapshot>,
    ctx: &'a Context,
    breakpoints: Vec<Breakpoint>,
    /// Einmaliger Haltepunkt und der kleinste Stackzeiger, bei dem er zählt
    once: Option<(u64, u64)>,
    values: (Vec<String>, Names),
    memory: Option<(String, Names)>,
}

fn is_call(code: u32) -> bool {
    // BL, BLR und die Varianten mit Zeigerprüfung
    code >> 26 == 0b10_0101 || code & 0xfeff_f000 == 0xd63f_0000
}

impl<'a> Session<'a> {
    fn start(port: u16, state: &'a Mutex<Snapshot>, ctx: &'a Context) -> io::Result<Self> {
        let mut gdb = Gdb::connect(port)?;
        let modules = gdb.module_info().unwrap_or_default();
        let session = Self {
            gdb,
            state,
            ctx,
            breakpoints: Vec::new(),
            once: None,
            values: Default::default(),
            memory: None,
        };
        session.update(|s| {
            s.is_connected = true;
            s.modules = modules;
        });
        Ok(session)
    }

    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        if let Ok(mut state) = self.state.lock() {
            change(&mut state);
        }
    }

    fn run(&mut self, inbox: &Receiver<Action>) -> io::Result<()> {
        self.look()?;
        loop {
            let running = self.gdb.is_running;
            self.update(|s| s.is_running = running);
            self.ctx.request_repaint();
            let action = loop {
                match inbox.recv_timeout(Duration::from_millis(30)) {
                    Ok(action) => break Some(action),
                    Err(RecvTimeoutError::Disconnected) => return self.leave(),
                    Err(RecvTimeoutError::Timeout) => {
                        if self.gdb.poll_stop()? && self.is_wanted()? {
                            break None;
                        }
                    }
                }
            };
            if let Some(action) = action {
                self.act(action)?;
            }
            if !self.gdb.is_running {
                self.look()?;
            }
        }
    }

    /// Alles wegräumen, sonst knallt das Spiel nach dem Trennen in einen alten Haltepunkt.
    fn leave(&mut self) -> io::Result<()> {
        if self.gdb.is_running {
            self.gdb.pause()?;
        }
        self.clear_once()?;
        for point in std::mem::take(&mut self.breakpoints) {
            let _ = self.gdb.set_breakpoint(point.address, false);
        }
        let watches = self.state.lock().map(|s| s.watches.clone());
        for (at, len, kind) in watches.unwrap_or_default() {
            let _ = self.gdb.set_watch(at, len, kind, false);
        }
        Ok(())
    }

    fn act(&mut self, action: Action) -> io::Result<()> {
        let was_running = self.gdb.is_running;
        match action {
            Action::Pause => {
                if was_running {
                    self.gdb.pause()?;
                }
                return self.clear_once();
            }
            Action::Values(texts, names) => {
                self.values = (texts, names);
                return Ok(());
            }
            Action::Thread(id) => {
                self.update(|s| s.thread = id);
                return Ok(());
            }
            Action::Memory(text, names) => self.memory = Some((text, names)),
            Action::Resume | Action::Step | Action::Over | Action::Out => {
                if was_running {
                    return Ok(());
                }
                self.update(|s| s.error = None);
                return match action {
                    Action::Resume => self.resume(),
                    Action::Step => self.step(),
                    Action::Over => self.over(),
                    _ => self.out(),
                };
            }
            // der rest geht nur, wenn das spiel steht
            Action::Breakpoint(point, on) => {
                self.halted(was_running, |s| s.breakpoint(point, on))?;
            }
            Action::Watch(at, len, kind, on) => self.halted(was_running, |s| {
                s.gdb.set_watch(at, len, kind, on)?;
                s.update(|s| {
                    s.watches.retain(|w| *w != (at, len, kind));
                    if on {
                        s.watches.push((at, len, kind));
                    }
                });
                Ok(())
            })?,
            Action::Live(base, wish) => {
                let quiet = wish == Wish::Look;
                self.halted(was_running, |s| {
                    let known: Vec<u64> = s.breakpoints.iter().map(|b| b.address).collect();
                    match live::grant(&mut s.gdb, base, &known, wish) {
                        Ok(live) => s.update(|s| {
                            let rupees = s.live.as_ref().and_then(|l| l.rupees);
                            let rupees = live.rupees.or(rupees);
                            s.live = Some(Live { rupees, ..live });
                        }),
                        Err(e) => {
                            if quiet {
                                s.update(|s| s.live = None);
                            }
                            return Err(e);
                        }
                    }
                    Ok(())
                })?;
            }
            Action::Write {
                to,
                kind,
                value,
                names,
            } => self.halted(was_running, |s| s.write(&to, kind, &value, &names))?,
        }
        if was_running && !self.gdb.is_running {
            self.resume()?;
        }
        Ok(())
    }

    /// Fehler vom Stub landen in der Anzeige, die Verbindung bleibt.
    fn halted(
        &mut self,
        was_running: bool,
        work: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        if was_running {
            self.gdb.pause()?;
        }
        let error = work(self).err().map(|e| e.to_string());
        self.update(|s| s.error = error);
        Ok(())
    }

    fn breakpoint(&mut self, point: Breakpoint, on: bool) -> io::Result<()> {
        let known = self.breakpoints.iter().any(|b| b.address == point.address);
        if known != on {
            self.gdb.set_breakpoint(point.address, on)?;
        }
        self.breakpoints.retain(|b| b.address != point.address);
        if on {
            self.breakpoints.push(point);
        }
        self.show_breakpoints();
        Ok(())
    }

    fn show_breakpoints(&self) {
        let points = self.breakpoints.clone();
        self.update(|s| s.breakpoints = points);
    }

    /// Einen Befehl weiter. Ein Haltepunkt genau hier muss dafür kurz weg.
    fn step(&mut self) -> io::Result<()> {
        let pc = self.gdb.registers()?.pc;
        let here = self.breakpoints.iter().any(|b| b.address == pc);
        if here {
            self.gdb.set_breakpoint(pc, false)?;
        }
        let result = self.gdb.step();
        if here {
            self.gdb.set_breakpoint(pc, true)?;
        }
        result
    }

    fn resume(&mut self) -> io::Result<()> {
        let pc = self.gdb.registers()?.pc;
        if self.breakpoints.iter().any(|b| b.address == pc) {
            self.step()?;
        }
        self.gdb.resume()
    }

    fn run_to(&mut self, address: u64, sp: u64) -> io::Result<()> {
        self.clear_once()?;
        if !self.breakpoints.iter().any(|b| b.address == address) {
            self.gdb.set_breakpoint(address, true)?;
        }
        self.once = Some((address, sp));
        self.resume()
    }

    fn over(&mut self) -> io::Result<()> {
        let registers = self.gdb.registers()?;
        let code = self.gdb.read_memory(registers.pc, 4)?;
        let code = u32::from_le_bytes([code[0], code[1], code[2], code[3]]);
        if is_call(code) {
            self.run_to(registers.pc + 4, registers.sp)
        } else {
            self.step()
        }
    }

    fn out(&mut self) -> io::Result<()> {
        let registers = self.gdb.registers()?;
        let calls = self.gdb.backtrace(&registers)?;
        // am anfang einer funktion steht der aufrufer nur in x30, später liegt er im stack
        let frame = self.gdb.read_memory(registers.x[29], 16).ok();
        let saved = frame.map(|f| u64::from_le_bytes(std::array::from_fn(|i| f[8 + i])));
        let target = match saved {
            Some(v) if calls.contains(&v.wrapping_sub(4)) && registers.x[29] >= registers.sp => {
                let fresh = self.is_fresh(registers.pc);
                if fresh { registers.x[30] } else { v }
            }
            _ => registers.x[30],
        };
        self.run_to(target, registers.sp)
    }

    /// Steht das Spiel noch vor dem Befehl, der x29 und x30 sichert?
    fn is_fresh(&mut self, pc: u64) -> bool {
        let Ok(code) = self.gdb.read_memory(pc, 32) else {
            return false;
        };
        let codes = code
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c));
        for code in codes {
            // STP x29, x30, [sp, …]
            if code & 0x7fff == 0x7bfd && matches!(code >> 22, 0x2a4 | 0x2a6) {
                return true;
            }
            // LDP x29, x30: hier wird schon wieder aufgeräumt
            if code & 0x7fff == 0x7bfd && matches!(code >> 22, 0x2a3 | 0x2a5) {
                return false;
            }
            // RET oder ein sprung, also ist der anfang schon vorbei
            if code == 0xd65f_03c0 || is_call(code) || code >> 26 == 0b00_0101 {
                return code == 0xd65f_03c0;
            }
        }
        false
    }

    fn clear_once(&mut self) -> io::Result<()> {
        let Some((address, _)) = self.once.take() else {
            return Ok(());
        };
        if !self.breakpoints.iter().any(|b| b.address == address) {
            self.gdb.set_breakpoint(address, false)?;
        }
        Ok(())
    }

    fn select(&mut self) -> io::Result<()> {
        if let Some(thread) = self.gdb.stopped.clone()
            && self.gdb.select_thread(&thread).is_ok()
        {
            self.update(|s| s.thread = thread);
        }
        Ok(())
    }

    /// Soll das Spiel hier wirklich stehen bleiben? Wenn nicht, läuft es gleich weiter.
    fn is_wanted(&mut self) -> io::Result<bool> {
        self.select()?;
        let registers = self.gdb.registers()?;
        let pc = registers.pc;
        let mut wanted = true;
        if let Some(i) = self.breakpoints.iter().position(|b| b.address == pc) {
            let point = self.breakpoints[i].clone();
            if !point.condition.trim().is_empty() {
                let mut place = Place {
                    gdb: &mut self.gdb,
                    registers: registers.clone(),
                    names: &point.names,
                };
                match expression::evaluate(&point.condition, &mut place) {
                    Ok(value) => wanted = value.is_true(),
                    Err(e) => self.update(|s| s.error = Some(format!("Condition: {e}"))),
                }
            }
            if wanted {
                self.breakpoints[i].hits += 1;
                self.show_breakpoints();
            }
        }
        match self.once {
            Some((address, sp)) if address == pc => {
                // tiefer im stack ist das ein anderer aufruf von der gleichen funktion
                let done = registers.sp >= sp;
                let own = self.breakpoints.iter().any(|b| b.address == pc);
                if done || own && wanted {
                    self.clear_once()?;
                    return Ok(true);
                }
                self.gdb.set_breakpoint(pc, false)?;
                self.gdb.step()?;
                self.gdb.set_breakpoint(pc, true)?;
                self.gdb.resume()?;
                Ok(false)
            }
            _ if wanted => {
                self.clear_once()?;
                Ok(true)
            }
            _ => {
                self.resume()?;
                Ok(false)
            }
        }
    }

    fn write(&mut self, to: &str, kind: &str, value: &str, names: &Names) -> io::Result<()> {
        let registers = self.gdb.registers()?;
        let mut place = Place {
            gdb: &mut self.gdb,
            registers: registers.clone(),
            names,
        };
        let value = expression::evaluate(value, &mut place).map_err(io::Error::other)?;
        let to = to.trim();
        if expression::register(&registers, to).is_some() {
            let number = match to {
                "sp" => 31,
                "pc" => 32,
                "lr" => 30,
                _ => to[1..].parse().unwrap_or(0),
            };
            return self.gdb.write_register(number, value.int() as u64);
        }
        let address = expression::evaluate(to, &mut place).map_err(io::Error::other)?;
        let bytes = expression::encode(kind, value);
        self.gdb.write_memory(address.int() as u64, &bytes)
    }

    fn look(&mut self) -> io::Result<()> {
        let threads = self.gdb.threads()?;
        let thread = self.state.lock().map(|s| s.thread.clone());
        let mut thread = thread.unwrap_or_default();
        if !threads.contains(&thread) {
            thread = threads.first().cloned().unwrap_or_default();
        }
        if !thread.is_empty() {
            self.gdb.select_thread(&thread)?;
        }
        let registers = self.gdb.registers()?;
        let backtrace = self.gdb.backtrace(&registers)?;
        let mut values = Vec::new();
        for text in &self.values.0 {
            let mut place = Place {
                gdb: &mut self.gdb,
                registers: registers.clone(),
                names: &self.values.1,
            };
            let value = expression::evaluate(text, &mut place);
            values.push((text.clone(), value.map(|v| v.to_string())));
        }
        let mut memory = None;
        let mut error = None;
        if let Some((text, names)) = &self.memory {
            let mut place = Place {
                gdb: &mut self.gdb,
                registers: registers.clone(),
                names,
            };
            let data = expression::evaluate(text, &mut place)
                .map(|v| v.int() as u64)
                .and_then(|at| Ok((at, place.read(at, 256)?)));
            match data {
                Ok(data) => memory = Some(data),
                Err(e) => error = Some(format!("Memory: {e}")),
            }
        }
        self.update(|state| {
            state.threads = threads;
            state.thread = thread;
            state.registers = Some(registers);
            state.backtrace = backtrace;
            state.values = values;
            state.memory = memory;
            if error.is_some() {
                state.error = error;
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeSet,
        io::{Read, Write},
        net::TcpListener,
        time::Instant,
    };

    /// Winziges Programm: 1000 zählt x0 hoch, 1008 ruft 2000 auf, 1010 springt zurück nach 1000.
    struct Machine {
        registers: [u64; 34],
        points: BTreeSet<u64>,
        memory: HashMap<u64, u8>,
    }

    impl Machine {
        fn code(at: u64) -> u32 {
            match at {
                0x1008 => 0x9400_0000 | ((0x2000 - 0x1008) / 4),
                0x2008 => 0xd65f_03c0,
                _ => 0xd503_201f,
            }
        }

        fn step(&mut self) {
            let pc = self.registers[32];
            self.registers[32] = match pc {
                0x1000 => {
                    self.registers[0] += 1;
                    0x1004
                }
                0x1008 => {
                    self.registers[30] = 0x100c;
                    0x2000
                }
                0x1010 => 0x1000,
                0x2008 => self.registers[30],
                _ => pc + 4,
            };
        }

        fn answer(&mut self, command: &str) -> Option<String> {
            let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let number = |t: &str| u64::from_str_radix(t, 16).unwrap();
            let (first, rest) = command.split_at(1);
            Some(match first {
                "?" => "T05thread:1;".into(),
                "g" => hex(&self.registers.map(u64::to_le_bytes).concat()),
                "Z" | "z" if rest.starts_with('0') => {
                    let at = number(rest.split(',').nth(1).unwrap());
                    if first == "Z" {
                        self.points.insert(at);
                    } else {
                        assert!(self.points.remove(&at), "{at:x} gab es nicht");
                    }
                    "OK".into()
                }
                "s" => {
                    self.step();
                    "T05thread:1;".into()
                }
                "c" => {
                    for _ in 0..100_000 {
                        // echte stubs bleiben auf dem haltepunkt kleben
                        if self.points.contains(&self.registers[32]) {
                            return Some("T05thread:1;".into());
                        }
                        self.step();
                    }
                    // ohne haltepunkte läuft es halt einfach
                    return None;
                }
                "m" => {
                    let (at, len) = rest.split_once(',').unwrap();
                    let bytes = (0..number(len)).map(|i| {
                        let at = number(at) + i;
                        let code = Self::code(at & !3).to_le_bytes()[(at & 3) as usize];
                        self.memory.get(&at).copied().unwrap_or(code)
                    });
                    hex(&bytes.collect::<Vec<_>>())
                }
                "M" => {
                    let (place, data) = rest.split_once(':').unwrap();
                    let at = number(place.split(',').next().unwrap());
                    for i in 0..data.len() / 2 {
                        let byte = number(&data[i * 2..i * 2 + 2]) as u8;
                        self.memory.insert(at + i as u64, byte);
                    }
                    "OK".into()
                }
                "P" => {
                    let (n, value) = rest.split_once('=').unwrap();
                    self.registers[number(n) as usize] = number(value).swap_bytes();
                    "OK".into()
                }
                "H" => "OK".into(),
                "D" => return None,
                _ if command == "qfThreadInfo" => "m1".into(),
                _ if command == "qsThreadInfo" => "l".into(),
                _ => String::new(),
            })
        }
    }

    fn stub(listener: TcpListener) -> BTreeSet<u64> {
        let mut machine = Machine {
            registers: [0; 34],
            points: BTreeSet::new(),
            memory: HashMap::new(),
        };
        machine.registers[31] = 0x8000;
        machine.registers[32] = 0x1000;
        let (mut stream, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut chunk = [0; 512];
        while let Ok(n) = stream.read(&mut chunk) {
            if n == 0 {
                break;
            }
            data.extend(&chunk[..n]);
            while let Some(end) = data.iter().position(|b| *b == b'#') {
                if data.len() < end + 3 {
                    break;
                }
                let start = data.iter().position(|b| *b == b'$').unwrap();
                let command = String::from_utf8(data[start + 1..end].to_vec()).unwrap();
                data.drain(..end + 3);
                if let Some(reply) = machine.answer(&command) {
                    write!(stream, "+${reply}#00").unwrap();
                }
            }
        }
        machine.points
    }

    #[test]
    fn steps_conditions_and_memory_work_together() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let machine = thread::spawn(move || stub(listener));
        let debugger = Debugger::connect(&Context::default(), port);
        let wait = |what: &str, done: &dyn Fn(&Snapshot) -> bool| {
            let start = Instant::now();
            loop {
                let state = debugger.state();
                assert!(!state.ended, "{what}: {:?}", state.error);
                if !state.is_running && state.registers.is_some() && done(&state) {
                    return state;
                }
                assert!(start.elapsed().as_secs() < 10, "{what}: {state:?}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let at = |pc: u64| move |s: &Snapshot| s.registers.as_ref().is_some_and(|r| r.pc == pc);
        debugger.send(Action::Values(
            vec!["x0 + eins".into()],
            Names::from([("eins".into(), 1)]),
        ));
        debugger.send(Action::Step);
        wait("schritt", &at(0x1004));
        let point = Breakpoint {
            address: 0x1008,
            condition: "x0 == 5".into(),
            ..Breakpoint::default()
        };
        debugger.send(Action::Breakpoint(point.clone(), true));
        debugger.send(Action::Resume);
        let state = wait("bedingung", &at(0x1008));
        assert_eq!(state.registers.unwrap().x[0], 5);
        assert_eq!(state.values[0].1, Ok("6".into()));
        assert_eq!(state.breakpoints[0].hits, 1);

        debugger.send(Action::Over);
        wait("drüber", &at(0x100c));
        debugger.send(Action::Write {
            to: "x0".into(),
            kind: "u32",
            value: "3".into(),
            names: Names::new(),
        });
        wait("register", &|s| {
            s.registers.as_ref().is_some_and(|r| r.x[0] == 3)
        });
        debugger.send(Action::Breakpoint(point, false));
        let inner = Breakpoint {
            address: 0x2004,
            ..Breakpoint::default()
        };
        debugger.send(Action::Breakpoint(inner, true));
        debugger.send(Action::Resume);
        wait("innen", &at(0x2004));
        debugger.send(Action::Out);
        wait("raus", &at(0x100c));

        debugger.send(Action::Write {
            to: "0x3000".into(),
            kind: "f32",
            value: "1.5".into(),
            names: Names::new(),
        });
        debugger.send(Action::Memory("0x3000".into(), Names::new()));
        let state = wait("speicher", &|s| s.memory.is_some());
        assert_eq!(state.memory.unwrap().1[..4], 1.5f32.to_le_bytes());
        debugger.send(Action::Watch(0x3000, 4, Watch::Write, true));
        wait("beobachten", &|s| s.error.is_some());
        drop(debugger);
        assert!(machine.join().unwrap().is_empty(), "alte haltepunkte übrig");
    }
}
