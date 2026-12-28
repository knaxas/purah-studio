//! Malt die 3D-Karte mit der Grafikkarte. Alles hier läuft nur, während egui gerade malt.
use std::collections::HashMap;

use eframe::{
    egui::PaintCallbackInfo,
    egui_glow::Painter,
    glow::{self, HasContext as _, PixelUnpackData},
};

use super::load::{CELLS, GROUND_VERTEX, Geometry, POINTS, Part, Picture, Tile, VERTEX};

pub enum Upload {
    Model(usize, Geometry3),
    Picture(Picture),
    Tile(usize, Tile3),
    /// Wie groß die Bilder sind, dann alle Böden hintereinander
    Grounds(usize, Vec<u8>),
    DropModel(usize),
    DropTile(usize),
    Clear,
}

/// Der Teil vom Modell, den nur die Grafikkarte braucht
pub struct Geometry3 {
    pub vertices: Vec<u8>,
    pub triangles: Vec<u8>,
    pub parts: Vec<Part>,
}

impl Geometry3 {
    pub fn from(geometry: &mut Geometry) -> Self {
        let triangles = geometry.triangles.iter();
        let copy = |p: &Part| Part {
            levels: p.levels.clone(),
            texture: p.texture.clone(),
            ..*p
        };
        Self {
            vertices: std::mem::take(&mut geometry.vertices),
            triangles: triangles.flat_map(|i| i.to_le_bytes()).collect(),
            parts: geometry.parts.iter().map(copy).collect(),
        }
    }
}

pub struct Tile3 {
    pub vertices: Vec<u8>,
    pub paint: Vec<u8>,
    pub water: Option<(Vec<u8>, Vec<u8>)>,
}

impl Tile3 {
    pub fn from(tile: &mut Tile) -> Self {
        let water = tile.water.take().map(|w| {
            let triangles = w.triangles.iter().flat_map(|i| i.to_le_bytes());
            (w.vertices, triangles.collect())
        });
        Self {
            vertices: std::mem::take(&mut tile.vertices),
            paint: std::mem::take(&mut tile.paint),
            water,
        }
    }
}

/// Ein Modell, das an vielen Stellen steht
pub struct Draw {
    pub model: usize,
    pub level: usize,
    pub first: usize,
    pub count: usize,
}

pub struct GroundDraw {
    pub tile: usize,
    pub corner: [f32; 3],
    /// Welche Viertel, der Rest kommt von feineren Kacheln
    pub quarters: [bool; 4],
}

/// Alles für ein Bild
#[derive(Default)]
pub struct Frame {
    pub view: [f32; 16],
    pub eye: [f32; 3],
    pub sky: [f32; 3],
    pub haze: f32,
    pub draws: Vec<Draw>,
    /// Je Objekt drei Zeilen Lage und eine Farbe
    pub places: Vec<u8>,
    pub ground: Vec<GroundDraw>,
    /// Wie oft sich jedes Bodenbild pro Meter wiederholt
    pub repeat: Vec<f32>,
    pub water: bool,
    pub uploads: Vec<Upload>,
}

pub const PLACE: usize = 64;

struct Model3 {
    array: glow::VertexArray,
    buffers: [glow::Buffer; 2],
    parts: Vec<Part>,
}

struct Ground3 {
    array: glow::VertexArray,
    buffer: glow::Buffer,
    paint: glow::Texture,
    water: Option<(glow::VertexArray, [glow::Buffer; 2], i32)>,
}

struct Target {
    size: [i32; 2],
    soft: glow::Framebuffer,
    plain: glow::Framebuffer,
    buffers: [glow::Renderbuffer; 3],
}

struct Tools {
    object: glow::Program,
    ground: glow::Program,
    places: glow::Buffer,
    /// Dreiecke für die vier Viertel einer Bodenkachel, für alle gleich
    quarters: glow::Buffer,
    quarter: i32,
    white: glow::Texture,
}

#[derive(Default)]
pub struct Gpu {
    tools: Option<Tools>,
    target: Option<Target>,
    models: HashMap<usize, Model3>,
    pictures: HashMap<String, glow::Texture>,
    tiles: HashMap<usize, Ground3>,
    grounds: Option<glow::Texture>,
    pub error: Option<String>,
}

fn quarter_triangles() -> Vec<u32> {
    let side = CELLS + 1;
    let half = CELLS / 2;
    let mut out = Vec::new();
    for quarter in 0..4 {
        let (left, top) = (quarter % 2 * half, quarter / 2 * half);
        let point = |x: usize, z: usize| (z * side + x) as u32;
        for z in top..top + half {
            for x in left..left + half {
                let [a, b, c, d] =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, k)| point(x + i, z + k));
                out.extend([a, c, b, b, c, d]);
            }
        }
        // die schürzen: erst drei waagrechte linien, dann drei senkrechte
        for line in [0, 1] {
            let (row, column) = (top / half + line, left / half + line);
            for i in 0..half {
                let (x, z) = (left + i, top + i);
                let low = |line: usize, i: usize| (POINTS + line * side + i) as u32;
                let edges = [
                    [
                        point(x, row * half),
                        point(x + 1, row * half),
                        low(row, x),
                        low(row, x + 1),
                    ],
                    [
                        point(column * half, z),
                        point(column * half, z + 1),
                        low(3 + column, z),
                        low(3 + column, z + 1),
                    ],
                ];
                for [a, b, c, d] in edges {
                    out.extend([a, c, b, b, c, d]);
                }
            }
        }
    }
    out
}

fn bytes(list: &[u32]) -> Vec<u8> {
    list.iter().flat_map(|i| i.to_le_bytes()).collect()
}

type Try<T> = Result<T, String>;

fn program(gl: &glow::Context, vertex: &str, fragment: &str) -> Try<glow::Program> {
    let old = gl.version().is_embedded;
    let head = if old {
        "#version 300 es\nprecision highp float;\nprecision highp int;\n"
    } else {
        "#version 330 core\n"
    };
    let light = include_str!("light.glsl");
    let sources = [
        (glow::VERTEX_SHADER, format!("{head}{vertex}")),
        (glow::FRAGMENT_SHADER, format!("{head}{light}{fragment}")),
    ];
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in sources {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

fn buffer(gl: &glow::Context, target: u32, data: &[u8]) -> Try<glow::Buffer> {
    unsafe {
        let buffer = gl.create_buffer()?;
        gl.bind_buffer(target, Some(buffer));
        gl.buffer_data_u8_slice(target, data, glow::STATIC_DRAW);
        Ok(buffer)
    }
}

fn ground_array(gl: &glow::Context, data: &[u8]) -> Try<(glow::VertexArray, glow::Buffer)> {
    unsafe {
        let array = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(array));
        let buffer = buffer(gl, glow::ARRAY_BUFFER, data)?;
        let size = GROUND_VERTEX as i32;
        gl.vertex_attrib_pointer_f32(0, 2, glow::UNSIGNED_SHORT, false, size, 0);
        gl.vertex_attrib_pointer_f32(1, 1, glow::FLOAT, false, size, 4);
        gl.vertex_attrib_pointer_f32(2, 4, glow::BYTE, true, size, 8);
        (0..3).for_each(|i| gl.enable_vertex_attrib_array(i));
        Ok((array, buffer))
    }
}

fn smooth(gl: &glow::Context, target: u32) {
    let filter = [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::REPEAT),
        (glow::TEXTURE_WRAP_T, glow::REPEAT),
    ];
    unsafe {
        gl.generate_mipmap(target);
        for (name, value) in filter {
            gl.tex_parameter_i32(target, name, value as i32);
        }
    }
}

fn texture(gl: &glow::Context, side: [usize; 2], rgba: &[u8]) -> Try<glow::Texture> {
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            side[0] as i32,
            side[1] as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            PixelUnpackData::Slice(Some(rgba)),
        );
        smooth(gl, glow::TEXTURE_2D);
        Ok(texture)
    }
}

impl Tools {
    fn new(gl: &glow::Context) -> Try<Self> {
        let version = gl.version();
        let enough = if version.is_embedded { (3, 0) } else { (3, 3) };
        if (version.major, version.minor) < enough {
            return Err("The 3D map needs a graphics driver with OpenGL 3.3".into());
        }
        let triangles = quarter_triangles();
        Ok(Self {
            object: program(gl, include_str!("object.vert"), include_str!("object.frag"))?,
            ground: program(gl, include_str!("ground.vert"), include_str!("ground.frag"))?,
            places: unsafe { gl.create_buffer()? },
            quarters: {
                unsafe { gl.bind_vertex_array(None) };
                buffer(gl, glow::ELEMENT_ARRAY_BUFFER, &bytes(&triangles))?
            },
            quarter: triangles.len() as i32 / 4,
            white: texture(gl, [1, 1], &[255; 4])?,
        })
    }
}

impl Target {
    fn new(gl: &glow::Context, size: [i32; 2]) -> Try<Self> {
        let [w, h] = size;
        unsafe {
            let most = gl.get_parameter_i32(glow::MAX_SAMPLES);
            let new = |samples: i32, format: u32| -> Try<glow::Renderbuffer> {
                let buffer = gl.create_renderbuffer()?;
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
                let kind = glow::RENDERBUFFER;
                gl.renderbuffer_storage_multisample(kind, samples, format, w, h);
                Ok(buffer)
            };
            let soft_samples = most.min(4);
            let buffers = [
                new(soft_samples, glow::RGBA8)?,
                new(soft_samples, glow::DEPTH_COMPONENT32F)?,
                new(0, glow::RGBA8)?,
            ];
            let frame = |color: glow::Renderbuffer| -> Try<glow::Framebuffer> {
                let frame = gl.create_framebuffer()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(color),
                );
                Ok(frame)
            };
            let plain = frame(buffers[2])?;
            let soft = frame(buffers[0])?;
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(buffers[1]),
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("The graphics driver refused to draw the 3D map".into());
            }
            Ok(Self {
                size,
                soft,
                plain,
                buffers,
            })
        }
    }

    fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.soft);
            gl.delete_framebuffer(self.plain);
            self.buffers.iter().for_each(|b| gl.delete_renderbuffer(*b));
        }
    }
}

impl Gpu {
    pub fn paint(&mut self, info: &PaintCallbackInfo, painter: &Painter, frame: &mut Frame) {
        if self.error.is_some() {
            return;
        }
        let gl = painter.gl();
        let area = info.viewport_in_pixels();
        let size = [area.width_px, area.height_px];
        if size[0] <= 0 || size[1] <= 0 {
            return;
        }
        if let Err(e) = self.draw(gl, frame, size) {
            self.error = Some(e);
        }
        let Some(target) = &self.target else { return };
        let (w, h) = (size[0], size[1]);
        let (x, y) = (area.left_px, area.from_bottom_px);
        let (color, near) = (glow::COLOR_BUFFER_BIT, glow::NEAREST);
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target.soft));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.plain));
            gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, color, near);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target.plain));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, painter.intermediate_fbo());
            gl.enable(glow::SCISSOR_TEST);
            gl.blit_framebuffer(0, 0, w, h, x, y, x + w, y + h, color, near);
            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
        }
    }

    fn upload(&mut self, gl: &glow::Context, what: Upload) -> Try<()> {
        match what {
            Upload::Model(index, geometry) => unsafe {
                let array = gl.create_vertex_array()?;
                gl.bind_vertex_array(Some(array));
                let points = buffer(gl, glow::ARRAY_BUFFER, &geometry.vertices)?;
                let size = VERTEX as i32;
                gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, size, 0);
                gl.vertex_attrib_pointer_f32(1, 3, glow::BYTE, true, size, 12);
                gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, size, 16);
                for i in 0..7 {
                    gl.enable_vertex_attrib_array(i);
                    gl.vertex_attrib_divisor(i, u32::from(i > 2));
                }
                let triangles = buffer(gl, glow::ELEMENT_ARRAY_BUFFER, &geometry.triangles)?;
                let model = Model3 {
                    array,
                    buffers: [points, triangles],
                    parts: geometry.parts,
                };
                if let Some(old) = self.models.insert(index, model) {
                    old.delete(gl);
                }
            },
            Upload::Picture(picture) => {
                let new = texture(gl, picture.side, &picture.rgba)?;
                self.pictures.insert(picture.name, new);
            }
            Upload::Tile(index, tile) => unsafe {
                let (array, points) = ground_array(gl, &tile.vertices)?;
                let quarters = self.tools.as_ref().map(|t| t.quarters);
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, quarters);
                let water = match &tile.water {
                    Some((vertices, triangles)) => {
                        let (array, points) = ground_array(gl, vertices)?;
                        let list = buffer(gl, glow::ELEMENT_ARRAY_BUFFER, triangles)?;
                        Some((array, [points, list], triangles.len() as i32 / 4))
                    }
                    None => None,
                };
                let paint = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(paint));
                let side = (tile.paint.len() as f32 / 4.0).sqrt() as i32;
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8UI as i32,
                    side,
                    side,
                    0,
                    glow::RGBA_INTEGER,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(&tile.paint)),
                );
                for filter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, filter, glow::NEAREST as i32);
                }
                let tile = Ground3 {
                    array,
                    buffer: points,
                    paint,
                    water,
                };
                if let Some(old) = self.tiles.insert(index, tile) {
                    old.delete(gl);
                }
            },
            Upload::Grounds(side, rgba) => unsafe {
                let texture = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(texture));
                gl.tex_image_3d(
                    glow::TEXTURE_2D_ARRAY,
                    0,
                    glow::RGBA8 as i32,
                    side as i32,
                    side as i32,
                    (rgba.len() / (side * side * 4)) as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(&rgba)),
                );
                smooth(gl, glow::TEXTURE_2D_ARRAY);
                if let Some(old) = self.grounds.replace(texture) {
                    gl.delete_texture(old);
                }
            },
            Upload::DropModel(index) => {
                if let Some(old) = self.models.remove(&index) {
                    old.delete(gl);
                }
            }
            Upload::DropTile(index) => {
                if let Some(old) = self.tiles.remove(&index) {
                    old.delete(gl);
                }
            }
            Upload::Clear => {
                self.models.drain().for_each(|(_, old)| old.delete(gl));
                self.tiles.drain().for_each(|(_, old)| old.delete(gl));
                for (_, old) in self.pictures.drain() {
                    unsafe { gl.delete_texture(old) };
                }
            }
        }
        Ok(())
    }

    fn draw(&mut self, gl: &glow::Context, frame: &mut Frame, size: [i32; 2]) -> Try<()> {
        unsafe {
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.active_texture(glow::TEXTURE0);
        }
        if self.tools.is_none() {
            self.tools = Some(Tools::new(gl)?);
        }
        for upload in std::mem::take(&mut frame.uploads) {
            self.upload(gl, upload)?;
        }
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            if let Some(old) = self.target.take() {
                old.delete(gl);
            }
            self.target = Some(Target::new(gl, size)?);
        }
        let (Some(tools), Some(target)) = (&self.tools, &self.target) else {
            return Ok(());
        };
        let start = |program: glow::Program| unsafe {
            gl.use_program(Some(program));
            let place = |name: &str| gl.get_uniform_location(program, name);
            gl.uniform_matrix_4_f32_slice(place("view").as_ref(), false, &frame.view);
            gl.uniform_3_f32_slice(place("sky").as_ref(), &frame.sky);
            gl.uniform_1_f32(place("haze").as_ref(), frame.haze);
        };
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.soft));
            gl.viewport(0, 0, size[0], size[1]);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            let [r, g, b] = frame.sky;
            gl.clear_color(r, g, b, 1.0);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, self.grounds);
            gl.active_texture(glow::TEXTURE0);
            start(tools.object);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(tools.places));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &frame.places, glow::STREAM_DRAW);
            let place = |name: &str| gl.get_uniform_location(tools.object, name);
            let (base, cutout) = (place("base"), place("cutout"));
            let (layer, wall) = (place("layer"), place("wall"));
            gl.uniform_3_f32_slice(place("eye").as_ref(), &frame.eye);
            gl.uniform_1_i32(place("picture").as_ref(), 0);
            gl.uniform_1_i32(place("grounds").as_ref(), 1);
            for draw in &frame.draws {
                let Some(model) = self.models.get(&draw.model) else {
                    continue;
                };
                gl.bind_vertex_array(Some(model.array));
                for i in 0..4 {
                    let at = (draw.first * PLACE + i * 16) as i32;
                    let (slot, step) = (3 + i as u32, PLACE as i32);
                    gl.vertex_attrib_pointer_f32(slot, 4, glow::FLOAT, false, step, at);
                }
                for part in &model.parts {
                    let list = &part.levels[draw.level];
                    if list.is_empty() {
                        continue;
                    }
                    let own = part.texture.as_ref().and_then(|t| self.pictures.get(t));
                    gl.bind_texture(glow::TEXTURE_2D, Some(own.copied().unwrap_or(tools.white)));
                    let gray = own.is_none() && part.texture.is_some();
                    let color = if gray { [0.6; 3] } else { part.color };
                    gl.uniform_3_f32_slice(base.as_ref(), &color);
                    gl.uniform_1_i32(cutout.as_ref(), i32::from(part.cutout));
                    let number = part.layer.filter(|_| self.grounds.is_some());
                    gl.uniform_1_i32(layer.as_ref(), number.map_or(-1, i32::from));
                    let is_wall = part.is_wall && number.is_some();
                    gl.uniform_1_i32(wall.as_ref(), i32::from(is_wall));
                    // von oben schaut man so durch die decke vom untergrund
                    if part.is_wall {
                        gl.enable(glow::CULL_FACE);
                    } else {
                        gl.disable(glow::CULL_FACE);
                    }
                    gl.draw_elements_instanced(
                        glow::TRIANGLES,
                        list.len() as i32,
                        glow::UNSIGNED_INT,
                        list.start as i32 * 4,
                        draw.count as i32,
                    );
                }
            }

            gl.disable(glow::CULL_FACE);
            start(tools.ground);
            let place = |name: &str| gl.get_uniform_location(tools.ground, name);
            let (corner, water) = (place("corner"), place("water"));
            let quarters = place("quarters");
            gl.uniform_1_f32_slice(place("repeat").as_ref(), &frame.repeat);
            gl.uniform_3_f32_slice(place("eye").as_ref(), &frame.eye);
            gl.uniform_1_i32(place("paint").as_ref(), 0);
            gl.uniform_1_i32(place("grounds").as_ref(), 1);
            gl.uniform_1_i32(water.as_ref(), 0);
            for draw in &frame.ground {
                let Some(tile) = self.tiles.get(&draw.tile) else {
                    continue;
                };
                gl.bind_vertex_array(Some(tile.array));
                gl.bind_texture(glow::TEXTURE_2D, Some(tile.paint));
                gl.uniform_3_f32_slice(corner.as_ref(), &draw.corner);
                for (i, _) in draw.quarters.iter().enumerate().filter(|q| *q.1) {
                    let at = i as i32 * tools.quarter * 4;
                    gl.draw_elements(glow::TRIANGLES, tools.quarter, glow::UNSIGNED_INT, at);
                }
            }
            if frame.water {
                gl.uniform_1_i32(water.as_ref(), 1);
                gl.enable(glow::BLEND);
                gl.blend_equation(glow::FUNC_ADD);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
                for draw in frame.ground.iter().filter(|d| d.quarters.contains(&true)) {
                    let water = self.tiles.get(&draw.tile).and_then(|t| t.water.as_ref());
                    let Some((array, _, count)) = water else {
                        continue;
                    };
                    gl.bind_vertex_array(Some(*array));
                    let shown = draw.quarters.map(|q| f32::from(u8::from(q)));
                    gl.uniform_4_f32_slice(quarters.as_ref(), &shown);
                    gl.uniform_3_f32_slice(corner.as_ref(), &draw.corner);
                    gl.draw_elements(glow::TRIANGLES, *count, glow::UNSIGNED_INT, 0);
                }
                gl.depth_mask(true);
            }
            gl.disable(glow::DEPTH_TEST);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        Ok(())
    }
}

impl Model3 {
    fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.array);
            self.buffers.iter().for_each(|b| gl.delete_buffer(*b));
        }
    }
}

impl Ground3 {
    fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.array);
            gl.delete_buffer(self.buffer);
            gl.delete_texture(self.paint);
            if let Some((array, buffers, _)) = &self.water {
                gl.delete_vertex_array(*array);
                buffers.iter().for_each(|b| gl.delete_buffer(*b));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarters_only_use_existing_points() {
        let triangles = quarter_triangles();
        let count = POINTS + (CELLS + 1) * 6;
        assert!(triangles.iter().all(|i| (*i as usize) < count));
        assert_eq!(triangles.len() % 4, 0);
        // jeder punkt der kachel kommt vor
        let mut used = vec![false; count];
        triangles.iter().for_each(|i| used[*i as usize] = true);
        assert!(used.iter().all(|u| *u));
    }
}
