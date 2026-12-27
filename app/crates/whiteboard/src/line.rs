//! Changing a line's points while the rest of it stays where it is.

use std::f64::consts::PI;

use crate::board::Board;
use crate::geometry::{Bounds, add, rotate, sub};
use crate::scene::{Element, Kind, Point};

/// Sets a line's points, given in its own coordinates from before.
pub fn set_points(element: &mut Element, points: Vec<Point>) {
    let Some(first) = points.first().copied() else {
        return;
    };
    let points: Vec<_> = points.into_iter().map(|point| sub(point, first)).collect();
    let none = Board::default();
    let before = none.center(element);
    let size = Bounds::around(points.iter().copied());
    (element.width, element.height) = (size.width(), size.height());
    match &mut element.kind {
        Kind::Linear(line) => line.points = points,
        Kind::Freedraw(stroke) => stroke.points = points,
        _ => return,
    }
    // A turned line turns about its middle, which the points just moved.
    let turned = rotate(first, sub(before, none.center(element)), element.angle);
    (element.x, element.y) = (element.x + turned[0], element.y + turned[1]);
}

/// Moves some of a line's points, given in its own coordinates.
pub fn move_points(element: &mut Element, moved: &[(usize, Point)]) {
    let Some(points) = element.points() else {
        return;
    };
    let mut points = points.to_vec();
    for (at, to) in moved {
        if let Some(point) = points.get_mut(*at) {
            *point = *to;
        }
    }
    set_points(element, points);
}

pub fn delete_points(element: &mut Element, deleted: &[usize]) {
    let Some(points) = element.points() else {
        return;
    };
    let kept: Vec<_> = points
        .iter()
        .enumerate()
        .filter(|(at, _)| !deleted.contains(at))
        .map(|(_, point)| *point)
        .collect();
    set_points(element, kept);
}

/// Where the pointer counts as when a line is held to steps of 15 degrees
/// from a point.
pub fn locked_to_angle(from: Point, to: Point) -> Point {
    let [w, h] = sub(to, from);
    if w == 0. && h == 0. {
        return to;
    }
    let step = PI / 12.;
    let angle = ((h / w).atan() / step).round() * step;
    let (sin, cos) = angle.sin_cos();
    let along = w * cos + h * sin;
    add(from, [along * cos, along * sin])
}
