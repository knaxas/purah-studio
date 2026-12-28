use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::json;

/// gcc bringt die typen aus <stdfloat> mit, clang nicht. stdlib.h muss vor die alloc.hpp,
/// sonst streiten sich die beiden um malloc.
const COMPAT: &str = "#pragma once
#include <stdlib.h>
#if defined(__clang__) && defined(__cplusplus)
namespace std {
using float16_t = _Float16;
using float32_t = float;
using float64_t = double;
using float128_t = long double;
}
#endif
";

fn make_variables(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (name, value) = l.split('#').next()?.split_once('=')?;
            let name = name.trim_end_matches([':', '?', '+']).trim();
            Some((name.to_owned(), value.trim().to_owned()))
        })
        .collect()
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            sources(&path, out)?;
        } else if ["cpp", "c", "hpp", "h"]
            .iter()
            .any(|e| path.extension() == Some(e.as_ref()))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Die `compile_commands.json` kommt in den Cache, dann bleibt der Mod-Ordner sauber.
/// Gleiche Schalter wie in der `common.mk`, nur ohne das, was clang nicht kennt.
pub fn write_compile_commands(root: &Path, devkitpro: &Path, cache: &Path) -> io::Result<usize> {
    let code = root.join("code");
    let source = code.join("source");
    let config = make_variables(&fs::read_to_string(code.join("config.mk"))?);
    let get = |name: &str| config.get(name).map_or("", String::as_str);
    let kind = match get("LOAD_KIND") {
        "AsRtld" => 1,
        _ => 2,
    };
    let mut flags: Vec<String> = [
        "-O2",
        "-Wall",
        "-march=armv8-a+crc+crypto",
        "-fPIC",
        "-fvisibility=hidden",
        "-ffunction-sections",
        "-fdata-sections",
        "-Wno-format-zero-length",
        "-Wno-unknown-warning-option",
        "-D__SWITCH__",
        "-D__RTLD_6XX__",
    ]
    .map(str::to_owned)
    .to_vec();
    flags.push(format!("-DEXL_LOAD_KIND={}", get("LOAD_KIND")));
    flags.push(format!("-DEXL_LOAD_KIND_ENUM={kind}"));
    flags.push(format!("-DEXL_PROGRAM_ID=0x{}", get("PROGRAM_ID")));
    flags.extend(get("C_FLAGS").split_whitespace().map(str::to_owned));
    let mut includes = vec![devkitpro.join("libnx/include"), source.clone()];
    for entry in fs::read_dir(&source)?.flatten() {
        if entry.path().is_dir() {
            includes.push(entry.path());
        }
    }
    flags.extend(includes.iter().map(|i| format!("-I{}", i.display())));
    fs::create_dir_all(cache)?;
    let compat = cache.join("compat.h");
    fs::write(&compat, COMPAT)?;
    flags.extend(["-include".to_owned(), compat.display().to_string()]);
    let compiler = devkitpro.join("devkitA64/bin/aarch64-none-elf-g++.exe");
    let lib = source.join("lib.hpp");
    let mut files = Vec::new();
    sources(&source, &mut files)?;
    let entries: Vec<_> = files
        .iter()
        .map(|file| {
            let mut arguments = vec![compiler.display().to_string()];
            arguments.extend(flags.clone());
            let extension = file.extension().unwrap_or_default().to_string_lossy();
            if extension.starts_with('h') {
                arguments.extend(["-x".to_owned(), "c++-header".to_owned()]);
                // manche header gehen nur, wenn vorher schon lib.hpp drin war
                if lib.is_file() && file.starts_with(source.join("program")) {
                    arguments.extend(["-include".to_owned(), lib.display().to_string()]);
                }
            }
            if extension != "c" {
                let own = get("CXX_FLAGS").split_whitespace().map(str::to_owned);
                arguments.extend(own);
                let cpp = ["-std=gnu++23", "-fno-rtti", "-fno-exceptions"];
                arguments.extend(cpp.map(str::to_owned));
            }
            arguments.extend(["-c".to_owned(), file.display().to_string()]);
            json!({"directory": code, "file": file, "arguments": arguments})
        })
        .collect();
    let text = serde_json::to_string_pretty(&entries)?;
    let target = cache.join("compile_commands.json");
    // gleicher inhalt soll clangd nicht alles neu einlesen lassen
    if fs::read_to_string(&target).ok().as_deref() != Some(&text) {
        fs::write(target, text)?;
    }
    Ok(files.len())
}
