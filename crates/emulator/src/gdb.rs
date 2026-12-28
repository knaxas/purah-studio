use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

/// Die Leitung zum GDB-Stub vom Emulator
pub struct Gdb {
    stream: TcpStream,
    buffer: Vec<u8>,
    ready: VecDeque<String>,
    pub is_running: bool,
    /// Welcher Thread zuletzt angehalten hat
    pub stopped: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    Write,
    Read,
    Both,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
}

const TIMEOUT: Duration = Duration::from_secs(5);

fn broken(message: &str) -> io::Error {
    io::Error::other(message.to_owned())
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

impl Gdb {
    pub fn connect(port: u16) -> io::Result<Self> {
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_millis(20)))?;
        let mut gdb = Self {
            stream,
            buffer: Vec::new(),
            ready: VecDeque::new(),
            // beim verbinden hält der stub das spiel an
            is_running: false,
            stopped: None,
        };
        gdb.stream.write_all(b"+")?;
        gdb.command("?")?;
        Ok(gdb)
    }

    fn send(&mut self, text: &str) -> io::Result<()> {
        let sum = text.bytes().fold(0u8, u8::wrapping_add);
        write!(self.stream, "${text}#{sum:02x}")
    }

    fn fill(&mut self) -> io::Result<()> {
        let mut chunk = [0; 0x4000];
        match self.stream.read(&mut chunk) {
            Ok(0) => return Err(broken("The emulator closed the connection.")),
            Ok(n) => self.buffer.extend(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
        while let Some(start) = self.buffer.iter().position(|b| *b == b'$') {
            let Some(len) = self.buffer[start..].iter().position(|b| *b == b'#') else {
                break;
            };
            let end = start + len;
            if self.buffer.len() < end + 3 {
                break;
            }
            let body = String::from_utf8_lossy(&self.buffer[start + 1..end]).into_owned();
            self.buffer.drain(..end + 3);
            self.stream.write_all(b"+")?;
            self.ready.push_back(body);
        }
        Ok(())
    }

    fn packet(&mut self) -> io::Result<String> {
        let start = Instant::now();
        loop {
            if let Some(packet) = self.ready.pop_front() {
                return Ok(packet);
            }
            if start.elapsed() > TIMEOUT {
                return Err(broken("The emulator does not answer."));
            }
            self.fill()?;
        }
    }

    pub fn command(&mut self, text: &str) -> io::Result<String> {
        self.send(text)?;
        self.packet()
    }

    fn expect_ok(&mut self, text: &str) -> io::Result<()> {
        match self.command(text)?.as_str() {
            "OK" => Ok(()),
            "" => Err(broken("The emulator cannot do that.")),
            other => Err(broken(&format!("The emulator reports {other}"))),
        }
    }

    /// Merkt sich den Thread aus sowas wie `T05thread:1f;`
    fn note(&mut self, packet: &str) -> bool {
        if !packet.starts_with(['T', 'S']) {
            return false;
        }
        let thread = packet.split_once("thread:").map(|p| p.1);
        self.stopped = thread.and_then(|t| t.split(';').next()).map(str::to_owned);
        true
    }

    fn wait_stop(&mut self) -> io::Result<()> {
        loop {
            // davor können noch andere pakete kommen
            let packet = self.packet()?;
            if self.note(&packet) {
                return Ok(());
            }
        }
    }

    /// `true`, sobald das Spiel an einem Haltepunkt oder Fehler hängt.
    pub fn poll_stop(&mut self) -> io::Result<bool> {
        if !self.is_running {
            return Ok(false);
        }
        self.fill()?;
        while let Some(packet) = self.ready.pop_front() {
            if self.note(&packet) {
                self.is_running = false;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn pause(&mut self) -> io::Result<()> {
        self.stream.write_all(&[3])?;
        self.wait_stop()?;
        self.is_running = false;
        Ok(())
    }

    pub fn resume(&mut self) -> io::Result<()> {
        self.send("c")?;
        self.is_running = true;
        Ok(())
    }

    pub fn step(&mut self) -> io::Result<()> {
        self.send("s")?;
        self.wait_stop()
    }

    pub fn set_breakpoint(&mut self, address: u64, on: bool) -> io::Result<()> {
        let kind = if on { 'Z' } else { 'z' };
        self.expect_ok(&format!("{kind}0,{address:x},4"))
    }

    /// Hält an, sobald jemand diesen Speicher anfasst. Kann nicht jeder Emulator.
    pub fn set_watch(&mut self, address: u64, len: u64, kind: Watch, on: bool) -> io::Result<()> {
        let sign = if on { 'Z' } else { 'z' };
        let number = match kind {
            Watch::Write => 2,
            Watch::Read => 3,
            Watch::Both => 4,
        };
        self.expect_ok(&format!("{sign}{number},{address:x},{len:x}"))
    }

    /// Fragt den Stub nach seinen Modulen. Kennt er den Befehl nicht, kommt einfach nix zurück.
    pub fn module_info(&mut self) -> io::Result<String> {
        let text: String = "get info".bytes().map(|b| format!("{b:02x}")).collect();
        let mut out = String::new();
        let mut reply = self.command(&format!("qRcmd,{text}"))?;
        // „O“ sind häppchen, danach kommt noch ein OK
        while let Some(part) = reply.strip_prefix('O').filter(|p| *p != "K") {
            out += &String::from_utf8_lossy(&from_hex(part).unwrap_or_default());
            reply = self.packet()?;
        }
        out += &String::from_utf8_lossy(&from_hex(&reply).unwrap_or_default());
        Ok(out)
    }

    pub fn threads(&mut self) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        let mut reply = self.command("qfThreadInfo")?;
        while let Some(ids) = reply.strip_prefix('m') {
            out.extend(ids.split(',').map(str::to_owned));
            reply = self.command("qsThreadInfo")?;
        }
        Ok(out)
    }

    pub fn select_thread(&mut self, id: &str) -> io::Result<()> {
        self.expect_ok(&format!("Hg{id}"))
    }

    pub fn registers(&mut self) -> io::Result<Registers> {
        let reply = self.command("g")?;
        let bytes = from_hex(&reply).filter(|b| b.len() >= 33 * 8);
        let bytes = bytes.ok_or_else(|| broken("The registers arrived incomplete."))?;
        let word =
            |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().expect("8 Bytes"));
        Ok(Registers {
            x: std::array::from_fn(word),
            sp: word(31),
            pc: word(32),
        })
    }

    pub fn read_memory(&mut self, address: u64, len: usize) -> io::Result<Vec<u8>> {
        let reply = self.command(&format!("m{address:x},{len:x}"))?;
        from_hex(&reply)
            .filter(|b| b.len() == len && !reply.starts_with('E'))
            .ok_or_else(|| broken("This memory cannot be read."))
    }

    pub fn write_memory(&mut self, address: u64, data: &[u8]) -> io::Result<()> {
        // manche stubs haben kleine puffer
        for (i, part) in data.chunks(512).enumerate() {
            let hex: String = part.iter().map(|b| format!("{b:02x}")).collect();
            let at = address + i as u64 * 512;
            self.expect_ok(&format!("M{at:x},{:x}:{hex}", part.len()))?;
        }
        Ok(())
    }

    /// 0 bis 30 sind x0 bis x30, 31 ist sp und 32 ist pc.
    pub fn write_register(&mut self, number: usize, value: u64) -> io::Result<()> {
        let hex: String = value
            .to_le_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.expect_ok(&format!("P{number:x}={hex}"))
    }

    /// Wer wen aufgerufen hat, über die Frame-Pointer. Die Adressen zeigen direkt auf den Aufruf.
    pub fn backtrace(&mut self, registers: &Registers) -> io::Result<Vec<u64>> {
        let mut out = vec![registers.pc, registers.x[30].saturating_sub(4)];
        let mut frame = registers.x[29];
        for _ in 0..64 {
            if frame == 0 || frame % 8 != 0 {
                break;
            }
            let Ok(data) = self.read_memory(frame, 16) else {
                break;
            };
            let word = |i: usize| u64::from_le_bytes(data[i..i + 8].try_into().expect("8 Bytes"));
            let (next, caller) = (word(0), word(8));
            if caller == 0 {
                break;
            }
            if out.last() != Some(&(caller - 4)) {
                out.push(caller - 4);
            }
            // der stack wächst nach unten, alles andere wäre ne schleife
            if next <= frame {
                break;
            }
            frame = next;
        }
        Ok(out)
    }
}

impl Drop for Gdb {
    fn drop(&mut self) {
        // sonst bleibt das spiel nach dem trennen eingefroren
        if !self.is_running {
            let _ = self.send("c");
        }
        let _ = self.send("D");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    fn stub(listener: TcpListener) {
        let (mut s, _) = listener.accept().unwrap();
        let mut registers = vec![0u8; 34 * 8];
        registers[29 * 8..30 * 8].copy_from_slice(&0x1000u64.to_le_bytes());
        registers[30 * 8..31 * 8].copy_from_slice(&0x2004u64.to_le_bytes());
        registers[32 * 8..33 * 8].copy_from_slice(&0x3000u64.to_le_bytes());
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let mut data = Vec::new();
        let mut chunk = [0; 512];
        while let Ok(n) = s.read(&mut chunk) {
            if n == 0 {
                break;
            }
            data.extend(&chunk[..n]);
            if data.contains(&3) {
                data.retain(|b| *b != 3);
                s.write_all(b"$OK#9a$T05#b9").unwrap();
            }
            while let Some(start) = data.iter().position(|b| *b == b'$') {
                let Some(end) = data.iter().position(|b| *b == b'#') else {
                    break;
                };
                let command = String::from_utf8(data[start + 1..end].to_vec()).unwrap();
                data.drain(..(end + 3).min(data.len()));
                let reply = match command.as_str() {
                    "?" => "T05".to_owned(),
                    "g" => hex(&registers),
                    "m1000,10" => {
                        hex(&[&0u64.to_le_bytes()[..], &0x4004u64.to_le_bytes()].concat())
                    }
                    "Z0,3000,4" | "Z2,1000,4" | "M1000,2:beef" | "P5=0100000000000000" => {
                        "OK".into()
                    }
                    "qfThreadInfo" => "m1,2".into(),
                    "qsThreadInfo" => "l".into(),
                    "c" | "D" => continue,
                    _ => String::new(),
                };
                // zerstückelt senden, so kommts übers netz auch an
                let packet = format!("+${reply}#00");
                let (a, b) = packet.split_at(packet.len() / 2);
                s.write_all(a.as_bytes()).unwrap();
                s.write_all(b.as_bytes()).unwrap();
            }
        }
    }

    #[test]
    fn talks_to_a_stub() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || stub(listener));
        let mut gdb = Gdb::connect(port).unwrap();
        gdb.set_breakpoint(0x3000, true).unwrap();
        assert!(gdb.set_breakpoint(0x1, true).is_err());
        gdb.resume().unwrap();
        assert!(!gdb.poll_stop().unwrap());
        gdb.pause().unwrap();
        gdb.set_watch(0x1000, 4, Watch::Write, true).unwrap();
        assert!(gdb.set_watch(0x1000, 4, Watch::Read, true).is_err());
        gdb.write_memory(0x1000, &[0xbe, 0xef]).unwrap();
        gdb.write_register(5, 1).unwrap();
        assert_eq!(gdb.threads().unwrap(), ["1", "2"]);
        let registers = gdb.registers().unwrap();
        assert_eq!(registers.pc, 0x3000);
        assert_eq!(gdb.backtrace(&registers).unwrap(), [0x3000, 0x2000, 0x4000]);
    }
}
