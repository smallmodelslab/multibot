//! Making elements larger or smaller and turning them, always from how they
//! were when they were taken hold of.

use std::f64::consts::{PI, TAU};

use crate::binding;
use crate::board::Board;
use crate::elbow;
use crate::geometry::{Bounds, add, distance_to_segment, rotate, sub};
use crate::label;
use crate::scene::{Element, Kind, Point};
use crate::text;

/// The smallest text can be made.
const LEAST_FONT: f64 = 1.;
/// How far above the box the handle that turns it is, on screen.
const TURN_ABOVE: f64 = 16.;
/// How near a side counts as on it, on screen.
const SIDE_REACH: f64 = 4.;
/// Half a handle's side, on screen.
pub const HANDLE: f64 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// A side or corner: left -1, right 1; top -1, bottom 1.
    Edge(i8, i8),
    Turn,
}

/// The box around what is selected, and what it can be changed by.
pub struct Frame {
    pub bounds: Bounds,
    pub angle: f64,
    /// How far around the bounds it is drawn, on screen.
    margin: f64,
    corners: Vec<(i8, i8)>,
    turns: bool,
}

const CORNERS: [(i8, i8); 4] = [(-1, -1), (1, -1), (1, 1), (-1, 1)];

impl Frame {
    /// None for what has no box: a straight line, an elbow arrow, or
    /// something locked.
    pub fn around(board: &Board, selected: &[&Element]) -> Option<Self> {
        let [element] = selected else {
            let bounds = board.bounds_of(selected.iter().copied());
            return (selected.len() > 1).then_some(Self {
                bounds,
                angle: 0.,
                margin: 6.,
                corners: CORNERS.to_vec(),
                turns: true,
            });
        };
        let straight = element.linear().is_some_and(|line| line.points.len() == 2);
        if element.locked || element.is_elbow() || straight {
            return None;
        }
        let margin = match element.kind {
            Kind::Linear(_) => 12.,
            Kind::Image(_) => 0.,
            _ => 4.,
        };
        // A straight stroke is made longer at its ends only.
        let corners = match element.points() {
            Some([_, [x, y]]) if *x != 0. && *y != 0. && (x * y) < 0. => vec![(1, -1), (-1, 1)],
            _ => CORNERS.to_vec(),
        };
        Some(Self {
            bounds: board.extent(element),
            angle: element.angle,
            margin,
            corners,
            turns: !matches!(element.kind, Kind::Frame { .. }),
        })
    }

    /// Its handles' middles on the board.
    pub fn handles(&self, zoom: f64) -> Vec<(Handle, Point)> {
        let bounds = self.bounds.grow(self.margin / zoom);
        let center = self.bounds.center();
        let mut handles: Vec<_> = self
            .corners
            .iter()
            .map(|(x, y)| (Handle::Edge(*x, *y), on_box(bounds, *x, *y)))
            .collect();
        if self.turns {
            handles.push((Handle::Turn, [center[0], bounds.top - TURN_ABOVE / zoom]));
        }
        handles
            .into_iter()
            .map(|(handle, at)| (handle, rotate(at, center, self.angle)))
            .collect()
    }

    /// The handle or side at a point.
    pub fn at(&self, point: Point, zoom: f64) -> Option<Handle> {
        let turned = rotate(point, self.bounds.center(), -self.angle);
        let handles = self.handles(zoom);
        let on = |at: Point| {
            let away = sub(turned, rotate(at, self.bounds.center(), -self.angle));
            away.iter().all(|away| away.abs() <= HANDLE / zoom)
        };
        if let Some((handle, _)) = handles.iter().rev().find(|(_, at)| on(*at)) {
            return Some(*handle);
        }
        let reach = SIDE_REACH / zoom;
        let bounds = if self.margin == 0. {
            self.bounds
        } else {
            self.bounds.grow(reach)
        };
        [(0, -1), (0, 1), (-1, 0), (1, 0)]
            .into_iter()
            .find_map(|(x, y)| {
                let [a, b] = if x == 0 {
                    [on_box(bounds, -1, y), on_box(bounds, 1, y)]
                } else {
                    [on_box(bounds, x, -1), on_box(bounds, x, 1)]
                };
                (distance_to_segment(turned, a, b) <= reach).then_some(Handle::Edge(x, y))
            })
    }

    /// Where on the board a handle's own side or corner is, for the pointer to
    /// keep its distance from.
    pub fn hold(&self, handle: Handle) -> Point {
        let Handle::Edge(x, y) = handle else {
            return self.bounds.center();
        };
        rotate(on_box(self.bounds, x, y), self.bounds.center(), self.angle)
    }
}

fn on_box(bounds: Bounds, x: i8, y: i8) -> Point {
    let [cx, cy] = bounds.center();
    let at = |side: i8, low: f64, middle: f64, high: f64| match side {
        -1 => low,
        1 => high,
        _ => middle,
    };
    [
        at(x, bounds.left, cx, bounds.right),
        at(y, bounds.top, cy, bounds.bottom),
    ]
}

#[derive(Clone, Copy, Default)]
pub struct Hold {
    /// Keeps the proportions.
    pub ratio: bool,
    /// Grows from the middle.
    pub center: bool,
}

/// An angle from 0 up to a full turn.
fn normal(angle: f64) -> f64 {
    angle.rem_euclid(TAU)
}

fn scale_points(element: &mut Element, by: Point) {
    let scale = |point: &mut Point| *point = [point[0] * by[0], point[1] * by[1]];
    match &mut element.kind {
        Kind::Linear(line) => {
            line.points.iter_mut().for_each(scale);
            for segment in line.fixed_segments.iter_mut().flatten() {
                scale(&mut segment.start);
                scale(&mut segment.end);
            }
        }
        Kind::Freedraw(stroke) => {
            stroke.points.iter_mut().for_each(scale);
            stroke.last_committed.iter_mut().for_each(scale);
        }
        Kind::Image(image) => scale_sign(&mut image.scale, by),
        _ => {}
    }
}

fn scale_sign(scale: &mut Point, by: Point) {
    for (scale, by) in scale.iter_mut().zip(by) {
        if by < 0. {
            *scale = -*scale;
        }
    }
}

/// Moves an element so its middle is at a point.
fn center_at(element: &mut Element, middle: Point) {
    let [dx, dy] = sub(middle, Board::default().center(element));
    (element.x, element.y) = (element.x + dx, element.y + dy);
}

/// Keeps a shape's label and the arrows holding on to it with it.
fn settle(board: &mut Board, id: &str, size: (f64, f64), from_top: bool, along: &[String]) {
    label::refit(board, id, from_top);
    binding::scale_gaps(board, id, size);
    binding::follow(board, id, &|arrow| along.iter().any(|id| id == arrow));
}

fn size_of(board: &Board, id: &str) -> (f64, f64) {
    board
        .get(id)
        .map_or((0., 0.), |element| (element.width, element.height))
}

fn set_label_font(board: &mut Board, start: &Board, container: &Element, by: f64) {
    if let Some(label) = start.label(container) {
        let size = label.text().map_or(0., |text| text.font_size) * by;
        board.change(&label.id, |label| {
            if let Some(text) = label.text_mut() {
                text.font_size = size;
            }
        });
    }
}

/// Resizes elements by a handle dragged to a point; `start` holds them, and
/// their labels, as they were.
pub fn resize(
    board: &mut Board,
    start: &Board,
    ids: &[String],
    (x, y): (i8, i8),
    to: Point,
    hold: Hold,
) {
    match ids {
        [id] => {
            let Some(old) = start.get(id) else { return };
            if old.text().is_some() {
                resize_text(board, start, old, (x, y), to, hold);
            } else {
                resize_one(board, start, old, (x, y), to, hold);
            }
        }
        _ => resize_many(board, start, ids, (x, y), to, hold),
    }
}

/// How much a pointer at a point scales a box held by a side or corner.
fn stretch(bounds: Bounds, (x, y): (i8, i8), [px, py]: Point) -> Point {
    let along = |side: i8, low: f64, high: f64, at: f64| {
        let length = high - low;
        match side {
            _ if length == 0. => 1.,
            1 => (at - low) / length,
            -1 => (high - at) / length,
            _ => 1.,
        }
    };
    [
        along(x, bounds.left, bounds.right, px),
        along(y, bounds.top, bounds.bottom, py),
    ]
}

/// How far across a box the part that stays put is.
fn fixed(side: i8, center: bool, otherwise: f64) -> f64 {
    match side {
        _ if center => 0.5,
        1 => 0.,
        -1 => 1.,
        _ => otherwise,
    }
}

/// The middle of a turned box whose size changed while one part stayed put.
fn new_middle(bounds: Bounds, angle: f64, fixed: Point, size: Point) -> Point {
    let at = [
        bounds.left + bounds.width() * fixed[0],
        bounds.top + bounds.height() * fixed[1],
    ];
    let away = [(0.5 - fixed[0]) * size[0], (0.5 - fixed[1]) * size[1]];
    add(
        rotate(at, bounds.center(), angle),
        rotate(away, [0., 0.], angle),
    )
}

fn resize_one(
    board: &mut Board,
    start: &Board,
    old: &Element,
    (x, y): (i8, i8),
    to: Point,
    hold: Hold,
) {
    let bounds = start.extent(old);
    let [mut sx, mut sy] = stretch(bounds, (x, y), rotate(to, bounds.center(), -old.angle));
    if hold.center {
        (sx, sy) = (2. * sx - 1., 2. * sy - 1.);
    }
    if hold.ratio {
        (sx, sy) = match (x, y) {
            (_, 0) => (sx, sx.abs()),
            (0, _) => (sy.abs(), sy),
            _ => {
                let most = sx.abs().max(sy.abs());
                (most.copysign(sx), most.copysign(sy))
            }
        };
    }
    let label = start.label(old);
    let mut font = 1.;
    if let Some(label) = label {
        let size = label.text().map_or(0., |text| text.font_size);
        if hold.ratio {
            let mut next = old.clone();
            next.width = (old.width * sx).abs();
            font = if old.is_arrow() {
                sx.abs()
            } else {
                label::max_width(&next, size) / label::max_width(old, size)
            };
            if size * font < LEAST_FONT {
                return;
            }
        } else if old.width > 0. && old.height > 0. {
            let (width, height) = label::least_size(label);
            (sx, sy) = (sx.max(width / old.width), sy.max(height / old.height));
        }
    }
    let size = [bounds.width() * sx, bounds.height() * sy];
    if sx == 0. || sy == 0. || !size.iter().all(|side| side.is_finite()) {
        return;
    }
    let mut next = old.clone();
    scale_points(&mut next, [sx, sy]);
    (next.width, next.height) = ((old.width * sx).abs(), (old.height * sy).abs());
    let still = [fixed(x, hold.center, 0.5), fixed(y, hold.center, 0.5)];
    center_at(&mut next, new_middle(bounds, old.angle, still, size));
    let before = size_of(board, &old.id);
    set_geometry(board, &next);
    set_label_font(board, start, old, font);
    settle(board, &old.id, before, y < 0 && !hold.center, &[]);
}

/// Gives an element another's place, size and points, keeping the rest.
fn set_geometry(board: &mut Board, next: &Element) {
    board.change(&next.id, |element| {
        (element.x, element.y) = (next.x, next.y);
        (element.width, element.height) = (next.width, next.height);
        element.angle = next.angle;
        element.kind = next.kind.clone();
    });
}

/// Text grows with its letters by a corner, and wraps by its left and right.
fn resize_text(
    board: &mut Board,
    start: &Board,
    old: &Element,
    (x, y): (i8, i8),
    to: Point,
    hold: Hold,
) {
    let Some(written) = old.text() else { return };
    let bounds = start.extent(old);
    let [sx, sy] = stretch(bounds, (x, y), rotate(to, bounds.center(), -old.angle));
    let mut next = old.clone();
    let still = if y == 0 {
        let least = text::least_wrap(written.font_family, written.font_size);
        next.width = (old.width * sx).max(least);
        let shown = text::wrap(
            &written.original_text,
            written.font_family,
            written.font_size,
            next.width,
        );
        (_, next.height) = text::measure(
            &shown,
            written.font_family,
            written.font_size,
            written.line_height,
        );
        if let Some(text) = next.text_mut() {
            (text.text, text.auto_resize) = (shown, false);
        }
        [fixed(x, false, 0.), 0.]
    } else {
        let by = if x == 0 { sy } else { sx.max(sy) };
        if written.font_size * by < LEAST_FONT {
            return;
        }
        (next.width, next.height) = (old.width * by, old.height * by);
        if let Some(text) = next.text_mut() {
            text.font_size *= by;
        }
        [fixed(x, hold.center, 0.5), fixed(y, hold.center, 0.5)]
    };
    let size = [next.width, next.height];
    center_at(&mut next, new_middle(bounds, old.angle, still, size));
    let before = size_of(board, &old.id);
    set_geometry(board, &next);
    settle(board, &old.id, before, false, &[]);
}

fn resize_many(
    board: &mut Board,
    start: &Board,
    ids: &[String],
    (x, y): (i8, i8),
    to: Point,
    hold: Hold,
) {
    let old: Vec<_> = ids.iter().filter_map(|id| start.get(id)).collect();
    let bounds = start.bounds_of(old.iter().copied());
    let still = [fixed(x, hold.center, 0.5), fixed(y, hold.center, 0.5)];
    let anchor = [
        bounds.left + bounds.width() * still[0],
        bounds.top + bounds.height() * still[1],
    ];
    let twice = if hold.center { 2. } else { 1. };
    let along = |axis: usize, side: i8, length: f64| {
        let away = to[axis] - anchor[axis];
        let by = if length == 0. {
            0.
        } else {
            away.abs() / length * twice
        };
        (
            if side == 0 { 1. } else { by },
            if away * f64::from(side) < 0. { -1. } else { 1. },
        )
    };
    let (mut sx, flip_x) = along(0, x, bounds.width());
    let (mut sy, flip_y) = along(1, y, bounds.height());
    let keep = hold.ratio
        || old.iter().any(|element| {
            element.angle != 0. || element.text().is_some() || !element.group_ids.is_empty()
        });
    if keep {
        let by = match (x, y) {
            (_, 0) => sx,
            (0, _) => sy,
            _ => sx.max(sy),
        };
        (sx, sy) = (by, by);
    }
    scale_all(board, start, ids, anchor, [sx * flip_x, sy * flip_y], keep);
}

/// Scales elements about a point, flipping them where a factor is negative;
/// text keeps its size unless letters grow along.
pub fn scale_all(
    board: &mut Board,
    start: &Board,
    ids: &[String],
    anchor: Point,
    by: Point,
    letters: bool,
) {
    if by.contains(&0.) {
        return;
    }
    let size = by[0].abs();
    let mut all = Vec::new();
    for old in ids.iter().filter_map(|id| start.get(id)) {
        if old.container_id().is_some() {
            continue;
        }
        let fonts = [Some(old), start.label(old)].into_iter().flatten();
        if letters
            && fonts
                .filter_map(Element::text)
                .any(|text| text.font_size * size < LEAST_FONT)
        {
            return;
        }
        let mut next = old.clone();
        scale_points(&mut next, by);
        (next.width, next.height) = (old.width * by[0].abs(), old.height * by[1].abs());
        next.angle = normal(old.angle * by[0].signum() * by[1].signum());
        let on_line = old.points().is_some();
        let place = |axis: usize, at: f64, length: f64| {
            let across = if by[axis] < 0. && !on_line {
                length
            } else {
                0.
            };
            anchor[axis] + by[axis].signum() * ((at - anchor[axis]) * by[axis].abs() + across)
        };
        (next.x, next.y) = (place(0, old.x, next.width), place(1, old.y, next.height));
        if let Some(line) = next.linear_mut().filter(|line| line.elbowed) {
            for held in [&mut line.start_binding, &mut line.end_binding]
                .into_iter()
                .flatten()
            {
                if let Some(at) = &mut held.fixed_point {
                    for (at, by) in at.iter_mut().zip(by) {
                        if by < 0. {
                            *at = 1. - *at;
                        }
                    }
                }
            }
        }
        if let Some(text) = next.text_mut() {
            text.font_size *= size;
        }
        all.push((old, next));
    }
    let sizes: Vec<_> = all.iter().map(|(old, _)| size_of(board, &old.id)).collect();
    for (old, next) in &all {
        set_geometry(board, next);
        set_label_font(board, start, old, if letters { size } else { 1. });
    }
    for ((old, _), size) in all.iter().zip(sizes) {
        settle(board, &old.id, size, false, ids);
    }
}

/// Turns elements about their middle until the top points at a point.
pub fn turn(board: &mut Board, start: &Board, ids: &[String], to: Point, steps: bool) {
    let old: Vec<_> = ids.iter().filter_map(|id| start.get(id)).collect();
    let center = match old.as_slice() {
        [one] => start.center(one),
        _ => start.bounds_of(old.iter().copied()).center(),
    };
    let [x, y] = sub(to, center);
    let mut angle = 2.5 * PI + y.atan2(x);
    if steps {
        let step = PI / 12.;
        angle = ((angle + step / 2.) / step).floor() * step;
    }
    for element in &old {
        if element.container_id().is_some() || matches!(element.kind, Kind::Frame { .. }) {
            continue;
        }
        let mut next = (*element).clone();
        if old.len() == 1 {
            next.angle = normal(angle);
        } else if element.is_elbow() {
            continue;
        } else {
            let own = start.center(element);
            let [dx, dy] = sub(rotate(own, center, angle), own);
            (next.x, next.y) = (element.x + dx, element.y + dy);
            next.angle = normal(angle + element.angle);
        }
        set_geometry(board, &next);
    }
    for element in &old {
        label::place(board, &element.id);
        binding::follow(board, &element.id, &|arrow| {
            old.iter()
                .any(|element| element.id == arrow && !element.is_elbow())
        });
    }
}

/// Finds an elbow arrow's way anew.
pub fn reroute(board: &mut Board, id: &str, dragging: Option<f64>) {
    let Some(arrow) = board.get(id).filter(|arrow| arrow.is_elbow()) else {
        return;
    };
    let mut next = arrow.clone();
    elbow::route(board, &mut next, dragging);
    set_geometry(board, &next);
    label::place(board, id);
}
