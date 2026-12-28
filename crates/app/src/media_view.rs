use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Color32, ColorImage, ComboBox, Context, DragValue, FontFamily, FontId, Key, Modifiers,
    ScrollArea, TextEdit, TextureHandle, TextureOptions, Ui, vec2,
};
use media::{
    bars::Bars,
    font::Font,
    ground::Ground,
    image::Image,
    sound::{Audio, Sound},
    texture::{Pixels, Textures},
    video::Video,
};

use crate::{
    jobs::Job,
    play,
    shared::{BAD, GOOD},
};

enum File {
    Textures(Arc<Textures>),
    Sound(Arc<Sound>),
    Bars(Arc<Bars>, Vec<Row>),
    Font(Arc<Font>),
    Picture(Arc<Image>),
    /// Zahlen, die man als Bild zeigen kann
    Drawn(Drawn, Arc<Image>),
    Video(Video),
}

#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    Ground(Ground),
    Sky,
}

impl Drawn {
    fn detect(name: &str, data: &[u8]) -> Option<Self> {
        match Ground::detect(name, data) {
            Some(kind) => Some(Self::Ground(kind)),
            None => media::sky::read(data).map(|_| Self::Sky),
        }
    }

    fn open(self, data: &[u8]) -> Result<File, String> {
        let image = match self {
            Self::Ground(kind) => kind.image(data).map_err(text)?,
            Self::Sky => media::sky::read(data).ok_or("This is no sky")?,
        };
        Ok(File::Drawn(self, image.into()))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ground(kind) => kind.name(),
            Self::Sky => "Sky colors",
        }
    }

    fn to_png(self, data: &[u8], image: &Image) -> media::Result<Vec<u8>> {
        match self {
            Self::Ground(kind) => kind.to_png(data),
            Self::Sky => image.to_png(),
        }
    }

    fn replace(self, data: &[u8], picture: &[u8]) -> media::Result<Vec<u8>> {
        match self {
            Self::Ground(kind) => kind.replace(data, picture),
            Self::Sky => media::sky::replace(data, &Image::from_any(picture)?),
        }
    }
}

/// Was gerade an einem Klang eingestellt wird
enum Change {
    Loop(usize, bool, u32, u32),
    Copy(usize, String),
}

const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "tga", "webp"];
const SOUNDS: [&str; 7] = ["wav", "mp3", "ogg", "flac", "m4a", "aac", "aiff"];
const SAMPLE: &str =
    "The quick brown fox jumps over the lazy dog\nABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 !?&%";

/// Zeile in der Tonliste, einmal ausgelesen
struct Row {
    name: String,
    info: String,
    can_play: Result<(), String>,
    can_replace: Result<(), String>,
    /// Nur der Anfang, dann so viele Werte
    beginning: Option<usize>,
}

enum Done {
    Picture(Shown, Image),
    File(Vec<u8>),
    Play(usize, Audio),
    Saved(PathBuf),
}

/// Welches Bild gerade gemeint ist: Stand der Datei, Textur, Ebene, Stufe
type Shown = (u64, usize, usize, usize);

type Version = (u64, Arc<Vec<u8>>);

pub struct MediaView {
    file: File,
    drawn: Option<Drawn>,
    now: Version,
    undo: Vec<Version>,
    saved: u64,
    counter: u64,
    pub read_only: bool,
    job: Option<Job<Result<Done, String>>>,
    message: Option<Result<String, String>>,
    texture: usize,
    layer: usize,
    mip: usize,
    /// 0 heißt einpassen
    zoom: f32,
    opaque: bool,
    picture: Option<(Shown, Image)>,
    handle: Option<(Shown, bool, TextureHandle)>,
    tried: Option<Shown>,
    filter: String,
    playing: Option<(usize, Instant)>,
    format: Option<Pixels>,
    new_size: bool,
    /// Name für eine Kopie in einem Bildarchiv
    copy_name: String,
    change: Option<Change>,
    sample: String,
    height: f32,
    font: Option<(u64, FontFamily)>,
}

fn text(e: media::Error) -> String {
    e.to_string()
}

fn length(sound: &Sound) -> String {
    let seconds = sound.samples as f64 / f64::from(sound.rate.max(1));
    let kind = match sound.channels {
        1 => "Mono".into(),
        2 => "Stereo".into(),
        n => format!("{n} channels"),
    };
    let looped = if sound.looped.is_some() {
        ", looped"
    } else {
        ""
    };
    format!(
        "{seconds:.2} s, {} Hz, {kind}, {}{looped}",
        sound.rate, sound.codec
    )
}

fn open(data: &[u8]) -> Option<Result<File, String>> {
    if Textures::detect(data) {
        return Some(
            Textures::open(data)
                .map(|t| File::Textures(t.into()))
                .map_err(text),
        );
    }
    if Sound::detect(data) {
        return Some(
            Sound::open(data)
                .map(|s| File::Sound(s.into()))
                .map_err(text),
        );
    }
    if Font::detect(data) {
        return Some(Font::open(data).map(|f| File::Font(f.into())).map_err(text));
    }
    if Video::detect(data) {
        return Some(Video::open(data).map(File::Video).map_err(text));
    }
    if data.starts_with(b"\x89PNG") || data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(
            Image::from_any(data)
                .map(|i| File::Picture(i.into()))
                .map_err(text),
        );
    }
    if Bars::detect(data) {
        return Some(Bars::open(data).map(bars).map_err(text));
    }
    None
}

fn reopen(drawn: Option<Drawn>, data: &[u8]) -> Option<Result<File, String>> {
    match drawn {
        Some(kind) => Some(kind.open(data)),
        None => open(data),
    }
}

fn bars(bars: Bars) -> File {
    let rows = bars.entries.iter().enumerate().map(|(i, entry)| {
        let sound = bars.sound(i);
        let nothing = || Err("This entry has no sound".to_owned());
        let mut row = Row {
            name: entry.name.clone(),
            info: String::new(),
            can_play: nothing(),
            can_replace: nothing(),
            beginning: None,
        };
        match sound {
            Ok(sound) => {
                row.info = length(&sound);
                if sound.is_prefetch && sound.present > 0 {
                    row.info += ", only the beginning is here";
                }
                row.can_replace = sound.can_replace().map_err(text);
                row.can_play = match sound.present {
                    0 => Err("The sound is in the folder Sound/Resource/Stream".into()),
                    _ => Ok(()),
                };
                row.beginning = sound.is_prefetch.then_some(sound.present);
            }
            Err(e) if entry.sound.is_some() => row.info = e.to_string(),
            Err(_) => row.info = "no sound".into(),
        }
        row
    });
    let rows = rows.collect();
    File::Bars(bars.into(), rows)
}

impl MediaView {
    /// None, wenn es weder Bild noch Ton ist
    pub fn new(name: &str, data: Vec<u8>) -> Option<Result<Self, (String, Vec<u8>)>> {
        let drawn = Drawn::detect(name, &data);
        let file = match reopen(drawn, &data)? {
            Ok(file) => file,
            Err(e) => return Some(Err((e, data))),
        };
        Some(Ok(Self {
            file,
            drawn,
            now: (0, data.into()),
            undo: Vec::new(),
            saved: 0,
            counter: 0,
            read_only: false,
            job: None,
            message: None,
            texture: 0,
            layer: 0,
            mip: 0,
            zoom: 0.0,
            opaque: false,
            picture: None,
            handle: None,
            tried: None,
            filter: String::new(),
            playing: None,
            format: None,
            new_size: false,
            copy_name: String::new(),
            change: None,
            sample: SAMPLE.into(),
            height: 32.0,
            font: None,
        }))
    }

    pub fn is_drawn(name: &str, data: &[u8]) -> bool {
        Drawn::detect(name, data).is_some()
    }

    pub fn data(&self) -> &Arc<Vec<u8>> {
        &self.now.1
    }

    pub fn is_modified(&self) -> bool {
        self.now.0 != self.saved
    }

    pub fn revision(&self) -> u64 {
        self.now.0
    }

    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn status(&self) -> String {
        match &self.file {
            File::Textures(t) => format!("{}   {} texture(s)", t.name(), t.list.len()),
            File::Sound(s) => format!("BWAV   {}", length(s)),
            File::Bars(b, _) => format!("BARS   {} sounds", b.entries.len()),
            File::Font(f) => format!("Font   {}", f.ending().to_uppercase()),
            File::Drawn(kind, i) => format!("{}   {} x {}", kind.name(), i.width, i.height),
            File::Picture(i) => format!("Picture   {} x {}", i.width, i.height),
            File::Video(v) => format!("Video   {} x {}", v.width, v.height),
        }
    }

    /// Neuen Inhalt übernehmen, der alte bleibt für Strg+Z.
    pub fn change(&mut self, data: Vec<u8>) -> Result<(), String> {
        self.file =
            reopen(self.drawn, &data).unwrap_or_else(|| Err("The result is unusable".into()))?;
        self.counter += 1;
        let old = std::mem::replace(&mut self.now, (self.counter, data.into()));
        self.undo.push(old);
        // ganze dateien, da reichen ein paar schritte
        if self.undo.len() > 10 {
            self.undo.remove(0);
        }
        Ok(())
    }

    fn take_back(&mut self) {
        if let Some(old) = self.undo.pop()
            && let Some(Ok(file)) = reopen(self.drawn, &old.1)
        {
            self.file = file;
            self.now = old;
            self.message = None;
        }
    }

    fn sound(&self, index: usize) -> Result<Sound, String> {
        match &self.file {
            File::Sound(s) => Ok(Sound::clone(s)),
            File::Bars(b, _) => b.sound(index).map_err(text),
            _ => Err("This is not a sound".into()),
        }
    }

    fn start(
        &mut self,
        ctx: &Context,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        self.message = None;
        self.job = Some(Job::start(ctx, move |_| work()));
    }

    pub fn accepts(&self, path: &Path) -> bool {
        let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
        let extension = extension.to_string_lossy();
        match &self.file {
            File::Textures(_) | File::Picture(_) | File::Drawn(..) => {
                PICTURES.contains(&&*extension)
            }
            File::Sound(_) => SOUNDS.contains(&&*extension),
            File::Font(font) => extension == font.ending(),
            File::Video(_) => media::video::ENDINGS.contains(&&*extension),
            File::Bars(..) => false,
        }
    }

    pub fn replace_shown(&mut self, ctx: &Context, path: PathBuf) {
        self.replace(ctx, self.texture, path);
    }

    fn replace(&mut self, ctx: &Context, index: usize, path: PathBuf) {
        if self.read_only {
            self.message = Some(Err("Open a mod to make changes.".into()));
            return;
        }
        let video = path.clone();
        let read =
            move || fs::read(&path).map_err(|e| format!("{} cannot be read: {e}", path.display()));
        match &self.file {
            File::Textures(textures) => {
                let (textures, layer) = (textures.clone(), self.layer);
                let (format, new_size) = (self.format, self.new_size);
                self.start(ctx, move || {
                    let mut image = Image::from_any(&read()?).map_err(text)?;
                    let old = &textures.list[index];
                    if !new_size {
                        image = image.scaled(old.width, old.height);
                    }
                    let new = match format.or(old.pixels) {
                        Some(format) if old.layers == 1 => textures.rebuild(index, format, &image),
                        _ => textures.replace(index, layer, &image),
                    };
                    Ok(Done::File(new.map_err(text)?))
                });
            }
            File::Font(font) => {
                let font = font.clone();
                self.start(ctx, move || {
                    let new = read()?;
                    // kaputte schriften würden die vorschau abschießen
                    let bad = |e| format!("This font cannot be read: {e}");
                    skrifa::FontRef::new(&new).map_err(bad)?;
                    Ok(Done::File(font.replace(&new).map_err(text)?))
                });
            }
            File::Picture(old) => {
                let old = old.clone();
                self.start(ctx, move || {
                    let image = Image::from_any(&read()?).map_err(text)?;
                    let image = image.scaled(old.width, old.height);
                    Ok(Done::File(image.to_png().map_err(text)?))
                });
            }
            File::Drawn(kind, _) => {
                let (kind, old) = (*kind, self.now.1.clone());
                self.start(ctx, move || {
                    Ok(Done::File(kind.replace(&old, &read()?).map_err(text)?))
                });
            }
            File::Video(old) => {
                let old = old.clone();
                self.start(ctx, move || {
                    Ok(Done::File(old.convert(&video).map_err(text)?))
                });
            }
            File::Sound(sound) => {
                let sound = sound.clone();
                self.start(ctx, move || {
                    let audio = Audio::from_any(&read()?).map_err(text)?;
                    Ok(Done::File(sound.replace(audio).map_err(text)?))
                });
            }
            File::Bars(bars, _) => {
                let bars = bars.clone();
                self.start(ctx, move || {
                    let audio = Audio::from_any(&read()?).map_err(text)?;
                    let sound = bars.sound(index).and_then(|s| s.replace(audio));
                    let new = sound.and_then(|s| bars.replace(index, &s)).map_err(text)?;
                    Ok(Done::File(new))
                });
            }
        }
    }

    /// Holt sich aus dem ganzen Klang den Anfang für die Sammlung.
    fn take_beginning(&mut self, ctx: &Context, index: usize, samples: usize, path: PathBuf) {
        let File::Bars(bars, _) = &self.file else {
            return;
        };
        let bars = bars.clone();
        self.start(ctx, move || {
            let data = fs::read(&path);
            let data = data.map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
            let full = Sound::open(&data).map_err(text)?;
            let new = full.beginning(samples).map_err(text)?;
            Ok(Done::File(bars.replace(index, &new).map_err(text)?))
        });
    }

    fn apply(&mut self, result: media::Result<Vec<u8>>) {
        let result = result.map_err(text).and_then(|data| self.change(data));
        self.message = Some(result.map(|()| "Changed. Ctrl+Z undoes it.".into()));
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        let crashed = Err("Something crashed, the file is probably damaged.".into());
        self.message = match result.unwrap_or(crashed) {
            Ok(Done::Picture(shown, image)) => {
                self.picture = Some((shown, image));
                None
            }
            Ok(Done::File(data)) => Some(
                self.change(data)
                    .map(|()| "Changed. Ctrl+Z undoes it.".into()),
            ),
            Ok(Done::Play(index, audio)) => {
                let seconds = audio.len() as f64 / f64::from(audio.rate.max(1));
                match play::start(audio.for_playback().to_wav()) {
                    Ok(()) => {
                        let time = Duration::from_secs_f64(seconds);
                        self.playing = Some((index, Instant::now() + time));
                        ctx.request_repaint_after(time);
                        None
                    }
                    Err(e) => Some(Err(e)),
                }
            }
            Ok(Done::Saved(path)) => Some(Ok(format!("{} written", path.display()))),
            Err(e) => Some(Err(e)),
        };
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll(ui.ctx());
        let free = ui.memory(|m| m.focused().is_none());
        if free && !self.read_only && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)) {
            self.take_back();
        }
        if self.playing.is_some_and(|p| p.1 <= Instant::now()) {
            self.playing = None;
        }
        match &self.file {
            File::Textures(textures) => {
                let textures = textures.clone();
                self.textures(ui, &textures);
            }
            File::Sound(sound) => {
                let info = length(sound);
                let can = sound.can_replace().map_err(text);
                ui.label(info);
                let play = match sound.present {
                    0 => can.clone(),
                    _ => Ok(()),
                };
                ui.horizontal(|ui| self.sound_buttons(ui, 0, "klang", &play, &can));
                self.changes(ui);
                self.messages(ui);
            }
            File::Bars(..) => self.list(ui),
            File::Font(font) => {
                let font = font.clone();
                self.font(ui, &font);
            }
            File::Drawn(kind, image) => {
                let (kind, image) = (*kind, image.clone());
                let shown = (self.now.0, 0, 0, 0);
                if self.picture.as_ref().is_none_or(|p| p.0 != shown) {
                    self.picture = Some((shown, Image::clone(&image)));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save as PNG …").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("PNG", &["png"])
                            .save_file()
                    {
                        let data = self.now.1.clone();
                        self.start(&ui.ctx().clone(), move || {
                            save(path, kind.to_png(&data, &image).map_err(text)?)
                        });
                    }
                    self.replace_button(ui, "Picture", &PICTURES);
                    self.zoom(ui);
                    self.messages(ui);
                });
                ui.weak(kind.name());
                self.picture(ui);
            }
            File::Picture(image) => {
                let shown = (self.now.0, 0, 0, 0);
                if self.picture.as_ref().is_none_or(|p| p.0 != shown) {
                    self.picture = Some((shown, Image::clone(image)));
                }
                ui.horizontal_wrapped(|ui| {
                    self.replace_button(ui, "Picture", &PICTURES);
                    self.zoom(ui);
                    self.messages(ui);
                });
                self.picture(ui);
            }
            File::Video(video) => {
                let video = video.clone();
                self.video(ui, &video);
            }
        }
    }

    fn replace_button(&mut self, ui: &mut Ui, kind: &str, endings: &[&str]) {
        let can = match self.read_only {
            true => Err("Open a mod to make changes.".to_owned()),
            false => Ok(()),
        };
        let idle = self.job.is_none();
        let button = ui.add_enabled(idle && can.is_ok(), egui::Button::new("Replace …"));
        if explain(button, &can).clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter(kind, endings).pick_file()
        {
            self.replace(&ui.ctx().clone(), self.texture, path);
        }
    }

    fn font(&mut self, ui: &mut Ui, font: &Font) {
        let ending = font.ending();
        ui.horizontal_wrapped(|ui| {
            let save_as = format!("As {} …", ending.to_uppercase());
            if ui.button(save_as).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Font", &[ending])
                    .set_file_name(format!("font.{ending}"))
                    .save_file()
            {
                self.message = Some(match save(path, font.data.clone()) {
                    Ok(_) => Ok("Written".into()),
                    Err(e) => Err(e),
                });
            }
            self.replace_button(ui, "Font", &[ending]);
            ui.add(egui::Slider::new(&mut self.height, 8.0..=120.0).text("Size"));
            self.messages(ui);
        });
        let family = match &self.font {
            Some((revision, family)) if *revision == self.now.0 => family.clone(),
            _ => {
                if let Err(e) = skrifa::FontRef::new(&font.data) {
                    ui.colored_label(BAD, format!("This font cannot be read: {e}"));
                    return;
                }
                // gleicher inhalt, gleicher name, sonst lädt egui die ewig neu
                let mut hash = std::hash::DefaultHasher::new();
                std::hash::Hash::hash(&font.data, &mut hash);
                let name = format!("preview {:x}", std::hash::Hasher::finish(&hash));
                let family = FontFamily::Name(name.as_str().into());
                ui.ctx().add_font(egui::epaint::text::FontInsert::new(
                    &name,
                    egui::FontData::from_owned(font.data.clone()),
                    vec![egui::epaint::text::InsertFontFamily {
                        family: family.clone(),
                        priority: egui::epaint::text::FontPriority::Highest,
                    }],
                ));
                self.font = Some((self.now.0, family));
                // die neue schrift gibt es erst im nächsten bild
                ui.ctx().request_repaint();
                return;
            }
        };
        ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let edit = TextEdit::multiline(&mut self.sample)
                    .font(FontId::new(self.height, family))
                    .desired_width(f32::INFINITY);
                ui.add(edit).on_hover_text("Type something to try the font");
            });
    }

    fn video(&mut self, ui: &mut Ui, video: &Video) {
        ui.label(format!(
            "{} x {}, {:.1} s, {}",
            video.width,
            video.height,
            video.seconds,
            video.codecs.join(", ")
        ));
        ui.horizontal(|ui| {
            if ui.button("Play in another program").clicked() {
                let path = std::env::temp_dir().join("purah-studio-preview.webm");
                let result = fs::write(&path, &**self.data());
                let result =
                    result.and_then(|()| std::process::Command::new("explorer").arg(&path).spawn());
                self.message = result.err().map(|e| Err(e.to_string()));
            }
            self.replace_button(ui, "Video", &media::video::ENDINGS);
            if self.job.is_some() {
                ui.spinner();
                ui.label("Converting, long videos take a few minutes …");
            }
            self.messages(ui);
        });
        ui.weak("Other videos are converted with ffmpeg to the size of this one. The sound of cutscenes is in another file.");
    }

    fn zoom(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.opaque, "Ignore transparency");
        for (zoom, name) in [(0.0, "Fit"), (1.0, "100 %"), (4.0, "400 %")] {
            ui.selectable_value(&mut self.zoom, zoom, name);
        }
    }

    /// Zeile zum Eintippen, für Schleife oder neuen Eintrag
    fn changes(&mut self, ui: &mut Ui) {
        let Some(mut change) = self.change.take() else {
            return;
        };
        let (mut apply, mut keep) = (false, true);
        ui.horizontal_wrapped(|ui| {
            match &mut change {
                Change::Loop(index, on, start, end) => {
                    let total = self.sound(*index).map_or(0, |s| s.samples as u32);
                    ui.checkbox(on, "Repeat");
                    ui.add_enabled_ui(*on, |ui| {
                        ui.label("from");
                        ui.add(DragValue::new(start).range(0..=total).speed(100.0));
                        ui.label("to");
                        ui.add(DragValue::new(end).range(0..=total).speed(100.0));
                        ui.weak(format!("of {total} samples"));
                    });
                }
                Change::Copy(_, name) => {
                    let label = ui.label("Name of the new entry");
                    ui.add(TextEdit::singleline(name).desired_width(260.0))
                        .labelled_by(label.id);
                }
            }
            apply = ui.button("Apply").clicked();
            keep = !ui.button("Cancel").clicked();
        });
        if !apply {
            self.change = keep.then_some(change);
            return;
        }
        let result = match (&change, &self.file) {
            (Change::Copy(index, name), File::Bars(bars, _)) => bars.add(*index, name.trim()),
            (Change::Loop(_, on, start, end), File::Sound(sound)) => {
                sound.with_loop(on.then_some((*start, *end)))
            }
            (Change::Loop(index, on, start, end), File::Bars(bars, _)) => bars
                .sound(*index)
                .and_then(|s| s.with_loop(on.then_some((*start, *end))))
                .and_then(|new| bars.replace(*index, &new)),
            _ => return,
        };
        if result.is_err() {
            self.change = Some(change);
        }
        self.apply(result);
    }

    fn messages(&self, ui: &mut Ui) {
        match &self.message {
            Some(Ok(text)) => _ = ui.colored_label(GOOD, text),
            Some(Err(text)) => _ = ui.colored_label(BAD, text),
            None if self.job.is_some() => _ = ui.weak("One moment …"),
            None => _ = ui.label(""),
        }
    }

    fn sound_buttons(
        &mut self,
        ui: &mut Ui,
        index: usize,
        name: &str,
        can_play: &Result<(), String>,
        can_replace: &Result<(), String>,
    ) {
        let idle = self.job.is_none();
        let ctx = ui.ctx().clone();
        if self.playing.is_some_and(|p| p.0 == index) {
            if ui.button("Stop").clicked() {
                play::stop();
                self.playing = None;
            }
        } else {
            let button = ui.add_enabled(idle && can_play.is_ok(), egui::Button::new("Play"));
            if explain(button, can_play).clicked()
                && let Ok(sound) = self.sound(index)
            {
                self.start(&ctx, move || {
                    Ok(Done::Play(index, sound.decode().map_err(text)?))
                });
            }
        }
        let button = ui.add_enabled(idle && can_play.is_ok(), egui::Button::new("As WAV …"));
        if explain(button, can_play).clicked()
            && let Ok(sound) = self.sound(index)
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("WAV", &["wav"])
                .set_file_name(format!("{name}.wav"))
                .save_file()
        {
            self.start(&ctx, move || {
                save(path, sound.decode().map_err(text)?.to_wav())
            });
        }
        let locked = Err("Open a mod to make changes.".to_owned());
        let can_replace = if self.read_only { &locked } else { can_replace };
        let button = ui.add_enabled(idle && can_replace.is_ok(), egui::Button::new("Replace …"));
        if explain(button, can_replace).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Sound", &SOUNDS)
                .pick_file()
        {
            self.replace(&ctx, index, path);
        }
        let button = ui.add_enabled(idle && !self.read_only, egui::Button::new("Loop …"));
        if button.clicked()
            && let Ok(sound) = self.sound(index)
        {
            let (start, end) = sound.looped.unwrap_or((0, sound.samples as u32));
            self.change = Some(Change::Loop(index, sound.looped.is_some(), start, end));
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Filter");
            ui.add(TextEdit::singleline(&mut self.filter).desired_width(220.0));
            self.messages(ui);
        });
        self.changes(ui);
        let File::Bars(bars, rows) = &mut self.file else {
            return;
        };
        let bars = bars.clone();
        let rows = std::mem::take(rows);
        let filter = self.filter.to_lowercase();
        let shown: Vec<usize> = (0..rows.len())
            .filter(|i| rows[*i].name.to_lowercase().contains(&filter))
            .collect();
        let height = ui.spacing().interact_size.y;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, height, shown.len(), |ui, range| {
                for i in &shown[range] {
                    let row = &rows[*i];
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            self.sound_buttons(ui, *i, &row.name, &row.can_play, &row.can_replace);
                            let idle = self.job.is_none() && !self.read_only;
                            ui.add_enabled_ui(idle, |ui| {
                                ui.menu_button("More", |ui| self.more(ui, &bars, *i, row));
                            });
                            ui.label(&row.name);
                            ui.weak(&row.info);
                            let shared = bars.shared_with(*i);
                            if shared > 0 {
                                ui.weak(format!("(also applies to {shared} others)"));
                            }
                        });
                    });
                }
            });
        if let File::Bars(_, place) = &mut self.file {
            *place = rows;
        }
    }

    fn more(&mut self, ui: &mut Ui, bars: &Bars, index: usize, row: &Row) {
        if ui.button("Copy as new entry …").clicked() {
            self.change = Some(Change::Copy(index, format!("{}_Copy", row.name)));
        }
        if ui.button("Remove entry").clicked() {
            self.apply(bars.remove(index));
        }
        let hint = "Pick the edited file from Sound/Resource/Stream, its beginning goes in here";
        if let Some(samples) = row.beginning
            && ui
                .button("Take the beginning from the full sound …")
                .on_hover_text(hint)
                .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("BWAV", &["bwav"])
                .pick_file()
        {
            self.take_beginning(&ui.ctx().clone(), index, samples, path);
        }
    }

    fn textures(&mut self, ui: &mut Ui, textures: &Arc<Textures>) {
        let Some(texture) = textures
            .list
            .get(self.texture.min(textures.list.len().max(1) - 1))
        else {
            ui.label("This file contains no texture.");
            return;
        };
        let title = |i: usize| {
            let name = &textures.list[i].name;
            if name.is_empty() {
                format!("Texture {i}")
            } else {
                name.clone()
            }
        };
        self.texture = self.texture.min(textures.list.len() - 1);
        self.layer = self.layer.min(texture.layers - 1);
        self.mip = self.mip.min(texture.mips - 1);
        let ctx = ui.ctx().clone();
        let format = texture
            .pixels
            .map_or(format!("Format {:#x}", texture.format), |p| p.to_string());
        ui.horizontal_wrapped(|ui| {
            if textures.list.len() > 1 {
                ComboBox::from_id_salt("textur")
                    .selected_text(title(self.texture))
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for i in 0..textures.list.len() {
                            ui.selectable_value(&mut self.texture, i, title(i));
                        }
                    });
            }
            ui.label(format!("{} x {}, {format}", texture.width, texture.height));
            if texture.layers > 1 {
                ui.label("Layer");
                ui.add(DragValue::new(&mut self.layer).range(0..=texture.layers - 1));
            }
            if texture.mips > 1 {
                ui.label("Mip level");
                ui.add(DragValue::new(&mut self.mip).range(0..=texture.mips - 1));
            }
            self.zoom(ui);
        });
        let wanted = (self.now.0, self.texture, self.layer, self.mip);
        let current = self.picture.as_ref().is_some_and(|p| p.0 == wanted);
        ui.horizontal_wrapped(|ui| {
            let idle = self.job.is_none();
            if ui
                .add_enabled(idle && current, egui::Button::new("As PNG …"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name(format!("{}.png", title(self.texture)))
                    .save_file()
                && let Some((_, image)) = self.picture.clone()
            {
                self.start(&ctx, move || save(path, image.to_png().map_err(text)?));
            }
            let can = match texture.pixels {
                _ if self.read_only => Err("Open a mod to make changes.".to_owned()),
                Some(_) => Ok(()),
                _ => Err("The editor does not know this image format".to_owned()),
            };
            let button = ui.add_enabled(idle && can.is_ok(), egui::Button::new("Replace …"));
            if explain(button, &can).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Picture", &PICTURES)
                    .pick_file()
            {
                self.replace(&ctx, self.texture, path);
            }
            if texture.layers == 1 && can.is_ok() {
                let name = |p: Option<Pixels>| p.map_or("Same format".into(), |p| p.to_string());
                ComboBox::from_id_salt("format")
                    .selected_text(name(self.format))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.format, None, name(None));
                        for pixels in Pixels::CHOICES {
                            ui.selectable_value(&mut self.format, Some(pixels), name(Some(pixels)));
                        }
                    });
                let convert = idle && current && self.format.is_some() && self.mip == 0;
                if ui
                    .add_enabled(convert, egui::Button::new("Convert"))
                    .on_hover_text("Saves this texture in the chosen format")
                    .clicked()
                    && let (Some((_, image)), Some(format)) = (self.picture.clone(), self.format)
                {
                    let (textures, index) = (textures.clone(), self.texture);
                    self.start(&ctx, move || {
                        let new = textures.rebuild(index, format, &image).map_err(text)?;
                        Ok(Done::File(new))
                    });
                }
                ui.checkbox(&mut self.new_size, "Use the size of the picture")
                    .on_hover_text("Otherwise the picture is scaled to the size of the texture");
            }
            if textures.is_archive() && !self.read_only && idle {
                self.archive_buttons(ui, textures);
            }
            self.messages(ui);
        });
        // ein fehlgeschlagener versuch wird nicht jedes bild wiederholt
        if !current && self.job.is_none() && self.tried != Some(wanted) {
            self.tried = Some(wanted);
            let textures = textures.clone();
            let message = self.message.take();
            self.start(&ctx, move || {
                let image = textures.image(wanted.1, wanted.2, wanted.3).map_err(text)?;
                Ok(Done::Picture(wanted, image))
            });
            self.message = message;
        }
        self.picture(ui);
    }

    /// In einem Bildarchiv kann man Bilder dazutun oder rauswerfen.
    fn archive_buttons(&mut self, ui: &mut Ui, textures: &Arc<Textures>) {
        ui.separator();
        let (ctx, index) = (ui.ctx().clone(), self.texture);
        let label = ui.label("New name");
        let name = egui::TextEdit::singleline(&mut self.copy_name).desired_width(150.0);
        ui.add(name).labelled_by(label.id);
        let name = self.copy_name.trim().to_owned();
        let taken = name.is_empty() || textures.list.iter().any(|t| t.name == name);
        let hint = "Adds a copy of this picture under the new name, replace it afterwards";
        let copy = ui.add_enabled(!taken, egui::Button::new("Add copy"));
        if copy.on_hover_text(hint).clicked() {
            self.texture = textures.list.len();
            self.copy_name.clear();
            let textures = textures.clone();
            self.start(&ctx, move || {
                Ok(Done::File(textures.copy(index, &name).map_err(text)?))
            });
            return;
        }
        let several = textures.list.len() > 1;
        let remove = ui.add_enabled(several, egui::Button::new("Remove"));
        let hint = "Menus that still use this picture will not work anymore";
        if remove.on_hover_text(hint).clicked() {
            let textures = textures.clone();
            self.start(&ctx, move || {
                Ok(Done::File(textures.remove(index).map_err(text)?))
            });
        }
    }

    fn picture(&mut self, ui: &mut Ui) {
        let Some((shown, image)) = &self.picture else {
            return;
        };
        let state = (*shown, self.opaque);
        if self.handle.as_ref().is_none_or(|h| (h.0, h.1) != state) {
            let limit = ui.input(|i| i.max_texture_side);
            let mut small = None;
            while small
                .as_ref()
                .unwrap_or(image)
                .width
                .max(small.as_ref().unwrap_or(image).height)
                > limit
            {
                small = Some(small.as_ref().unwrap_or(image).half());
            }
            let source = small.as_ref().unwrap_or(image);
            let size = [source.width, source.height];
            let mut rgba = source.rgba.clone();
            if self.opaque {
                rgba.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            }
            let pixels = ColorImage::from_rgba_unmultiplied(size, &rgba);
            let options = TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                ..TextureOptions::LINEAR
            };
            let handle = ui.ctx().load_texture("vorschau", pixels, options);
            self.handle = Some((*shown, self.opaque, handle));
        }
        let Some((_, _, handle)) = &self.handle else {
            return;
        };
        let real = vec2(image.width as f32, image.height as f32);
        let points = ui.ctx().pixels_per_point();
        let room = ui.available_size() - vec2(8.0, 8.0);
        let size = if self.zoom > 0.0 {
            real * self.zoom / points
        } else {
            // kleine bilder darf man ruhig groß sehen
            real * (room.x / real.x).min(room.y / real.y).clamp(0.001, 8.0)
        };
        ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                checkers(ui, area);
                let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(handle.id(), area, all, Color32::WHITE);
            });
    }
}

impl Drop for MediaView {
    fn drop(&mut self) {
        if self.playing.is_some() {
            play::stop();
        }
    }
}

fn explain(response: egui::Response, can: &Result<(), String>) -> egui::Response {
    match can {
        Ok(()) => response,
        Err(reason) => response.on_disabled_hover_text(reason),
    }
}

fn save(path: PathBuf, data: Vec<u8>) -> Result<Done, String> {
    project::write_atomic(&path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Done::Saved(path))
}

/// Kariert, damit man Transparenz sieht
fn checkers(ui: &Ui, area: egui::Rect) {
    const SIZE: f32 = 12.0;
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let visible = painter.clip_rect();
    if !visible.is_positive() {
        return;
    }
    painter.rect_filled(visible, 0.0, Color32::from_gray(70));
    let first = ((visible.min - area.min) / SIZE).floor();
    let count = (visible.size() / SIZE).ceil() + vec2(1.0, 1.0);
    for y in 0..count.y as i32 {
        for x in 0..count.x as i32 {
            let (x, y) = (x + first.x as i32, y + first.y as i32);
            if (x + y) % 2 == 0 {
                let corner = area.min + vec2(x as f32, y as f32) * SIZE;
                let square = egui::Rect::from_min_size(corner, vec2(SIZE, SIZE));
                painter.rect_filled(square, 0.0, Color32::from_gray(100));
            }
        }
    }
}
