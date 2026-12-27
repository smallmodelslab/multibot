//! Boards as pictures.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context as _;
use tiny_skia::{
    FillRule, FilterQuality, Mask, Paint, PathBuilder, Pattern, Pixmap, Rect, SpreadMode, Transform,
};

use crate::board::{Board, frame_name};
use crate::color::Color;
use crate::files::{self, Picture};
use crate::geometry::Bounds;
use crate::scene::{BoardFile, Element, Image, Kind};
use crate::shape::{corner_radius, rounded_box, to_path};

/// The room left around what is drawn.
const PADDING: f64 = 16.;

/// Draws a board on white, no larger than an agent can take in, needing no
/// window.
pub fn render_png(elements: &[Element], files: &[BoardFile]) -> anyhow::Result<Vec<u8>> {
    let board = Board::new(elements.to_vec());
    let pictures = files
        .iter()
        // One that cannot be read is drawn as missing.
        .filter_map(|file| Some((file.id.clone(), Arc::new(files::read(file).ok()?))))
        .collect();
    let drawn: Vec<_> = board.live().collect();
    let bounds = room_for(&board, &drawn);
    let size = bounds.width().max(bounds.height());
    let look = Look {
        scale: (1600. / size).min(2.),
        dark: false,
        background: true,
    };
    Ok(render(&board, &drawn, &pictures, look)?.encode_png()?)
}

/// The part of a board a picture of some elements shows.
pub fn room_for(board: &Board, elements: &[&Element]) -> Bounds {
    let names: Vec<_> = elements
        .iter()
        .filter_map(|element| frame_name(element, 1.))
        .collect();
    let bounds = board
        .bounds_of(elements.iter().copied())
        .union(board.bounds_of(&names));
    let bounds = if bounds.is_none() {
        Bounds::new(0., 0., 0., 0.)
    } else {
        bounds
    };
    bounds.grow(PADDING)
}

#[derive(Clone, Copy)]
pub struct Look {
    pub scale: f64,
    pub dark: bool,
    pub background: bool,
}

fn paint(color: Color, opacity: f64) -> Paint<'static> {
    let mut paint = Paint::default();
    let part = |part: f64| part.clamp(0., 1.) as f32;
    if let Some(color) = tiny_skia::Color::from_rgba(
        part(color.r),
        part(color.g),
        part(color.b),
        part(color.a * opacity),
    ) {
        paint.set_color(color);
    }
    paint
}

fn rect(bounds: Bounds) -> Option<Rect> {
    let [left, top, right, bottom] =
        [bounds.left, bounds.top, bounds.right, bounds.bottom].map(|side| side as f32);
    Rect::from_ltrb(left, top, right, bottom)
}

/// Draws some of a board's elements, with what is written on them.
pub fn render(
    board: &Board,
    elements: &[&Element],
    pictures: &HashMap<String, Arc<Picture>>,
    look: Look,
) -> anyhow::Result<Pixmap> {
    let bounds = room_for(board, elements);
    let pixels = |length: f64| (length * look.scale) as u32;
    let mut canvas = Canvas {
        pixmap: Pixmap::new(pixels(bounds.width()), pixels(bounds.height()))
            .context("a board too large to draw")?,
        view: Transform::from_translate(-bounds.left as f32, -bounds.top as f32)
            .post_scale(look.scale as f32, look.scale as f32),
        dark: look.dark,
    };
    if look.background {
        let white = canvas.shown(Color::WHITE);
        let part = |part: f64| part as f32;
        canvas.pixmap.fill(
            tiny_skia::Color::from_rgba(part(white.r), part(white.g), part(white.b), 1.)
                .unwrap_or(tiny_skia::Color::WHITE),
        );
    }
    for element in elements {
        // What is written on another is drawn right after it.
        if board
            .container(element)
            .is_some_and(|on| elements.iter().any(|one| one.id == on.id))
        {
            continue;
        }
        let label = board.label(element);
        canvas.draw(
            board,
            element,
            label.filter(|_| element.is_arrow()),
            pictures,
        );
        if let Some(label) = label {
            canvas.draw(board, label, None, pictures);
        }
    }
    for name in elements
        .iter()
        .filter_map(|element| frame_name(element, 1.))
    {
        canvas.draw(board, &name, None, pictures);
    }
    Ok(canvas.pixmap)
}

struct Canvas {
    pixmap: Pixmap,
    view: Transform,
    dark: bool,
}

impl Canvas {
    fn shown(&self, color: Color) -> Color {
        if self.dark { color.in_dark() } else { color }
    }

    /// Lets only the inside of a box through, or only its outside.
    fn mask(&self, bounds: Bounds, inside: bool) -> Option<Mask> {
        let mut mask = Mask::new(self.pixmap.width(), self.pixmap.height())?;
        let path = PathBuilder::from_rect(rect(bounds)?);
        mask.fill_path(&path, FillRule::Winding, true, self.view);
        if !inside {
            mask.invert();
        }
        Some(mask)
    }

    fn draw(
        &mut self,
        board: &Board,
        element: &Element,
        label: Option<&Element>,
        pictures: &HashMap<String, Arc<Picture>>,
    ) {
        let extent = board.extent(element);
        let [x, y] = match element.points() {
            Some(_) => [element.x, element.y],
            None => [extent.left, extent.top],
        };
        let [cx, cy] = extent.center();
        let place = Transform::from_translate(x as f32, y as f32)
            .post_concat(Transform::from_rotate_at(
                element.angle.to_degrees() as f32,
                cx as f32,
                cy as f32,
            ))
            .post_concat(self.view);
        let frame = element.frame_id.as_deref().and_then(|id| board.get(id));
        let opacity = element.opacity / 100. * frame.map_or(1., |frame| frame.opacity / 100.);
        let mask = match (label, frame) {
            // A line breaks where it is written on.
            (Some(label), _) => self.mask(board.extent(label).grow(5.), false),
            (None, Some(frame)) => self.mask(board.extent(frame), true),
            (None, None) => None,
        };
        let shape = board.shape(element);
        for part in &shape.parts {
            let rule = if part.even_odd {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
            let paint = paint(self.shown(part.color), opacity);
            self.pixmap
                .fill_path(&part.path, &paint, rule, place, mask.as_ref());
        }
        for picture in &shape.pictures {
            if let Some(pixels) = files::premultiplied(&picture.rgba) {
                self.stamp(
                    &pixels,
                    picture.bounds,
                    None,
                    place,
                    opacity,
                    0.,
                    mask.as_ref(),
                );
            }
        }
        match &element.kind {
            Kind::Image(image) => {
                self.image(element, image, pictures, place, opacity, mask.as_ref());
            }
            Kind::Frame { .. } => {
                let bounds = Bounds::new(0., 0., element.width, element.height);
                let path = to_path(&rounded_box(bounds, crate::FRAME_RADIUS));
                if let Some(path) =
                    path.and_then(|path| crate::shape::stroke(&path, crate::FRAME_WIDTH, None))
                {
                    let paint = paint(self.shown(Color::hex(crate::FRAME_COLOR)), opacity);
                    self.pixmap
                        .fill_path(&path, &paint, FillRule::Winding, place, None);
                }
            }
            _ => {}
        }
    }

    fn image(
        &mut self,
        element: &Element,
        image: &Image,
        pictures: &HashMap<String, Arc<Picture>>,
        place: Transform,
        opacity: f64,
        mask: Option<&Mask>,
    ) {
        let (w, h) = (element.width, element.height);
        let bounds = Bounds::new(0., 0., w, h);
        let picture = image.file_id.as_ref().and_then(|id| pictures.get(id));
        let Some(picture) = picture else {
            if let Some(rect) = rect(bounds) {
                let paint = paint(self.shown(Color::hex(0xe7e7e7)), opacity);
                self.pixmap.fill_rect(rect, &paint, place, mask);
            }
            return;
        };
        let part = image.crop.as_ref().map(|crop| {
            Bounds::new(
                crop.x / picture.width,
                crop.y / picture.height,
                (crop.x + crop.width) / picture.width,
                (crop.y + crop.height) / picture.height,
            )
        });
        let [sx, sy] = image.scale.map(|scale| if scale < 0. { -1. } else { 1. });
        let flip = Transform::from_translate(-w as f32 / 2., -h as f32 / 2.)
            .post_scale(sx, sy)
            .post_translate(w as f32 / 2., h as f32 / 2.);
        if let Some(pixels) = files::premultiplied(&picture.pixels) {
            let radius = corner_radius(w.min(h), element);
            self.stamp(
                &pixels,
                bounds,
                part,
                flip.post_concat(place),
                opacity,
                radius,
                mask,
            );
        }
    }

    /// Draws pixels, or a part of them, into a box.
    #[expect(clippy::too_many_arguments, reason = "all of one picture's place")]
    fn stamp(
        &mut self,
        pixels: &Pixmap,
        bounds: Bounds,
        part: Option<Bounds>,
        place: Transform,
        opacity: f64,
        radius: f64,
        mask: Option<&Mask>,
    ) {
        let part = part.unwrap_or(Bounds::new(0., 0., 1., 1.));
        let (w, h) = (f64::from(pixels.width()), f64::from(pixels.height()));
        let sx = bounds.width() / (part.width() * w);
        let sy = bounds.height() / (part.height() * h);
        let fit = Transform::from_translate((-part.left * w) as f32, (-part.top * h) as f32)
            .post_scale(sx as f32, sy as f32)
            .post_translate(bounds.left as f32, bounds.top as f32);
        // Drawn much smaller, pixels are averaged first, or they shimmer.
        let shown = f64::from(self.view.get_scale().0) * sx.max(sy);
        let halved;
        let (pixels, fit) = if shown < 0.5 {
            let by = (0.5 / shown).ceil().max(1.) as f32;
            let (hw, hh) = ((w as f32 / by).ceil(), (h as f32 / by).ceil());
            halved = smaller(pixels, hw as u32, hh as u32);
            (
                halved.as_ref().unwrap_or(pixels),
                fit.pre_scale(w as f32 / hw, h as f32 / hh),
            )
        } else {
            (pixels, fit)
        };
        let paint = Paint {
            shader: Pattern::new(
                pixels.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                opacity as f32,
                fit,
            ),
            ..Paint::default()
        };
        let path = if radius > 0. {
            to_path(&rounded_box(bounds, radius))
        } else {
            rect(bounds).map(PathBuilder::from_rect)
        };
        if let Some(path) = path {
            self.pixmap
                .fill_path(&path, &paint, FillRule::Winding, place, mask);
        }
    }
}

/// Pixels averaged down to a smaller size.
fn smaller(pixels: &Pixmap, width: u32, height: u32) -> Option<Pixmap> {
    let image =
        image::RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.data().to_vec())?;
    let image = image::imageops::thumbnail(&image, width.max(1), height.max(1));
    Pixmap::from_vec(
        image.into_raw(),
        tiny_skia::IntSize::from_wh(width.max(1), height.max(1))?,
    )
}
