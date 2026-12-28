//! `.zip` mit Modell und Texturen, zum Beispiel von Sketchfab
use std::io::{Cursor, Read};

use super::{Path, PathBuf};
use crate::{
    Error, Result, fail,
    figure::{self, ENDINGS, Figure},
};

/// Mehr packen wir nicht aus, sonst kann eine winzige Datei die Platte füllen
const MOST: u64 = 2 << 30;

fn ending(path: &Path) -> String {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    ending.to_lowercase()
}

pub fn read(path: &Path) -> Result<Figure> {
    let broken = |e: &dyn std::fmt::Display| Error(format!("The ZIP cannot be unpacked: {e}"));
    let folder = tempfile::tempdir().map_err(|e| broken(&e))?;
    let data = std::fs::read(path)
        .map_err(|e| Error(format!("{} cannot be read: {e}", path.display())))?;
    let mut waiting = vec![(data, folder.path().to_owned())];
    let mut left = MOST;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut round = 0;
    while let Some((data, target)) = waiting.pop() {
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| broken(&e))?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| broken(&e))?;
            // namen mit „..“ drin wollen woanders hin, die kommen nicht rein
            let Some(name) = entry.enclosed_name() else {
                continue;
            };
            let hidden = |part: std::path::Component<'_>| {
                let part = part.as_os_str().to_string_lossy();
                part.starts_with('.') || part == "__MACOSX"
            };
            if entry.is_dir() || name.components().any(hidden) {
                continue;
            }
            let mut own = Vec::new();
            let mut limited = (&mut entry).take(left + 1);
            limited.read_to_end(&mut own).map_err(|e| broken(&e))?;
            left = match left.checked_sub(own.len() as u64) {
                Some(left) => left,
                None => return fail("The ZIP is too big when it is unpacked"),
            };
            let to = target.join(&name);
            // sketchfab packt das modell nochmal in ein eigenes zip
            if ending(&to) == "zip" {
                round += 1;
                if round <= 8 {
                    waiting.push((own, to.with_extension("")));
                }
                continue;
            }
            let write = || {
                std::fs::create_dir_all(to.parent().unwrap_or(&target))?;
                std::fs::write(&to, &own)
            };
            write().map_err(|e| broken(&e))?;
            files.push(to);
        }
    }
    let rank = |path: &PathBuf| {
        let place = ENDINGS.iter().position(|e| *e == ending(path))?;
        (ending(path) != "zip").then_some(place)
    };
    let mut models: Vec<(usize, std::cmp::Reverse<u64>, &PathBuf)> = files
        .iter()
        .filter_map(|path| {
            let size = std::fs::metadata(path).map_or(0, |m| m.len());
            Some((rank(path)?, std::cmp::Reverse(size), path))
        })
        .collect();
    models.sort();
    let Some(&(_, _, model)) = models.first() else {
        return fail("There is no 3D model in this ZIP");
    };
    // bilder liegen gern ganz woanders, neben dem modell findet sie jeder leser
    for file in &files {
        let is_picture = ["png", "jpg", "jpeg", "tga", "bmp", "webp"].contains(&&*ending(file));
        if let (true, Some(name), Some(own)) = (is_picture, file.file_name(), model.parent()) {
            let to = own.join(name);
            if !to.exists() {
                std::fs::copy(file, to).map_err(|e| broken(&e))?;
            }
        }
    }
    let mut figure = figure::load(model)?;
    if models.len() > 1 {
        let name = model.file_name().unwrap_or_default().to_string_lossy();
        figure.notes.push(format!(
            "The ZIP has {} models, “{name}” was used",
            models.len()
        ));
    }
    Ok(figure)
}
