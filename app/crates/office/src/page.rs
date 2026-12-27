//! What a page shows, laid out once in its own units and painted at any
//! scale.

use std::sync::Arc;

use gpui::{FontId, GlyphId};

use crate::{fonts::Fonts, pictures::Picture};

pub type Spot = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Spot {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }

    pub fn moved(&self, x: f32, y: f32) -> Self {
        Self::new(self.x + x, self.y + y, self.w, self.h)
    }

    /// Less what is given from each side: left, top, right, bottom.
    pub fn inset(&self, by: [f32; 4]) -> Self {
        Self::new(
            self.x + by[0],
            self.y + by[1],
            (self.w - by[0] - by[2]).max(0.),
            (self.h - by[1] - by[3]).max(0.),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn hex(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches('#');
        // Some writers put the opacity first.
        let text = if text.len() == 8 {
            text.get(2..)?
        } else {
            text
        };
        if text.len() == 3 {
            let value = u32::from_str_radix(text, 16).ok()?;
            let part = |shift: u32| ((value >> shift) & 15) as u8 * 17;
            return Some(Self::rgb(part(8), part(4), part(0)));
        }
        if text.len() != 6 {
            return None;
        }
        let value = u32::from_str_radix(text, 16).ok()?;
        Some(Self::rgb(
            (value >> 16) as u8,
            (value >> 8) as u8,
            value as u8,
        ))
    }

    pub fn faded(self, by: f32) -> Self {
        Self {
            a: (f32::from(self.a) * by.clamp(0., 1.)).round() as u8,
            ..self
        }
    }

    fn luminance(self) -> f32 {
        0.299 * f32::from(self.r) + 0.587 * f32::from(self.g) + 0.114 * f32::from(self.b)
    }

    pub fn is_dark(self) -> bool {
        self.luminance() < 128.
    }

    /// Dark enough that Word writes in white on it by itself.
    pub fn is_very_dark(self) -> bool {
        self.luminance() <= 62.
    }

    pub fn mix(self, other: Self, by: f32) -> Self {
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * by).round() as u8;
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }
}

impl From<Color> for gpui::Hsla {
    fn from(color: Color) -> Self {
        gpui::Rgba {
            r: f32::from(color.r) / 255.,
            g: f32::from(color.g) / 255.,
            b: f32::from(color.b) / 255.,
            a: f32::from(color.a) / 255.,
        }
        .into()
    }
}

/// Where a point goes: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const SAME: Self = Self {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        e: 0.,
        f: 0.,
    };

    pub fn shift(e: f32, f: f32) -> Self {
        Self { e, f, ..Self::SAME }
    }

    pub fn scale(a: f32, d: f32) -> Self {
        Self { a, d, ..Self::SAME }
    }

    pub fn turn(degrees: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.,
            f: 0.,
        }
    }

    pub fn then(self, next: Self) -> Self {
        Self {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            e: next.a * self.e + next.c * self.f + next.e,
            f: next.b * self.e + next.d * self.f + next.f,
        }
    }

    /// Turned and mirrored around the middle of `rect`.
    pub fn around(rect: Rect, degrees: f32, flip_x: bool, flip_y: bool) -> Self {
        let (x, y) = rect.center();
        let side = |flip| if flip { -1. } else { 1. };
        Self::shift(-x, -y)
            .then(Self::scale(side(flip_x), side(flip_y)))
            .then(Self::turn(degrees))
            .then(Self::shift(x, y))
    }

    pub fn apply(&self, (x, y): Spot) -> Spot {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// Neither turned, mirrored nor stretched.
    fn is_plain(&self) -> bool {
        self.b.abs() < 1e-4 && self.c.abs() < 1e-4 && self.a > 0. && (self.a - self.d).abs() < 1e-4
    }

    /// How much lengths grow, whichever way they run.
    pub fn growth(&self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    /// The box around where a box goes.
    pub fn around_rect(&self, rect: Rect) -> Rect {
        let corners = [
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.x, rect.bottom()),
            (rect.right(), rect.bottom()),
        ]
        .map(|corner| self.apply(corner));
        bounds_of(corners)
    }
}

pub fn bounds_of(spots: impl IntoIterator<Item = Spot>) -> Rect {
    let mut low = (f32::MAX, f32::MAX);
    let mut high = (f32::MIN, f32::MIN);
    for (x, y) in spots {
        low = (low.0.min(x), low.1.min(y));
        high = (high.0.max(x), high.1.max(y));
    }
    if high.0 < low.0 {
        return Rect::default();
    }
    Rect::new(low.0, low.1, high.0 - low.0, high.1 - low.1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move(Spot),
    Line(Spot),
    Cubic(Spot, Spot, Spot),
    Close,
}

/// Lines and curves, open or closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline(pub Vec<Step>);

impl Outline {
    pub fn rect(rect: Rect) -> Self {
        Self::polygon(&[
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.right(), rect.bottom()),
            (rect.x, rect.bottom()),
        ])
    }

    pub fn polygon(spots: &[Spot]) -> Self {
        let mut outline = Self::line(spots);
        outline.0.push(Step::Close);
        outline
    }

    pub fn line(spots: &[Spot]) -> Self {
        Self(
            spots
                .iter()
                .enumerate()
                .map(|(index, spot)| {
                    if index == 0 {
                        Step::Move(*spot)
                    } else {
                        Step::Line(*spot)
                    }
                })
                .collect(),
        )
    }

    pub fn ellipse(rect: Rect) -> Self {
        let mut outline = Self::default();
        outline.0.push(Step::Move((rect.x, rect.center().1)));
        outline.arc((rect.w / 2., rect.h / 2.), 180., 360.);
        outline.0.push(Step::Close);
        outline
    }

    pub fn here(&self) -> Spot {
        self.0
            .iter()
            .rev()
            .find_map(|step| match step {
                Step::Move(spot) | Step::Line(spot) | Step::Cubic(_, _, spot) => Some(*spot),
                Step::Close => None,
            })
            .unwrap_or_default()
    }

    /// Goes on along an ellipse, from the angle where the outline now is
    /// through `sweep`, both in degrees, clockwise.
    pub fn arc(&mut self, radii: Spot, start: f32, sweep: f32) {
        let sweep = sweep.clamp(-360., 360.);
        let (x, y) = self.here();
        let (sin, cos) = start.to_radians().sin_cos();
        let center = (x - radii.0 * cos, y - radii.1 * sin);
        let pieces = (sweep.abs() / 90.).ceil().max(1.) as usize;
        let each = (sweep / pieces as f32).to_radians();
        let reach = 4. / 3. * (each / 4.).tan();
        let mut angle = start.to_radians();
        for _ in 0..pieces {
            let next = angle + each;
            let ((s0, c0), (s1, c1)) = (angle.sin_cos(), next.sin_cos());
            let spot = |x: f32, y: f32| (center.0 + radii.0 * x, center.1 + radii.1 * y);
            self.0.push(Step::Cubic(
                spot(c0 - reach * s0, s0 + reach * c0),
                spot(c1 + reach * s1, s1 - reach * c1),
                spot(c1, s1),
            ));
            angle = next;
        }
    }

    pub fn moved(&self, by: &Affine) -> Self {
        Self(
            self.0
                .iter()
                .map(|step| match *step {
                    Step::Move(spot) => Step::Move(by.apply(spot)),
                    Step::Line(spot) => Step::Line(by.apply(spot)),
                    Step::Cubic(one, two, spot) => {
                        Step::Cubic(by.apply(one), by.apply(two), by.apply(spot))
                    }
                    Step::Close => Step::Close,
                })
                .collect(),
        )
    }

    pub fn bounds(&self) -> Rect {
        bounds_of(self.0.iter().flat_map(|step| match *step {
            Step::Move(spot) | Step::Line(spot) => vec![spot],
            Step::Cubic(one, two, spot) => vec![one, two, spot],
            Step::Close => vec![],
        }))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pen {
    pub color: Color,
    pub width: f32,
    /// Lengths drawn and left out in turn; none for an unbroken line.
    pub dash: Vec<f32>,
    pub round: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub id: GlyphId,
    pub x: f32,
    pub y: f32,
    /// What it stands for, or starts to.
    pub character: char,
    pub is_emoji: bool,
}

/// Letters of one font, size and colour, from a spot on their baseline.
#[derive(Clone, Debug)]
pub struct Glyphs {
    pub font: FontId,
    pub size: f32,
    pub color: Color,
    pub x: f32,
    pub y: f32,
    pub glyphs: Vec<Glyph>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Web(String),
    /// A place in the document, by its name.
    Place(String),
}

impl Target {
    /// An address the browser may be sent to.
    pub fn web(address: &str) -> Option<Self> {
        let address = address.trim();
        let scheme = address.split_once(':')?.0.to_ascii_lowercase();
        matches!(scheme.as_str(), "http" | "https" | "mailto")
            .then(|| Self::Web(address.to_owned()))
    }
}

#[derive(Clone, Debug)]
pub enum Item {
    Fill(Rect, Color),
    Shape(Arc<Outline>, Color),
    Stroke(Arc<Outline>, Arc<Pen>),
    Glyphs(Glyphs),
    Picture(Rect, Arc<Picture>),
    Clip(Rect, Vec<Item>),
    /// Not drawn: where a click leads.
    Link(Rect, Arc<Target>),
    /// Not drawn: a place links lead to.
    Place(Arc<str>, Spot),
}

#[derive(Debug, Default)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
}

/// Moves what is drawn, turning letters into their outlines where they no
/// longer stand upright.
pub fn place(items: Vec<Item>, by: &Affine, fonts: &Fonts) -> Vec<Item> {
    if *by == Affine::SAME {
        return items;
    }
    items
        .into_iter()
        .map(|item| place_one(item, by, fonts))
        .collect()
}

fn place_one(item: Item, by: &Affine, fonts: &Fonts) -> Item {
    let is_plain = by.is_plain();
    match item {
        Item::Fill(rect, color) if is_plain => Item::Fill(by.around_rect(rect), color),
        Item::Fill(rect, color) => Item::Shape(Arc::new(Outline::rect(rect).moved(by)), color),
        Item::Shape(outline, color) => Item::Shape(Arc::new(outline.moved(by)), color),
        Item::Stroke(outline, pen) => {
            let growth = by.growth();
            let pen = if (growth - 1.).abs() < 1e-4 {
                pen
            } else {
                Arc::new(Pen {
                    width: pen.width * growth,
                    dash: pen.dash.iter().map(|length| length * growth).collect(),
                    ..Pen::clone(&pen)
                })
            };
            Item::Stroke(Arc::new(outline.moved(by)), pen)
        }
        Item::Glyphs(mut run) if is_plain => {
            (run.x, run.y) = by.apply((run.x, run.y));
            run.size *= by.a;
            for glyph in &mut run.glyphs {
                glyph.x *= by.a;
                glyph.y *= by.a;
            }
            Item::Glyphs(run)
        }
        Item::Glyphs(run) => Item::Shape(Arc::new(fonts.outline(&run).moved(by)), run.color),
        Item::Picture(rect, picture) if is_plain => Item::Picture(by.around_rect(rect), picture),
        Item::Picture(rect, picture) => {
            let (rect, picture) = picture.moved(rect, by);
            Item::Picture(rect, Arc::new(picture))
        }
        Item::Clip(rect, items) => Item::Clip(by.around_rect(rect), place(items, by, fonts)),
        Item::Link(rect, target) => Item::Link(by.around_rect(rect), target),
        Item::Place(name, spot) => Item::Place(name, by.apply(spot)),
    }
}

pub fn shift(items: Vec<Item>, x: f32, y: f32) -> Vec<Item> {
    items
        .into_iter()
        .map(|item| shift_one(item, x, y))
        .collect()
}

fn shift_one(item: Item, x: f32, y: f32) -> Item {
    let by = Affine::shift(x, y);
    match item {
        Item::Fill(rect, color) => Item::Fill(rect.moved(x, y), color),
        Item::Shape(outline, color) => Item::Shape(Arc::new(outline.moved(&by)), color),
        Item::Stroke(outline, pen) => Item::Stroke(Arc::new(outline.moved(&by)), pen),
        Item::Glyphs(mut run) => {
            run.x += x;
            run.y += y;
            Item::Glyphs(run)
        }
        Item::Picture(rect, picture) => Item::Picture(rect.moved(x, y), picture),
        Item::Clip(rect, items) => Item::Clip(rect.moved(x, y), shift(items, x, y)),
        Item::Link(rect, target) => Item::Link(rect.moved(x, y), target),
        Item::Place(name, spot) => Item::Place(name, by.apply(spot)),
    }
}
