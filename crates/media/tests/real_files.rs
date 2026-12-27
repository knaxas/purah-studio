//! Echte Texturen und Klänge. Braucht PURAH_TEST_DUMPS, sonst übersprungen.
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
    texture::Textures,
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

fn each(ending: &str, count: usize, work: impl Fn(&str, &[u8]) -> Result<(), String> + Sync) {
    let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
        eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
        return;
    };
    for version in ["1.0.0", "1.2.1"] {
        let romfs = Path::new(&root).join(format!("Dump_{version}/romfs"));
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
        if !pixels.is_writable() || t.width * t.height > 512 * 512 {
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
        let mut seen = WORST.lock().unwrap();
        let entry = seen.entry(pixels.to_string()).or_default();
        *entry = (entry.0.max(d), entry.1 + d, entry.2 + 1);
        if d > 14.0 {
            return Err(format!("{name} weicht um {d:.1} ab"));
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
    if sound.present == 0 || (sound.is_prefetch && sound.codec == Codec::Opus) {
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

/// Kaputte Dateien müssen eine Meldung geben, nie abstürzen.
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
