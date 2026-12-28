use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use formats::{
    edit::{Codec, describe},
    havok,
};
use model::{
    Model, animation, collision, gltf, material,
    preview::{Body, Textures},
    render, scene,
};
use project::{
    GamePath, Settings, Workspace, config_dir, index, is_archive,
    terrain::{Brush, Relief, Terrain, Tool},
};

const HELP: &str = "\
purah-studio-cli [--version 1.0.0] [--romfs folder] [--mod folder] <command>

  ls [path]                 files in a folder or archive
  cat <path>                a file as text
  put <path> <text file>    writes a text back into the mod, - reads from the input
  extract <path> <file>     saves the unpacked file
  replace <path> <file>     puts a file into the mod
  copy <path> <new path>    copies a game file into the mod under a new name
  reset <path>              takes the original back
  grep <text> [name part]   searches names and contents
  sizes                     updates the size table of the mod
  actor <from> <new> [name] copies an actor and registers it everywhere
  set <files> <key> <value> changes a value in many files: 5, *2, +10, -1
  try <files> <key> <value> like set, but only shows what would change
  users <name> [files]      where a name is used
  check                     looks for mistakes in the mod
  import <folder> [version] merges a finished mod into yours, entry by entry
  gltf <model> <file> [animations]
                            saves a model for Blender, with textures
  mesh <model> <file>       replaces the meshes of a model with yours,
                            from glTF, FBX, OBJ and others
  collision <collision> <gltf file>          saves the collision mesh
  collision <collision> <file> replace  builds it from your meshes
  cave <folder> <gltf file> saves a cave, the folder contains C.crbin
  cave <folder> <file> replace
                            puts your changed cave back
  motion <animations> <file> [model] [name]
                            replaces animations with the same names. FBX also
                            needs the model, a single one can replace [name]
  preview <model> <png> [animations] [name]
                            draws a picture of a model
  ground <x> <z>            height, material and water at a place
  ground <x> <z> <radius> <tool> [value]
                            raise 5, flatten [height], smooth, paint 8,
                            water 105, grass 0 to 255, undo with reset
  heights <x> <z> <radius> <png>          saves the ground as a 16 bit picture
  heights <x> <z> <radius> <png> replace  shapes the ground like the picture
                            add --depths to work underground
  clean                     removes files which are identical to the game

These work without the game:
  show <file>               a file from your disk as text, also progress.sav
  store <file> <text file>  writes the text back into it, - reads from the input.
                            The first version stays next to it as .bak
  asm <offset> <instruction>
                            the bytes for a patch
  patches <mod folder>      checks the patches and cheats of a mod

Paths look like Pack/Actor/Enemy_Bokoblin_Junior.pack.zs//Life/...";

struct Arguments {
    version: Option<String>,
    romfs: Option<PathBuf>,
    overlay: Option<PathBuf>,
    depths: bool,
    rest: Vec<String>,
}

fn arguments() -> Result<Arguments, String> {
    let mut out = Arguments {
        version: None,
        romfs: None,
        overlay: None,
        depths: false,
        rest: Vec::new(),
    };
    let mut all = std::env::args().skip(1);
    while let Some(word) = all.next() {
        let mut value = || all.next().ok_or(format!("{word} needs a value"));
        match word.as_str() {
            "--version" => out.version = Some(value()?),
            "--romfs" => out.romfs = Some(value()?.into()),
            "--mod" => out.overlay = Some(PathBuf::from(value()?).join("romfs")),
            "--depths" => out.depths = true,
            _ => out.rest.push(word),
        }
    }
    Ok(out)
}

fn open(arguments: &Arguments) -> Result<Workspace, String> {
    let romfs = match &arguments.romfs {
        Some(path) => path.clone(),
        None => {
            let (settings, _) = Settings::load(&config_dir());
            let game = match &arguments.version {
                Some(v) => settings.games.iter().find(|g| g.version == *v).cloned(),
                None => settings.game().cloned(),
            };
            game.ok_or("This game version is not set up. Use --romfs.")?
                .romfs
        }
    };
    Workspace::open(&romfs, arguments.overlay.clone())
}

fn text_of(name: &str, data: Vec<u8>) -> Result<String, String> {
    match Codec::open(&data) {
        Some(Ok((_, text))) => Ok(text),
        Some(Err(e)) => Err(e.to_string()),
        None => String::from_utf8(data)
            .map_err(|e| format!("{}, no text", describe(name, e.as_bytes()))),
    }
}

/// Schreibt den Text zurück in die Datei und hebt das Original auf.
fn store(file: &Path, old: &[u8], text: &str) -> Result<(), String> {
    let data = match Codec::open(old) {
        Some(Ok((codec, _))) => codec.encode(text).map_err(|e| e.to_string())?,
        Some(Err(e)) => return Err(e.to_string()),
        None => return Err("This file is no format with a text form".into()),
    };
    let mut copy = file.as_os_str().to_owned();
    copy.push(".bak");
    let copy = PathBuf::from(copy);
    if !copy.exists() {
        fs::write(&copy, old).map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    project::write_atomic(file, &data).map_err(|e| format!("{}: {e}", file.display()))
}

fn find(ws: &Workspace, path: &GamePath, query: &str, out: &mut impl Write) -> Result<(), String> {
    if is_archive(&path.0) {
        for inner in ws.list_archive(path)? {
            let _ = find(ws, &inner, query, out);
        }
        return Ok(());
    }
    let text = text_of(&path.0, ws.read(path)?)?;
    for (i, line) in text.lines().enumerate().filter(|(_, l)| l.contains(query)) {
        writeln!(out, "{path}:{}: {}", i + 1, line.trim()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn picture(ws: &Workspace, name: &str) -> Option<media::image::Image> {
    let data = ws.read(&GamePath(format!("TexToGo/{name}.txtg"))).ok()?;
    let textures = media::texture::Textures::open(&data).ok()?;
    textures.image(0, 0, 0).ok()
}

fn print(out: &mut impl Write, lines: &[String]) {
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
}

fn run() -> Result<(), String> {
    let arguments = arguments()?;
    let words: Vec<&str> = arguments.rest.iter().map(String::as_str).collect();
    if words.is_empty() || words[0] == "help" {
        println!("{HELP}");
        return Ok(());
    }
    let read = |file: &str| fs::read(file).map_err(|e| format!("{file}: {e}"));
    let text = |file: &str| match file {
        "-" => {
            let mut text = String::new();
            let read = std::io::stdin().read_to_string(&mut text);
            read.map(|_| text).map_err(|e| e.to_string())
        }
        _ => String::from_utf8(read(file)?).map_err(|e| e.to_string()),
    };
    match words.as_slice() {
        ["show", file] => {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(text_of(file, read(file)?)?.as_bytes());
            return Ok(());
        }
        ["store", file, new] => return store(Path::new(file), &read(file)?, &text(new)?),
        ["asm", at, rest @ ..] => {
            let digits = at.trim_start_matches("0x");
            let number = u32::from_str_radix(digits, 16);
            let number = number.map_err(|_| format!("{at} is not an offset"))?;
            let code = build::asm::assemble(&rest.join(" "), number)?;
            let bytes: Vec<String> = code.to_le_bytes().map(|b| format!("{b:02X}")).to_vec();
            println!("{number:08X} {}", bytes.concat());
            return Ok(());
        }
        ["patches", folder] => {
            let project = project::Mod::open(Path::new(folder))?;
            for (name, data) in build::patch::collect(&project)? {
                println!("{name}, {} bytes", data.len());
            }
            return Ok(());
        }
        _ => {}
    }
    let ws = open(&arguments)?;
    let path = |i: usize| GamePath(words[i].to_owned());
    let field = if arguments.depths {
        "MinusField"
    } else {
        "MainField"
    };
    let number = |v: &str| v.parse::<f32>().map_err(|_| format!("{v} is not a number"));
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match words.as_slice() {
        ["ls"] | ["ls", _] => {
            let folder = words.get(1).copied().unwrap_or_default();
            let names: Vec<String> = if is_archive(folder) {
                let all = ws.list_archive(&path(1))?;
                all.into_iter().map(|p| p.0).collect()
            } else {
                let all = ws.list(folder.trim_end_matches('/'))?;
                all.into_iter().map(|e| e.path.0).collect()
            };
            for name in names {
                let _ = writeln!(out, "{name}");
            }
        }
        ["gltf", _, file] | ["gltf", _, file, _] => {
            let models = Model::open(&ws.read(&path(1))?).map_err(|e| e.to_string())?;
            let animations = match words.get(3) {
                Some(_) => animation::read(&ws.read(&path(3))?).map_err(|e| e.to_string())?,
                None => Vec::new(),
            };
            let file = Path::new(file);
            for model in &models {
                let target = if models.len() > 1 {
                    file.with_file_name(format!("{}.glb", model.name))
                } else {
                    file.to_owned()
                };
                let png = |name: &str| picture(&ws, name)?.to_png().ok();
                let data = gltf::export(model, &animations, png).map_err(|e| e.to_string())?;
                fs::write(&target, data).map_err(|e| format!("{}: {e}", target.display()))?;
                let _ = writeln!(out, "{}", target.display());
            }
        }
        ["mesh", _, file] => {
            let meshes = scene::meshes(Path::new(file)).map_err(|e| e.to_string())?;
            let models = Model::open(&ws.read(&path(1))?).map_err(|e| e.to_string())?;
            let fits = |model: &&Model| {
                let mut names = model.shapes.iter().map(|s| &s.name);
                names.any(|name| meshes.iter().any(|m| m.name == *name))
            };
            let model = models.iter().find(fits).or(models.first());
            let model = model.ok_or("This file contains no models")?;
            let meshes = scene::meshes_for(Path::new(file), model).map_err(|e| e.to_string())?;
            let (data, report) = model.replace_meshes(&meshes).map_err(|e| e.to_string())?;
            ws.write(&path(1), data)?;
            print(&mut out, &report.replaced);
            print(&mut out, &report.notes);
        }
        ["collision", _, file] | ["collision", _, file, "replace"] => {
            let data = ws.read(&path(1))?;
            let old = havok::collision(&data).map_err(|e| e.to_string())?;
            if words.len() == 3 {
                fs::write(file, collision::export(&old)).map_err(|e| format!("{file}: {e}"))?;
            } else {
                let meshes = scene::meshes(Path::new(file)).map_err(|e| e.to_string())?;
                let new = collision::import(&meshes, &old.materials);
                let new = new.map_err(|e| e.to_string())?;
                let data = havok::with_collision(&data, &new).map_err(|e| e.to_string())?;
                ws.write(&path(1), data)?;
            }
        }
        ["cave", _, file] => {
            let meshes = project::cave::meshes(&ws, words[1])?;
            fs::write(file, gltf::simple(&meshes)).map_err(|e| format!("{file}: {e}"))?;
        }
        ["cave", _, file, "replace"] => {
            let text = project::cave::replace(&ws, words[1], Path::new(file))?;
            let _ = writeln!(out, "{text}");
        }
        ["ground", x, z, rest @ ..] => {
            let mut terrain = Terrain::open(&ws, field)?;
            let (x, z) = (number(x)?, number(z)?);
            let tool = match rest {
                [] => {
                    let spot = terrain.look(x, z)?;
                    let _ = writeln!(out, "height {:.2}", spot.height);
                    let _ = writeln!(out, "material {}", spot.material);
                    if let Some(water) = spot.water {
                        let _ = writeln!(out, "water {water:.2}");
                    }
                    return Ok(());
                }
                [_, "raise", by] => Tool::Raise(number(by)?),
                [_, "flatten"] => Tool::Flatten(None),
                [_, "flatten", to] => Tool::Flatten(Some(number(to)?)),
                [_, "smooth"] => Tool::Smooth,
                [_, "paint", id] => Tool::Paint(id.parse().map_err(|_| "0 to 255 expected")?),
                [_, "water", level] => Tool::Water(number(level)?),
                [_, "grass", v] => Tool::Grass(v.parse().map_err(|_| "0 to 255 expected")?),
                _ => return Err(format!("This is not a ground tool\n\n{HELP}")),
            };
            let change = terrain.apply(&Brush {
                tool,
                x,
                z,
                radius: number(rest[0])?,
                soft: 0.5,
            })?;
            print(&mut out, &change.files);
            print(&mut out, &change.notes);
        }
        ["heights", x, z, radius, file] | ["heights", x, z, radius, file, "replace"] => {
            let mut terrain = Terrain::open(&ws, field)?;
            let (x, z, radius) = (number(x)?, number(z)?, number(radius)?);
            let range = terrain.range();
            if words.len() == 5 {
                // so fein wie das spiel es höchstens hat
                let side = (radius * 8.0).clamp(16.0, 2048.0) as usize + 1;
                let relief = terrain.relief(x, z, radius, side)?;
                let png = media::image::gray_to_png(side, side, &relief.to_gray(range));
                let png = png.map_err(|e| e.to_string())?;
                fs::write(file, png).map_err(|e| format!("{file}: {e}"))?;
            } else {
                let picture = media::image::gray_from_png(&read(file)?);
                let (side, _, values) = picture.map_err(|e| e.to_string())?;
                let change = terrain.apply(&Brush {
                    tool: Tool::Relief(Relief::from_gray(side, &values, range)?),
                    x,
                    z,
                    radius,
                    soft: 0.1,
                })?;
                print(&mut out, &change.files);
                print(&mut out, &change.notes);
            }
        }
        ["motion", _, file, rest @ ..] if rest.len() < 3 => {
            let models = match rest {
                [model, ..] => Model::open(&ws.read(&GamePath((*model).into()))?),
                [] => Ok(Vec::new()),
            };
            let models = models.map_err(|e| e.to_string())?;
            let mut data = ws.read(&path(1))?;
            let known = animation::read(&data).map_err(|e| e.to_string())?;
            let known: Vec<&str> = known.iter().map(|a| a.name.as_str()).collect();
            let new = scene::motions_for(
                Path::new(file),
                &known,
                rest.get(1).copied(),
                models.first(),
            );
            for (name, motions) in new.map_err(|e| e.to_string())? {
                data = animation::replace(&data, &name, &motions).map_err(|e| e.to_string())?;
                let _ = writeln!(out, "{name}");
            }
            ws.write(&path(1), data)?;
        }
        ["preview", _, file] | ["preview", _, file, _, _] => {
            let data = ws.read(&path(1))?;
            let models = Model::open(&data).map_err(|e| e.to_string())?;
            let model = models.first().ok_or("This file contains no models")?;
            let mut textures = Textures::default();
            let mut load = |name: &str| {
                let image = picture(&ws, name)?;
                Some(render::Texture {
                    width: image.width,
                    height: image.height,
                    rgba: image.rgba,
                })
            };
            let mut body = {
                let names = ws.read(&GamePath(material::NAMES.into())).ok();
                let names = names.and_then(|n| material::Names::read(&n).ok());
                let body = formats::mcpk::Package::parse(&data).map(|p| p.body);
                let sheets = body
                    .ok()
                    .and_then(|b| material::read(&b, &names.unwrap_or_default()).ok());
                let sheets = sheets
                    .and_then(|s| s.into_iter().next())
                    .unwrap_or_default();
                Body::new(model, &sheets, &mut textures, &mut load)
            };
            if let [_, _, _, _, name] = words.as_slice() {
                let all = animation::read(&ws.read(&path(3))?).map_err(|e| e.to_string())?;
                let animation = all.iter().find(|a| a.name == *name);
                let animation = animation.ok_or_else(|| {
                    let names: Vec<_> = all.iter().map(|a| a.name.as_str()).collect();
                    format!("Unknown animation, there are: {}", names.join(", "))
                })?;
                body.pose(
                    &model.bones,
                    Some((animation, animation.frames as f32 / 2.0)),
                );
            }
            let (low, high) = body.bounds();
            let size = [1024, 1024];
            let camera = render::Camera::around(low, high);
            let image = media::image::Image {
                width: size[0],
                height: size[1],
                rgba: render::draw(&body.meshes, &textures.levels, &camera, size),
            };
            let png = image.to_png().map_err(|e| e.to_string())?;
            fs::write(file, png).map_err(|e| format!("{file}: {e}"))?;
        }
        ["cat", _] => {
            let _ = out.write_all(text_of(words[1], ws.read(&path(1))?)?.as_bytes());
        }
        ["put", _, file] => {
            let text = text(file)?;
            let data = match Codec::open(&ws.read(&path(1))?) {
                Some(Ok((codec, _))) => codec.encode(&text).map_err(|e| e.to_string())?,
                Some(Err(e)) => return Err(e.to_string()),
                None => text.into_bytes(),
            };
            ws.write(&path(1), data)?;
        }
        ["extract", _, file] => {
            project::write_atomic(Path::new(file), &ws.read(&path(1))?)
                .map_err(|e| format!("{file}: {e}"))?;
        }
        ["replace", _, file] => ws.write(&path(1), read(file)?)?,
        ["copy", _, _] => ws.copy(&path(1), &path(2))?,
        ["reset", _] => ws.reset(&path(1))?,
        ["actor", from, name] | ["actor", from, name, _] => {
            let new = project::actor::NewActor {
                from: (*from).into(),
                name: (*name).into(),
                title: words.get(3).copied().unwrap_or_default().into(),
                caption: String::new(),
            };
            print(&mut out, &ws.create_actor(&new)?);
        }
        [mode @ ("set" | "try"), files, key, value] => {
            let changes = ws.change_all(files, key, &value.parse()?, *mode == "set")?;
            print(&mut out, &changes);
        }
        ["users", name] | ["users", name, _] => {
            let files = words.get(2).copied().unwrap_or_default();
            print(&mut out, &ws.users_of(name, files, |_, _, _| true)?);
        }
        ["check"] => print(&mut out, &ws.check()?),
        ["clean"] => print(&mut out, &ws.drop_unchanged()?),
        ["import", folder] | ["import", folder, _] => {
            let romfs = project::combine::find_romfs(Path::new(folder))
                .ok_or("There is no romfs folder in this mod.")?;
            let base = open(&Arguments {
                version: words.get(2).map(|v| (*v).into()),
                romfs: if words.len() == 3 {
                    None
                } else {
                    Some(ws.dump.clone())
                },
                overlay: None,
                depths: false,
                rest: Vec::new(),
            })?;
            let _ = write!(out, "{}", ws.take_over(&romfs, &base)?.text());
        }
        ["sizes"] => {
            print(&mut out, &ws.update_sizes()?);
        }
        ["grep", query] | ["grep", query, _] => {
            let part = words.get(2).copied().unwrap_or_default();
            for name in index(&ws.dump).map_err(|e| e.to_string())? {
                if name.contains(part) {
                    if name.contains(query) {
                        let _ = writeln!(out, "{name}");
                    }
                    let _ = find(&ws, &GamePath(name), query, &mut out);
                }
            }
        }
        _ => {
            return Err(format!(
                "Unknown command, see purah-studio-cli help: {}",
                words.join(" ")
            ));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
