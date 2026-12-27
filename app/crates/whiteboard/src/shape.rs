//! What an element looks like: filled outlines in its own coordinates, which
//! the board and the PNG both draw.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::{Arc, LazyLock, Mutex};

use tiny_skia::{LineCap, LineJoin, Path, PathBuilder, Stroke, StrokeDash};

use crate::color::{self, Color};
use crate::geometry::{self, Bounds, curve_bounds, distance, rotate};
use crate::rough::{Op, Options, Set, SetKind, simplify};
use crate::scene::{Arrowhead, Element, FillStyle, Kind, Linear, Point, StrokeStyle};
use crate::text;

/// Closer than this, a line's ends are one.
pub const LOOP_WITHIN: f64 = 8.;

/// How much closer strokes are followed than the board at its own size, for
/// when it is zoomed into.
const RESOLUTION: f32 = 4.;

pub struct Part {
    pub path: Path,
    pub even_odd: bool,
    pub color: Color,
}

/// An emoji, at its place.
pub struct Picture {
    pub rgba: Arc<image::RgbaImage>,
    pub bounds: Bounds,
}

#[derive(Default)]
pub struct Shape {
    /// Back to front.
    pub parts: Vec<Part>,
    pub pictures: Vec<Picture>,
    /// A line's own curve, without its heads.
    pub curve: Vec<Op>,
}

impl Shape {
    /// The curve's pieces, each with where it starts.
    pub fn curves(&self) -> impl Iterator<Item = [Point; 4]> {
        let mut at = [0., 0.];
        self.curve.iter().filter_map(move |op| match *op {
            Op::Move(to) => {
                at = to;
                None
            }
            Op::Line(to) => {
                let from = std::mem::replace(&mut at, to);
                Some([from, from, to, to])
            }
            Op::Curve(a, b, to) => Some([std::mem::replace(&mut at, to), a, b, to]),
        })
    }

    pub fn curve_bounds(&self) -> Bounds {
        self.curves().fold(Bounds::NONE, |bounds, curve| {
            bounds.union(curve_bounds(curve))
        })
    }

    /// The piece of the curve ending nearest a point.
    pub fn curve_to(&self, end: Point) -> Option<[Point; 4]> {
        // The first of those as near, as Excalidraw takes it.
        self.curves().reduce(|best, curve| {
            if distance(curve[3], end) < distance(best[3], end) {
                curve
            } else {
                best
            }
        })
    }
}

/// Shapes already made, those not asked for lately forgotten.
#[derive(Default)]
struct Shapes {
    recent: HashMap<u64, Arc<Shape>>,
    older: HashMap<u64, Arc<Shape>>,
}

static SHAPES: LazyLock<Mutex<Shapes>> = LazyLock::new(Mutex::default);
const KEEP_RECENT: usize = 8192;

/// Everything an element's shape depends on.
fn fingerprint(element: &Element) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut number = |value: f64| value.to_bits().hash(&mut hasher);
    for value in [
        element.width,
        element.height,
        element.stroke_width,
        element.roughness,
    ] {
        number(value);
    }
    for [x, y] in element.points().unwrap_or_default() {
        number(*x);
        number(*y);
    }
    element.type_name().hash(&mut hasher);
    element.seed.hash(&mut hasher);
    element.stroke_color.hash(&mut hasher);
    element.background_color.hash(&mut hasher);
    element.fill_style.name().hash(&mut hasher);
    element.stroke_style.name().hash(&mut hasher);
    if let Some(roundness) = &element.roundness {
        (roundness.kind, roundness.value.map(f64::to_bits)).hash(&mut hasher);
    }
    match &element.kind {
        Kind::Text(text) => {
            text.text.hash(&mut hasher);
            text.font_family.hash(&mut hasher);
            text.text_align.name().hash(&mut hasher);
            (text.font_size.to_bits(), text.line_height.to_bits()).hash(&mut hasher);
        }
        Kind::Linear(line) => {
            line.elbowed.hash(&mut hasher);
            line.start_arrowhead.map(Arrowhead::name).hash(&mut hasher);
            line.end_arrowhead.map(Arrowhead::name).hash(&mut hasher);
        }
        Kind::Freedraw(stroke) => {
            stroke.simulate_pressure.hash(&mut hasher);
            stroke.last_committed.is_some().hash(&mut hasher);
            for pressure in &stroke.pressures {
                pressure.to_bits().hash(&mut hasher);
            }
        }
        _ => {}
    }
    hasher.finish()
}

/// An element's shape in its own coordinates, from its x and y, before it is
/// turned.
pub fn shape(element: &Element) -> Arc<Shape> {
    let key = fingerprint(element);
    let lock = || {
        SHAPES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    {
        let mut shapes = lock();
        if let Some(shape) = shapes.recent.get(&key) {
            return shape.clone();
        }
        if let Some(shape) = shapes.older.remove(&key) {
            shapes.recent.insert(key, shape.clone());
            return shape;
        }
    }
    let shape = Arc::new(make(element));
    let mut shapes = lock();
    if shapes.recent.len() >= KEEP_RECENT {
        shapes.older = std::mem::take(&mut shapes.recent);
    }
    shapes.recent.insert(key, shape.clone());
    shape
}

pub fn is_loop(points: &[Point]) -> bool {
    points.len() >= 3 && distance(points[0], points[points.len() - 1]) <= LOOP_WITHIN
}

/// How far a side's corners are rounded.
pub fn corner_radius(side: f64, element: &Element) -> f64 {
    match &element.roundness {
        Some(roundness) if roundness.kind == 3 => {
            let radius = roundness.value.unwrap_or(32.);
            if side <= radius * 4. {
                side * 0.25
            } else {
                radius
            }
        }
        Some(_) => side * 0.25,
        None => 0.,
    }
}

/// Small shapes are drawn less roughly, or they would lose their form.
fn adjusted_roughness(element: &Element) -> f64 {
    let most = element.width.max(element.height);
    let least = element.width.min(element.height);
    let round = element.roundness.is_some()
        && matches!(
            element.kind,
            Kind::Rectangle | Kind::Diamond | Kind::Linear(_)
        );
    if (least >= 20. && most >= 50.)
        || (least >= 15. && round)
        || (element.linear().is_some() && most >= 50.)
    {
        element.roughness
    } else {
        (element.roughness / if most < 10. { 3. } else { 2. }).min(2.5)
    }
}

fn dotted(width: f64) -> [f64; 2] {
    [1.5, 6. + width]
}

/// Rough.js's options for an element, and its dashes.
fn options(element: &Element, continuous: bool) -> (Options, Option<[f64; 2]>) {
    let solid = element.stroke_style == StrokeStyle::Solid;
    let fills = match &element.kind {
        Kind::Rectangle | Kind::Diamond | Kind::Ellipse => true,
        Kind::Linear(line) => !line.arrow && is_loop(&line.points),
        Kind::Freedraw(stroke) => is_loop(&stroke.points),
        _ => false,
    };
    let options = Options {
        seed: element.seed,
        roughness: adjusted_roughness(element),
        stroke_width: if solid {
            element.stroke_width
        } else {
            element.stroke_width + 0.5
        },
        fill: (fills && !color::is_transparent(&element.background_color))
            .then_some(element.fill_style),
        gap: element.stroke_width * 4.,
        multi_stroke: solid,
        preserve_vertices: continuous || element.roughness < 2.,
        curve_fitting: if matches!(element.kind, Kind::Ellipse) {
            1.
        } else {
            0.95
        },
        outline: true,
    };
    let dash = match element.stroke_style {
        StrokeStyle::Solid => None,
        StrokeStyle::Dashed => Some([8., 8. + element.stroke_width]),
        StrokeStyle::Dotted => Some(dotted(element.stroke_width)),
    };
    (options, dash)
}

/// Draws Rough.js's sets as filled outlines.
struct Ink {
    stroke: Color,
    fill: Color,
    stroke_width: f64,
    fill_width: f64,
    dash: Option<[f64; 2]>,
}

impl Ink {
    fn draw(&self, sets: &[Set], parts: &mut Vec<Part>) {
        for set in sets {
            let Some(path) = to_path(&set.ops) else {
                continue;
            };
            let (path, even_odd, color) = match set.kind {
                SetKind::Fill { even_odd } => (Some(path), even_odd, self.fill),
                SetKind::Stroke => (
                    stroke(&path, self.stroke_width, self.dash),
                    false,
                    self.stroke,
                ),
                SetKind::Sketch => (stroke(&path, self.fill_width, None), false, self.fill),
            };
            if let Some(path) = path.filter(|_| color.a > 0.) {
                parts.push(Part {
                    path,
                    even_odd,
                    color,
                });
            }
        }
    }
}

pub fn to_path(ops: &[Op]) -> Option<Path> {
    let mut path = PathBuilder::with_capacity(ops.len(), ops.len() * 3);
    let p = |[x, y]: Point| (x as f32, y as f32);
    for op in ops {
        match *op {
            Op::Move(to) => {
                let (x, y) = p(to);
                path.move_to(x, y);
            }
            Op::Line(to) => {
                let (x, y) = p(to);
                path.line_to(x, y);
            }
            Op::Curve(a, b, to) => {
                let ((ax, ay), (bx, by), (x, y)) = (p(a), p(b), p(to));
                path.cubic_to(ax, ay, bx, by, x, y);
            }
        }
    }
    path.finish()
}

/// The outline of a stroke with round ends and corners.
pub fn stroke(path: &Path, width: f64, dash: Option<[f64; 2]>) -> Option<Path> {
    let stroke = Stroke {
        width: width as f32,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    match dash.and_then(|dash| StrokeDash::new(dash.map(|length| length as f32).to_vec(), 0.)) {
        Some(dash) => path.dash(&dash, RESOLUTION)?.stroke(&stroke, RESOLUTION),
        None => path.stroke(&stroke, RESOLUTION),
    }
}

fn make(element: &Element) -> Shape {
    let mut shape = Shape::default();
    let ink = |options: &Options, dash| Ink {
        stroke: color::parse(&element.stroke_color),
        fill: color::parse(&element.background_color),
        stroke_width: options.stroke_width,
        fill_width: element.stroke_width / 2.,
        dash,
    };
    let (w, h) = (element.width, element.height);
    match &element.kind {
        Kind::Rectangle => {
            let (options, dash) = options(element, element.roundness.is_some());
            let sets = if element.roundness.is_some() {
                options.path(
                    &rounded_box(Bounds::new(0., 0., w, h), corner_radius(w.min(h), element)),
                    false,
                )
            } else {
                options.polygon(&Bounds::new(0., 0., w, h).corners())
            };
            ink(&options, dash).draw(&sets, &mut shape.parts);
        }
        Kind::Diamond => {
            let (options, dash) = options(element, element.roundness.is_some());
            let sets = if element.roundness.is_some() {
                options.path(&rounded_diamond(element), false)
            } else {
                options.polygon(&diamond_points(element))
            };
            ink(&options, dash).draw(&sets, &mut shape.parts);
        }
        Kind::Ellipse => {
            let (options, dash) = options(element, false);
            let sets = options.ellipse([w / 2., h / 2.], w, h);
            ink(&options, dash).draw(&sets, &mut shape.parts);
        }
        Kind::Linear(line) => make_line(element, line, &ink, &mut shape),
        Kind::Freedraw(freedraw) => {
            if is_loop(&freedraw.points) {
                let (options, dash) = options(element, false);
                let options = Options {
                    outline: false,
                    ..options
                };
                let sets = options.curve(&simplify(&freedraw.points, 0.75));
                ink(&options, dash).draw(&sets, &mut shape.parts);
            }
            let outline = crate::freehand::outline(freedraw, element.stroke_width);
            if let Some(path) = smooth(&outline) {
                shape.parts.push(Part {
                    path,
                    even_odd: false,
                    color: color::parse(&element.stroke_color),
                });
            }
        }
        Kind::Text(written) => {
            let color = color::parse(&element.stroke_color);
            let size = written.font_size;
            let baseline = text::baseline(written.font_family, size, written.line_height);
            let mut path = PathBuilder::new();
            for (row, line) in written.text.split('\n').enumerate() {
                if line.is_empty() {
                    continue;
                }
                let shaped = text::line(line, written.font_family);
                let x = match written.text_align {
                    crate::scene::TextAlign::Left => 0.,
                    crate::scene::TextAlign::Center => (w - shaped.width * size) / 2.,
                    crate::scene::TextAlign::Right => w - shaped.width * size,
                };
                let y = row as f64 * size * written.line_height + baseline;
                let place = tiny_skia::Transform::from_scale(size as f32, size as f32)
                    .post_translate(x as f32, y as f32);
                if let Some(outline) = shaped
                    .outline
                    .clone()
                    .and_then(|outline| outline.transform(place))
                {
                    path.push_path(&outline);
                }
                shape.pictures.extend(shaped.pictures.iter().map(|picture| {
                    let left = x + picture.at[0] * size;
                    let top = y + picture.at[1] * size;
                    Picture {
                        rgba: picture.rgba.clone(),
                        bounds: Bounds::new(
                            left,
                            top,
                            left + picture.width * size,
                            top + picture.height * size,
                        ),
                    }
                }));
            }
            if let Some(path) = path.finish() {
                shape.parts.push(Part {
                    path,
                    even_odd: false,
                    color,
                });
            }
        }
        Kind::Image(_) | Kind::Frame { .. } | Kind::Other(_) => {}
    }
    shape
}

/// A closed curve passing between points, as Excalidraw draws a stroke's
/// outline.
fn smooth(points: &[Point]) -> Option<Path> {
    let first = *points.first()?;
    let p = |[x, y]: Point| (x as f32, y as f32);
    let mut path = PathBuilder::new();
    let (x, y) = p(first);
    path.move_to(x, y);
    for (at, point) in points.iter().enumerate() {
        let next = points.get(at + 1).unwrap_or(&first);
        let ((ax, ay), (x, y)) = (p(*point), p(geometry::middle(*point, *next)));
        path.quad_to(ax, ay, x, y);
    }
    path.line_to(x, y);
    path.close();
    path.finish()
}

fn quad(from: Point, control: Point, to: Point) -> Op {
    let toward = |a: Point| {
        [
            a[0] + 2. * (control[0] - a[0]) / 3.,
            a[1] + 2. * (control[1] - a[1]) / 3.,
        ]
    };
    Op::Curve(toward(from), toward(to), to)
}

pub fn rounded_box(bounds: Bounds, r: f64) -> Vec<Op> {
    let Bounds {
        left,
        top,
        right,
        bottom,
    } = bounds;
    vec![
        Op::Move([left + r, top]),
        Op::Line([right - r, top]),
        quad([right - r, top], [right, top], [right, top + r]),
        Op::Line([right, bottom - r]),
        quad([right, bottom - r], [right, bottom], [right - r, bottom]),
        Op::Line([left + r, bottom]),
        quad([left + r, bottom], [left, bottom], [left, bottom - r]),
        Op::Line([left, top + r]),
        quad([left, top + r], [left, top], [left + r, top]),
    ]
}

/// A diamond's top, right, bottom and left, a little off its middle as
/// Excalidraw draws it.
pub fn diamond_points(element: &Element) -> [Point; 4] {
    let x = (element.width / 2.).floor() + 1.;
    let y = (element.height / 2.).floor() + 1.;
    [[x, 0.], [element.width, y], [x, element.height], [0., y]]
}

fn rounded_diamond(element: &Element) -> Vec<Op> {
    let [top, right, bottom, left] = diamond_points(element);
    let v = corner_radius((top[0] - left[0]).abs(), element);
    let h = corner_radius((right[1] - top[1]).abs(), element);
    let at = |[x, y]: Point, dx: f64, dy: f64| [x + dx, y + dy];
    vec![
        Op::Move(at(top, v, h)),
        Op::Line(at(right, -v, -h)),
        Op::Curve(right, right, at(right, -v, h)),
        Op::Line(at(bottom, v, -h)),
        Op::Curve(bottom, bottom, at(bottom, -v, -h)),
        Op::Line(at(left, v, h)),
        Op::Curve(left, left, at(left, v, -h)),
        Op::Line(at(top, -v, h)),
        Op::Curve(top, top, at(top, v, h)),
    ]
}

/// An elbow arrow's line, its corners rounded.
fn elbow_path(points: &[Point]) -> Vec<Op> {
    let mut path = vec![Op::Move(points[0])];
    for three in points.windows(3) {
        let [before, corner, after] = [three[0], three[1], three[2]];
        let radius = (distance(corner, after) / 2.)
            .min(distance(corner, before) / 2.)
            .min(16.);
        let toward = |to: Point| {
            let (dx, dy) = (to[0] - corner[0], to[1] - corner[1]);
            if dx.abs() > dy.abs() {
                [corner[0] + radius * dx.signum(), corner[1]]
            } else {
                [
                    corner[0],
                    corner[1] + radius * if dy < 0. { -1. } else { 1. },
                ]
            }
        };
        let (start, end) = (toward(before), toward(after));
        path.push(Op::Line(start));
        path.push(quad(start, corner, end));
    }
    path.push(Op::Line(points[points.len() - 1]));
    path
}

fn make_line(
    element: &Element,
    line: &Linear,
    ink: &impl Fn(&Options, Option<[f64; 2]>) -> Ink,
    shape: &mut Shape,
) {
    let points = &line.points;
    let (options, dash) = options(element, line.elbowed);
    let sets = if line.elbowed {
        if points.iter().flatten().any(|at| at.abs() > 1e6) {
            return;
        }
        options.path(&elbow_path(points), false)
    } else if element.roundness.is_some() {
        options.curve(points)
    } else if options.fill.is_some() {
        options.polygon(points)
    } else {
        options.linear_path(points)
    };
    ink(&options, dash).draw(&sets, &mut shape.parts);
    shape.curve = sets
        .into_iter()
        .find(|set| set.kind == SetKind::Stroke)
        .map(|set| set.ops)
        .unwrap_or_default();
    if line.arrow {
        // Preserved corners are an elbow arrow's line's alone.
        let options = Options {
            preserve_vertices: element.roughness < 2.,
            ..options
        };
        for (head, start) in [(line.start_arrowhead, true), (line.end_arrowhead, false)] {
            if let Some(head) = head {
                draw_head(element, points, head, start, &options, dash, ink, shape);
            }
        }
    }
}

/// Where an arrowhead's strokes go, from the curve's direction at its end.
struct Head {
    tip: Point,
    /// Back along the line.
    base: Point,
    /// The points beside the tip.
    sides: [Point; 2],
    size: f64,
}

fn head_at(ops: &[Op], points: &[Point], head: Arrowhead, start: bool) -> Option<Head> {
    // The piece of the curve at the arrow's end.
    let at = if start { 1 } else { ops.len().checked_sub(1)? };
    let Op::Curve(p1, p2, p3) = *ops.get(at)? else {
        return None;
    };
    let p0 = match *ops.get(at - 1)? {
        Op::Move(to) | Op::Line(to) | Op::Curve(_, _, to) => to,
    };
    let tip = if start { p0 } else { p3 };
    let near = geometry::on_curve([p3, p2, p1, p0], 0.3);
    let along = geometry::unit(geometry::sub(tip, near));
    let last = points.len() - 1;
    let length = if start {
        distance(points[0], points[1.min(last)])
    } else {
        distance(points[last], points[last.saturating_sub(1)])
    };
    let size: f64 = match head {
        Arrowhead::Arrow => 25.,
        Arrowhead::Diamond | Arrowhead::DiamondOutline => 12.,
        Arrowhead::CrowfootMany | Arrowhead::CrowfootOne | Arrowhead::CrowfootOneOrMany => 20.,
        _ => 15.,
    };
    let share = match head {
        Arrowhead::Diamond | Arrowhead::DiamondOutline => 0.25,
        _ => 0.5,
    };
    let size = size.min(length * share);
    let base = geometry::sub(tip, geometry::scale(along, size));
    let angle: f64 = match head {
        Arrowhead::Bar => 90.,
        Arrowhead::Arrow => 20.,
        _ => 25.,
    };
    let angle = angle.to_radians();
    let sides = match head {
        Arrowhead::CrowfootMany | Arrowhead::CrowfootOneOrMany => {
            [rotate(tip, base, -angle), rotate(tip, base, angle)]
        }
        _ => [rotate(base, tip, -angle), rotate(base, tip, angle)],
    };
    Some(Head {
        tip,
        base,
        sides,
        size,
    })
}

#[expect(clippy::too_many_arguments, reason = "one head of one arrow")]
fn draw_head(
    element: &Element,
    points: &[Point],
    head: Arrowhead,
    start: bool,
    options: &Options,
    dash: Option<[f64; 2]>,
    ink: &impl Fn(&Options, Option<[f64; 2]>) -> Ink,
    shape: &mut Shape,
) {
    let Some(at) = head_at(&shape.curve, points, head, start) else {
        return;
    };
    let color = color::parse(&element.stroke_color);
    let solid = |fill: Color| Ink {
        fill,
        stroke: color,
        ..ink(options, None)
    };
    let filled = |roughness: f64| Options {
        fill: Some(FillStyle::Solid),
        roughness: options.roughness.min(roughness),
        ..options.clone()
    };
    match head {
        Arrowhead::Dot | Arrowhead::Circle | Arrowhead::CircleOutline => {
            let diameter = at.size + element.stroke_width - 2.;
            let fill = if head == Arrowhead::CircleOutline {
                Color::WHITE
            } else {
                color
            };
            solid(fill).draw(
                &filled(0.5).ellipse(at.tip, diameter, diameter),
                &mut shape.parts,
            );
        }
        Arrowhead::Triangle | Arrowhead::TriangleOutline => {
            let fill = if head == Arrowhead::TriangleOutline {
                Color::WHITE
            } else {
                color
            };
            let corners = [at.tip, at.sides[0], at.sides[1], at.tip];
            solid(fill).draw(&filled(1.).polygon(&corners), &mut shape.parts);
        }
        Arrowhead::Diamond | Arrowhead::DiamondOutline => {
            let last = points.len() - 1;
            let [px, py] = if start {
                points[1.min(last)]
            } else {
                points[last.saturating_sub(1)]
            };
            let [x, y] = at.tip;
            let across = if start {
                rotate([x + at.size * 2., y], at.tip, (py - y).atan2(px - x))
            } else {
                rotate([x - at.size * 2., y], at.tip, (y - py).atan2(x - px))
            };
            let fill = if head == Arrowhead::DiamondOutline {
                Color::WHITE
            } else {
                color
            };
            let corners = [at.tip, at.sides[0], across, at.sides[1], at.tip];
            solid(fill).draw(&filled(1.).polygon(&corners), &mut shape.parts);
        }
        Arrowhead::CrowfootOne => {
            ink(options, dash).draw(&options.line(at.sides[0], at.sides[1]), &mut shape.parts);
        }
        Arrowhead::Bar
        | Arrowhead::Arrow
        | Arrowhead::CrowfootMany
        | Arrowhead::CrowfootOneOrMany => {
            // Dots closer together keep a small head legible.
            let dash = (element.stroke_style == StrokeStyle::Dotted).then(|| {
                let [dot, gap] = dotted(element.stroke_width - 1.);
                [dot, gap - 1.]
            });
            let options = Options {
                roughness: options.roughness.min(1.),
                ..options.clone()
            };
            let ink = ink(&options, dash);
            // A crow's foot opens from the line toward what it points at.
            let from = match head {
                Arrowhead::CrowfootMany | Arrowhead::CrowfootOneOrMany => at.base,
                _ => at.tip,
            };
            for side in at.sides {
                ink.draw(&options.line(side, from), &mut shape.parts);
            }
            if head == Arrowhead::CrowfootOneOrMany
                && let Some(one) = head_at(&shape.curve, points, Arrowhead::CrowfootOne, start)
            {
                ink.draw(&options.line(one.sides[0], one.sides[1]), &mut shape.parts);
            }
        }
    }
}
