use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Liest ein Log mit, das immer länger wird. Jeder Aufruf gibt nur die neuen Zeilen.
pub struct Follower {
    pub path: PathBuf,
    position: u64,
    rest: Vec<u8>,
}

const CHUNK: u64 = 8 << 20;

impl Follower {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            position: 0,
            rest: Vec::new(),
        }
    }

    pub fn read(&mut self) -> io::Result<Vec<String>> {
        let mut file = File::open(&self.path)?;
        // eden fängt seine logdatei bei jedem start von vorn an
        if file.metadata()?.len() < self.position {
            self.position = 0;
            self.rest.clear();
        }
        file.seek(SeekFrom::Start(self.position))?;
        let read = file.take(CHUNK).read_to_end(&mut self.rest)?;
        self.position += read as u64;
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') else {
            return Ok(Vec::new());
        };
        let rest = self.rest.split_off(end + 1);
        let text = std::mem::replace(&mut self.rest, rest);
        let text = String::from_utf8_lossy(&text);
        Ok(text.lines().map(str::to_owned).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn half_lines_and_restarts_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.log");
        let mut file = File::create(&path).unwrap();
        let mut log = Follower::new(&path);
        write!(file, "eins\nzw").unwrap();
        assert_eq!(log.read().unwrap(), ["eins"]);
        write!(file, "ei\r\n").unwrap();
        assert_eq!(log.read().unwrap(), ["zwei"]);
        assert!(log.read().unwrap().is_empty());
        std::fs::write(&path, "neu\n").unwrap();
        assert_eq!(log.read().unwrap(), ["neu"]);
    }
}
