use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Color32, ColorImage, ComboBox, Context, DragValue, Key, Modifiers, ScrollArea, TextEdit,
    TextureHandle, TextureOptions, Ui, vec2,
};
use media::{
    bars::Bars,
    image::Image,
    sound::{Audio, Sound},
    texture::Textures,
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
}

/// Zeile in der Tonliste, einmal ausgelesen
struct Row {
    name: String,
    info: String,
    can_play: Result<(), String>,
    can_replace: Result<(), String>,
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
    if Bars::detect(data) {
        return Some(Bars::open(data).map(bars).map_err(text));
    }
    None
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
        };
        match sound {
            Ok(sound) => {
                row.info = length(&sound);
                if sound.is_prefetch && sound.present > 0 {
                    row.info += ", only the beginning is here";
                }
                row.can_replace = sound.can_replace().map_err(text);
                row.can_play = row.can_replace.clone();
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
    pub fn new(data: Vec<u8>) -> Option<Result<Self, (String, Vec<u8>)>> {
        let file = match open(&data)? {
            Ok(file) => file,
            Err(e) => return Some(Err((e, data))),
        };
        Some(Ok(Self {
            file,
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
        }))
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
        }
    }

    /// Neuen Inhalt übernehmen, der alte bleibt für Strg+Z.
    pub fn change(&mut self, data: Vec<u8>) -> Result<(), String> {
        self.file = open(&data).unwrap_or_else(|| Err("The result is unusable".into()))?;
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
            && let Some(Ok(file)) = open(&old.1)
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
            File::Textures(_) => Err("This is not a sound".into()),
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
        match self.file {
            File::Textures(_) => extension == "png",
            File::Sound(_) => extension == "wav",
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
        let read =
            move || fs::read(&path).map_err(|e| format!("{} cannot be read: {e}", path.display()));
        match &self.file {
            File::Textures(textures) => {
                let (textures, layer) = (textures.clone(), self.layer);
                self.start(ctx, move || {
                    let image = Image::from_png(&read()?).map_err(text)?;
                    let new = textures.replace(index, layer, &image).map_err(text)?;
                    Ok(Done::File(new))
                });
            }
            File::Sound(sound) => {
                let sound = sound.clone();
                self.start(ctx, move || {
                    let audio = Audio::from_wav(&read()?).map_err(text)?;
                    Ok(Done::File(sound.replace(audio).map_err(text)?))
                });
            }
            File::Bars(bars, _) => {
                let bars = bars.clone();
                self.start(ctx, move || {
                    let audio = Audio::from_wav(&read()?).map_err(text)?;
                    let sound = bars.sound(index).and_then(|s| s.replace(audio));
                    let new = sound.and_then(|s| bars.replace(index, &s)).map_err(text)?;
                    Ok(Done::File(new))
                });
            }
        }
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
                    .map(|()| "Replaced. Ctrl+Z undoes it.".into()),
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
                ui.horizontal(|ui| self.sound_buttons(ui, 0, "klang", &can, &can));
                self.messages(ui);
            }
            File::Bars(..) => self.list(ui),
        }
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
                .add_filter("WAV", &["wav"])
                .pick_file()
        {
            self.replace(&ctx, index, path);
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Filter");
            ui.add(TextEdit::singleline(&mut self.filter).desired_width(220.0));
            self.messages(ui);
        });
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
            ui.checkbox(&mut self.opaque, "Ignore transparency");
            for (zoom, name) in [(0.0, "Fit"), (1.0, "100 %"), (4.0, "400 %")] {
                ui.selectable_value(&mut self.zoom, zoom, name);
            }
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
                Some(p) if p.is_writable() => Ok(()),
                _ => Err("The editor cannot write this image format".to_owned()),
            };
            let button =
                ui.add_enabled(idle && can.is_ok(), egui::Button::new("Replace with PNG …"));
            if explain(button, &can).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .pick_file()
            {
                self.replace(&ctx, self.texture, path);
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
