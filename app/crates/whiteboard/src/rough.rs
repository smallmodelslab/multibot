//! Hand-drawn lines and fills: a port of Rough.js 4, whose random numbers come
//! from an element's seed, so a shape looks the same here as everywhere else
//! Excalidraw draws it.

use std::f64::consts::PI;

use crate::scene::{FillStyle, Point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetKind {
    /// An outline, stroked.
    Stroke,
    /// An area, filled.
    Fill { even_odd: bool },
    /// Hachure lines, stroked in the fill's colour.
    Sketch,
}

#[derive(Clone, Debug)]
pub struct Set {
    pub kind: SetKind,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub seed: i32,
    pub roughness: f64,
    pub stroke_width: f64,
    pub fill: Option<FillStyle>,
    /// The gap between hachure lines.
    pub gap: f64,
    pub multi_stroke: bool,
    pub preserve_vertices: bool,
    /// How closely an ellipse is followed.
    pub curve_fitting: f64,
    pub outline: bool,
}

const MAX_OFFSET: f64 = 2.;
const BOWING: f64 = 1.;
const CURVE_STEPS: f64 = 9.;
const HACHURE_ANGLE: f64 = -41.;
const FILL_ROUGHNESS_GAIN: f64 = 0.8;

struct Random(i32);

impl Random {
    fn new(seed: i32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(48271);
        f64::from(self.0 & 0x7fff_ffff) / f64::from(1u32 << 31)
    }
}

/// Rough.js's options with their random numbers as they are being used up.
struct Pen<'a> {
    options: &'a Options,
    random: Random,
    roughness: f64,
    multi_stroke: bool,
}

impl Pen<'_> {
    fn between(&mut self, min: f64, max: f64, gain: f64) -> f64 {
        self.roughness * gain * (self.random.next() * (max - min) + min)
    }

    fn offset(&mut self, by: f64) -> f64 {
        self.between(-by, by, 1.)
    }

    fn near(&mut self, [x, y]: Point, by: f64) -> Point {
        [x + self.offset(by), y + self.offset(by)]
    }

    fn line(&mut self, from: Point, to: Point, overlay: bool, ops: &mut Vec<Op>) {
        let ([x1, y1], [x2, y2]) = (from, to);
        let length_sq = (x1 - x2).powi(2) + (y1 - y2).powi(2);
        let length = length_sq.sqrt();
        let gain = if length < 200. {
            1.
        } else if length > 500. {
            0.4
        } else {
            -0.0016668 * length + 1.233334
        };
        let full = if MAX_OFFSET * MAX_OFFSET * 100. > length_sq {
            length / 10.
        } else {
            MAX_OFFSET
        };
        let by = if overlay { full / 2. } else { full };
        let diverge = 0.2 + self.random.next() * 0.2;
        let bow_x = BOWING * MAX_OFFSET * (y2 - y1) / 200.;
        let bow_y = BOWING * MAX_OFFSET * (x1 - x2) / 200.;
        let bow_x = self.between(-bow_x, bow_x, gain);
        let bow_y = self.between(-bow_y, bow_y, gain);
        let preserve = self.options.preserve_vertices;
        let mut near = |x: f64, y: f64, exact: bool| {
            if exact {
                [x, y]
            } else {
                [
                    x + self.between(-by, by, gain),
                    y + self.between(-by, by, gain),
                ]
            }
        };
        ops.push(Op::Move(near(x1, y1, preserve)));
        ops.push(Op::Curve(
            near(
                bow_x + x1 + (x2 - x1) * diverge,
                bow_y + y1 + (y2 - y1) * diverge,
                false,
            ),
            near(
                bow_x + x1 + 2. * (x2 - x1) * diverge,
                bow_y + y1 + 2. * (y2 - y1) * diverge,
                false,
            ),
            near(x2, y2, preserve),
        ));
    }

    fn double_line(&mut self, from: Point, to: Point, twice: bool, ops: &mut Vec<Op>) {
        self.line(from, to, false, ops);
        if twice {
            self.line(from, to, true, ops);
        }
    }

    fn linear_path(&mut self, points: &[Point], close: bool) -> Vec<Op> {
        let mut ops = Vec::new();
        let twice = self.multi_stroke;
        for pair in points.windows(2) {
            self.double_line(pair[0], pair[1], twice, &mut ops);
        }
        if close && points.len() > 2 {
            self.double_line(points[points.len() - 1], points[0], twice, &mut ops);
        }
        ops
    }

    fn curve_with_offset(&mut self, points: &[Point], by: f64) -> Vec<Op> {
        let mut near = vec![self.near(points[0], by), self.near(points[0], by)];
        for (at, point) in points.iter().enumerate().skip(1) {
            near.push(self.near(*point, by));
            if at == points.len() - 1 {
                near.push(self.near(*point, by));
            }
        }
        self.through(&near)
    }

    /// A smooth curve through points, the first and last of which only steer
    /// it.
    fn through(&mut self, points: &[Point]) -> Vec<Op> {
        let mut ops = Vec::new();
        match points {
            [_, middle, last] => {
                ops.push(Op::Move(*middle));
                ops.push(Op::Curve(*middle, *last, *last));
            }
            [first, last] => {
                let twice = self.multi_stroke;
                self.double_line(*first, *last, twice, &mut ops);
            }
            [_, first, _, _, ..] => {
                ops.push(Op::Move(*first));
                for four in points.windows(4) {
                    let [a, b] = controls(four);
                    ops.push(Op::Curve(a, b, four[2]));
                }
            }
            _ => {}
        }
        ops
    }

    fn curve(&mut self, points: &[Point]) -> Vec<Op> {
        let roughness = self.roughness;
        let mut ops = self.curve_with_offset(points, 1. + roughness * 0.2);
        if self.multi_stroke {
            let mut again = Pen {
                options: self.options,
                random: Random::new(self.options.seed.wrapping_add(1)),
                roughness,
                multi_stroke: true,
            };
            ops.extend(again.curve_with_offset(points, 1.5 * (1. + roughness * 0.22)));
        }
        ops
    }

    fn path(&mut self, path: &[Op], closed: bool) -> Vec<Op> {
        let mut ops = Vec::new();
        let (mut first, mut current) = ([0., 0.], [0., 0.]);
        for op in path {
            match *op {
                Op::Move(to) => (first, current) = (to, to),
                Op::Line(to) => {
                    self.double_line(current, to, self.multi_stroke, &mut ops);
                    current = to;
                }
                Op::Curve(a, b, to) => {
                    self.bezier(current, a, b, to, &mut ops);
                    current = to;
                }
            }
        }
        if closed {
            self.double_line(current, first, self.multi_stroke, &mut ops);
        }
        ops
    }

    fn bezier(&mut self, from: Point, a: Point, b: Point, to: Point, ops: &mut Vec<Op>) {
        let preserve = self.options.preserve_vertices;
        for by in [MAX_OFFSET, MAX_OFFSET + 0.3]
            .into_iter()
            .take(1 + usize::from(self.multi_stroke))
        {
            let start = if by == MAX_OFFSET || preserve {
                from
            } else {
                self.near(from, MAX_OFFSET)
            };
            ops.push(Op::Move(start));
            let end = if preserve { to } else { self.near(to, by) };
            ops.push(Op::Curve(self.near(a, by), self.near(b, by), end));
        }
    }

    fn solid_polygon(&mut self, polygons: &[Vec<Point>]) -> Vec<Op> {
        let mut ops = Vec::new();
        for points in polygons.iter().filter(|points| points.len() > 2) {
            for (at, point) in points.iter().enumerate() {
                let near = self.near(*point, MAX_OFFSET);
                ops.push(if at == 0 {
                    Op::Move(near)
                } else {
                    Op::Line(near)
                });
            }
        }
        ops
    }

    fn pattern(&mut self, polygons: &[Vec<Point>], style: FillStyle) -> Vec<Op> {
        let gap = self.options.gap.max(0.1);
        let mut ops = Vec::new();
        let angles: &[f64] = match style {
            FillStyle::CrossHatch => &[HACHURE_ANGLE, HACHURE_ANGLE + 90.],
            _ => &[HACHURE_ANGLE],
        };
        for angle in angles {
            let step = if self.roughness >= 1. && self.random.next() > 0.7 {
                gap
            } else {
                1.
            };
            let lines = hachure_lines(polygons, gap, angle + 90., step);
            for [from, to] in lines {
                if style == FillStyle::Zigzag {
                    if from == to {
                        continue;
                    }
                    let turn = PI / 180. * HACHURE_ANGLE;
                    let (dx, dy) = (gap * 0.5 * turn.cos(), gap * 0.5 * turn.sin());
                    self.double_line([from[0] - dx, from[1] + dy], to, true, &mut ops);
                    self.double_line([from[0] + dx, from[1] - dy], to, true, &mut ops);
                } else {
                    self.double_line(from, to, true, &mut ops);
                }
            }
        }
        ops
    }

    /// The same shape again as one area, for a solid fill.
    fn as_fill(&mut self, draw: impl FnOnce(&mut Self) -> Vec<Op>) -> Vec<Op> {
        let (roughness, multi_stroke) = (self.roughness, self.multi_stroke);
        if roughness != 0. {
            self.roughness += FILL_ROUGHNESS_GAIN;
        }
        self.multi_stroke = false;
        let ops = draw(self);
        (self.roughness, self.multi_stroke) = (roughness, multi_stroke);
        ops.into_iter()
            .enumerate()
            .filter(|(at, op)| *at == 0 || !matches!(op, Op::Move(_)))
            .map(|(_, op)| op)
            .collect()
    }
}

/// The controls of the curve between the middle two of four points.
fn controls(four: &[Point]) -> [Point; 2] {
    let at = |axis: usize| {
        (
            four[1][axis] + (four[2][axis] - four[0][axis]) / 6.,
            four[2][axis] + (four[1][axis] - four[3][axis]) / 6.,
        )
    };
    let ((ax, bx), (ay, by)) = (at(0), at(1));
    [[ax, ay], [bx, by]]
}

impl Options {
    fn pen(&self) -> Pen<'_> {
        Pen {
            options: self,
            random: Random::new(self.seed),
            roughness: self.roughness,
            multi_stroke: self.multi_stroke,
        }
    }

    fn sets(&self, fill: Option<Set>, outline: Vec<Op>) -> Vec<Set> {
        let outline = self.outline.then_some(Set {
            kind: SetKind::Stroke,
            ops: outline,
        });
        fill.into_iter().chain(outline).collect()
    }

    pub fn line(&self, from: Point, to: Point) -> Vec<Set> {
        let mut ops = Vec::new();
        self.pen()
            .double_line(from, to, self.multi_stroke, &mut ops);
        vec![Set {
            kind: SetKind::Stroke,
            ops,
        }]
    }

    pub fn linear_path(&self, points: &[Point]) -> Vec<Set> {
        vec![Set {
            kind: SetKind::Stroke,
            ops: self.pen().linear_path(points, false),
        }]
    }

    pub fn polygon(&self, points: &[Point]) -> Vec<Set> {
        let mut pen = self.pen();
        let outline = pen.linear_path(points, true);
        let fill = self
            .fill
            .map(|style| fill_polygons(&mut pen, &[points.to_vec()], style));
        self.sets(fill, outline)
    }

    pub fn ellipse(&self, center: Point, width: f64, height: f64) -> Vec<Set> {
        let mut pen = self.pen();
        let size = (((width / 2.).powi(2) + (height / 2.).powi(2)) / 2.).sqrt();
        let steps = (CURVE_STEPS / 200f64.sqrt() * (PI * 2. * size).sqrt())
            .max(CURVE_STEPS)
            .ceil();
        let increment = PI * 2. / steps;
        let fit = 1. - self.curve_fitting;
        let (rx, ry) = ((width / 2.).abs(), (height / 2.).abs());
        let rx = rx + pen.offset(rx * fit);
        let ry = ry + pen.offset(ry * fit);
        let round = |pen: &mut Pen| {
            let inner = pen.between(0.4, 1., 1.);
            let overlap = increment * pen.between(0.1, inner, 1.);
            let (all, core) = ellipse_points(pen, increment, center, rx, ry, 1., overlap);
            let mut ops = pen.through(&all);
            if pen.multi_stroke && pen.roughness != 0. {
                let (all, _) = ellipse_points(pen, increment, center, rx, ry, 1.5, 0.);
                ops.extend(pen.through(&all));
            }
            (ops, core)
        };
        let (outline, core) = round(&mut pen);
        let fill = self.fill.map(|style| match style {
            FillStyle::Solid => Set {
                kind: SetKind::Fill { even_odd: false },
                ops: round(&mut pen).0,
            },
            _ => Set {
                kind: SetKind::Sketch,
                ops: pen.pattern(&[core], style),
            },
        });
        self.sets(fill, outline)
    }

    pub fn curve(&self, points: &[Point]) -> Vec<Set> {
        let mut pen = self.pen();
        let outline = pen.curve(points);
        let fill = self
            .fill
            .filter(|_| points.len() >= 3)
            .map(|style| match style {
                FillStyle::Solid => Set {
                    kind: SetKind::Fill { even_odd: true },
                    ops: pen.as_fill(|pen| pen.curve(points)),
                },
                _ => {
                    let bezier = curve_to_bezier(points);
                    let mut polygon = Vec::new();
                    for four in bezier.windows(4).step_by(3) {
                        flatten([four[0], four[1], four[2], four[3]], 10., &mut polygon);
                    }
                    let polygon = simplify(&polygon, (1. + self.roughness) / 2.);
                    Set {
                        kind: SetKind::Sketch,
                        ops: pen.pattern(&[polygon], style),
                    }
                }
            });
        self.sets(fill, outline)
    }

    /// A path of one subpath.
    pub fn path(&self, path: &[Op], closed: bool) -> Vec<Set> {
        let mut pen = self.pen();
        let outline = pen.path(path, closed);
        let fill = self.fill.map(|style| match style {
            FillStyle::Solid => Set {
                kind: SetKind::Fill { even_odd: true },
                ops: pen.as_fill(|pen| pen.path(path, closed)),
            },
            _ => {
                let polygon = simplify(&points_on_path(path, closed), (1. + self.roughness) / 2.);
                Set {
                    kind: SetKind::Sketch,
                    ops: pen.pattern(&[polygon], style),
                }
            }
        });
        self.sets(fill, outline)
    }
}

fn fill_polygons(pen: &mut Pen, polygons: &[Vec<Point>], style: FillStyle) -> Set {
    match style {
        FillStyle::Solid => Set {
            kind: SetKind::Fill { even_odd: true },
            ops: pen.solid_polygon(polygons),
        },
        _ => Set {
            kind: SetKind::Sketch,
            ops: pen.pattern(polygons, style),
        },
    }
}

fn ellipse_points(
    pen: &mut Pen,
    increment: f64,
    [cx, cy]: Point,
    rx: f64,
    ry: f64,
    by: f64,
    overlap: f64,
) -> (Vec<Point>, Vec<Point>) {
    let on =
        |angle: f64, scale: f64| [cx + scale * rx * angle.cos(), cy + scale * ry * angle.sin()];
    let (mut core, mut all) = (Vec::new(), Vec::new());
    if pen.roughness == 0. {
        let increment = increment / 4.;
        all.push(on(-increment, 1.));
        let mut angle = 0.;
        while angle <= PI * 2. {
            core.push(on(angle, 1.));
            all.push(on(angle, 1.));
            angle += increment;
        }
        all.push(on(0., 1.));
        all.push(on(increment, 1.));
    } else {
        let start = pen.offset(0.5) - PI / 2.;
        all.push(pen.near(on(start - increment, 0.9), by));
        let end = PI * 2. + start - 0.01;
        let mut angle = start;
        while angle < end {
            let point = pen.near(on(angle, 1.), by);
            core.push(point);
            all.push(point);
            angle += increment;
        }
        all.push(pen.near(on(start + PI * 2. + overlap * 0.5, 1.), by));
        all.push(pen.near(on(start + overlap, 0.98), by));
        all.push(pen.near(on(start + overlap * 0.5, 0.9), by));
    }
    (all, core)
}

fn rotate_about_origin([x, y]: Point, degrees: f64) -> Point {
    let (sin, cos) = (PI / 180. * degrees).sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

struct Edge {
    top: f64,
    bottom: f64,
    x: f64,
    slope: f64,
}

/// Parallel lines across polygons, a gap apart.
fn hachure_lines(polygons: &[Vec<Point>], gap: f64, angle: f64, step: f64) -> Vec<[Point; 2]> {
    let mut edges = Vec::new();
    for polygon in polygons {
        let mut points: Vec<_> = polygon
            .iter()
            .map(|point| rotate_about_origin(*point, angle))
            .collect();
        if points.first() != points.last() {
            points.push(points[0]);
        }
        if points.len() < 3 {
            continue;
        }
        for pair in points.windows(2) {
            let ([x1, y1], [x2, y2]) = (pair[0], pair[1]);
            if y1 != y2 {
                edges.push(Edge {
                    top: y1.min(y2),
                    bottom: y1.max(y2),
                    x: if y1 < y2 { x1 } else { x2 },
                    slope: (x2 - x1) / (y2 - y1),
                });
            }
        }
    }
    edges.sort_by(|a, b| {
        a.top
            .total_cmp(&b.top)
            .then(a.x.total_cmp(&b.x))
            .then(a.bottom.total_cmp(&b.bottom))
    });
    let mut lines = Vec::new();
    let Some(first) = edges.first() else {
        return lines;
    };
    let mut y = first.top;
    let mut waiting = edges.into_iter().peekable();
    let mut active: Vec<Edge> = Vec::new();
    let mut iteration = 0u64;
    while !active.is_empty() || waiting.peek().is_some() {
        while let Some(edge) = waiting.next_if(|edge| edge.top <= y) {
            active.push(edge);
        }
        active.retain(|edge| edge.bottom > y);
        active.sort_by(|a, b| a.x.total_cmp(&b.x));
        if step != 1. || (iteration as f64) % gap == 0. {
            for [from, to] in active.as_chunks().0 {
                // As JavaScript rounds, halves up.
                let round = |x: f64| (x + 0.5).floor();
                lines.push([[round(from.x), y], [round(to.x), y]]);
            }
        }
        y += step;
        for edge in &mut active {
            edge.x += step * edge.slope;
        }
        iteration += 1;
    }
    for line in &mut lines {
        *line = line.map(|point| rotate_about_origin(point, -angle));
    }
    lines
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Points along a curve, closer together where it bends.
pub fn flatten(curve: [Point; 4], tolerance: f64, out: &mut Vec<Point>) {
    let [p1, p2, p3, p4] = curve;
    let bend = |axis: usize| {
        let u = 3. * p2[axis] - 2. * p1[axis] - p4[axis];
        let v = 3. * p3[axis] - 2. * p4[axis] - p1[axis];
        (u * u).max(v * v)
    };
    if bend(0) + bend(1) < tolerance {
        if out.last().is_none_or(|last| distance(*last, p1) > 1.) {
            out.push(p1);
        }
        out.push(p4);
        return;
    }
    let (q1, q2, q3) = (lerp(p1, p2, 0.5), lerp(p2, p3, 0.5), lerp(p3, p4, 0.5));
    let (r1, r2) = (lerp(q1, q2, 0.5), lerp(q2, q3, 0.5));
    let middle = lerp(r1, r2, 0.5);
    flatten([p1, q1, r1, middle], tolerance, out);
    flatten([middle, r2, q3, p4], tolerance, out);
}

fn points_on_path(path: &[Op], closed: bool) -> Vec<Point> {
    let mut points = Vec::new();
    let mut start = [0., 0.];
    let mut pending: Vec<Point> = Vec::new();
    let settle = |pending: &mut Vec<Point>, points: &mut Vec<Point>| {
        let mut curve = Vec::new();
        for four in pending.windows(4).step_by(3) {
            flatten([four[0], four[1], four[2], four[3]], 1., &mut curve);
        }
        points.append(&mut curve);
        pending.clear();
    };
    for op in path {
        match *op {
            Op::Move(to) => {
                start = to;
                points.push(to);
            }
            Op::Line(to) => {
                settle(&mut pending, &mut points);
                points.push(to);
            }
            Op::Curve(a, b, to) => {
                if pending.is_empty() {
                    pending.push(points.last().copied().unwrap_or(start));
                }
                pending.extend([a, b, to]);
            }
        }
    }
    settle(&mut pending, &mut points);
    if closed {
        points.push(start);
    }
    points
}

/// The Ramer–Douglas–Peucker algorithm: the same line with fewer points.
pub fn simplify(points: &[Point], epsilon: f64) -> Vec<Point> {
    fn within(points: &[Point], epsilon: f64, out: &mut Vec<Point>) {
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let (mut farthest, mut at) = (0., 1);
        for (index, point) in points.iter().enumerate().take(points.len() - 1).skip(1) {
            let away = crate::geometry::distance_to_segment(*point, *first, *last);
            if away > farthest {
                (farthest, at) = (away, index);
            }
        }
        if farthest > epsilon {
            within(&points[..=at], epsilon, out);
            within(&points[at..], epsilon, out);
        } else {
            if out.is_empty() {
                out.push(*first);
            }
            out.push(*last);
        }
    }
    let mut out = Vec::new();
    within(points, epsilon, &mut out);
    out
}

/// A smooth curve through three points or more, as beziers end to end.
pub fn curve_to_bezier(points: &[Point]) -> Vec<Point> {
    if let [a, b, c] = points {
        return vec![*a, *b, *c, *c];
    }
    let mut steered = vec![points[0]];
    steered.extend(points);
    steered.push(points[points.len() - 1]);
    let mut out = vec![points[0]];
    for four in steered.windows(4) {
        let [a, b] = controls(four);
        out.extend([a, b, four[2]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// The fixture is Rough.js's own output for the same shapes and seeds.
    #[test]
    fn sketches_are_the_ones_rough_js_makes() {
        let fixture: Value =
            serde_json::from_str(include_str!("../fixtures/sketches.json")).unwrap();
        for (at, case) in fixture["shapes"].as_array().unwrap().iter().enumerate() {
            let number = |value: &Value| value.as_f64().unwrap();
            let args = case["args"].as_array().unwrap();
            let points = || -> Vec<Point> {
                let points = args[0].as_array().unwrap();
                points
                    .iter()
                    .map(|point| [number(&point[0]), number(&point[1])])
                    .collect()
            };
            let name = case["name"].as_str().unwrap();
            let roughness = number(&case["roughness"]);
            let options = Options {
                seed: number(&case["seed"]) as i32,
                roughness,
                stroke_width: 2.,
                fill: match case["fill"].as_str() {
                    Some("solid") => Some(FillStyle::Solid),
                    Some("hachure") => Some(FillStyle::Hachure),
                    Some("cross-hatch") => Some(FillStyle::CrossHatch),
                    Some(_) => Some(FillStyle::Zigzag),
                    None => None,
                },
                gap: 8.,
                multi_stroke: true,
                preserve_vertices: roughness < 2.,
                curve_fitting: if name == "ellipse" { 1. } else { 0.95 },
                outline: true,
            };
            let sets = match name {
                "polygon" => options.polygon(&points()),
                "linearPath" => options.linear_path(&points()),
                "curve" => options.curve(&points()),
                "ellipse" => {
                    let [x, y, w, h] = [0, 1, 2, 3].map(|at| number(&args[at]));
                    options.ellipse([x, y], w, h)
                }
                _ => options.path(
                    &crate::shape::rounded_box(
                        crate::geometry::Bounds::new(0., 0., 200., 90.),
                        25.,
                    ),
                    false,
                ),
            };
            let theirs = case["sets"].as_array().unwrap();
            assert_eq!(sets.len(), theirs.len(), "{at} {name}");
            for (ours, theirs) in sets.iter().zip(theirs) {
                let ours: Vec<f64> = ours
                    .ops
                    .iter()
                    .flat_map(|op| match *op {
                        Op::Move(to) | Op::Line(to) => to.to_vec(),
                        Op::Curve(a, b, to) => [a, b, to].concat(),
                    })
                    .collect();
                let theirs: Vec<f64> = theirs["ops"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|op| op.as_array().unwrap()[1..].iter().map(number))
                    .collect();
                assert_eq!(ours.len(), theirs.len(), "{at} {name}");
                for (place, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
                    assert!(
                        (ours - theirs).abs() < 1e-3,
                        "{at} {name} {place}: {ours} {theirs}"
                    );
                }
            }
        }
    }
}
