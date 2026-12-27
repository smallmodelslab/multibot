//! Photos, gradients and patterns: what is painted as pixels, made at the
//! size it is shown at.

use std::{
    fmt,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io::Cursor,
    sync::Arc,
};

use image::{Frame, ImageReader, Limits, RgbaImage, imageops};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    RadialGradient, Shader, SpreadMode, Transform,
};

use crate::{
    metafile,
    package::Package,
    page::{Affine, Color, Outline, Rect, Spot, Step},
};

/// The most pixels a picture is painted with, along a side.
const WIDEST: f32 = 4096.;

#[derive(Clone)]
pub struct Picture {
    pub cover: Cover,
    /// Its size on the page.
    pub size: (f32, f32),
    /// What of it shows, where that isn't all of its box.
    pub shape: Option<Outline>,
    /// Tells it from the others, and the same one used twice.
    pub key: u64,
}

#[derive(Clone)]
pub enum Cover {
    Image(Image),
    Linear {
        from: Spot,
        to: Spot,
        stops: Vec<(f32, Color)>,
    },
    /// From the middle out, in a unit square laid by `by`.
    Around {
        by: Affine,
        is_square: bool,
        middle: Spot,
        stops: Vec<(f32, Color)>,
    },
    Pattern {
        name: String,
        front: Color,
        back: Color,
    },
}

#[derive(Clone)]
pub struct Image {
    pub package: Arc<Package>,
    pub part: String,
    /// What is cut from each side, as parts of its size: left, top, right,
    /// bottom.
    pub crop: [f32; 4],
    /// Where the unit square it fills goes, in the picture's box.
    pub by: Affine,
    /// The size it is repeated at, for one that is.
    pub tile: Option<(f32, f32)>,
    pub tint: Tint,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tint {
    pub fade: Option<f32>,
    pub is_gray: bool,
    pub brighter: f32,
    pub contrast: f32,
    pub duotone: Option<(Color, Color)>,
    /// A colour that isn't shown.
    pub without: Option<Color>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {:?} ", self.size, self.shape)?;
        match &self.cover {
            Cover::Image(it) => write!(
                f,
                "{:p} {} {:?} {:?} {:?} {:?}",
                Arc::as_ptr(&it.package),
                it.part,
                it.crop,
                it.by,
                it.tile,
                it.tint
            ),
            Cover::Linear { from, to, stops } => write!(f, "{from:?} {to:?} {stops:?}"),
            Cover::Around {
                by,
                is_square,
                middle,
                stops,
            } => write!(f, "{by:?} {is_square} {middle:?} {stops:?}"),
            Cover::Pattern { name, front, back } => write!(f, "{name} {front:?} {back:?}"),
        }
    }
}

impl Picture {
    pub fn new(cover: Cover, size: (f32, f32), shape: Option<Outline>) -> Self {
        let mut picture = Self {
            cover,
            size,
            shape,
            key: 0,
        };
        let mut hasher = DefaultHasher::new();
        format!("{picture:?}").hash(&mut hasher);
        picture.key = hasher.finish();
        picture
    }

    /// The same turned, mirrored or stretched along with its box.
    pub fn moved(&self, rect: Rect, by: &Affine) -> (Rect, Self) {
        let shape = match &self.shape {
            Some(shape) => shape.clone(),
            None => Outline::rect(Rect::new(0., 0., rect.w, rect.h)),
        };
        let onto = Affine::shift(rect.x, rect.y).then(*by);
        let placed = onto.around_rect(shape.bounds());
        let local = onto.then(Affine::shift(-placed.x, -placed.y));
        let cover = match &self.cover {
            Cover::Image(image) => Cover::Image(Image {
                by: image.by.then(local),
                ..image.clone()
            }),
            Cover::Linear { from, to, stops } => Cover::Linear {
                from: local.apply(*from),
                to: local.apply(*to),
                stops: stops.clone(),
            },
            Cover::Around {
                by,
                is_square,
                middle,
                stops,
            } => Cover::Around {
                by: by.then(local),
                is_square: *is_square,
                middle: *middle,
                stops: stops.clone(),
            },
            pattern @ Cover::Pattern { .. } => pattern.clone(),
        };
        let picture = Self::new(cover, (placed.w, placed.h), Some(shape.moved(&local)));
        (placed, picture)
    }

    /// Its pixels, at so many for each unit of the page.
    pub fn render(&self, scale: f32) -> Option<RgbaImage> {
        let (w, h) = self.size;
        if w <= 0. || h <= 0. {
            return None;
        }
        let scale = scale.min(WIDEST / w.max(h));
        let fits = |length: f32| (length * scale).ceil().clamp(1., WIDEST) as u32;
        let (width, height) = (fits(w), fits(h));
        if let (Cover::Image(image), None) = (&self.cover, &self.shape)
            && image.tile.is_none()
            && image.by == Affine::scale(w, h)
        {
            return image.pixels(width, height);
        }

        let mut canvas = Pixmap::new(width, height)?;
        let outline = match &self.shape {
            Some(shape) => shape.clone(),
            None => Outline::rect(Rect::new(0., 0., w, h)),
        };
        let path = skia_path(&outline)?;
        let onto = Transform::from_scale(scale, scale);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        // Kept for as long as the paint points to it.
        let tile;
        paint.shader = match &self.cover {
            Cover::Image(image) => {
                let shown = image.tile.unwrap_or((
                    (image.by.a.hypot(image.by.b)).abs(),
                    (image.by.c.hypot(image.by.d)).abs(),
                ));
                let pixels = image.pixels(fits(shown.0), fits(shown.1))?;
                let (across, down) = (pixels.width() as f32, pixels.height() as f32);
                tile = pixmap(&pixels)?;
                let unit = match image.tile {
                    Some((w, h)) => Affine::scale(w / across, h / down)
                        .then(Affine::shift(image.by.e, image.by.f)),
                    None => Affine::scale(1. / across, 1. / down).then(image.by),
                };
                tiny_skia::Pattern::new(
                    tile.as_ref(),
                    if image.tile.is_some() {
                        SpreadMode::Repeat
                    } else {
                        SpreadMode::Pad
                    },
                    FilterQuality::Bilinear,
                    1.,
                    transform(&unit),
                )
            }
            Cover::Linear { from, to, stops } => LinearGradient::new(
                Point::from_xy(from.0, from.1),
                Point::from_xy(to.0, to.1),
                skia_stops(stops),
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| flat(stops)),
            Cover::Around {
                by,
                is_square: false,
                middle,
                stops,
            } => {
                // As far as the corner furthest from the middle.
                let reach = (middle.0.max(1. - middle.0)).hypot(middle.1.max(1. - middle.1));
                let middle = Point::from_xy(middle.0, middle.1);
                RadialGradient::new(
                    middle,
                    0.,
                    middle,
                    reach,
                    skia_stops(stops),
                    SpreadMode::Pad,
                    transform(by),
                )
                .unwrap_or_else(|| flat(stops))
            }
            Cover::Around {
                by, middle, stops, ..
            } => {
                tile = squares(*middle, stops)?;
                let unit = Affine::scale(1. / 128., 1. / 128.).then(*by);
                tiny_skia::Pattern::new(
                    tile.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.,
                    transform(&unit),
                )
            }
            Cover::Pattern { name, front, back } => {
                tile = pattern(name, *front, *back)?;
                tiny_skia::Pattern::new(
                    tile.as_ref(),
                    SpreadMode::Repeat,
                    FilterQuality::Nearest,
                    1.,
                    Transform::identity(),
                )
            }
        };
        canvas.fill_path(&path, &paint, FillRule::EvenOdd, onto, None);
        let pixels = canvas
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let pixel = pixel.demultiply();
                [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
            })
            .collect();
        RgbaImage::from_raw(width, height, pixels)
    }
}

/// Ready for the window, which wants its colours the other way round.
pub fn frame(mut pixels: RgbaImage) -> Arc<gpui::RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(gpui::RenderImage::new(vec![Frame::new(pixels)]))
}

impl Image {
    /// All of a picture in a box of this size.
    pub fn filling(package: &Arc<Package>, part: &str, size: (f32, f32)) -> Self {
        Self {
            package: package.clone(),
            part: part.to_owned(),
            crop: [0.; 4],
            by: Affine::scale(size.0, size.1),
            tile: None,
            tint: Tint::default(),
        }
    }

    /// What is left after cropping, in no more pixels than asked for.
    fn pixels(&self, width: u32, height: u32) -> Option<RgbaImage> {
        let bytes = self.package.bytes(&self.part).ok()?;
        let mut pixels = decode(&bytes, (width, height))?;
        let [left, top, right, bottom] = self.crop;
        if self.crop != [0.; 4] {
            pixels = crop(&pixels, (left, top, right, bottom))?;
        }
        if pixels.width() > width || pixels.height() > height {
            let (width, height) = (pixels.width().min(width), pixels.height().min(height));
            pixels = imageops::thumbnail(&pixels, width.max(1), height.max(1));
        }
        self.tint.apply(&mut pixels);
        Some(pixels)
    }

    /// Its own size in pixels.
    pub fn natural_size(&self) -> Option<(u32, u32)> {
        let bytes = self.package.bytes(&self.part).ok()?;
        ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
            .or_else(|| metafile::size(&bytes))
    }
}

fn decode(bytes: &[u8], shown: (u32, u32)) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if reader.format().is_none() {
        return metafile::render(bytes, shown);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

/// Cropping less than nothing leaves room around it.
fn crop(pixels: &RgbaImage, (left, top, right, bottom): (f32, f32, f32, f32)) -> Option<RgbaImage> {
    let (w, h) = (pixels.width() as f32, pixels.height() as f32);
    let (x, y) = ((left * w).round() as i64, (top * h).round() as i64);
    let width = (w * (1. - left - right)).round().clamp(1., 20_000.) as u32;
    let height = (h * (1. - top - bottom)).round().clamp(1., 20_000.) as u32;
    if x >= 0
        && y >= 0
        && x + i64::from(width) <= i64::from(pixels.width())
        && y + i64::from(height) <= i64::from(pixels.height())
    {
        return Some(imageops::crop_imm(pixels, x as u32, y as u32, width, height).to_image());
    }
    if u64::from(width) * u64::from(height) > 64_000_000 {
        return None;
    }
    let mut room = RgbaImage::new(width, height);
    imageops::replace(&mut room, pixels, -x, -y);
    Some(room)
}

impl Tint {
    fn apply(&self, pixels: &mut RgbaImage) {
        if *self == Self::default() {
            return;
        }
        let fade = self.fade.unwrap_or(1.);
        for pixel in pixels.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            if let Some(without) = self.without {
                let far = |one: u8, other: u8| one.abs_diff(other) > 8;
                if !far(r, without.r) && !far(g, without.g) && !far(b, without.b) {
                    pixel.0[3] = 0;
                    continue;
                }
            }
            let mut color = [
                f32::from(r) / 255.,
                f32::from(g) / 255.,
                f32::from(b) / 255.,
            ];
            let gray = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
            if self.is_gray {
                color = [gray; 3];
            }
            if let Some((dark, light)) = self.duotone {
                let mixed = dark.mix(light, gray);
                color = [mixed.r, mixed.g, mixed.b].map(|part| f32::from(part) / 255.);
            }
            if self.brighter != 0. || self.contrast != 0. {
                let steeper = if self.contrast >= 0. {
                    1. / (1. - self.contrast.min(0.99))
                } else {
                    1. + self.contrast
                };
                color = color.map(|part| (part - 0.5) * steeper + 0.5 + self.brighter);
            }
            let whole = |part: f32| (part.clamp(0., 1.) * 255.).round() as u8;
            pixel.0 = [
                whole(color[0]),
                whole(color[1]),
                whole(color[2]),
                (f32::from(a) * fade).round() as u8,
            ];
        }
    }
}

fn transform(by: &Affine) -> Transform {
    Transform::from_row(by.a, by.b, by.c, by.d, by.e, by.f)
}

fn skia_color(color: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a)
}

fn skia_stops(stops: &[(f32, Color)]) -> Vec<GradientStop> {
    stops
        .iter()
        .map(|(at, color)| GradientStop::new(*at, skia_color(*color)))
        .collect()
}

fn flat(stops: &[(f32, Color)]) -> Shader<'static> {
    Shader::SolidColor(skia_color(
        stops.first().map_or(Color::default(), |(_, color)| *color),
    ))
}

fn pixmap(pixels: &RgbaImage) -> Option<Pixmap> {
    let mut map = Pixmap::new(pixels.width(), pixels.height())?;
    for (to, from) in map.pixels_mut().iter_mut().zip(pixels.pixels()) {
        let [r, g, b, a] = from.0;
        *to = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(map)
}

pub fn skia_path(outline: &Outline) -> Option<tiny_skia::Path> {
    let mut path = PathBuilder::new();
    for step in &outline.0 {
        match *step {
            Step::Move((x, y)) => path.move_to(x, y),
            Step::Line((x, y)) => path.line_to(x, y),
            Step::Cubic((x1, y1), (x2, y2), (x, y)) => path.cubic_to(x1, y1, x2, y2, x, y),
            Step::Close => path.close(),
        }
    }
    path.finish()
}

fn color_at(stops: &[(f32, Color)], at: f32) -> Color {
    let after = stops.partition_point(|(stop, _)| *stop < at);
    match (
        after.checked_sub(1).and_then(|it| stops.get(it)),
        stops.get(after),
    ) {
        (Some((from, one)), Some((to, other))) if to > from => {
            one.mix(*other, (at - from) / (to - from))
        }
        (_, Some((_, color))) | (Some((_, color)), None) => *color,
        (None, None) => Color::default(),
    }
}

/// Rectangles around a middle, each in its colour.
fn squares(middle: Spot, stops: &[(f32, Color)]) -> Option<Pixmap> {
    let mut map = Pixmap::new(128, 128)?;
    for (index, pixel) in map.pixels_mut().iter_mut().enumerate() {
        let spot = (
            ((index % 128) as f32 + 0.5) / 128.,
            ((index / 128) as f32 + 0.5) / 128.,
        );
        let part = |at: f32, middle: f32| {
            if at < middle {
                (middle - at) / middle.max(0.001)
            } else {
                (at - middle) / (1. - middle).max(0.001)
            }
        };
        let out = part(spot.0, middle.0).max(part(spot.1, middle.1));
        let color = color_at(stops, out);
        *pixel = tiny_skia::ColorU8::from_rgba(color.r, color.g, color.b, color.a).premultiply();
    }
    Some(map)
}

/// Office's hatches, dots and grids, in tiles of eight pixels.
fn pattern(name: &str, front: Color, back: Color) -> Option<Pixmap> {
    // Which of a tile's pixels come first as it gets darker.
    const ORDER: [[u8; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];
    let is_front = |x: usize, y: usize| -> bool {
        let up = (x + y) % 8;
        let down = (x + 8 - y) % 8;
        if let Some(part) = name
            .strip_prefix("pct")
            .and_then(|it| it.parse::<f32>().ok())
        {
            return f32::from(ORDER[y][x]) < part / 100. * 64.;
        }
        match name {
            "ltUpDiag" => up.is_multiple_of(4),
            "dkUpDiag" => up % 4 < 2,
            "wdUpDiag" | "upDiag" => up < 3,
            "ltDnDiag" => down.is_multiple_of(4),
            "dkDnDiag" => down % 4 < 2,
            "wdDnDiag" | "dnDiag" => down < 3,
            "dashUpDiag" => up.is_multiple_of(4) && y < 4,
            "dashDnDiag" => down.is_multiple_of(4) && y < 4,
            "horz" => y == 0,
            "ltHorz" | "narHorz" => y.is_multiple_of(4),
            "dkHorz" => y % 4 < 2,
            "dashHorz" => (y == 0 && x < 4) || (y == 4 && x >= 4),
            "vert" => x == 0,
            "ltVert" | "narVert" => x.is_multiple_of(4),
            "dkVert" => x % 4 < 2,
            "dashVert" => (x == 0 && y < 4) || (x == 4 && y >= 4),
            "cross" | "lgGrid" => x == 0 || y == 0,
            "smGrid" => x.is_multiple_of(4) || y.is_multiple_of(4),
            "dotGrid" => (x == 0 && y.is_multiple_of(2)) || (y == 0 && x.is_multiple_of(2)),
            "diagCross" | "openDmnd" => up == 0 || down == 0,
            "dotDmnd" => (up == 0 || down == 0) && x.is_multiple_of(2),
            "trellis" => up % 4 < 2 || down % 4 < 2,
            "smCheck" => (x / 2 + y / 2).is_multiple_of(2),
            "lgCheck" => (x / 4 + y / 4).is_multiple_of(2),
            "solidDmnd" => x.abs_diff(4) + y.abs_diff(4) < 4,
            "horzBrick" => y.is_multiple_of(4) || (x == 0 && y < 4) || (x == 4 && y >= 4),
            "diagBrick" => up == 0 || (down == 0 && x < 4),
            "zigZag" => y % 4 == x.abs_diff(4) % 4,
            "wave" => y % 4 == if x < 4 { 1 } else { 2 },
            "divot" => (x == 2 && y == 2) || (x == 6 && y == 6),
            "plaid" => (y < 4 && (x + y).is_multiple_of(2)) || (y >= 4 && x < 4),
            "sphere" | "shingle" | "weave" => up == 0 || (down == 4 && y >= 4),
            "smConfetti" => ORDER[y][x] < 8,
            "lgConfetti" => ORDER[y / 2 * 2][x / 2 * 2] < 16,
            _ => ORDER[y][x] < 32,
        }
    };
    let mut map = Pixmap::new(8, 8)?;
    for (index, pixel) in map.pixels_mut().iter_mut().enumerate() {
        let color = if is_front(index % 8, index / 8) {
            front
        } else {
            back
        };
        *pixel = tiny_skia::ColorU8::from_rgba(color.r, color.g, color.b, color.a).premultiply();
    }
    Some(map)
}
