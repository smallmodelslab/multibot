//! The outline of a stroke drawn by hand, thinner where the pen moved faster:
//! a port of perfect-freehand 1 with Excalidraw's settings.

use std::f64::consts::PI;

use crate::scene::{Freedraw, Point};

const THINNING: f64 = 0.6;
const SMOOTHING: f64 = 0.5;
const STREAMLINE: f64 = 0.5;
/// The pressure of a point that came without one.
const UNKNOWN: f64 = -1.;
const RATE_OF_PRESSURE_CHANGE: f64 = 0.275;
/// A half turn and a little, so a cap's end is not lost to rounding.
const FIXED_PI: f64 = PI + 0.0001;

struct StrokePoint {
    point: Point,
    pressure: f64,
    vector: Point,
    distance: f64,
    running_length: f64,
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn mul(a: Point, by: f64) -> Point {
    [a[0] * by, a[1] * by]
}

/// Perpendicular.
fn per(a: Point) -> Point {
    [a[1], -a[0]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn distance_sq(a: Point, b: Point) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

fn unit(a: Point) -> Point {
    let length = a[0].hypot(a[1]);
    [a[0] / length, a[1] / length]
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    add(a, mul(sub(b, a), t))
}

fn turn(a: Point, center: Point, angle: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    let d = sub(a, center);
    [
        d[0] * cos - d[1] * sin + center[0],
        d[0] * sin + d[1] * cos + center[1],
    ]
}

fn stroke_points(points: Vec<(Point, f64)>, size: f64, last: bool) -> Vec<StrokePoint> {
    let t = 0.15 + (1. - STREAMLINE) * 0.85;
    let mut points = points;
    if points.len() == 2 {
        let (end, _) = points.pop().expect("two points");
        for step in 1..5 {
            points.push((lerp(points[0].0, end, f64::from(step) / 4.), UNKNOWN));
        }
    }
    if points.len() == 1 {
        points.push((add(points[0].0, [1., 1.]), points[0].1));
    }
    let mut out = vec![StrokePoint {
        point: points[0].0,
        pressure: if points[0].1 >= 0. { points[0].1 } else { 0.25 },
        vector: [1., 1.],
        distance: 0.,
        running_length: 0.,
    }];
    let mut started = false;
    let mut length = 0.;
    let end = points.len() - 1;
    for (at, (to, pressure)) in points.iter().enumerate().skip(1) {
        let previous = out[out.len() - 1].point;
        let point = if last && at == end {
            *to
        } else {
            lerp(previous, *to, t)
        };
        if point == previous {
            continue;
        }
        let distance = distance_sq(point, previous).sqrt();
        length += distance;
        // The first few points tell more of the hand landing than of the line.
        if at < end && !started {
            if length < size {
                continue;
            }
            started = true;
        }
        out.push(StrokePoint {
            point,
            pressure: if *pressure >= 0. { *pressure } else { 0.5 },
            vector: unit(sub(previous, point)),
            distance,
            running_length: length,
        });
    }
    out[0].vector = out.get(1).map_or([0., 0.], |next| next.vector);
    out
}

fn radius(size: f64, pressure: f64) -> f64 {
    size * ((0.5 - THINNING * (0.5 - pressure)) * PI / 2.).sin()
}

/// The points around a stroke, to be joined smoothly.
pub fn outline(stroke: &Freedraw, stroke_width: f64) -> Vec<Point> {
    let size = stroke_width * 4.25;
    let simulate = stroke.simulate_pressure;
    let pressures = if simulate { &[][..] } else { &stroke.pressures };
    let points: Vec<_> = stroke
        .points
        .iter()
        .enumerate()
        .map(|(at, point)| (*point, pressures.get(at).copied().unwrap_or(UNKNOWN)))
        .collect();
    if points.is_empty() {
        return Vec::new();
    }
    let points = stroke_points(points, size, stroke.last_committed.is_some());
    let count = points.len();
    let total = points[count - 1].running_length;
    let near_sq = (size * SMOOTHING).powi(2);
    let simulated = |previous: f64, distance: f64| {
        let speed = (distance / size).min(1.);
        let rate = (1. - speed).min(1.);
        (previous + (rate - previous) * (speed * RATE_OF_PRESSURE_CHANGE)).min(1.)
    };
    let mut previous_pressure =
        points
            .iter()
            .take(10)
            .fold(points[0].pressure, |previous, point| {
                let pressure = if simulate {
                    simulated(previous, point.distance)
                } else {
                    point.pressure
                };
                (previous + pressure) / 2.
            });
    let mut r = radius(size, points[count - 1].pressure);
    let mut first_radius = None;
    let mut previous_vector = points[0].vector;
    let (mut left, mut right) = (Vec::<Point>::new(), Vec::<Point>::new());
    let mut previous_left = points[0].point;
    let mut previous_right = previous_left;
    let mut was_sharp = false;
    for (
        at,
        StrokePoint {
            point,
            pressure,
            vector,
            distance,
            running_length,
        },
    ) in points.iter().enumerate()
    {
        if at < count - 1 && total - running_length < 3. {
            continue;
        }
        let pressure = if simulate {
            simulated(previous_pressure, *distance)
        } else {
            *pressure
        };
        r = radius(size, pressure);
        first_radius.get_or_insert(r);
        r = r.max(0.01);
        let next_vector = points.get(at + 1).unwrap_or(&points[at]).vector;
        let next_dot = if at < count - 1 {
            dot(*vector, next_vector)
        } else {
            1.
        };
        let sharp = dot(*vector, previous_vector) < 0. && !was_sharp;
        let next_sharp = next_dot < 0.;
        if sharp || next_sharp {
            let offset = mul(per(previous_vector), r);
            let step = 1. / 13.;
            let mut t = 0.;
            while t <= 1. {
                previous_left = turn(sub(*point, offset), *point, FIXED_PI * t);
                left.push(previous_left);
                previous_right = turn(add(*point, offset), *point, FIXED_PI * -t);
                right.push(previous_right);
                t += step;
            }
            if next_sharp {
                was_sharp = true;
            }
            continue;
        }
        was_sharp = false;
        if at == count - 1 {
            let offset = mul(per(*vector), r);
            left.push(sub(*point, offset));
            right.push(add(*point, offset));
            continue;
        }
        let offset = mul(per(lerp(next_vector, *vector, next_dot)), r);
        let to_left = sub(*point, offset);
        if at <= 1 || distance_sq(previous_left, to_left) > near_sq {
            left.push(to_left);
            previous_left = to_left;
        }
        let to_right = add(*point, offset);
        if at <= 1 || distance_sq(previous_right, to_right) > near_sq {
            right.push(to_right);
            previous_right = to_right;
        }
        previous_pressure = pressure;
        previous_vector = *vector;
    }
    let first = points[0].point;
    let last = if count > 1 {
        points[count - 1].point
    } else {
        add(first, [1., 1.])
    };
    if count == 1 {
        let toward = unit(per(sub(first, last)));
        let start = add(first, mul(toward, -first_radius.unwrap_or(r)));
        return (1..=13)
            .map(|step| turn(start, first, FIXED_PI * 2. * f64::from(step) / 13.))
            .collect();
    }
    let start_cap: Vec<_> = (1..=13)
        .map(|step| turn(right[0], first, FIXED_PI * f64::from(step) / 13.))
        .collect();
    let direction = per(mul(points[count - 1].vector, -1.));
    let end = add(last, mul(direction, r));
    let end_cap = (1..=29).map(|step| turn(end, last, FIXED_PI * 3. * f64::from(step) / 29.));
    let mut out = left;
    out.extend(end_cap);
    out.extend(right.into_iter().rev());
    out.extend(start_cap);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// The fixture is perfect-freehand's own output for the same strokes.
    #[test]
    fn strokes_are_the_ones_perfect_freehand_makes() {
        let fixture: Value =
            serde_json::from_str(include_str!("../fixtures/sketches.json")).unwrap();
        for (at, case) in fixture["strokes"].as_array().unwrap().iter().enumerate() {
            let points = |key: &str| -> Vec<Point> {
                let number = |value: &Value| value.as_f64().unwrap();
                let points = case[key].as_array().unwrap();
                points
                    .iter()
                    .map(|point| [number(&point[0]), number(&point[1])])
                    .collect()
            };
            let pressures = case["pressures"].as_array().unwrap();
            let stroke = Freedraw {
                points: points("points"),
                pressures: pressures.iter().filter_map(Value::as_f64).collect(),
                simulate_pressure: case["simulate"].as_bool().unwrap(),
                last_committed: Some([1., 1.]),
            };
            let (ours, theirs) = (outline(&stroke, 2.), points("outline"));
            assert_eq!(ours.len(), theirs.len(), "stroke {at}");
            for (ours, theirs) in ours.iter().zip(&theirs) {
                assert!(
                    crate::geometry::distance(*ours, *theirs) < 1e-3,
                    "{at} {ours:?} {theirs:?}"
                );
            }
        }
    }
}
