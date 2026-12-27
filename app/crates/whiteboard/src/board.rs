//! A board's elements and where each lies.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use rand::RngExt as _;

use crate::geometry::{Bounds, add, curve_bounds, distance, middle, on_curve, rotate, sub};
use crate::index;
use crate::scene::{Element, Kind, Point, in_order, now};
use crate::shape::{Shape, shape};

struct Item {
    element: Element,
    shape: OnceLock<Arc<Shape>>,
    extent: OnceLock<Bounds>,
}

impl Item {
    fn new(element: Element) -> Self {
        Self {
            element,
            shape: OnceLock::new(),
            extent: OnceLock::new(),
        }
    }
}

/// Elements back to front, removed ones included.
#[derive(Default)]
pub struct Board {
    items: Vec<Item>,
    at: HashMap<String, usize>,
    /// Elements changed here since last asked, as they were before; none for
    /// new ones.
    before: HashMap<String, Option<Element>>,
}

pub fn nonce() -> i64 {
    i64::from(rand::rng().random_range(0..i32::MAX))
}

/// An id as Excalidraw makes them.
pub fn new_id() -> String {
    const LETTERS: &[u8; 64] = b"useandom-26T198340PX75pxJACKVERYMINDBUSHWOLF_GQZbfghjklqvwyzrict";
    let mut random = rand::rng();
    (0..21)
        .map(|_| char::from(LETTERS[random.random_range(0..64)]))
        .collect()
}

impl Board {
    pub fn new(mut elements: Vec<Element>) -> Self {
        in_order(&mut elements);
        let mut board = Self::default();
        for element in elements {
            board.push(element);
        }
        board
    }

    /// What changed here since last asked, as it was before.
    pub fn take_before(&mut self) -> HashMap<String, Option<Element>> {
        std::mem::take(&mut self.before)
    }

    fn push(&mut self, element: Element) {
        if let Some(at) = self.at.get(&element.id) {
            self.items[*at] = Item::new(element);
        } else {
            self.at.insert(element.id.clone(), self.items.len());
            self.items.push(Item::new(element));
        }
    }

    /// Every element, removed ones included.
    pub fn all(&self) -> impl DoubleEndedIterator<Item = &Element> {
        self.items.iter().map(|item| &item.element)
    }

    pub fn live(&self) -> impl DoubleEndedIterator<Item = &Element> {
        self.all().filter(|element| !element.is_deleted)
    }

    pub fn any(&self, id: &str) -> Option<&Element> {
        Some(&self.items[*self.at.get(id)?].element)
    }

    pub fn get(&self, id: &str) -> Option<&Element> {
        self.any(id).filter(|element| !element.is_deleted)
    }

    /// Changes an element, making it a new version if anything did change.
    pub fn change(&mut self, id: &str, change: impl FnOnce(&mut Element)) -> bool {
        let Some(at) = self.at.get(id) else {
            return false;
        };
        let item = &mut self.items[*at];
        let mut changed = item.element.clone();
        change(&mut changed);
        let old = &item.element;
        (changed.version, changed.version_nonce, changed.updated) =
            (old.version, old.version_nonce, old.updated);
        if changed == *old {
            return false;
        }
        changed.version += 1;
        changed.version_nonce = nonce();
        changed.updated = now();
        let old = std::mem::replace(item, Item::new(changed)).element;
        self.before.entry(id.to_owned()).or_insert(Some(old));
        true
    }

    /// Makes an element here newer than the version of it others have.
    pub fn outrun(&mut self, id: &str, version: i64) {
        if let Some(at) = self.at.get(id) {
            let own = &mut self.items[*at].element.version;
            *own = (*own).max(version + 1);
        }
    }

    /// Puts a new element in front, or right in front of another.
    pub fn insert(&mut self, element: Element, above: Option<&str>) {
        let id = element.id.clone();
        self.before.entry(id.clone()).or_insert(None);
        self.push(element);
        let mut ids: Vec<String> = self.all().map(|element| element.id.clone()).collect();
        if let Some(above) = above.and_then(|above| ids.iter().position(|id| id == above)) {
            ids.pop();
            ids.insert(above + 1, id.clone());
        }
        self.reorder(&ids, &HashSet::from([id]));
    }

    /// Takes others' elements, each as it is, and orders the board anew.
    pub fn take(&mut self, elements: Vec<Element>) {
        for element in elements {
            if let Some(before) = self.before.get_mut(&element.id) {
                *before = Some(element.clone());
            }
            self.push(element);
        }
        let mut all: Vec<_> = std::mem::take(&mut self.items);
        // Two at one place are ordered by id, so every board agrees.
        all.sort_by(|a, b| {
            let key = |item: &Item| {
                (
                    item.element.index.is_none(),
                    item.element.index.clone(),
                    item.element.id.clone(),
                )
            };
            key(a).cmp(&key(b))
        });
        self.items = all;
        self.reindex();
        self.repair_order();
    }

    fn reindex(&mut self) {
        self.at = self
            .items
            .iter()
            .enumerate()
            .map(|(at, item)| (item.element.id.clone(), at))
            .collect();
    }

    /// Gives elements without a place, or out of place, one where they are.
    pub fn repair_order(&mut self) {
        let indices: Vec<_> = self
            .items
            .iter()
            .map(|item| item.element.index.as_deref())
            .collect();
        for (at, index) in index::repairs(&indices) {
            let id = self.items[at].element.id.clone();
            self.change(&id, |element| element.index = Some(index));
        }
    }

    /// Orders the board's elements as asked, giving those that moved their
    /// new places.
    pub fn reorder(&mut self, ids: &[String], moved: &HashSet<String>) {
        let mut items: HashMap<String, Item> = std::mem::take(&mut self.items)
            .into_iter()
            .map(|item| (item.element.id.clone(), item))
            .collect();
        self.items = ids.iter().filter_map(|id| items.remove(id)).collect();
        self.items.extend(items.into_values());
        self.reindex();
        let mut at = 0;
        while at < self.items.len() {
            if !moved.contains(&self.items[at].element.id) {
                at += 1;
                continue;
            }
            let from = at;
            while at < self.items.len() && moved.contains(&self.items[at].element.id) {
                at += 1;
            }
            let bound = |at: Option<usize>| {
                at.and_then(|at| self.items.get(at))
                    .and_then(|item| item.element.index.as_deref())
            };
            let places =
                index::many_between(bound(from.checked_sub(1)), bound(Some(at)), at - from);
            for (offset, place) in places.into_iter().enumerate() {
                let id = self.items[from + offset].element.id.clone();
                self.change(&id, |element| element.index = Some(place));
            }
        }
        self.repair_order();
    }

    /// The text written in or on an element.
    pub fn label(&self, element: &Element) -> Option<&Element> {
        self.get(element.label_id()?)
    }

    /// What a text is written in or on.
    pub fn container(&self, element: &Element) -> Option<&Element> {
        self.get(element.container_id()?)
    }

    pub fn shape(&self, element: &Element) -> Arc<Shape> {
        match self.at.get(&element.id).map(|at| &self.items[*at]) {
            Some(item) if std::ptr::eq(&item.element, element) => {
                item.shape.get_or_init(|| shape(element)).clone()
            }
            _ => shape(element),
        }
    }

    /// The box an element fills before it is turned.
    pub fn extent(&self, element: &Element) -> Bounds {
        if element.container_id().is_some()
            && let Some(container) = self.container(element)
            && container.linear().is_some()
        {
            let [x, y] = self.label_place(container, element);
            return Bounds::new(x, y, x + element.width, y + element.height);
        }
        let find = || {
            let at = [element.x, element.y];
            match &element.kind {
                Kind::Linear(line) => {
                    let curve = self.shape(element).curve_bounds();
                    let bounds = if curve.is_none() {
                        Bounds::around(line.points.iter().copied())
                    } else {
                        curve
                    };
                    bounds.moved(at)
                }
                Kind::Freedraw(stroke) if !stroke.points.is_empty() => {
                    Bounds::around(stroke.points.iter().copied()).moved(at)
                }
                _ => Bounds::between(at, [at[0] + element.width, at[1] + element.height]),
            }
        };
        match self.at.get(&element.id).map(|at| &self.items[*at]) {
            Some(item) if std::ptr::eq(&item.element, element) => *item.extent.get_or_init(find),
            _ => find(),
        }
    }

    /// The point an element is turned about.
    pub fn center(&self, element: &Element) -> Point {
        self.extent(element).center()
    }

    /// The box an element fills as it is turned, its label on a line too.
    pub fn bounds(&self, element: &Element) -> Bounds {
        let extent = self.extent(element);
        let center = extent.center();
        let turn = |point: Point| rotate(point, center, element.angle);
        match &element.kind {
            Kind::Linear(_) => {
                let at = [element.x, element.y];
                let shape = self.shape(element);
                let mut bounds = if element.angle == 0. {
                    extent
                } else {
                    shape.curves().fold(Bounds::NONE, |bounds, curve| {
                        bounds.union(curve_bounds(curve.map(|point| turn(add(point, at)))))
                    })
                };
                if bounds.is_none() {
                    bounds = Bounds::around(extent.corners().map(turn));
                }
                if let Some(label) = self.label(element) {
                    bounds = bounds.union(self.extent(label));
                }
                bounds
            }
            Kind::Freedraw(stroke) if element.angle != 0. && !stroke.points.is_empty() => {
                Bounds::around(
                    stroke
                        .points
                        .iter()
                        .map(|point| turn(add(*point, [element.x, element.y]))),
                )
            }
            Kind::Diamond => {
                let [cx, cy] = center;
                Bounds::around(
                    [
                        [cx, extent.top],
                        [cx, extent.bottom],
                        [extent.left, cy],
                        [extent.right, cy],
                    ]
                    .map(turn),
                )
            }
            Kind::Ellipse => {
                let (w, h) = (extent.width() / 2., extent.height() / 2.);
                let (sin, cos) = element.angle.sin_cos();
                let (w, h) = ((w * cos).hypot(h * sin), (h * cos).hypot(w * sin));
                Bounds::new(center[0] - w, center[1] - h, center[0] + w, center[1] + h)
            }
            _ => Bounds::around(extent.corners().map(turn)),
        }
    }

    pub fn bounds_of<'a>(&self, elements: impl IntoIterator<Item = &'a Element>) -> Bounds {
        elements.into_iter().fold(Bounds::NONE, |bounds, element| {
            bounds.union(self.bounds(element))
        })
    }

    /// A line's or stroke's points where they are on the board.
    pub fn points(&self, element: &Element) -> Vec<Point> {
        let center = self.center(element);
        element
            .points()
            .unwrap_or_default()
            .iter()
            .map(|point| rotate(add(*point, [element.x, element.y]), center, element.angle))
            .collect()
    }

    /// A point on the board in a line's own coordinates.
    pub fn on_line(&self, element: &Element, point: Point) -> Point {
        sub(
            rotate(point, self.center(element), -element.angle),
            [element.x, element.y],
        )
    }

    /// The middle of a line's stretch before one of its points, along its
    /// curve.
    pub fn stretch_middle(&self, element: &Element, end: usize) -> Point {
        let points = element.points().unwrap_or_default();
        let center = self.center(element);
        let place =
            |point: Point| rotate(add(point, [element.x, element.y]), center, element.angle);
        if points.len() > 2
            && element.roundness.is_some()
            && !element.is_elbow()
            && let Some(curve) = self.shape(element).curve_to(points[end])
        {
            return place(half_way(curve));
        }
        place(middle(points[end - 1], points[end]))
    }

    /// Where a line's label has its top left.
    pub fn label_place(&self, line: &Element, label: &Element) -> Point {
        let points = line.points().unwrap_or_default();
        let at = if points.len() < 2 {
            [line.x, line.y]
        } else if points.len() % 2 == 1 {
            let middle = add(points[points.len() / 2], [line.x, line.y]);
            rotate(middle, self.center(line), line.angle)
        } else {
            self.stretch_middle(line, points.len() / 2)
        };
        [at[0] - label.width / 2., at[1] - label.height / 2.]
    }
}

/// A frame's name over its top left, no larger however far the board is zoomed
/// into.
pub fn frame_name(frame: &Element, zoom: f64) -> Option<Element> {
    let Kind::Frame { name } = &frame.kind else {
        return None;
    };
    let words = name.clone().unwrap_or_else(|| "Frame".into());
    let (font, size, line_height) = (crate::text::HELVETICA, 14. / zoom, 1.25);
    let (width, height) = crate::text::measure(&words, font, size, line_height);
    let mut element = frame.clone();
    element.id = format!("{} name", frame.id);
    (element.y, element.width, element.height) = (frame.y - 3. / zoom - height, width, height);
    element.stroke_color = "#999999".into();
    element.kind = Kind::Text(crate::scene::Text {
        text: words.clone(),
        original_text: words,
        font_size: size,
        font_family: font,
        text_align: crate::scene::TextAlign::Left,
        vertical_align: crate::scene::VerticalAlign::Top,
        container_id: None,
        auto_resize: true,
        line_height,
    });
    Some(element)
}

/// The points along a curve its length is measured by.
fn steps(curve: [Point; 4]) -> Vec<Point> {
    (0..=20)
        .map(|step| on_curve(curve, f64::from(step) / 20.))
        .collect()
}

pub fn curve_length(curve: [Point; 4]) -> f64 {
    steps(curve)
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .sum()
}

fn half_way(curve: [Point; 4]) -> Point {
    let half = curve_length(curve) / 2.;
    let mut along = 0.;
    for (at, pair) in steps(curve).windows(2).enumerate() {
        let step = distance(pair[0], pair[1]);
        if along + step >= half && step > 0. {
            return on_curve(curve, (at as f64 + (half - along) / step) / 20.);
        }
        along += step;
    }
    curve[3]
}
