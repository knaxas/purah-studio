//! WebM, davon nur die Eckdaten. Abspielen kann das ein richtiger Player besser.
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{Error, Result, fail, slice};

/// Was `ffmpeg` alles umwandeln kann, steht so auch im Dateidialog
pub const ENDINGS: [&str; 8] = ["webm", "mp4", "mkv", "mov", "avi", "m4v", "wmv", "gif"];

fn program() -> Option<PathBuf> {
    if let Some(own) = std::env::var_os("PURAH_FFMPEG").map(PathBuf::from) {
        return own.is_file().then_some(own);
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let folders = std::env::var_os("PATH").unwrap_or_default();
    let mut all = std::env::split_paths(&folders).map(|f| f.join(name));
    all.find(|p| p.is_file())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Video {
    pub width: u64,
    pub height: u64,
    pub seconds: f64,
    /// Einer pro Spur, zum Beispiel `V_VP9`
    pub codecs: Vec<String>,
    scale: u64,
}

fn number(data: &[u8], at: usize, keep_marker: bool) -> Result<(u64, usize)> {
    let first = slice(data, at, 1)?[0];
    let size = first.leading_zeros() as usize + 1;
    if size > 8 {
        return fail("The video file is damaged");
    }
    let mut value = u64::from(first);
    if !keep_marker {
        value &= (1u64 << (8 - size)) - 1;
    }
    for b in slice(data, at + 1, size - 1)? {
        value = value << 8 | u64::from(*b);
    }
    Ok((value, size))
}

fn integer(raw: &[u8]) -> u64 {
    raw.iter().take(8).fold(0, |v, b| v << 8 | u64::from(*b))
}

impl Video {
    pub fn detect(data: &[u8]) -> bool {
        data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
    }

    pub fn open(data: &[u8]) -> Result<Self> {
        let mut video = Self {
            scale: 1_000_000,
            ..Self::default()
        };
        video.walk(data)?;
        if video.codecs.is_empty() {
            return fail("This video file contains no tracks");
        }
        video.seconds *= video.scale as f64 / 1e9;
        Ok(video)
    }

    /// Macht aus irgendeinem Video eins, wie es das Spiel an dieser Stelle hat. Ton haben die im
    /// Spiel nie, der liegt woanders.
    pub fn convert(&self, path: &Path) -> Result<Vec<u8>> {
        let error = |e: std::io::Error| Error(format!("{} cannot be read: {e}", path.display()));
        let mut start = Vec::new();
        let file = std::fs::File::open(path).map_err(error)?;
        std::io::Read::read_to_end(&mut std::io::Read::take(file, 4), &mut start).map_err(error)?;
        if Self::detect(&start) {
            let data = std::fs::read(path).map_err(error)?;
            let new = Self::open(&data)?;
            let fits = [new.width, new.height] == [self.width, self.height];
            if fits && new.codecs == self.codecs {
                return Ok(data);
            }
        }
        let Some(program) = program() else {
            return fail(
                "Converting videos needs ffmpeg. Install it from ffmpeg.org, or use a VP9 video \
                 in a .webm file with the same size",
            );
        };
        let failed = |e: std::io::Error| Error(format!("ffmpeg did not run: {e}"));
        let folder = tempfile::tempdir().map_err(failed)?;
        let to = folder.path().join("video.webm");
        let (w, h) = (self.width, self.height);
        // nichts verzerren, lieber schwarze balken
        let picture = format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:-1:-1,setsar=1,fps=30"
        );
        let mut command = Command::new(program);
        command
            .args(["-v", "error", "-nostdin", "-y", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-map_metadata",
                "-1",
                "-vf",
                &picture,
            ])
            .args([
                "-c:v",
                "libvpx-vp9",
                "-profile:v",
                "0",
                "-pix_fmt",
                "yuv420p",
            ])
            .args([
                "-b:v",
                "3M",
                "-deadline",
                "good",
                "-cpu-used",
                "4",
                "-row-mt",
                "1",
            ])
            .arg(&to)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let output = command.output().map_err(failed)?;
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr);
            let last = text.trim().lines().last().unwrap_or("unknown error");
            return fail(format!("This video cannot be converted: {last}"));
        }
        std::fs::read(&to).map_err(failed)
    }

    fn walk(&mut self, data: &[u8]) -> Result<()> {
        let mut at = 0;
        while at < data.len() {
            let (id, used) = number(data, at, true)?;
            at += used;
            let (size, used) = number(data, at, false)?;
            at += used;
            let size = usize::try_from(size).unwrap_or(usize::MAX);
            let body = &data[at..at.saturating_add(size).min(data.len())];
            match id {
                0x1853_8067 | 0x1549_a966 | 0x1654_ae6b | 0xae | 0xe0 => self.walk(body)?,
                0x2a_d7b1 => self.scale = integer(body),
                0x4489 => {
                    self.seconds = match body.len() {
                        4 => f32::from_bits(integer(body) as u32).into(),
                        _ => f64::from_bits(integer(body)),
                    }
                }
                0x86 => self
                    .codecs
                    .push(String::from_utf8_lossy(body).trim_end_matches('\0').into()),
                0xb0 => self.width = integer(body),
                0xba => self.height = integer(body),
                // ab hier kommen nur noch bilder
                0x1f43_b675 => return Ok(()),
                _ => {}
            }
            at = at
                .checked_add(size)
                .ok_or_else(|| Error("The video file is damaged".into()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_videos_get_converted() {
        let Some(program) = program() else {
            eprintln!("ffmpeg fehlt, Test übersprungen");
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let from = folder.path().join("a b.mp4");
        let done = Command::new(program)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=s=200x200:r=24:d=1",
            ])
            .arg(&from)
            .status()
            .unwrap();
        assert!(done.success());
        let old = Video {
            width: 320,
            height: 180,
            codecs: vec!["V_VP9".into()],
            ..Video::default()
        };
        let data = old.convert(&from).unwrap();
        let new = Video::open(&data).unwrap();
        assert_eq!((new.width, new.height), (320, 180));
        assert_eq!(new.codecs, old.codecs);
        assert!((new.seconds - 1.0).abs() < 0.1, "{new:?}");
        let fits = folder.path().join("fertig.webm");
        std::fs::write(&fits, &data).unwrap();
        assert_eq!(old.convert(&fits).unwrap(), data);
        std::fs::write(&from, b"kein video").unwrap();
        assert!(old.convert(&from).is_err());
    }
}
