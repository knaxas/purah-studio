//! Packt den Ordner template/ ins Programm, damit neue Mods ohne weitere Downloads gehen
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let skip = ["build", "deploy", "dist", "romfs", "__pycache__"];
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if !path.is_dir() {
            out.push(path);
        } else if !skip.contains(&&*entry.file_name().to_string_lossy()) {
            collect(&path, out);
        }
    }
}

fn main() {
    let here = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = here.join("../../template").canonicalize().unwrap();
    println!("cargo:rerun-if-changed=../../template");
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    let mut hasher = DefaultHasher::new();
    let mut code = String::from("pub const FILES: &[(&str, &[u8])] = &[\n");
    for file in &files {
        let name = file.strip_prefix(&root).unwrap().to_string_lossy();
        let name = name.replace('\\', "/");
        (&name, fs::read(file).unwrap()).hash(&mut hasher);
        code += &format!("    ({name:?}, include_bytes!({file:?})),\n");
    }
    code += &format!(
        "];\npub const STAMP: &str = \"{:016x}\";\n",
        hasher.finish()
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("template.rs"), code).unwrap();
}
