//! Höhlen aus dem Spiel holen und umgebaut in den Mod legen
use std::path::Path;

use model::{Mesh, cave::Cave, scene};

use crate::{GamePath, Workspace};

const TABLE: &str = "C.crbin";

pub fn chunk(cave: &Cave, number: usize) -> String {
    format!("{TABLE}.{:08x}/{number:06}.{}", cave.id, cave.ending())
}

/// Alles in voller Auflösung, `folder` ist der Ordner mit `C.crbin`.
pub fn meshes(workspace: &Workspace, folder: &str) -> Result<Vec<Mesh>, String> {
    let read = |name: &str| workspace.read(&GamePath(format!("{folder}/{name}")));
    let cave = Cave::parse(&read(TABLE)?).map_err(|e| e.to_string())?;
    let load = |i: usize| read(&chunk(&cave, i)).map_err(model::Error);
    cave.meshes(load, None, true).map_err(|e| e.to_string())
}

/// Tauscht die Höhle gegen das Modell in `file` und sagt, was passiert ist.
pub fn replace(workspace: &Workspace, folder: &str, file: &Path) -> Result<String, String> {
    let path = |name: &str| GamePath(format!("{folder}/{name}"));
    let table = workspace.read(&path(TABLE))?;
    let cave = Cave::parse(&table).map_err(|e| e.to_string())?;
    let load = |i: usize| {
        workspace
            .read(&path(&chunk(&cave, i)))
            .map_err(model::Error)
    };
    let new = scene::meshes(file).map_err(|e| e.to_string())?;
    let new = cave
        .replace(&table, load, &new)
        .map_err(|e| e.to_string())?;
    let count = new.chunks.len();
    for (number, data) in new.chunks {
        workspace.write(&path(&chunk(&cave, number)), data)?;
    }
    // das Verzeichnis zuletzt, vorher passen die alten Stellen noch
    workspace.write(&path(TABLE), new.table)?;
    Ok(format!(
        "{} parts of the cave changed, {} files written. The collision is a separate file",
        new.cells,
        count + 1
    ))
}
