//! Arrows holding on to shapes: each end keeps a focus, how far beside the
//! shape's middle it points, and a gap, how far from its edge it stops.

use crate::board::Board;
use crate::color::is_transparent;
use crate::elbow;
use crate::geometry::{
    Bounds, add, cross, distance, distance_to_segment, inside, on_curve, rotate, same, scale,
    segments_cross, sub, unit,
};
use crate::label;
use crate::line;
use crate::scene::{Binding, Bound, Element, FillStyle, Kind, Point};
use crate::shape::{corner_radius, diamond_points};

/// How far around a shape an arrow's end is taken as holding on to it, on
/// screen.
const REACH: f64 = 10.;
const REACH_OFFSET: f64 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    Finish,
}

impl End {
    pub const BOTH: [Self; 2] = [Self::Start, Self::Finish];

    /// The place of this end's point among so many.
    pub fn at(self, count: usize) -> usize {
        match self {
            Self::Start => 0,
            Self::Finish => count.saturating_sub(1),
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Start => Self::Finish,
            Self::Finish => Self::Start,
        }
    }
}

pub fn binding(element: &Element, end: End) -> Option<&Binding> {
    let line = element.arrow()?;
    match end {
        End::Start => line.start_binding.as_ref(),
        End::Finish => line.end_binding.as_ref(),
    }
}

fn set_binding(element: &mut Element, end: End, binding: Option<Binding>) {
    if let Some(line) = element.linear_mut() {
        match end {
            End::Start => line.start_binding = binding,
            End::Finish => line.end_binding = binding,
        }
    }
}

/// A shape's edge before it is turned, as closed runs of points, moved out by
/// an offset.
fn edge(element: &Element, offset: f64) -> Vec<Point> {
    let (x, y, w, h) = (element.x, element.y, element.width, element.height);
    let center = [x + w / 2., y + h / 2.];
    let bend = |curve: [Point; 4]| (0..=12).map(move |t| on_curve(curve, f64::from(t) / 12.));
    match &element.kind {
        Kind::Ellipse => (0..=96)
            .map(|step| {
                let angle = f64::from(step) / 96. * std::f64::consts::TAU;
                let (rx, ry) = (w / 2. + offset, h / 2. + offset);
                add(center, [rx * angle.cos(), ry * angle.sin()])
            })
            .collect(),
        Kind::Diamond => {
            let [top, right, bottom, left] = diamond_points(element).map(|p| add(p, [x, y]));
            if element.roundness.is_none() {
                let [top, right] = [[top[0], top[1] - offset], [right[0] + offset, right[1]]];
                let [bottom, left] = [[bottom[0], bottom[1] + offset], [left[0] - offset, left[1]]];
                return vec![top, right, bottom, left, top];
            }
            let v = corner_radius((top[0] - left[0]).abs(), element);
            let h = corner_radius((right[1] - top[1]).abs(), element);
            let mut points = Vec::new();
            for (corner, from, to) in [
                (top, [-v, h], [v, h]),
                (right, [-v, -h], [-v, h]),
                (bottom, [v, -h], [-v, -h]),
                (left, [v, h], [v, -h]),
            ] {
                let out = scale(unit(sub(corner, center)), offset);
                let corner = add(corner, out);
                points.extend(bend([add(corner, from), corner, corner, add(corner, to)]));
            }
            points.push(points[0]);
            points
        }
        _ => {
            let r = corner_radius(w.min(h), element);
            let bounds = Bounds::new(x, y, x + w, y + h);
            if r <= 0. {
                let mut corners = bounds.grow(offset).corners().to_vec();
                corners.push(corners[0]);
                return corners;
            }
            let mut points = Vec::new();
            let grown = bounds.grow(offset).corners();
            let sides = [
                ([0., r], [r, 0.]),
                ([-r, 0.], [0., r]),
                ([0., -r], [-r, 0.]),
                ([r, 0.], [0., -r]),
            ];
            for ((corner, grown), (from, to)) in bounds.corners().into_iter().zip(grown).zip(sides)
            {
                let corner = add(corner, scale(unit(sub(grown, center)), offset));
                let near = |arm: Point| add(corner, scale(arm, 1. / 3.));
                points.extend(bend([
                    add(corner, from),
                    near(from),
                    near(to),
                    add(corner, to),
                ]));
            }
            points.push(points[0]);
            points
        }
    }
}

fn middle_of(element: &Element) -> Point {
    [
        element.x + element.width / 2.,
        element.y + element.height / 2.,
    ]
}

/// How far a point is from a shape's edge, inside or outside.
pub fn distance_to_edge(element: &Element, point: Point) -> f64 {
    let point = rotate(point, middle_of(element), -element.angle);
    edge(element, 0.)
        .windows(2)
        .map(|side| distance_to_segment(point, side[0], side[1]))
        .fold(f64::INFINITY, f64::min)
}

/// Whether a point is inside a shape's edge.
pub fn is_within(element: &Element, point: Point) -> bool {
    inside(
        rotate(point, middle_of(element), -element.angle),
        &edge(element, 0.),
    )
}

/// Where a segment crosses a shape's edge moved out by a gap, nearest its
/// start first.
pub fn crossings(element: &Element, from: Point, to: Point, gap: f64) -> Vec<Point> {
    let center = middle_of(element);
    let turned = [from, to].map(|point| rotate(point, center, -element.angle));
    let mut found: Vec<Point> = Vec::new();
    for side in edge(element, gap).windows(2) {
        if let Some(point) = segments_cross(turned, [side[0], side[1]])
            && !found.iter().any(|other| same(*other, point))
        {
            found.push(point);
        }
    }
    found.sort_by(|a, b| distance(*a, turned[0]).total_cmp(&distance(*b, turned[0])));
    found
        .into_iter()
        .map(|point| rotate(point, center, element.angle))
        .collect()
}

/// How far from a shape an arrow's end still holds on to it.
pub fn max_gap(element: &Element, zoom: f64) -> f64 {
    let ratio = if matches!(element.kind, Kind::Diamond) {
        0.5f64.sqrt()
    } else {
        1.
    };
    let smaller = ratio * element.width.min(element.height);
    (0.25 * smaller)
        .clamp(16., 32.)
        .max(REACH / zoom.min(1.) + REACH_OFFSET)
}

/// Whether an arrow's end at a point is near enough to hold on to a shape;
/// a filled one is held on to anywhere inside.
fn in_reach(board: &Board, element: &Element, point: Point, zoom: f64, whole: bool) -> bool {
    distance_to_edge(element, point) <= max_gap(element, zoom)
        || whole && board.bounds(element).contains(point)
}

fn lets_through(element: &Element) -> bool {
    element.fill_style != FillStyle::Solid || is_transparent(&element.background_color)
}

/// The shape an arrow's end at a point would hold on to.
pub fn bindable_at(board: &Board, point: Point, zoom: f64, elbow: bool) -> Option<&Element> {
    let mut candidates = board.live().rev().filter(|element| {
        element.is_bindable()
            && !element.locked
            && in_reach(
                board,
                element,
                point,
                zoom,
                (elbow || !lets_through(element)) && !matches!(element.kind, Kind::Frame { .. }),
            )
    });
    if !elbow {
        return candidates.next();
    }
    let mut found = Vec::new();
    for element in candidates {
        found.push(element);
        if !lets_through(element) {
            break;
        }
    }
    let mut near = found
        .iter()
        .filter(|element| in_reach(board, element, point, zoom, false));
    if let (Some(one), None) = (near.next(), near.next()) {
        return Some(one);
    }
    found.into_iter().min_by(|a, b| {
        let size = |element: &Element| element.width.hypot(element.height);
        size(a).total_cmp(&size(b))
    })
}

/// How far beside a shape's middle a line through two points passes, as a
/// share of the way to its corners.
fn focus_of(element: &Element, adjacent: Point, edge: Point) -> f64 {
    let center = middle_of(element);
    if same(adjacent, edge) {
        return 0.;
    }
    let a = rotate(adjacent, center, -element.angle);
    let b = rotate(edge, center, -element.angle);
    let turn = cross(sub(b, adjacent), sub(b, center));
    let sign = if turn == 0. { 0. } else { -turn.signum() };
    let (w, h) = (element.width, element.height);
    let along = [b, add(b, scale(unit(sub(b, a)), (w * 2.).max(h * 2.)))];
    let at = |x: f64, y: f64| [element.x + w * x, element.y + h * y];
    let diamond = matches!(element.kind, Kind::Diamond);
    let across = if diamond {
        [[at(0.5, -1.), at(0.5, 2.)], [at(-1., 0.5), at(2., 0.5)]]
    } else {
        [[at(-1., -1.), at(2., 2.)], [at(2., -1.), at(-1., 2.)]]
    };
    let mut crossed: Vec<_> = across
        .into_iter()
        .filter_map(|axis| segments_cross(along, axis))
        .collect();
    crossed.sort_by(|p, q| distance(*p, edge).total_cmp(&distance(*q, edge)));
    crossed
        .into_iter()
        .enumerate()
        .map(|(at, point)| {
            let reach = match (diamond, at) {
                (true, 0) => h / 2.,
                (true, _) => w / 2.,
                (false, _) => w.hypot(h) / 2.,
            };
            sign * distance(center, point) / reach
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.)
}

/// The point a line toward a shape aims for to keep its focus.
fn focus_point(element: &Element, focus: f64, adjacent: Point) -> Point {
    let center = middle_of(element);
    if focus == 0. {
        return center;
    }
    let (x, y, w, h) = (element.x, element.y, element.width, element.height);
    let corners = if matches!(element.kind, Kind::Diamond) {
        [
            [x, y + h / 2.],
            [x + w / 2., y],
            [x + w, y + h / 2.],
            [x + w / 2., y + h],
        ]
    } else {
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    };
    let corners = corners.map(|corner| {
        rotate(
            add(center, scale(sub(corner, center), focus.abs())),
            center,
            element.angle,
        )
    });
    // The side of the shape the line comes in through.
    let beyond = |side: usize| {
        let from = corners[side];
        cross(sub(adjacent, from), sub(corners[(side + 1) % 4], from))
    };
    let side = (0..3).find(|side| {
        let beside = if focus > 0. { side + 1 } else { (side + 3) % 4 };
        beyond(*side) > 0. && beyond(beside) < 0.
    });
    let side = side.unwrap_or(3);
    if focus > 0. {
        corners[(side + 1) % 4]
    } else {
        corners[side]
    }
}

/// Makes an arrow's end hold on to a shape where it is now.
pub fn bind(board: &mut Board, arrow: &str, shape: &str, end: End) {
    let (Some(element), Some(target)) = (board.get(arrow), board.get(shape)) else {
        return;
    };
    let Some(line) = element.arrow() else { return };
    // A straight arrow does not go from a shape to itself.
    if line.points.len() < 3
        && binding(element, end.other()).is_some_and(|other| other.element_id == shape)
    {
        return;
    }
    let made = if line.elbowed {
        Binding {
            element_id: shape.into(),
            focus: 0.,
            gap: 0.,
            fixed_point: Some(elbow::fixed_point(board, element, target, end)),
        }
    } else {
        let points = board.points(element);
        let at = end.at(points.len());
        let adjacent = match end {
            End::Start => points[1],
            End::Finish => points[at - 1],
        };
        let gap = distance_to_edge(target, points[at]).max(1.);
        Binding {
            element_id: shape.into(),
            focus: focus_of(target, adjacent, points[at]),
            gap: if gap > max_gap(target, 1.) {
                REACH + REACH_OFFSET
            } else {
                gap
            },
            fixed_point: None,
        }
    };
    board.change(arrow, |element| set_binding(element, end, Some(made)));
    board.change(shape, |element| {
        if !element.bound_elements.iter().any(|bound| bound.id == arrow) {
            element.bound_elements.push(Bound {
                id: arrow.into(),
                kind: "arrow".into(),
            });
        }
    });
}

/// Makes an arrow's end let go.
pub fn unbind(board: &mut Board, arrow: &str, end: End) {
    let Some(element) = board.get(arrow) else {
        return;
    };
    let Some(held) = binding(element, end).map(|binding| binding.element_id.clone()) else {
        return;
    };
    let still = binding(element, end.other()).is_some_and(|other| other.element_id == held);
    board.change(arrow, |element| set_binding(element, end, None));
    if !still {
        board.change(&held, |element| {
            element.bound_elements.retain(|bound| bound.id != arrow)
        });
    }
}

/// Binds an arrow's end to what it is at, or makes it let go.
pub fn rebind(board: &mut Board, arrow: &str, end: End, zoom: f64) {
    let Some(element) = board.get(arrow).filter(|element| element.is_arrow()) else {
        return;
    };
    let points = board.points(element);
    let point = points[end.at(points.len())];
    let target = bindable_at(board, point, zoom, element.is_elbow()).map(|at| at.id.clone());
    match target {
        Some(target) => {
            if binding(element, end).is_some_and(|held| held.element_id != target) {
                unbind(board, arrow, end);
            }
            bind(board, arrow, &target, end);
        }
        None => unbind(board, arrow, end),
    }
}

/// Whether an arrow's end is still near the shape it holds on to.
pub fn still_near(board: &Board, arrow: &Element, end: End, zoom: f64) -> bool {
    let Some(held) = binding(arrow, end).and_then(|held| board.get(&held.element_id)) else {
        return false;
    };
    let points = board.points(arrow);
    in_reach(board, held, points[end.at(points.len())], zoom, false)
}

/// Where an arrow's end goes to keep hold of its shape, on the board.
fn held_end(board: &Board, arrow: &Element, end: End) -> Option<Point> {
    let held = binding(arrow, end)?;
    let shape = board.get(&held.element_id)?;
    if arrow.is_elbow() {
        return Some(elbow::on_shape(shape, held.fixed_point?));
    }
    let points = board.points(arrow);
    let at = end.at(points.len());
    let adjacent = match end {
        End::Start => points[1],
        End::Finish => points[at - 1],
    };
    let aim = focus_point(shape, held.focus, adjacent);
    if held.gap == 0. {
        return Some(aim);
    }
    let far = distance(adjacent, points[at])
        + distance(adjacent, middle_of(shape))
        + shape.width.max(shape.height) * 2.;
    let to = add(adjacent, scale(unit(sub(aim, adjacent)), far));
    let crossed = crossings(shape, adjacent, to, held.gap);
    Some(match crossed.len() {
        0 => points[at],
        1 => aim,
        _ => crossed[0],
    })
}

/// Moves the ends of the arrows holding on to a shape after it changed,
/// except those that moved along with it.
pub fn follow(board: &mut Board, shape: &str, moved_along: &dyn Fn(&str) -> bool) {
    let Some(element) = board.get(shape) else {
        return;
    };
    let arrows: Vec<String> = element
        .bound_elements
        .iter()
        .filter(|bound| bound.kind == "arrow" && !moved_along(&bound.id))
        .map(|bound| bound.id.clone())
        .collect();
    for id in arrows {
        let Some(arrow) = board.get(&id) else {
            continue;
        };
        let holds = |end| binding(arrow, end).map(|held| held.element_id.as_str());
        if !End::BOTH.iter().any(|end| holds(*end) == Some(shape)) {
            continue;
        }
        let ends = End::BOTH.map(|end| holds(end).and_then(|held| board.get(held)));
        // Between two shapes apart, both ends turn toward each other.
        let overlap = match ends {
            [Some(a), Some(b)] => board.bounds(a).meets(board.bounds(b)),
            _ => true,
        };
        let count = arrow.points().map_or(0, <[Point]>::len);
        let straight = count == 2 && !arrow.is_elbow();
        let mut updates = Vec::new();
        for end in End::BOTH {
            let own = holds(end) == Some(shape);
            if (own || straight && !overlap)
                && let Some(point) = held_end(board, arrow, end)
            {
                updates.push((end.at(count), board.on_line(arrow, point)));
            }
        }
        if updates.is_empty() {
            continue;
        }
        let mut next = arrow.clone();
        line::move_points(&mut next, &updates);
        if next.is_elbow() {
            elbow::route(board, &mut next, None);
        }
        board.change(&id, |element| *element = next);
        label::place(board, &id);
    }
}

/// Keeps gaps in proportion when a shape is scaled.
pub fn scale_gaps(board: &mut Board, shape: &str, before: (f64, f64)) {
    let Some(element) = board.get(shape) else {
        return;
    };
    let (w, h) = (element.width, element.height);
    let by = if w < h { w / before.0 } else { h / before.1 };
    if !by.is_finite() {
        return;
    }
    let most = max_gap(element, 1.);
    let arrows: Vec<String> = element
        .bound_elements
        .iter()
        .map(|bound| bound.id.clone())
        .collect();
    for id in arrows {
        board.change(&id, |arrow| {
            let Some(line) = arrow
                .linear_mut()
                .filter(|line| line.arrow && !line.elbowed)
            else {
                return;
            };
            for held in [&mut line.start_binding, &mut line.end_binding]
                .into_iter()
                .flatten()
            {
                if held.element_id == shape {
                    held.gap = (held.gap * by).min(most).max(1.);
                }
            }
        });
    }
}

/// Lets go of elements that are being removed, and they of what holds them.
pub fn release(board: &mut Board, removed: &[String]) {
    for id in removed {
        let Some(element) = board.any(id) else {
            continue;
        };
        let holds: Vec<String> = element
            .bound_elements
            .iter()
            .map(|bound| bound.id.clone())
            .collect();
        let held: Vec<String> = End::BOTH
            .iter()
            .filter_map(|end| Some(binding(element, *end)?.element_id.clone()))
            .chain(element.container_id().map(str::to_owned))
            .collect();
        for arrow in holds {
            board.change(&arrow, |arrow| {
                for end in End::BOTH {
                    if binding(arrow, end).is_some_and(|held| held.element_id == *id) {
                        set_binding(arrow, end, None);
                    }
                }
            });
        }
        for shape in held {
            board.change(&shape, |shape| {
                shape.bound_elements.retain(|bound| bound.id != *id)
            });
        }
    }
}
