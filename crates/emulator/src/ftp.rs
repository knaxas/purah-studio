use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    path::Path,
    time::Duration,
};

use toolchain::Control;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Gerade genug FTP für die Server auf der Switch
pub struct Ftp {
    control: BufReader<TcpStream>,
}

fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let address = (host, port).to_socket_addrs()?.next();
    let address = address.ok_or_else(|| io::Error::other("The address is unknown."))?;
    let stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(stream)
}

impl Ftp {
    pub fn login(host: &str, port: u16, user: &str, password: &str) -> io::Result<Self> {
        let mut ftp = Self {
            control: BufReader::new(connect(host, port)?),
        };
        ftp.reply()?;
        let code = ftp.command(&format!("USER {user}"))?.0;
        if code == 331 {
            ftp.expect(&format!("PASS {password}"))?;
        }
        ftp.expect("TYPE I")?;
        Ok(ftp)
    }

    fn reply(&mut self) -> io::Result<(u16, String)> {
        let mut first = None;
        loop {
            let mut line = String::new();
            if self.control.read_line(&mut line)? == 0 {
                return Err(io::Error::other("The Switch closed the connection."));
            }
            let code: Option<u16> = line.get(..3).and_then(|c| c.parse().ok());
            let first = *first.get_or_insert(code.unwrap_or(0));
            // mehrzeilige antworten enden erst mit „code leerzeichen“
            if code == Some(first) && line.as_bytes().get(3) != Some(&b'-') {
                return Ok((first, line.trim().to_owned()));
            }
        }
    }

    fn command(&mut self, text: &str) -> io::Result<(u16, String)> {
        if text.contains(['\r', '\n']) {
            return Err(io::Error::other("Invalid character in the name."));
        }
        self.control
            .get_mut()
            .write_all(format!("{text}\r\n").as_bytes())?;
        self.reply()
    }

    fn expect(&mut self, text: &str) -> io::Result<String> {
        let (code, reply) = self.command(text)?;
        if code >= 400 || code == 0 {
            return Err(io::Error::other(format!("The Switch says: {reply}")));
        }
        Ok(reply)
    }

    fn store(&mut self, path: &str, source: &Path) -> io::Result<()> {
        let reply = self.expect("PASV")?;
        let numbers = reply
            .split_once('(')
            .and_then(|(_, r)| r.split_once(')'))
            .map_or("", |(n, _)| n);
        let parts: Vec<u16> = numbers.split(',').filter_map(|n| n.parse().ok()).collect();
        let [_, _, _, _, high, low] = parts[..] else {
            return Err(io::Error::other(format!("Unclear answer: {reply}")));
        };
        // die ip aus der antwort ist hinter nem router gern falsch, die vom login stimmt
        let host = self.control.get_ref().peer_addr()?.ip().to_string();
        let mut data = connect(&host, (high << 8) | (low & 0xff))?;
        self.expect(&format!("STOR {path}"))?;
        io::copy(&mut File::open(source)?, &mut data)?;
        data.shutdown(Shutdown::Write)?;
        drop(data);
        let (code, reply) = self.reply()?;
        if code >= 400 {
            return Err(io::Error::other(format!("The Switch says: {reply}")));
        }
        Ok(())
    }

    /// Schiebt einen fertigen Mod nach `/atmosphere/contents/<Titel>`.
    pub fn upload(
        &mut self,
        dist: &Path,
        target: &str,
        control: &Control,
    ) -> Result<usize, String> {
        let files = project::index(dist).map_err(|e| e.to_string())?;
        if files.is_empty() {
            return Err("Please build the mod first.".into());
        }
        let mut made = std::collections::BTreeSet::new();
        for (i, name) in files.iter().enumerate() {
            control.check().map_err(|e| e.to_string())?;
            control.report(name.clone(), Some(i as f32 / files.len() as f32));
            let patch = name.strip_prefix("exefs/").filter(|n| n.ends_with(".ips"));
            let path = match patch {
                // patches gehören nicht zu den mods, sondern in einen eigenen ordner
                Some(file) => {
                    let own = dist.file_name().unwrap_or_default().to_string_lossy();
                    format!("/atmosphere/exefs_patches/{own}/{file}")
                }
                None => format!("{target}/{name}"),
            };
            let ends = path.match_indices('/').map(|(i, _)| i).skip(1);
            for end in ends {
                if made.insert(path[..end].to_owned()) {
                    // gibts den ordner schon, meckert der server, das is ok
                    self.command(&format!("MKD {}", &path[..end]))
                        .map_err(|e| e.to_string())?;
                }
            }
            self.store(&path, &dist.join(name))
                .map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(files.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs, io::Read, net::TcpListener, thread};

    fn server(listener: TcpListener) -> BTreeMap<String, Vec<u8>> {
        let (s, _) = listener.accept().unwrap();
        let mut out = s.try_clone().unwrap();
        let mut files = BTreeMap::new();
        let mut data: Option<TcpListener> = None;
        out.write_all(b"220-Hallo\r\n220 bereit\r\n").unwrap();
        for line in BufReader::new(s).lines() {
            let Ok(line) = line else { break };
            let (command, argument) = line.split_once(' ').unwrap_or((&line, ""));
            let reply = match command {
                "USER" => "331 Passwort".to_owned(),
                "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0").unwrap();
                    let port = l.local_addr().unwrap().port();
                    data = Some(l);
                    format!("227 Passiv (10,0,0,9,{},{})", port >> 8, port & 255)
                }
                "MKD" if argument == "/atmosphere" => "550 gibt es schon".into(),
                "STOR" => {
                    out.write_all(b"150 los\r\n").unwrap();
                    let (mut d, _) = data.take().unwrap().accept().unwrap();
                    let mut content = Vec::new();
                    d.read_to_end(&mut content).unwrap();
                    files.insert(argument.to_owned(), content);
                    "226 fertig".into()
                }
                _ => "200 ok".into(),
            };
            out.write_all(format!("{reply}\r\n").as_bytes()).unwrap();
        }
        files
    }

    #[test]
    fn uploads_a_mod() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || server(listener));
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("romfs/A")).unwrap();
        fs::write(dir.path().join("romfs/A/ü b.bin"), vec![7; 200_000]).unwrap();
        let mut ftp = Ftp::login("127.0.0.1", port, "anonymous", "").unwrap();
        let sent = ftp.upload(dir.path(), "/atmosphere/contents/X", &Control::default());
        assert_eq!(sent, Ok(1));
        drop(ftp);
        let files = server.join().unwrap();
        assert_eq!(
            files["/atmosphere/contents/X/romfs/A/ü b.bin"].len(),
            200_000
        );
    }
}
