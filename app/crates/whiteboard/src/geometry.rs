//! Points, segments and curves on the board.

use crate::scene::Point;

/// Left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Bounds {
    pub const NONE: Self = Self {
        left: f64::INFINITY,
        top: f64::INFINITY,
        right: f64::NEG_INFINITY,
        bottom: f64::NEG_INFINITY,
    };

    pub fn new(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Around two corners in any order.
    pub fn between(a: Point, b: Point) -> Self {
        Self::around([a, b])
    }

    pub fn around(points: impl IntoIterator<Item = Point>) -> Self {
        points.into_iter().fold(Self::NONE, Self::with)
    }

    pub fn with(self, [x, y]: Point) -> Self {
        Self {
            left: self.left.min(x),
            top: self.top.min(y),
            right: self.right.max(x),
            bottom: self.bottom.max(y),
        }
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn is_none(self) -> bool {
        self.left > self.right || self.top > self.bottom
    }

    pub fn width(self) -> f64 {
        self.right - self.left
    }

    pub fn height(self) -> f64 {
        self.bottom - self.top
    }

    pub fn center(self) -> Point {
        [(self.left + self.right) / 2., (self.top + self.bottom) / 2.]
    }

    pub fn corners(self) -> [Point; 4] {
        [
            [self.left, self.top],
            [self.right, self.top],
            [self.right, self.bottom],
            [self.left, self.bottom],
        ]
    }

    pub fn grow(self, by: f64) -> Self {
        Self::new(
            self.left - by,
            self.top - by,
            self.right + by,
            self.bottom + by,
        )
    }

    pub fn moved(self, [x, y]: Point) -> Self {
        Self::new(self.left + x, self.top + y, self.right + x, self.bottom + y)
    }

    pub fn contains(self, [x, y]: Point) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub fn holds(self, other: Self) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    pub fn meets(self, other: Self) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}

pub fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

pub fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn scale(a: Point, by: f64) -> Point {
    [a[0] * by, a[1] * by]
}

pub fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub fn middle(a: Point, b: Point) -> Point {
    [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
}

pub fn same(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

pub fn unit(a: Point) -> Point {
    let length = a[0].hypot(a[1]);
    if length == 0. {
        [0., 0.]
    } else {
        scale(a, 1. / length)
    }
}

pub fn rotate(point: Point, center: Point, angle: f64) -> Point {
    if angle == 0. {
        return point;
    }
    let (sin, cos) = angle.sin_cos();
    let [x, y] = sub(point, center);
    [x * cos - y * sin + center[0], x * sin + y * cos + center[1]]
}

pub fn distance_to_segment(point: Point, a: Point, b: Point) -> f64 {
    let along = sub(b, a);
    let length_sq = along[0] * along[0] + along[1] * along[1];
    if length_sq == 0. {
        return distance(point, a);
    }
    let from = sub(point, a);
    let t = ((from[0] * along[0] + from[1] * along[1]) / length_sq).clamp(0., 1.);
    distance(point, add(a, scale(along, t)))
}

/// Where two segments cross.
pub fn segments_cross(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    let (r, s) = (sub(a[1], a[0]), sub(b[1], b[0]));
    let across = cross(r, s);
    if across == 0. {
        return None;
    }
    let between = sub(b[0], a[0]);
    let (t, u) = (cross(between, s) / across, cross(between, r) / across);
    ((0. ..=1.).contains(&t) && (0. ..=1.).contains(&u)).then(|| add(a[0], scale(r, t)))
}

/// Whether a point lies inside a polygon, by the even-odd rule.
pub fn inside(point: Point, polygon: &[Point]) -> bool {
    let mut inside = false;
    for (at, a) in polygon.iter().enumerate() {
        let b = polygon[(at + 1) % polygon.len()];
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

pub fn on_curve(curve: [Point; 4], t: f64) -> Point {
    let s = 1. - t;
    let [a, b, c, d] = [s * s * s, 3. * s * s * t, 3. * s * t * t, t * t * t];
    let at = |axis: usize| {
        a * curve[0][axis] + b * curve[1][axis] + c * curve[2][axis] + d * curve[3][axis]
    };
    [at(0), at(1)]
}

/// The box a curve fills exactly.
pub fn curve_bounds(curve: [Point; 4]) -> Bounds {
    let mut bounds = Bounds::between(curve[0], curve[3]);
    for axis in 0..2 {
        let [p0, p1, p2, p3] = curve.map(|point| point[axis]);
        let (i, j, k) = (p1 - p0, p2 - p1, p3 - p2);
        let (a, b, c) = (3. * i - 6. * j + 3. * k, 6. * j - 6. * i, 3. * i);
        let root = b * b - 4. * a * c;
        if root < 0. {
            continue;
        }
        let turns = if a == 0. {
            [-c / b, -c / b]
        } else {
            [(-b + root.sqrt()) / (2. * a), (-b - root.sqrt()) / (2. * a)]
        };
        for t in turns.into_iter().filter(|t| (0. ..=1.).contains(t)) {
            bounds = bounds.with(on_curve(curve, t));
        }
    }
    bounds
}
