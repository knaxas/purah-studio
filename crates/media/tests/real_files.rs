//! Echte Texturen und Klänge. Ohne PURAH_TEST_DUMPS passiert hier nix.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use media::{
    bars::Bars,
    image::Image,
    sound::{Audio, Codec, Sound},
    texture::{Pixels, Textures},
};

fn walk(dir: &Path, ending: &str, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            walk(&entry.path(), ending, out);
        } else if entry.file_name().to_string_lossy().ends_with(ending) {
            out.push(entry.path());
        }
    }
}

const VERSIONS: [&str; 5] = ["1.0.0", "1.1.0", "1.1.1", "1.2.0", "1.2.1"];

fn each(ending: &str, count: usize, work: impl Fn(&str, &[u8]) -> Result<(), String> + Sync) {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in VERSIONS {
        let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
        if !romfs.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        walk(&romfs, ending, &mut files);
        files.sort();
        let step = files.len().div_ceil(count).max(1);
        let files: Vec<_> = files.into_iter().step_by(step).collect();
        let next = AtomicUsize::new(0);
        let errors = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let mut data = fs::read(path).unwrap();
                        if ending.ends_with(".zs") {
                            // bars und co. brauchen kein wörterbuch
                            data = zstd::decode_all(data.as_slice()).unwrap();
                        }
                        let name = path.file_name().unwrap().to_string_lossy().into_owned();
                        if let Err(e) = work(&name, &data) {
                            errors.lock().unwrap().push(format!("{name}: {e}"));
                        }
                    }
                });
            }
        });
        let errors = errors.into_inner().unwrap();
        println!(
            "{version} {ending}: {} Dateien, {} Fehler",
            files.len(),
            errors.len()
        );
        for e in errors.iter().take(8) {
            println!("    {e}");
        }
        assert!(errors.is_empty());
    }
}

/// Mittlerer Fehler je Farbwert
fn difference(a: &Image, b: &Image, channels: usize) -> f64 {
    let mut sum = 0.0;
    for (x, y) in a.rgba.chunks(4).zip(b.rgba.chunks(4)) {
        // was durchsichtig ist, darf eine andere farbe haben
        for c in 0..channels {
            let share = f64::from(x[3]) / 255.0;
            let share = if c == 3 { 1.0 } else { share };
            sum += f64::from(x[c].abs_diff(y[c])) * share;
        }
    }
    sum / (a.width * a.height * channels) as f64
}

static WORST: Mutex<BTreeMap<String, (f64, f64, usize)>> = Mutex::new(BTreeMap::new());

fn texture(name: &str, data: &[u8]) -> Result<(), String> {
    let file = Textures::open(data).map_err(|e| e.to_string())?;
    for (i, t) in file.list.iter().enumerate() {
        let Some(pixels) = t.pixels else {
            let mut seen = WORST.lock().unwrap();
            seen.entry(format!("unbekannt {:#x}", t.format))
                .or_default()
                .2 += 1;
            continue;
        };
        for layer in 0..t.layers.min(2) {
            for mip in 0..t.mips {
                file.image(i, layer, mip)
                    .map_err(|e| format!("Stufe {mip}: {e}"))?;
            }
        }
        if t.width * t.height > 512 * 512 {
            continue;
        }
        let image = file.image(i, 0, 0).map_err(|e| e.to_string())?;
        if Image::from_png(&image.to_png().unwrap()).unwrap() != image {
            return Err("PNG-Rundlauf anders".into());
        }
        let new = file.replace(i, 0, &image).map_err(|e| e.to_string())?;
        let again = Textures::open(&new).map_err(|e| e.to_string())?;
        let other = again.image(i, 0, 0).map_err(|e| e.to_string())?;
        for mip in 1..t.mips {
            again
                .image(i, 0, mip)
                .map_err(|e| format!("neue Stufe {mip}: {e}"))?;
        }
        let d = difference(&image, &other, 4);
        grow(&file, i, &image)?;
        let mut seen = WORST.lock().unwrap();
        let entry = seen.entry(pixels.to_string()).or_default();
        *entry = (entry.0.max(d), entry.1 + d, entry.2 + 1);
        if d > 14.0 {
            return Err(format!("{name} weicht um {d:.1} ab"));
        }
    }
    Ok(())
}

/// Wo laut Datei überall Adressen stehen, je Abschnitt
fn links(data: &[u8]) -> Vec<(u32, u32, Vec<usize>)> {
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let table = u32_at(0x18) as usize;
    let sections = u32_at(table + 8) as usize;
    let entries = table + 16 + sections * 24;
    (0..sections)
        .map(|s| {
            let at = table + 16 + s * 24;
            let (first, count) = (u32_at(at + 16) as usize, u32_at(at + 20) as usize);
            let mut all = Vec::new();
            for e in (first..first + count).map(|e| entries + e * 8) {
                let mut place = u32_at(e) as usize;
                let groups = u16::from_le_bytes([data[e + 4], data[e + 5]]);
                for _ in 0..groups {
                    for _ in 0..data[e + 6] {
                        all.push(place);
                        place += 8;
                    }
                    place += usize::from(data[e + 7]) * 8;
                }
            }
            all.sort_unstable();
            (u32_at(at + 8), u32_at(at + 12), all)
        })
        .collect()
}

/// Unverändert neu geschrieben muss dasselbe rauskommen, danach kommt ein Bild dazu.
fn archive(data: &[u8]) -> Result<(), String> {
    let text = |e: media::Error| e.to_string();
    let file = Textures::open(data).map_err(text)?;
    let names = file.list.iter().map(|t| t.name.clone());
    let all: Vec<(usize, String)> = names.enumerate().collect();
    let again = file.arrange(&all).map_err(text)?;
    let table = u32::from_le_bytes(data[0x18..0x1c].try_into().unwrap()) as usize;
    let other = u32::from_le_bytes(again[0x18..0x1c].try_into().unwrap()) as usize;
    // die dateigröße bei 0x1c hängt an der tabelle, die darf anders aufgeteilt sein
    let same = |d: &[u8], end: usize| [&d[..0x1c], &d[0x20..end]].concat();
    if table != other {
        return Err(format!("Tabelle bei {other:#x} statt {table:#x}"));
    }
    let (a, b) = (same(data, table), same(&again, other));
    if a != b {
        let at = a.iter().zip(&b).position(|(a, b)| a != b).unwrap();
        return Err(format!("anders ab {at:#x}"));
    }
    if links(data) != links(&again) {
        for (a, b) in links(data).iter().zip(&links(&again)) {
            let lost: Vec<_> = a.2.iter().filter(|p| !b.2.contains(p)).take(9).collect();
            let more: Vec<_> = b.2.iter().filter(|p| !a.2.contains(p)).take(9).collect();
            println!(
                "{:x?} {:x?} fehlt {lost:x?} zu viel {more:x?}",
                (a.0, a.1),
                (b.0, b.1)
            );
        }
        return Err("andere Adressen".into());
    }
    let more = file.copy(0, "Purah_Test_00^t").map_err(text)?;
    let more = Textures::open(&more).map_err(text)?;
    let last = all.len();
    if more.list[last].name != "Purah_Test_00^t" {
        return Err("das neue Bild fehlt".into());
    }
    for (new, old) in [(last, 0), (last - 1, last - 1)] {
        if more.image(new, 0, 0).ok() != file.image(old, 0, 0).ok() {
            return Err(format!("Bild {new} ist kaputt"));
        }
    }
    let less = more.remove(last).map_err(text)?;
    if less != again {
        return Err("nach dem Entfernen anders".into());
    }
    if file.copy(0, &all[last - 1].1).is_ok() {
        return Err("doppelter Name ging durch".into());
    }
    Ok(())
}

/// Andere Größe und jedes andere Format, danach muss alles andere noch da sein.
fn grow(file: &Textures, index: usize, image: &Image) -> Result<(), String> {
    let t = &file.list[index];
    if t.layers != 1 || t.width * t.height > 128 * 128 || index > 3 {
        return Ok(());
    }
    let mut big = Image {
        width: image.width * 2 + 4,
        height: image.height + 8,
        rgba: Vec::new(),
    };
    for y in 0..big.height {
        for x in 0..big.width {
            let (x, y) = (x * image.width / big.width, y * image.height / big.height);
            let at = (y * image.width + x) * 4;
            big.rgba.extend(&image.rgba[at..at + 4]);
        }
    }
    let kinds = Pixels::CHOICES.into_iter().chain(t.pixels);
    for pixels in kinds {
        let new = file.rebuild(index, pixels, &big);
        let new = new.map_err(|e| format!("{pixels}: {e}"))?;
        let again = Textures::open(&new).map_err(|e| format!("{pixels}: {e}"))?;
        let other = &again.list[index];
        if (other.width, other.height, other.pixels) != (big.width, big.height, Some(pixels)) {
            return Err(format!(
                "{pixels}: {}x{} {:?}",
                other.width, other.height, other.pixels
            ));
        }
        for mip in 0..other.mips {
            again
                .image(index, 0, mip)
                .map_err(|e| format!("{pixels}: {e}"))?;
        }
        if matches!(pixels, Pixels::Bc7 | Pixels::Rgba8) {
            let d = difference(&big, &again.image(index, 0, 0).unwrap(), 4);
            let simple = file.rebuild(index, Pixels::Bc1, &big).unwrap();
            let simple = Textures::open(&simple).unwrap().image(index, 0, 0).unwrap();
            if d > 4.0 && d > difference(&big, &simple, 4) {
                return Err(format!("{pixels} weicht um {d:.1} ab"));
            }
        }
        for i in (0..file.list.len()).filter(|i| *i != index).take(3) {
            let (a, b) = (file.image(i, 0, 0), again.image(i, 0, 0));
            if a.map_err(|e| e.to_string())? != b.map_err(|e| e.to_string())? {
                return Err(format!("Textur {i} ist kaputt gegangen"));
            }
        }
    }
    Ok(())
}

fn report() {
    for (kind, (worst, sum, count)) in WORST.lock().unwrap().iter() {
        println!(
            "  {kind}: {count}x, Abweichung im Mittel {:.2}, höchstens {worst:.2}",
            sum / *count as f64
        );
    }
}

#[test]
fn txtg() {
    each(".txtg", 1500, texture);
    report();
}

#[test]
fn bntx() {
    each(".bntx", 1000, texture);
    each(".bntx.zs", 1000, texture);
    report();
}

/// Die Bilder der Menüs stecken alle in Archiven.
#[test]
fn picture_archives_are_written_exactly() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    let (mut count, mut games) = (0, 0);
    for version in VERSIONS {
        let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
        if !romfs.is_dir() {
            continue;
        }
        games += 1;
        let game = project::Workspace::open(&romfs, None).unwrap();
        for file in game.list("UI/LayoutArchive").unwrap() {
            if !project::is_archive(&file.path.0) {
                continue;
            }
            for inner in game.list_archive(&file.path).unwrap() {
                if inner.0.ends_with(".bntx") {
                    let result = archive(&game.read(&inner).unwrap());
                    result.unwrap_or_else(|e| panic!("{version} {inner}: {e}"));
                    count += 1;
                }
            }
        }
    }
    println!("{count} Archive");
    assert_eq!(count, games * 3);
}

/// Rauschabstand in dB
fn noise(a: &Audio, b: &Audio) -> f64 {
    let (mut signal, mut error) = (1.0, 1.0);
    for (x, y) in a.channels.iter().flatten().zip(b.channels.iter().flatten()) {
        signal += f64::from(*x).powi(2);
        error += (f64::from(*x) - f64::from(*y)).powi(2);
    }
    10.0 * (signal / error).log10()
}

fn sound(data: &[u8], stats: &Mutex<Vec<(Codec, f64)>>, odd: &AtomicUsize) -> Result<(), String> {
    let sound = Sound::open(data).map_err(|e| e.to_string())?;
    if sound.is_prefetch && sound.codec == Codec::Opus {
        let audio = sound.decode().map_err(|e| e.to_string())?;
        return if audio.len() == sound.present {
            Ok(())
        } else {
            Err("zu kurz".into())
        };
    }
    if sound.present == 0 {
        return if sound.decode().is_err() {
            Ok(())
        } else {
            Err("müsste ablehnen".into())
        };
    }
    let audio = sound.decode().map_err(|e| e.to_string())?;
    if !sound.is_prefetch && sound.actual_checksum().map_err(|e| e.to_string())? != sound.checksum()
    {
        odd.fetch_add(1, Ordering::Relaxed);
    }
    if audio.len() > 2_000_000 {
        return Ok(());
    }
    if Audio::from_wav(&audio.to_wav()).map_err(|e| e.to_string())? != audio {
        return Err("WAV-Rundlauf anders".into());
    }
    let new = sound.replace(audio.clone()).map_err(|e| e.to_string())?;
    let again = Sound::open(&new).map_err(|e| e.to_string())?;
    if again.actual_checksum().map_err(|e| e.to_string())? != again.checksum() && !again.is_prefetch
    {
        return Err("Prüfsumme falsch".into());
    }
    let other = again.decode().map_err(|e| e.to_string())?;
    if other.len() != audio.len() {
        return Err("Länge anders".into());
    }
    let peak = audio
        .channels
        .iter()
        .flatten()
        .map(|v| v.unsigned_abs())
        .max();
    if peak.unwrap_or(0) > 500 {
        stats
            .lock()
            .unwrap()
            .push((sound.codec, noise(&audio, &other)));
    }
    Ok(())
}

fn summary(stats: Mutex<Vec<(Codec, f64)>>, odd: AtomicUsize) {
    let stats = stats.into_inner().unwrap();
    for codec in [Codec::Pcm16, Codec::Adpcm, Codec::Opus] {
        let mut all: Vec<f64> = stats.iter().filter(|s| s.0 == codec).map(|s| s.1).collect();
        all.sort_by(f64::total_cmp);
        if let (Some(worst), Some(middle)) = (all.first(), all.get(all.len() / 2)) {
            println!(
                "  {codec}: {}x, Abstand Mitte {middle:.1} dB, schlechtester {worst:.1} dB",
                all.len()
            );
        }
    }
    println!("  andere Prüfsumme im Original: {}", odd.into_inner());
}

#[test]
fn bwav() {
    let (stats, odd) = Default::default();
    each(".bwav", 500, |_, data| sound(data, &stats, &odd));
    summary(stats, odd);
}

#[test]
fn bars() {
    let (stats, odd) = Default::default();
    each(".bars.zs", 60, |_, data| {
        let bars = Bars::open(data).map_err(|e| e.to_string())?;
        let again = Bars::open(&bars.same_again().unwrap()).unwrap();
        let bigger = Bars::open(&again.add(0, "Ganz_neuer_Klang").unwrap()).unwrap();
        let place = bigger
            .entries
            .iter()
            .position(|e| e.name == "Ganz_neuer_Klang");
        let back = bigger.remove(place.ok_or("neuer Eintrag fehlt")?).unwrap();
        if back != again.same_again().unwrap() {
            return Err("Eintrag hinterlässt Spuren".into());
        }
        for (i, entry) in bars.entries.iter().enumerate() {
            let Some(start) = entry.sound else { continue };
            let one = bars.sound(i).map_err(|e| format!("{}: {e}", entry.name))?;
            if entry.name.is_empty() {
                return Err("Name fehlt".into());
            }
            if i % 7 != 0 {
                continue;
            }
            sound(&data[start..], &stats, &odd).map_err(|e| format!("{}: {e}", entry.name))?;
            if one.is_prefetch && one.codec == Codec::Opus {
                continue;
            }
            let Ok(audio) = one.decode() else { continue };
            // doppelt so lang, dann muss alles dahinter rutschen
            let longer = Audio {
                rate: audio.rate,
                channels: audio.channels.iter().map(|c| c.repeat(2)).collect(),
            };
            let new = one.replace(longer).map_err(|e| e.to_string())?;
            let new = Bars::open(&bars.replace(i, &new).unwrap()).map_err(|e| e.to_string())?;
            for (k, entry) in bars.entries.iter().enumerate() {
                if entry.sound.is_none() || entry.sound == Some(start) {
                    continue;
                }
                let (a, b) = (
                    bars.sound(k).unwrap(),
                    new.sound(k).map_err(|e| e.to_string())?,
                );
                if a.checksum() != b.checksum() || a.samples != b.samples {
                    return Err(format!("{} ist verrutscht", entry.name));
                }
            }
        }
        Ok(())
    });
    summary(stats, odd);
}

#[test]
fn videos_can_be_read() {
    each(".webm", 40, |_, data| {
        let video = media::video::Video::open(data).map_err(|e| e.to_string())?;
        if video.width < 100 || video.height < 100 || !(0.1..2000.0).contains(&video.seconds) {
            return Err(format!("{video:?}"));
        }
        Ok(())
    });
}

/// Aus dem ganzen Klang muss genau der Anfang werden, der im Original dabei ist.
#[test]
fn beginnings_match_the_game() {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        return;
    };
    let folder = Path::new(&root).join("Dump_1.2.1/romfs/Sound/Resource/Stream");
    let (good, bad) = (AtomicUsize::new(0), AtomicUsize::new(0));
    each(".bars.zs", 80, |_, data| {
        let bars = Bars::open(data).map_err(|e| e.to_string())?;
        for i in 0..bars.entries.len() {
            let Ok(old) = bars.sound(i) else { continue };
            let full = fs::read(folder.join(format!("{}.bwav", bars.entries[i].name)));
            let Some(full) = full.ok().filter(|_| old.is_prefetch && i % 5 == 0) else {
                continue;
            };
            let full = Sound::open(&full).map_err(|e| e.to_string())?;
            if full.checksum() != old.checksum() {
                continue;
            }
            let new = Sound::open(&full.beginning(old.present).unwrap()).unwrap();
            let (new, old) = (new.decode().unwrap(), old.decode().unwrap());
            let same = noise(&old, &new) > 30.0 || new == old;
            if !same {
                println!("    {} ist anders", bars.entries[i].name);
            }
            if same { &good } else { &bad }.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    });
    println!("  {good:?} gleich, {bad:?} anders");
    assert_eq!(bad.into_inner(), 0);
}

#[test]
fn astc_blocks_survive() {
    // verlauf mit durchsichtigkeit, in allen blockgrößen aus dem spiel
    let (width, height) = (48, 48);
    let rgba = (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            [
                (x * 5) as u8,
                (y * 5) as u8,
                90,
                if x > 24 { (y * 5) as u8 } else { 255 },
            ]
        })
        .collect();
    let image = Image {
        width,
        height,
        rgba,
    };
    for (w, h) in [(4, 4), (8, 8), (12, 12)] {
        let encoder = media::astc::Encoder::new(w, h);
        let mut sum = 0.0;
        for y in 0..height / h {
            for x in 0..width / w {
                let source = image.block(x, y, w, h);
                let mut out = [0u32; 144];
                texture2ddecoder::decode_astc_block(&encoder.block(&source), w, h, &mut out);
                for (a, b) in source.iter().zip(&out) {
                    let [blue, green, red, alpha] = b.to_le_bytes();
                    for (a, b) in a.iter().zip([red, green, blue, alpha]) {
                        sum += f64::from(a.abs_diff(b));
                    }
                }
            }
        }
        let mean = sum / (width * height * 4) as f64;
        println!("ASTC {w}x{h}: {mean:.2}");
        assert!(mean < 8.0, "{w}x{h}: {mean}");
    }
}

/// Schreibt Bilder zum Anschauen raus: PURAH_TEST_IMAGES ist der Ordner, PURAH_TEST_NAMES die Dateien.
#[test]
fn export_images() {
    let (Some(root), Some(out), Ok(names)) = (
        std::env::var_os("PURAH_TEST_DUMPS"),
        std::env::var_os("PURAH_TEST_IMAGES"),
        std::env::var("PURAH_TEST_NAMES"),
    ) else {
        eprintln!("übersprungen: PURAH_TEST_IMAGES und PURAH_TEST_NAMES sind nicht gesetzt");
        return;
    };
    for name in names.split(',') {
        let mut data = fs::read(Path::new(&root).join("Dump_1.2.1/romfs").join(name)).unwrap();
        if name.ends_with(".zs") {
            data = zstd::decode_all(data.as_slice()).unwrap();
        }
        let file = Textures::open(&data).unwrap();
        let stem = Path::new(name)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        println!("{stem}: {:?}", file.list[0].pixels);
        let image = file.image(0, 0, 0).unwrap();
        let new = Textures::open(&file.replace(0, 0, &image).unwrap()).unwrap();
        for (kind, image) in [("alt", image), ("neu", new.image(0, 0, 0).unwrap())] {
            let path = Path::new(&out).join(format!("{stem}.{kind}.png"));
            fs::write(path, image.to_png().unwrap()).unwrap();
        }
    }
}

/// Kaputte Dateien sollen meckern und nicht gleich alles abschießen.
#[test]
fn damaged_files_never_panic() {
    let tried = AtomicUsize::new(0);
    let damage = |_: &str, data: &[u8]| {
        if data.len() > 400_000 {
            return Ok(());
        }
        let mut seed = data.len() as u64 | 1;
        let mut random = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        for round in 0..16 {
            let mut broken = data.to_vec();
            if round % 4 == 0 {
                broken.truncate(random(data.len()));
            } else {
                let area = if round % 2 == 0 { 256 } else { data.len() };
                for _ in 0..1 + random(4) {
                    let at = random(area.min(data.len()));
                    broken[at] = [0, 1, 0x7f, 0xff, random(256) as u8][random(5)];
                }
            }
            tried.fetch_add(1, Ordering::Relaxed);
            let result = std::panic::catch_unwind(|| {
                if let Ok(file) = Textures::open(&broken) {
                    for i in 0..file.list.len().min(3) {
                        if let Ok(image) = file.image(i, 0, 0)
                            && image.width * image.height <= 65536
                        {
                            let _ = file.replace(i, 0, &image);
                        }
                    }
                }
                let _ = Sound::open(&broken).map(|s| {
                    s.actual_checksum().ok();
                    let audio = s.decode()?;
                    s.replace(audio)
                });
                if let Ok(bars) = Bars::open(&broken) {
                    for i in 0..bars.entries.len().min(4) {
                        let _ = bars.sound(i).and_then(|s| s.decode());
                        bars.replace(i, b"BWAV").ok();
                    }
                }
            });
            result.map_err(|_| format!("Absturz in Runde {round}"))?;
        }
        Ok(())
    };
    each(".txtg", 150, damage);
    each(".bntx.zs", 100, damage);
    each(".bwav", 150, damage);
    each(".bars.zs", 60, damage);
    println!("{} beschädigte Fassungen probiert", tried.into_inner());
}
