//! What on the board is at a point.

use crate::binding::{distance_to_edge, is_within};
use crate::board::Board;
use crate::color::is_transparent;
use crate::geometry::{add, distance_to_segment, inside, on_curve, rotate};
use crate::scene::{Element, Kind, Point};
use crate::shape::is_loop;

/// How far from an element still counts as on it, on screen.
pub const REACH: f64 = 8.;

/// A line's own course on the board, as short straight pieces.
pub fn course(board: &Board, element: &Element) -> Vec<Point> {
    let center = board.center(element);
    let place = |point: Point| rotate(add(point, [element.x, element.y]), center, element.angle);
    match &element.kind {
        Kind::Freedraw(stroke) => stroke.points.iter().map(|point| place(*point)).collect(),
        _ => board
            .shape(element)
            .curves()
            .flat_map(|curve| (0..=10).map(move |step| on_curve(curve, f64::from(step) / 10.)))
            .map(place)
            .collect(),
    }
}

fn near(course: &[Point], point: Point, reach: f64) -> bool {
    course
        .windows(2)
        .any(|step| distance_to_segment(point, step[0], step[1]) <= reach)
}

/// Whether an element can be taken hold of anywhere inside its outline.
fn is_filled(element: &Element) -> bool {
    match &element.kind {
        Kind::Linear(line) if line.arrow => false,
        Kind::Linear(_) | Kind::Freedraw(_) => {
            !is_transparent(&element.background_color) && element.points().is_some_and(is_loop)
        }
        Kind::Text(_) | Kind::Image(_) => true,
        Kind::Frame { .. } => false,
        _ => !is_transparent(&element.background_color) || element.label_id().is_some(),
    }
}

/// Whether a point is on an element itself.
pub fn is_on(board: &Board, element: &Element, point: Point, reach: f64) -> bool {
    match &element.kind {
        Kind::Linear(_) | Kind::Freedraw(_) => {
            let course = course(board, element);
            near(&course, point, reach) || is_filled(element) && inside(point, &course)
        }
        Kind::Other(_) => false,
        _ => {
            distance_to_edge(element, point) <= reach
                || is_filled(element) && is_within(element, point)
        }
    }
}

/// Whether a point is in the box around an element.
pub fn in_box(board: &Board, element: &Element, point: Point, reach: f64) -> bool {
    let extent = board.extent(element);
    extent
        .grow(reach)
        .contains(rotate(point, extent.center(), -element.angle))
}

/// The label written on an element if a point is on it.
fn on_label(board: &Board, element: &Element, point: Point) -> bool {
    board
        .label(element)
        .is_some_and(|label| in_box(board, label, point, 0.))
}

fn is_shown(board: &Board, element: &Element, point: Point) -> bool {
    match element
        .frame_id
        .as_deref()
        .and_then(|frame| board.get(frame))
    {
        Some(frame) => in_box(board, frame, point, 0.),
        None => true,
    }
}

/// Everything at a point, back to front. A selected element with a box around
/// it is there anywhere in its box.
pub fn all_at(
    board: &Board,
    point: Point,
    zoom: f64,
    boxed: &dyn Fn(&Element) -> bool,
    locked: bool,
) -> Vec<String> {
    let reach = REACH / zoom;
    board
        .live()
        .filter(|element| locked || !element.locked)
        .filter(|element| element.container_id().is_none())
        .filter(|element| {
            boxed(element)
                && in_box(
                    board,
                    element,
                    point,
                    if element.is_image() { 0. } else { reach },
                )
                || on_label(board, element, point)
                || is_on(board, element, point, reach)
        })
        .filter(|element| is_shown(board, element, point))
        .map(|element| element.id.clone())
        .collect()
}

/// The element at a point: the front one, unless it is only barely there and
/// another lies under it.
pub fn at(board: &Board, point: Point, zoom: f64, all: &[String]) -> Option<String> {
    let front = all.last()?;
    if all.len() == 1
        || board.get(front).is_some_and(|element| {
            on_label(board, element, point) || is_on(board, element, point, REACH / zoom / 2.)
        })
    {
        return Some(front.clone());
    }
    all.get(all.len() - 2).cloned()
}

/// The text at a point, in shapes too.
pub fn text_at(board: &Board, point: Point) -> Option<&Element> {
    board.live().rev().find(|element| {
        element.text().is_some() && !element.locked && in_box(board, element, point, 0.)
    })
}

/// The shape or arrow that text put at a point would be written in.
pub fn container_at(board: &Board, point: Point, zoom: f64) -> Option<&Element> {
    board
        .live()
        .rev()
        .find(|element| {
            element.is_arrow() && is_on(board, element, point, REACH / zoom)
                || board.extent(element).contains(point)
        })
        .filter(|element| element.takes_label() && !element.locked)
}

/// The front frame a point is in.
pub fn frame_at(board: &Board, point: Point) -> Option<&Element> {
    board.live().rev().find(|element| {
        matches!(element.kind, Kind::Frame { .. }) && board.extent(element).contains(point)
    })
}
