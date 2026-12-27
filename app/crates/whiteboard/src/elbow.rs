//! Elbow arrows: lines of level and upright stretches that find their own way
//! between two ends.

use crate::binding::{self, End, bindable_at, crossings, distance_to_edge, max_gap};
use crate::board::Board;
use crate::geometry::{Bounds, add, cross, distance, rotate, scale, sub, unit};
use crate::scene::{Element, FixedSegment, Kind, Point};

/// How far off a shape an elbow arrow stops.
const GAP: f64 = 5.;
/// The room a route leaves around shapes.
const ROOM: f64 = 40.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heading {
    Up,
    Right,
    Down,
    Left,
}

use Heading::{Down, Left, Right, Up};

impl Heading {
    /// The way a vector mostly points.
    fn of([x, y]: Point) -> Self {
        if x > y.abs() {
            Right
        } else if x <= -y.abs() {
            Left
        } else if y > x.abs() {
            Down
        } else {
            Up
        }
    }

    fn is_level(self) -> bool {
        matches!(self, Left | Right)
    }

    fn back(self) -> Self {
        match self {
            Up => Down,
            Right => Left,
            Down => Up,
            Left => Right,
        }
    }

    /// A box grown by one amount ahead and another to the other sides.
    fn grow(self, bounds: Bounds, ahead: f64, sides: f64) -> Bounds {
        let by = |side: Self| if side == self { ahead } else { sides };
        Bounds::new(
            bounds.left - by(Left),
            bounds.top - by(Up),
            bounds.right + by(Right),
            bounds.bottom + by(Down),
        )
    }
}

fn middle_of(shape: &Element) -> Point {
    [shape.x + shape.width / 2., shape.y + shape.height / 2.]
}

/// The box around a shape as it is turned.
fn around(shape: &Element) -> Bounds {
    let bounds = Bounds::between(
        [shape.x, shape.y],
        [shape.x + shape.width, shape.y + shape.height],
    );
    Bounds::around(
        bounds
            .corners()
            .map(|corner| rotate(corner, middle_of(shape), shape.angle)),
    )
}

fn strictly_inside(bounds: Bounds, [x, y]: Point) -> bool {
    x > bounds.left && x < bounds.right && y > bounds.top && y < bounds.bottom
}

/// Where a place kept as a share of a shape's size is now.
pub fn on_shape(shape: &Element, fixed: Point) -> Point {
    let at = [
        shape.x + shape.width * fixed[0],
        shape.y + shape.height * fixed[1],
    ];
    rotate(at, middle_of(shape), shape.angle)
}

/// Where an arrow's end holds on to a shape, as a share of the shape's size.
pub fn fixed_point(board: &Board, arrow: &Element, shape: &Element, end: End) -> Point {
    let points = board.points(arrow);
    let at = snapped(shape, points[end.at(points.len())]);
    let [x, y] = rotate(at, middle_of(shape), -shape.angle);
    let share = [(x - shape.x) / shape.width, (y - shape.y) / shape.height];
    // Right on the middle, either way around would do; a hair off, one does.
    if share.iter().any(|share| (share - 0.5).abs() < 0.0001) {
        share.map(|share| {
            if (share - 0.5).abs() < 0.0001 {
                0.5001
            } else {
                share
            }
        })
    } else {
        share
    }
}

/// A point near a rectangle's corner, moved beside it.
fn beside_corner(shape: &Element, point: Point) -> Point {
    if matches!(shape.kind, Kind::Diamond | Kind::Ellipse) {
        return point;
    }
    let center = middle_of(shape);
    let [x, y] = rotate(point, center, -shape.angle);
    let (left, top) = (shape.x, shape.y);
    let (right, bottom) = (left + shape.width, top + shape.height);
    let to = match (x < left, x > right, y < top, y > bottom) {
        (true, _, true, _) if y - top > -GAP => [left - GAP, top],
        (true, _, true, _) => [left, top - GAP],
        (true, _, _, true) if x - left > -GAP => [left, bottom + GAP],
        (true, _, _, true) => [left - GAP, bottom],
        (_, true, _, true) if x < right + GAP => [right, bottom + GAP],
        (_, true, _, true) => [right + GAP, bottom],
        (_, true, true, _) if x < right + GAP => [right, top - GAP],
        (_, true, true, _) => [right + GAP, top],
        _ => return point,
    };
    rotate(to, center, shape.angle)
}

/// An arrow's end moved to just off a shape's edge.
fn snapped(shape: &Element, point: Point) -> Point {
    let point = beside_corner(shape, point);
    let bounds = around(shape);
    let center = bounds.center();
    let reach = shape.width.max(shape.height);
    let crossed = crossings(
        shape,
        center,
        add(center, scale(unit(sub(point, center)), reach)),
        0.,
    )
    .first()
    .copied();
    let now = distance(point, center);
    let full = distance(crossed.unwrap_or(point), center).max(1e-4);
    let ratio = now / full;
    if ratio > 0.9 {
        if now - full > GAP || crossed.is_some_and(|crossed| distance(point, crossed) < 0.01) {
            return point;
        }
        let from = crossed.unwrap_or(center);
        let by = if ratio > 1. { GAP } else { -GAP };
        return add(from, scale(unit(sub(point, from)), by));
    }
    let [cx, cy] = center;
    let to = match Heading::of(sub(point, center)) {
        Up => [cx + 0.1, bounds.top],
        Right => [bounds.right, cy + 0.1],
        Down => [cx - 0.1, bounds.bottom],
        Left => [bounds.left, cy - 0.1],
    };
    rotate(to, center, shape.angle)
}

/// An end near the middle of a shape's side moved right onto it.
fn to_middle(shape: &Element, point: Point) -> Point {
    let (x, y, w, h) = (shape.x, shape.y, shape.width, shape.height);
    let center = [x + w / 2. - 0.1, y + h / 2. - 0.1];
    let at = rotate(point, center, -shape.angle);
    let level = (at[1] - center[1]).abs() < (0.05 * h).clamp(5., 80.);
    let upright = (at[0] - center[0]).abs() < (0.05 * w).clamp(5., 80.);
    let to = if at[0] <= x + w / 2. && level {
        [x - GAP, center[1]]
    } else if at[1] <= y + h / 2. && upright {
        [center[0], y - GAP]
    } else if level {
        [x + w + GAP, center[1]]
    } else if upright {
        [center[0], y + h + GAP]
    } else {
        return point;
    };
    rotate(to, center, shape.angle)
}

/// The side of a shape a point is at.
fn side_of(shape: &Element, point: Point) -> Heading {
    let bounds = around(shape);
    let center = bounds.center();
    let away = sub(point, center);
    if matches!(shape.kind, Kind::Diamond) {
        return if point[0] < shape.x {
            Left
        } else if point[1] < shape.y {
            Up
        } else if point[0] > shape.x + shape.width {
            Right
        } else if point[1] > shape.y + shape.height {
            Down
        } else {
            Heading::of(rotate(away, [0., 0.], -shape.angle))
        };
    }
    let slope = |corner: Point| cross(sub(corner, center), away);
    let [top_left, top_right, bottom_right, bottom_left] = bounds.corners().map(slope);
    if top_left >= 0. && top_right <= 0. {
        Up
    } else if top_right >= 0. && bottom_right <= 0. {
        Right
    } else if bottom_right >= 0. && bottom_left <= 0. {
        Down
    } else {
        Left
    }
}

/// One end of a route.
struct Terminal<'a> {
    at: Point,
    heading: Heading,
    shape: Option<&'a Element>,
    /// The room its arrowhead takes.
    head: f64,
}

/// Finds an arrow's way between its ends as they are. While one is being
/// dragged at some zoom, it snaps to the shapes it is near.
pub fn route(board: &Board, arrow: &mut Element, dragging: Option<f64>) {
    let Some(line) = arrow.linear() else { return };
    let points: Vec<_> = line
        .points
        .iter()
        .map(|point| add(*point, [arrow.x, arrow.y]))
        .collect();
    let ends = [points[0], points[points.len() - 1]];
    if ends.iter().flatten().any(|at| at.abs() > 1e6) {
        return;
    }
    let heads = [line.start_arrowhead, line.end_arrowhead];
    let place = |end: End| {
        let at = ends[end.at(2)];
        let held = binding::binding(arrow, end);
        let bound = held.and_then(|held| board.get(&held.element_id));
        if let Some(zoom) = dragging {
            let shape = bindable_at(board, at, zoom, true).or(bound);
            return (
                shape.map_or(at, |shape| to_middle(shape, snapped(shape, at))),
                shape,
            );
        }
        let at = match (bound, held.and_then(|held| held.fixed_point)) {
            (Some(shape), fixed) => {
                let kept = on_shape(shape, fixed.unwrap_or([0., 0.]));
                if (distance_to_edge(shape, kept) - GAP).abs() > 0.01 {
                    snapped(shape, at)
                } else {
                    kept
                }
            }
            _ => at,
        };
        (at, bound)
    };
    let places = End::BOTH.map(place);
    let terminal = |own: usize| {
        let (at, shape) = places[own];
        let heading = match shape {
            None => Heading::of(sub(places[1 - own].0, at)),
            Some(shape) if distance_to_edge(shape, ends[own]) > max_gap(shape, 1.) => {
                Heading::of(sub(at, middle_of(shape)))
            }
            Some(shape) => side_of(shape, at),
        };
        let head = if heads[own].is_some() {
            GAP * 6.
        } else {
            GAP * 2.
        };
        Terminal {
            at,
            heading,
            shape,
            head,
        }
    };
    let [start, finish] = [terminal(0), terminal(1)];
    let fixed = line
        .fixed_segments
        .clone()
        .filter(|fixed| !fixed.is_empty());
    let (route, fixed) = match fixed {
        Some(fixed) if points.len() >= 4 => (along_fixed(&points, &start, &finish), Some(fixed)),
        _ => (tidy(find(&start, &finish)), None),
    };
    set_route(arrow, route, fixed);
}

/// Sets an arrow's points, on the board, and which stretches stay put.
fn set_route(arrow: &mut Element, route: Vec<Point>, fixed: Option<Vec<FixedSegment>>) {
    let first = route[0];
    let points: Vec<_> = route.iter().map(|point| sub(*point, first)).collect();
    let size = Bounds::around(points.iter().copied());
    (arrow.x, arrow.y) = (first[0], first[1]);
    (arrow.width, arrow.height) = (size.width(), size.height());
    arrow.angle = 0.;
    for key in ["startIsSpecial", "endIsSpecial"] {
        arrow.other.remove(key);
    }
    let Some(line) = arrow.linear_mut() else {
        return;
    };
    line.fixed_segments = fixed.map(|fixed| {
        fixed
            .iter()
            .filter(|segment| segment.index > 0 && segment.index < points.len())
            .map(|segment| FixedSegment {
                index: segment.index,
                start: points[segment.index - 1],
                end: points[segment.index],
            })
            .collect()
    });
    line.points = points;
}

/// A route whose moved stretches stay, only its first and last following the
/// ends.
fn along_fixed(points: &[Point], start: &Terminal, finish: &Terminal) -> Vec<Point> {
    let mut route = points.to_vec();
    let count = route.len();
    let follow = |next: Point, after: Point, end: Point| {
        if Heading::of(sub(after, next)).is_level() {
            [end[0], next[1]]
        } else {
            [next[0], end[1]]
        }
    };
    route[1] = follow(points[1], points[2], start.at);
    route[count - 2] = follow(points[count - 2], points[count - 3], finish.at);
    route[0] = start.at;
    route[count - 1] = finish.at;
    route
}

/// Moves one stretch of a route sideways to a point, to stay there.
pub fn move_stretch(arrow: &mut Element, index: usize, to: Point) -> usize {
    let Some(line) = arrow.linear() else {
        return index;
    };
    let mut route: Vec<_> = line
        .points
        .iter()
        .map(|point| add(*point, [arrow.x, arrow.y]))
        .collect();
    let mut fixed = line.fixed_segments.clone().unwrap_or_default();
    let mut index = index;
    let level = Heading::of(sub(route[index], route[index - 1])).is_level();
    // The ends stay, so the first and the last stretch get another beside.
    if index == 1 {
        route.insert(0, route[0]);
        index += 1;
        for segment in &mut fixed {
            segment.index += 1;
        }
    }
    if index == route.len() - 1 {
        route.push(route[index]);
    }
    let axis = usize::from(level);
    route[index - 1][axis] = to[axis];
    route[index][axis] = to[axis];
    if !fixed.iter().any(|segment| segment.index == index) {
        fixed.push(FixedSegment {
            index,
            start: [0., 0.],
            end: [0., 0.],
        });
        fixed.sort_by_key(|segment| segment.index);
    }
    set_route(arrow, route, Some(fixed));
    index
}

/// Drops the points a route goes straight through and stretches of no length.
fn tidy(route: Vec<Point>) -> Vec<Point> {
    let last = route.len() - 1;
    let long: Vec<_> = route
        .iter()
        .enumerate()
        .filter(|(at, point)| {
            route.len() < 4 || *at == 0 || *at == last || distance(route[at - 1], **point) > 1.
        })
        .map(|(_, point)| *point)
        .collect();
    let is_level = |a: Point, b: Point| (a[1] - b[1]).abs() < (a[0] - b[0]).abs();
    let mut out = vec![long[0]];
    for three in long.windows(3) {
        if is_level(three[0], three[1]) != is_level(three[1], three[2]) {
            out.push(three[1]);
        }
    }
    out.push(long[long.len() - 1]);
    out
}

/// The room each end's shape keeps for itself, meeting halfway between them.
fn rooms(
    a: Bounds,
    b: Bounds,
    grown: [Bounds; 2],
    shapes: [Bounds; 2],
    split: bool,
) -> [Bounds; 2] {
    let common = a.union(b);
    let one = |own: Bounds, other: Bounds, grown: Bounds, shape: Bounds, facing: Bounds| {
        let apart_y = own.top > other.bottom || own.bottom < other.top;
        let apart_x = own.left > other.right || own.right < other.left;
        // How much each side was grown.
        let by = Bounds::new(
            own.left - grown.left,
            own.top - grown.top,
            grown.right - own.right,
            grown.bottom - own.bottom,
        );
        let low = |own: f64,
                   other_low: f64,
                   other_high: f64,
                   half: f64,
                   apart: bool,
                   common: f64,
                   by: f64| {
            if own > other_high {
                if apart { half.min(own - by) } else { half }
            } else if own > other_low {
                own - by
            } else {
                common - by
            }
        };
        let high = |own: f64,
                    other_low: f64,
                    other_high: f64,
                    half: f64,
                    apart: bool,
                    common: f64,
                    by: f64| {
            if own < other_low {
                if apart { half.max(own + by) } else { half }
            } else if own < other_high {
                own + by
            } else {
                common + by
            }
        };
        Bounds::new(
            low(
                own.left,
                other.left,
                other.right,
                (shape.left + facing.right) / 2.,
                apart_y,
                common.left,
                by.left,
            ),
            low(
                own.top,
                other.top,
                other.bottom,
                (shape.top + facing.bottom) / 2.,
                apart_x,
                common.top,
                by.top,
            ),
            high(
                own.right,
                other.left,
                other.right,
                (shape.right + facing.left) / 2.,
                apart_y,
                common.right,
                by.right,
            ),
            high(
                own.bottom,
                other.top,
                other.bottom,
                (shape.bottom + facing.top) / 2.,
                apart_x,
                common.bottom,
                by.bottom,
            ),
        )
    };
    let first = one(a, b, grown[0], shapes[0], shapes[1]);
    let second = one(b, a, grown[1], shapes[1], shapes[0]);
    let all = first.union(second);
    let overlap = first.width() + second.width() > all.width() + 1e-11
        && first.height() + second.height() > all.height() + 1e-11;
    if !split || !overlap {
        return [first, second];
    }
    // Overlapping at a corner, they share it out along one side.
    let from = second.center();
    let turn = |p: Point, q: Point| cross(sub(p, from), sub(q, from)) > 0.;
    let [top_left, top_right, bottom_right, bottom_left] = a.corners();
    let right = b.left > a.right;
    let left = a.left > b.right;
    let below = a.bottom < b.top;
    let above = a.top > b.bottom;
    let upright = match (right, left, above, below) {
        (true, _, true, _) => turn(top_right, bottom_left),
        (true, _, _, true) => !turn(top_left, bottom_right),
        (_, true, _, true) => turn(top_right, bottom_left),
        (_, true, true, _) => turn(top_left, bottom_right),
        _ => return [first, second],
    };
    let (mut first, mut second) = (first, second);
    if upright {
        if right {
            let x = (first.right + second.left) / 2.;
            (first.right, second.left) = (x, x);
        } else {
            let x = (second.right + first.left) / 2.;
            (first.left, second.right) = (x, x);
        }
    } else if above {
        let y = (second.bottom + first.top) / 2.;
        (first.top, second.bottom) = (y, y);
    } else {
        let y = (first.bottom + second.top) / 2.;
        (first.bottom, second.top) = (y, y);
    }
    [first, second]
}

/// The point straight ahead of an end at the edge of its room.
fn ahead(room: Bounds, heading: Heading, [x, y]: Point) -> Point {
    match heading {
        Up => [x, room.top],
        Right => [room.right, y],
        Down => [x, room.bottom],
        Left => [room.left, y],
    }
}

fn find(start: &Terminal, finish: &Terminal) -> Vec<Point> {
    let both = [start, finish];
    let dots = both.map(|end| Bounds::between(end.at, end.at).grow(2.));
    let boxes = both.map(|end| end.shape.map(around));
    let near = |own: usize| match boxes[own] {
        Some(bounds) => both[own].heading.grow(bounds, both[own].head, 1.),
        None => dots[own],
    };
    let reach = |own: usize| match boxes[own] {
        Some(bounds) => bounds.grow(ROOM),
        None => dots[own],
    };
    let overlap = strictly_inside(reach(1), start.at) || strictly_inside(reach(0), finish.at);
    let own = if overlap { dots } else { [near(0), near(1)] };
    let free = boxes.iter().all(Option::is_none);
    let grown = [0, 1].map(|at| {
        let ahead = match (free, overlap) {
            (true, _) => 0.,
            (false, true) => ROOM,
            (false, false) => ROOM - both[at].head,
        };
        both[at]
            .heading
            .grow(own[at], ahead, if overlap { 0. } else { ROOM })
    });
    let shapes = [boxes[0].unwrap_or(own[0]), boxes[1].unwrap_or(own[1])];
    let rooms = rooms(own[0], own[1], grown, shapes, !overlap);
    let from = ahead(rooms[0], start.heading, start.at);
    let to = ahead(rooms[1], finish.heading, finish.at);
    let mut route = vec![start.at];
    match search(rooms, own[0].union(own[1]), (from, start), (to, finish)) {
        Some(found) => route.extend(found),
        // With no way around, straight there by one corner.
        None if start.heading.is_level() => route.push([finish.at[0], start.at[1]]),
        None => route.push([start.at[0], finish.at[1]]),
    }
    route.push(finish.at);
    route
}

#[derive(Clone, Copy)]
struct Node {
    f: f64,
    g: f64,
    closed: bool,
    visited: bool,
    parent: Option<usize>,
}

/// The shortest way with the fewest bends over the lines the rooms' sides
/// make.
fn search(
    rooms: [Bounds; 2],
    common: Bounds,
    (from, start): (Point, &Terminal),
    (to, finish): (Point, &Terminal),
) -> Option<Vec<Point>> {
    let (mut xs, mut ys) = (
        vec![common.left, common.right],
        vec![common.top, common.bottom],
    );
    for (at, heading) in [(from, start.heading), (to, finish.heading)] {
        if heading.is_level() {
            ys.push(at[1])
        } else {
            xs.push(at[0])
        }
    }
    for room in rooms {
        xs.extend([room.left, room.right]);
        ys.extend([room.top, room.bottom]);
    }
    for all in [&mut xs, &mut ys] {
        all.sort_by(f64::total_cmp);
        all.dedup();
    }
    let place = |node: usize| [xs[node % xs.len()], ys[node / xs.len()]];
    let node_at = |point: Point| {
        let x = xs.iter().position(|x| *x == point[0])?;
        let y = ys.iter().position(|y| *y == point[1])?;
        Some(y * xs.len() + x)
    };
    let empty = Node {
        f: 0.,
        g: 0.,
        closed: false,
        visited: false,
        parent: None,
    };
    let mut nodes = vec![empty; xs.len() * ys.len()];
    let (first, last) = (node_at(from)?, node_at(to)?);
    for end in [start, finish] {
        if end.shape.is_some()
            && let Some(node) = node_at(end.at)
        {
            nodes[node].closed = true;
        }
    }
    nodes[last].closed = false;
    nodes[first].closed = false;
    let blocked = if strictly_inside(rooms[1], from) || strictly_inside(rooms[0], to) {
        &[][..]
    } else {
        &rooms[..]
    };
    let steps = |a: Point, b: Point| (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
    let bend = steps(from, to);
    let mut open = vec![first];
    while let Some(at) =
        (0..open.len()).min_by(|a, b| nodes[open[*a]].f.total_cmp(&nodes[open[*b]].f))
    {
        let current = open.swap_remove(at);
        if nodes[current].closed {
            continue;
        }
        if current == last {
            let mut path = vec![place(current)];
            let mut node = current;
            while let Some(parent) = nodes[node].parent {
                path.push(place(parent));
                node = parent;
            }
            path.reverse();
            return Some(path);
        }
        nodes[current].closed = true;
        let (x, y) = (current % xs.len(), current / xs.len());
        let here = place(current);
        let coming = nodes[current].parent.map_or(start.heading, |parent| {
            Heading::of(sub(here, place(parent)))
        });
        for heading in [Up, Right, Down, Left] {
            let next = match heading {
                Up if y > 0 => current - xs.len(),
                Right if x + 1 < xs.len() => current + 1,
                Down if y + 1 < ys.len() => current + xs.len(),
                Left if x > 0 => current - 1,
                _ => continue,
            };
            let there = place(next);
            let half = scale(add(here, there), 0.5);
            if nodes[next].closed
                || blocked.iter().any(|room| strictly_inside(*room, half))
                || heading == coming.back()
                || next == first && heading == start.heading
                || next == last && heading == finish.heading
            {
                continue;
            }
            let turn = if heading == coming { 0. } else { bend.powi(3) };
            let g = nodes[current].g + steps(there, here) + turn;
            if !nodes[next].visited || g < nodes[next].g {
                if !nodes[next].visited {
                    open.push(next);
                }
                let bends = f64::from(bends_left(there, to, heading, finish.heading));
                let f = g + steps(to, there) + bends * bend.powi(2);
                nodes[next] = Node {
                    f,
                    g,
                    closed: false,
                    visited: true,
                    parent: Some(current),
                };
            }
        }
    }
    None
}

/// How many bends a way still needs at least to come in against a heading.
fn bends_left(from: Point, to: Point, heading: Heading, end: Heading) -> u8 {
    // Seen as if the end faced right.
    let turn = |[x, y]: Point| match end {
        Right => [x, y],
        Left => [-x, y],
        Up => [-y, x],
        Down => [y, x],
    };
    let (from, to) = (turn(from), turn(to));
    if heading == end {
        if from[0] >= to[0] {
            4
        } else if from[1] == to[1] {
            0
        } else {
            2
        }
    } else if heading == end.back() {
        if from[1] == to[1] { 4 } else { 2 }
    } else {
        let toward = match (heading, end) {
            (Up, Right | Left) | (Left, Up | Down) => from[1] > to[1],
            _ => from[1] < to[1],
        };
        if toward && from[0] < to[0] { 1 } else { 3 }
    }
}
