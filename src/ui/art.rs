//! Pictures: covers, the lily, and the pond behind everything.

use std::{collections::HashMap, f32::consts::TAU, fs, io::Cursor, path::Path};

use eframe::egui::{
    Color32, ColorImage, Context, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, Stroke, TextureFilter, TextureHandle,
    TextureOptions, TextureWrapMode, Vec2, epaint::RectShape, lerp, pos2, vec2,
};
use image::{ImageReader, Limits, imageops};
use lily_launcher::catalog::COVERS;

use super::theme::{DEEP, LEAF, POND, mix};

const SMOOTH: TextureOptions = TextureOptions {
    magnification: TextureFilter::Linear,
    minification: TextureFilter::Linear,
    wrap_mode: TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(TextureFilter::Linear),
};

pub struct Art {
    covers: HashMap<String, Cover>,
    pub lily: TextureHandle,
}

struct Cover {
    texture: TextureHandle,
    painted: bool,
    /// Whether there was a file to read when it was made.
    had_file: bool,
}

impl Art {
    pub fn new(ctx: &Context) -> Self {
        let lily = decode(include_bytes!("../../assets/lily.png")).expect("the lily");
        Self { covers: HashMap::new(), lily: ctx.load_texture("lily", lily, SMOOTH) }
    }

    /// The cover of a game, and whether it is only a stand-in that needs the title written on it.
    pub fn cover(&mut self, ctx: &Context, id: &str, file: Option<&Path>) -> (TextureHandle, bool) {
        let outdated = self.covers.get(id).is_none_or(|c| c.painted && !c.had_file && file.is_some());
        if outdated {
            let own = COVERS.iter().find(|(name, _)| *name == id).and_then(|(_, bytes)| decode(bytes));
            let picture = own.or_else(|| decode(&fs::read(file?).ok()?));
            let painted = picture.is_none();
            let texture = ctx.load_texture(id, picture.unwrap_or_else(|| stand_in(id)), SMOOTH);
            self.covers.insert(id.into(), Cover { texture, painted, had_file: file.is_some() });
        }
        let cover = &self.covers[id];
        (cover.texture.clone(), cover.painted)
    }
}

/// Small pictures are pixel art. Enlarged by whole pixels first, they stay crisp at any size.
fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(4096), Some(4096));
    reader.limits(limits);
    let mut image = reader.decode().ok()?.into_rgba8();
    let (w, h) = image.dimensions();
    if (300..=800).contains(&w) {
        let n = 1500_u32.div_ceil(w);
        image = imageops::resize(&image, w * n, h * n, imageops::FilterType::Nearest);
    }
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, &image))
}

/// Ripples in a colour of the game's own.
fn stand_in(id: &str) -> ColorImage {
    let hash = id.bytes().fold(2_166_136_261_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
    let part = |shift: u32| (hash >> shift & 0xff) as f32 / 255.0;
    let hue = |offset: f32| {
        let channel = |third: f32| (0.5 + 0.5 * ((part(0) + offset + third / 3.0) * TAU).cos()) * 120.0 + 30.0;
        Color32::from_rgb(channel(0.0) as u8, channel(2.0) as u8, channel(1.0) as u8)
    };
    let (top, bottom) = (hue(0.0), mix(hue(0.12), DEEP, 0.55));
    let (w, h) = (640_usize, 360_usize);
    let drops = [vec2(part(8), 0.35), vec2(part(16), 0.8), vec2(part(24), 0.1)];
    let pixel = |i: usize| {
        let p = vec2((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        let wave: f32 = drops
            .iter()
            .map(|d| {
                let r = ((p - *d) * vec2(1.0, 1.5)).length();
                ((r * 60.0).sin().max(0.0).powi(6)) * (-r * 4.0).exp()
            })
            .sum();
        mix(mix(top, bottom, p.y), Color32::WHITE, (wave * 0.35).min(0.5))
    };
    ColorImage::new([w, h], (0..w * h).map(pixel).collect())
}

/// Fills a rounded rectangle with a picture, cutting off what sticks out.
pub fn paint_cover(painter: &Painter, texture: &TextureHandle, rect: Rect, radius: CornerRadius, tint: Color32) {
    let (have, want) = (texture.resolution_vec2(), rect.size());
    let scale = (want.x / have.x).max(want.y / have.y);
    let part = want / (have * scale);
    // Titles are in the upper half, so more goes at the bottom.
    let uv = Rect::from_min_size(pos2((1.0 - part.x) * 0.5, (1.0 - part.y) * 0.3), part);
    painter.add(RectShape::filled(rect, radius, tint).with_texture(texture.id(), uv));
}

/// The background: dark water with a few leaves and rings on it.
pub fn pond(painter: &Painter, rect: Rect) {
    let mut water = Mesh::default();
    for (y, color) in [(rect.top(), POND), (rect.bottom(), DEEP)] {
        water.colored_vertex(pos2(rect.left(), y), color);
        water.colored_vertex(pos2(rect.right(), y), color);
    }
    water.add_triangle(0, 1, 2);
    water.add_triangle(1, 2, 3);
    painter.add(Shape::mesh(water));

    let at = |x: f32, y: f32| pos2(lerp(rect.x_range(), x), lerp(rect.y_range(), y));
    for (c, r) in [(at(0.93, 0.95), 330.0), (at(0.04, 0.55), 210.0), (at(0.62, 0.02), 240.0)] {
        for ring in 1..=4 {
            let size = vec2(1.0, 0.42) * r * ring as f32 / 2.6;
            let color = LEAF.gamma_multiply(0.075 / ring as f32);
            painter.add(Shape::ellipse_stroke(c, size, Stroke::new(1.5, color)));
        }
    }
    for (c, r, turn) in [
        (at(0.93, 0.95), 190.0, 0.62),
        (at(0.78, 1.0), 95.0, 0.1),
        (at(0.04, 0.55), 80.0, 0.9),
        (at(0.0, 0.98), 150.0, 0.8),
        (at(0.62, 0.02), 70.0, 0.3),
    ] {
        pad(painter, c, r, turn);
    }
}

/// A lily pad, seen from the side it is lit from.
fn pad(painter: &Painter, c: Pos2, r: f32, turn: f32) {
    let color = LEAF.gamma_multiply(0.055);
    let edge = |t: f32| {
        let v = Vec2::angled((turn + 0.045 + t * 0.91) * TAU) * r;
        c + vec2(v.x, v.y * 0.42)
    };
    const N: u32 = 64;
    let mut leaf = Mesh::default();
    leaf.colored_vertex(c, color);
    for i in 0..=N {
        leaf.colored_vertex(edge(i as f32 / N as f32), color);
        if i > 0 {
            leaf.add_triangle(0, i, i + 1);
        }
    }
    painter.add(Shape::mesh(leaf));
    let mut outline: Vec<_> = (0..=N).map(|i| edge(i as f32 / N as f32)).collect();
    outline.push(c);
    painter.add(Shape::closed_line(outline, Stroke::new(1.5, LEAF.gamma_multiply(0.07))));
    for i in 1..8 {
        painter.line_segment([c, c.lerp(edge(i as f32 / 8.0), 0.82)], Stroke::new(1.0, LEAF.gamma_multiply(0.05)));
    }
}
