use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
    thread::{self, JoinHandle},
};

use project::write_atomic;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Draft {
    pub file: Option<PathBuf>,
    pub game: Option<String>,
    pub text: String,
    /// Alles, was kein Text ist, liegt in einer eigenen Datei daneben.
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Session {
    pub project: Option<PathBuf>,
    #[serde(rename = "draft")]
    pub drafts: Vec<Draft>,
}

/// Hebt ungespeicherte Texte auf. Jedes Fenster hat dafür seinen eigenen Ordner und sperrt ihn ab.
pub struct Recovery {
    dir: PathBuf,
    lock: Option<File>,
    writer: Option<(Sender<Session>, JoinHandle<()>)>,
}

const FILE: &str = "entwurf.toml";

fn blob(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("{index}.bin"))
}

/// Räumt Entwürfe ab der Nummer weg, bei 0 auch die Liste.
fn clear(dir: &Path, from: usize) {
    if from == 0 {
        let _ = fs::remove_file(dir.join(FILE));
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let number = path
            .file_stem()
            .and_then(|s| s.to_str()?.parse::<usize>().ok());
        if path.extension().is_some_and(|e| e == "bin") && number.is_some_and(|n| n >= from) {
            let _ = fs::remove_file(path);
        }
    }
}

impl Recovery {
    /// Findet auch, was von einem abgestürzten Fenster noch übrig ist.
    pub fn open(data: &Path) -> (Option<Self>, Vec<Session>) {
        let root = data.join("wiederherstellung");
        let mut found = Vec::new();
        for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
            let dir = entry.path();
            let Ok(lock) = File::open(dir.join("lock")) else {
                continue;
            };
            // gesperrt heißt, das andere fenster läuft noch
            if lock.try_lock().is_err() {
                continue;
            }
            let text = fs::read_to_string(dir.join(FILE)).unwrap_or_default();
            if let Ok(mut session) = toml::from_str::<Session>(&text)
                && !session.drafts.is_empty()
            {
                for (i, draft) in session.drafts.iter_mut().enumerate() {
                    draft.bytes = fs::read(blob(&dir, i)).ok();
                }
                found.push(session);
            }
            drop(lock);
            clear(&dir, 0);
            let _ = fs::remove_file(dir.join("lock"));
            let _ = fs::remove_dir(dir);
        }
        (Self::start(&root), found)
    }

    fn start(root: &Path) -> Option<Self> {
        let start = std::time::SystemTime::UNIX_EPOCH.elapsed().ok()?.as_nanos();
        let dir = root.join(format!("{}-{start}", std::process::id()));
        fs::create_dir_all(&dir).ok()?;
        let lock = File::create(dir.join("lock")).ok()?;
        lock.try_lock().ok()?;
        let (sender, sessions) = channel::<Session>();
        let own = dir.clone();
        let writer = thread::spawn(move || {
            while let Ok(mut session) = sessions.recv() {
                while let Ok(newer) = sessions.try_recv() {
                    session = newer;
                }
                for (i, draft) in session.drafts.iter().enumerate() {
                    let _ = match &draft.bytes {
                        Some(bytes) => write_atomic(&blob(&own, i), bytes),
                        None => fs::remove_file(blob(&own, i)),
                    };
                }
                if session.drafts.is_empty() {
                    clear(&own, 0);
                } else if let Ok(text) = toml::to_string(&session) {
                    let _ = write_atomic(&own.join(FILE), text.as_bytes());
                    clear(&own, session.drafts.len());
                }
            }
        });
        Some(Self {
            dir,
            lock: Some(lock),
            writer: Some((sender, writer)),
        })
    }

    pub fn store(&self, session: Session) {
        if let Some((sender, _)) = &self.writer {
            let _ = sender.send(session);
        }
    }

    /// Ganz normal zugemacht, also bleibt auch nix zum Wiederherstellen liegen
    pub fn finish(&mut self) {
        if let Some((sender, writer)) = self.writer.take() {
            drop(sender);
            let _ = writer.join();
        }
        self.lock = None;
        clear(&self.dir, 0);
        let _ = fs::remove_file(self.dir.join("lock"));
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crashed_session_is_found_once_and_running_ones_are_left_alone() {
        let data = tempfile::tempdir().unwrap();
        let session = Session {
            project: None,
            drafts: vec![
                Draft {
                    file: Some("C:/Möd/x.cpp".into()),
                    game: None,
                    text: "int x; // \"ü\"\r\n".into(),
                    bytes: None,
                },
                Draft {
                    file: None,
                    game: Some("Sound/x.bwav".into()),
                    text: String::new(),
                    bytes: Some(vec![0, 255, 13, 10]),
                },
            ],
        };
        let (first, found) = Recovery::open(data.path());
        assert!(found.is_empty());
        let mut first = first.unwrap();
        first.store(session.clone());
        let (second, found) = Recovery::open(data.path());
        assert!(found.is_empty());
        second.unwrap().finish();

        // absturz: sperre weg, dateien noch da
        let (sender, writer) = first.writer.take().unwrap();
        drop(sender);
        writer.join().unwrap();
        first.lock = None;
        let (_third, found) = Recovery::open(data.path());
        assert_eq!(found, [session]);
        let (_fourth, found) = Recovery::open(data.path());
        assert!(found.is_empty());
    }
}
