//! Drawing on a board: the tools, what is selected, and what the pointer is
//! in the middle of.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::arrange::{self, group_of, is_in, whole_groups, with_parts};
use crate::binding::{self, End, bindable_at};
use crate::board::{Board, new_id, nonce};
use crate::color::is_transparent;
use crate::elbow;
use crate::geometry::{Bounds, add, distance, rotate, scale, sub};
use crate::history::{History, Selection};
use crate::hit;
use crate::label;
use crate::line;
use crate::resize::{Frame, Handle, Hold, reroute, resize, turn};
use crate::restore::{is_nothing, restore};
use crate::scene::{
    Bound, Element, Freedraw, Image, Kind, Linear, Point, Stamp, StrokeStyle, Text, TextAlign,
    VerticalAlign, now,
};
use crate::style::{self, ArrowType, Change, Style, roundness};
use crate::text;
use crate::writing::{Go, Rows, Writing};

pub const LEAST_ZOOM: f64 = 0.1;
pub const MOST_ZOOM: f64 = 30.;

/// The source the user opened. A later save must not overwrite a concurrent edit.
#[derive(Clone, Default)]
pub struct Document {
    pub id: Option<String>,
    pub source: String,
}
/// A pointer moved less than this has not dragged a line, on screen.
const DRAG: f64 = 10.;
/// A click this near a line's last point ends it.
const CONFIRM: f64 = 8.;
/// How near a point of a line is taken hold of, on screen.
const POINT_REACH: f64 = 11.;
/// A stretch shorter than this has no handle in its middle, on screen.
const SHORT: f64 = 40.;
/// Text put this near a shape's middle is written in the shape.
const CENTER_REACH: f64 = 30.;
/// A pointer dragged this far with the text tool sets how wide text wraps, on
/// screen.
const WRAP_DRAG: f64 = 36.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Hand,
    Select,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Draw,
    Text,
    Image,
    Erase,
}

/// The keys held with the pointer; `ctrl` is Command on a Mac.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Plain,
    Hand,
    Move,
    Cross,
    Grab,
    Grabbing,
    Text,
    /// Across, down, and the two ways between.
    Across,
    Down,
    Falling,
    Rising,
}

/// What of the board is shown: a place is on screen at (place + scroll) *
/// zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scroll: Point,
    pub zoom: f64,
    pub size: Point,
}

impl View {
    pub fn to_board(self, at: Point) -> Point {
        sub(scale(at, 1. / self.zoom), self.scroll)
    }

    pub fn to_screen(self, at: Point) -> Point {
        scale(add(at, self.scroll), self.zoom)
    }

    /// The part of the board shown.
    pub fn bounds(self) -> Bounds {
        Bounds::between(self.to_board([0., 0.]), self.to_board(self.size))
    }

    /// Zooms with a place on screen staying where it is.
    pub fn zoom_at(&mut self, zoom: f64, at: Point) {
        let zoom = zoom.clamp(LEAST_ZOOM, MOST_ZOOM);
        let place = self.to_board(at);
        self.zoom = zoom;
        self.scroll = sub(scale(at, 1. / zoom), place);
    }

    pub fn center_on(&mut self, at: Point) {
        self.scroll = sub(scale(self.size, 0.5 / self.zoom), at);
    }

    /// Shows all of some bounds, no larger than they are.
    pub fn show(&mut self, bounds: Bounds) {
        if bounds.is_none() {
            return;
        }
        let fits = (self.size[0] / bounds.width()).min(self.size[1] / bounds.height());
        let steps = ((fits * 10.).floor() / 10.).clamp(LEAST_ZOOM, 1.);
        self.zoom = steps;
        self.center_on(bounds.center());
    }
}

struct Moving {
    from: Point,
    hit: Option<String>,
    /// Whether the press itself selected what it hit.
    added: bool,
    /// Whether the press was in the box around several elements.
    in_box: bool,
    moved: Option<Moved>,
}

struct Moved {
    ids: Vec<String>,
    /// They, as they were.
    start: Board,
    copied: bool,
}

enum Gesture {
    None,
    Pan {
        at: Point,
    },
    Move(Moving),
    /// Selecting by a box; some may have been selected before.
    Box {
        from: Point,
        before: Selection,
        hit: Option<String>,
        moved: bool,
    },
    /// Selecting a line's points by a box.
    PointBox {
        from: Point,
        before: Vec<usize>,
        moved: bool,
        on_line: bool,
    },
    Resize {
        handle: (i8, i8),
        offset: Point,
        start: Board,
    },
    Turn {
        start: Board,
    },
    Make {
        id: String,
        from: Point,
        moved: bool,
    },
    Draw {
        id: String,
    },
    Line {
        id: String,
        from: Point,
        moved: bool,
    },
    Points {
        id: String,
        last: usize,
        offset: Point,
        moved: bool,
        was_selected: bool,
    },
    Stretch {
        id: String,
        index: usize,
        from: Point,
        moved: bool,
    },
    Erase {
        last: Point,
    },
    Write {
        id: String,
        from: Point,
    },
    /// Selecting text with the pointer; whole words after a double click.
    Mark {
        words: Option<Range<usize>>,
    },
}

/// A line being laid point by point.
struct Laying {
    id: String,
    /// How many of its points stay; one more follows the pointer.
    placed: usize,
}

/// What of a selected line can be taken hold of.
pub struct LineHandles {
    pub points: Vec<(Point, bool)>,
    /// The middles of stretches, by the point after each.
    pub middles: Vec<(usize, Point)>,
    /// Whether its points are being edited, which shows them larger.
    pub editing: bool,
}

pub struct Editor {
    pub board: Board,
    pub view: View,
    pub tool: Tool,
    /// Whether the tool stays after it was used.
    pub locked: bool,
    pub style: Style,
    pub selected: Selection,
    /// The group whose elements are selected one by one.
    pub group: Option<String>,
    /// The line whose points are being edited.
    pub line: Option<String>,
    /// Its selected points.
    pub line_points: Vec<usize>,
    pub writing: Option<Writing>,
    /// What the eraser went over, to be removed when it is lifted.
    pub erasing: HashSet<String>,
    /// The shapes an arrow's end would hold on to.
    pub suggested: Vec<String>,
    /// The box being dragged to select what is in it.
    pub selecting: Option<Bounds>,
    pub pointer: Pointer,
    gesture: Gesture,
    laying: Option<Laying>,
    history: History,
    /// What was selected when the last step was kept.
    was_selected: Selection,
    /// The newest of each element heard from others or told to them.
    known: HashMap<String, Stamp>,
    /// What others made meanwhile of elements in the middle of being changed.
    waiting: HashMap<String, Element>,
    copied_style: Vec<Change>,
    /// An image to be put where the pointer next presses, and its size.
    pub image: Option<(String, (f64, f64))>,
}

fn is_loop(points: &[Point], zoom: f64) -> bool {
    points.len() >= 3 && distance(points[0], points[points.len() - 1]) <= CONFIRM / zoom
}

impl Editor {
    pub fn new(elements: Vec<Element>) -> Self {
        let known = elements
            .iter()
            .map(|one| (one.id.clone(), one.stamp()))
            .collect();
        let mut board = Board::new(restore(elements, &Board::default()));
        board.repair_order();
        board.take_before();
        let mut editor = Self {
            board,
            view: View {
                scroll: [0., 0.],
                zoom: 1.,
                size: [0., 0.],
            },
            tool: Tool::Select,
            locked: false,
            style: Style::default(),
            selected: Selection::new(),
            group: None,
            line: None,
            line_points: Vec::new(),
            writing: None,
            erasing: HashSet::new(),
            suggested: Vec::new(),
            selecting: None,
            pointer: Pointer::Plain,
            gesture: Gesture::None,
            laying: None,
            history: History::default(),
            was_selected: Selection::new(),
            known,
            waiting: HashMap::new(),
            copied_style: Vec::new(),
            image: None,
        };
        let ids: Vec<String> = editor.board.live().map(|one| one.id.clone()).collect();
        editor.measure(&ids);
        editor.board.take_before();
        editor
    }

    /// Shows the whole board, for when it opens.
    pub fn show_all(&mut self) {
        let bounds = self.board.bounds_of(self.board.live());
        if !bounds.is_none() {
            // Keep the page clear of the floating tools, even when zoomed out.
            let [width, height] = self.view.size;
            self.view.size = [(width - 48.).max(1.), (height - 128.).max(1.)];
            self.view.show(bounds);
            self.view.size = [width, height];
            self.view.center_on(bounds.center());
        }
    }

    // What others do.

    /// Whether an element is in the middle of being changed here, which others'
    /// changes wait for.
    fn is_busy(&self, id: &str) -> bool {
        let own = |own: &str| own == id;
        self.writing
            .as_ref()
            .is_some_and(|writing| own(&writing.id))
            || self.laying.as_ref().is_some_and(|laying| own(&laying.id))
            || match &self.gesture {
                Gesture::Resize { start, .. } | Gesture::Turn { start } => start.get(id).is_some(),
                Gesture::Make { id, .. }
                | Gesture::Draw { id }
                | Gesture::Line { id, .. }
                | Gesture::Points { id, .. }
                | Gesture::Stretch { id, .. }
                | Gesture::Write { id, .. } => own(id),
                Gesture::Move(moving) => moving
                    .moved
                    .as_ref()
                    .is_some_and(|moved| moved.start.get(id).is_some()),
                _ => false,
            }
    }

    /// Takes elements others changed, but for those newer here.
    pub fn receive(&mut self, elements: Vec<Element>) {
        self.catch_up();
        let mut newer = Vec::new();
        for element in restore(elements, &self.board) {
            let own = self.board.any(&element.id);
            if !own.is_none_or(|own| element.newer_than(own)) {
                self.heard(&element);
            } else if self.is_busy(&element.id) {
                let waiting = self.waiting.get(&element.id);
                if waiting.is_none_or(|waiting| element.newer_than(waiting)) {
                    self.waiting.insert(element.id.clone(), element);
                }
            } else {
                newer.push(element);
            }
        }
        self.take(newer);
    }

    fn heard(&mut self, element: &Element) {
        let stamp = element.stamp();
        let known = self.known.entry(element.id.clone()).or_insert(stamp);
        *known = stamp.max(*known);
    }

    /// Settles what others made of what was being changed here: a change made
    /// here is the later one, and without one theirs is shown.
    fn catch_up(&mut self) {
        let mut newer = Vec::new();
        for (id, element) in std::mem::take(&mut self.waiting) {
            let own = self.board.any(&id).map(Element::stamp);
            if own > self.known.get(&id).copied() {
                self.board.outrun(&id, element.version);
                self.heard(&element);
            } else if self.is_busy(&id) {
                self.waiting.insert(id, element);
            } else {
                newer.push(element);
            }
        }
        if !newer.is_empty() {
            self.take(newer);
        }
    }

    fn take(&mut self, elements: Vec<Element>) {
        for element in &elements {
            self.heard(element);
        }
        let ids: Vec<String> = elements.iter().map(|element| element.id.clone()).collect();
        self.board.take(elements);
        self.measure(&ids);
        // Others' changes are not this person's to undo.
        if matches!(self.gesture, Gesture::None) && self.laying.is_none() && self.writing.is_none()
        {
            self.board.take_before();
        }
        self.drop_gone();
    }

    /// Text a bot wrote comes with its size guessed, which is put right here
    /// and for the others.
    fn measure(&mut self, ids: &[String]) {
        for id in ids {
            if self.is_busy(id) {
                continue;
            }
            let Some(element) = self.board.get(id) else {
                continue;
            };
            let Some(written) = element.text() else {
                continue;
            };
            let (width, height) = text::measure(
                &written.text,
                written.font_family,
                written.font_size,
                written.line_height,
            );
            // Another computer's measures differ a little, which is no reason
            // to change the text back and forth.
            let off = |own: f64, measured: f64| (own - measured).abs() > 1. + measured * 0.01;
            let wide = written.auto_resize || written.container_id.is_some();
            if off(element.height, height) || wide && off(element.width, width) {
                label::refresh(&mut self.board, id);
            }
        }
    }

    /// Forgets what is no longer there to be selected or edited.
    fn drop_gone(&mut self) {
        let board = &self.board;
        self.selected.retain(|id| board.get(id).is_some());
        self.line = self.line.take().filter(|id| board.get(id).is_some());
        self.suggested.retain(|id| board.get(id).is_some());
        self.group = self
            .group
            .take()
            .filter(|group| board.live().any(|one| is_in(one, group)));
    }

    /// The elements changed here since last asked, each as it is now.
    pub fn changes(&mut self) -> Vec<Element> {
        self.catch_up();
        let mut changes = Vec::new();
        for element in self.board.all() {
            // Its last point follows the pointer until the line is finished.
            if self
                .laying
                .as_ref()
                .is_some_and(|line| line.id == element.id)
            {
                continue;
            }
            let known = self.known.get(&element.id).copied();
            // What is still nothing is kept back until it is something.
            let nothing = !element.is_deleted
                && (is_nothing(element)
                    || element
                        .text()
                        .is_some_and(|text| text.original_text.is_empty()));
            if known.is_some_and(|known| known >= element.stamp())
                || known.is_none() && element.is_deleted
                || nothing
            {
                continue;
            }
            changes.push(element.clone());
        }
        for element in &changes {
            self.known.insert(element.id.clone(), element.stamp());
        }
        changes
    }

    // Undoing.

    /// Keeps what was just done as one step to undo.
    fn commit(&mut self) {
        let before = self.board.take_before();
        let was = std::mem::replace(&mut self.was_selected, self.selected.clone());
        self.history
            .keep(before, &self.board, [was, self.selected.clone()]);
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self, back: bool) {
        self.finish();
        if let Some(selected) = self.history.go(&mut self.board, back) {
            self.selected = selected;
            (self.line, self.group) = (None, None);
            self.line_points.clear();
            self.drop_gone();
            self.was_selected = self.selected.clone();
        }
    }

    // Selecting.

    pub fn selection(&self) -> Vec<&Element> {
        self.board
            .live()
            .filter(|element| self.selected.contains(&element.id))
            .collect()
    }

    /// The one selected line, whose points can be moved.
    pub fn selected_line(&self) -> Option<&Element> {
        if self.selected.len() != 1 {
            return None;
        }
        let line = self.board.get(self.selected.first()?)?;
        (line.linear().is_some() && !line.locked).then_some(line)
    }

    /// The box around the selection, unless a line's points are being edited.
    pub fn frame(&self) -> Option<Frame> {
        if self.line.is_some() || self.writing.is_some() {
            return None;
        }
        Frame::around(&self.board, &self.selection())
    }

    pub fn select(&mut self, ids: impl IntoIterator<Item = String>) {
        self.selected = ids.into_iter().collect();
        self.expand();
        if self
            .line
            .as_ref()
            .is_some_and(|line| !self.selected.contains(line))
        {
            self.stop_line();
        }
    }

    fn expand(&mut self) {
        self.selected = whole_groups(&self.board, &self.selected, self.group.as_deref());
    }

    pub fn select_none(&mut self) {
        self.selected.clear();
        self.group = None;
        self.stop_line();
    }

    fn stop_line(&mut self) {
        self.line = None;
        self.line_points.clear();
    }

    pub fn select_all(&mut self) {
        self.finish();
        if let Some(line) = self.line.as_deref().and_then(|id| self.board.get(id)) {
            self.line_points = (0..line.points().map_or(0, <[Point]>::len)).collect();
            return;
        }
        self.group = None;
        self.tool = Tool::Select;
        let ids: Vec<String> = self
            .board
            .live()
            .filter(|element| !element.locked && element.container_id().is_none())
            .map(|element| element.id.clone())
            .collect();
        self.select(ids);
    }

    fn all_at(&self, at: Point, locked: bool) -> Vec<String> {
        let alone = self.selected.len() == 1;
        let boxed = |element: &Element| {
            self.selected.contains(&element.id)
                && self.line.is_none()
                && (!alone && !element.linear().is_some_and(|line| line.points.len() == 2)
                    || Frame::around(&self.board, &[element]).is_some())
        };
        hit::all_at(&self.board, at, self.view.zoom, &boxed, locked)
    }

    fn at(&self, at: Point) -> Option<String> {
        hit::at(&self.board, at, self.view.zoom, &self.all_at(at, false))
    }

    /// Whether a point is in the box around several selected elements.
    fn in_box(&self, at: Point) -> bool {
        self.selected.len() > 1
            && self
                .board
                .bounds_of(self.selection())
                .grow(hit::REACH / self.view.zoom)
                .contains(at)
    }

    /// Selects what a menu is asked for at, locked elements too, and tells
    /// whether there is anything.
    pub fn select_at(&mut self, at: Point) -> bool {
        self.finish();
        let at = self.view.to_board(at);
        let all = self.all_at(at, true);
        let hit = hit::at(&self.board, at, self.view.zoom, &all);
        if self.in_box(at) || all.iter().any(|id| self.selected.contains(id)) {
            return true;
        }
        self.group = None;
        self.select(hit);
        !self.selected.is_empty()
    }

    // The pointer.

    pub fn set_tool(&mut self, tool: Tool) {
        self.finish();
        if self.tool != tool && tool != Tool::Select && tool != Tool::Hand {
            self.select_none();
        }
        self.tool = tool;
        self.image = None;
        self.suggested.clear();
    }

    pub fn next_arrow_type(&mut self) {
        self.style.arrow = match self.style.arrow {
            ArrowType::Sharp => ArrowType::Round,
            ArrowType::Round => ArrowType::Elbow,
            ArrowType::Elbow => ArrowType::Sharp,
        };
    }

    /// Whether the pointer is held on something.
    pub fn is_dragging(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }

    pub fn is_laying(&self) -> bool {
        self.laying.is_some()
    }

    pub fn is_moving(&self) -> bool {
        matches!(&self.gesture, Gesture::Move(Moving { moved: Some(_), .. }))
    }

    /// Starts moving what is shown along with the pointer.
    pub fn press_pan(&mut self, at: Point) {
        self.release_all();
        self.gesture = Gesture::Pan { at };
        self.pointer = Pointer::Grabbing;
    }

    pub fn press(&mut self, on_screen: Point, keys: Keys, clicks: usize) {
        if self.is_dragging() && self.laying.is_none() {
            self.release_all();
        }
        let at = self.view.to_board(on_screen);
        if self.writing.is_some() {
            if self.press_writing(at, keys, clicks) {
                return;
            }
            self.stop_writing(false);
            // The click that ends writing does nothing else.
            if self.tool == Tool::Text && !self.locked {
                self.tool = Tool::Select;
            }
        }
        if self.tool != Tool::Select && self.laying.is_none() {
            self.select_none();
        }
        match self.tool {
            Tool::Hand => self.press_pan(on_screen),
            Tool::Select => self.press_select(at, keys),
            Tool::Rectangle | Tool::Diamond | Tool::Ellipse => {
                let kind = match self.tool {
                    Tool::Rectangle => Kind::Rectangle,
                    Tool::Diamond => Kind::Diamond,
                    _ => Kind::Ellipse,
                };
                let id = self.make(kind, at);
                self.gesture = Gesture::Make {
                    id,
                    from: at,
                    moved: false,
                };
            }
            Tool::Arrow | Tool::Line => self.press_line(at, keys),
            Tool::Draw => {
                let id = self.make(
                    Kind::Freedraw(Freedraw {
                        points: vec![[0., 0.]],
                        pressures: Vec::new(),
                        simulate_pressure: true,
                        last_committed: None,
                    }),
                    at,
                );
                self.gesture = Gesture::Draw { id };
            }
            Tool::Text => self.press_text(at, keys),
            Tool::Erase => {
                self.gesture = Gesture::Erase { last: at };
                self.erase_at(at, keys.alt);
            }
            Tool::Image => {
                let Some((file, _)) = &self.image else { return };
                let image = Image {
                    file_id: Some(file.clone()),
                    scale: [1., 1.],
                    crop: None,
                };
                let id = self.make(Kind::Image(image), at);
                self.gesture = Gesture::Make {
                    id,
                    from: at,
                    moved: false,
                };
            }
        }
    }

    pub fn drag(&mut self, on_screen: Point, keys: Keys) {
        let at = self.view.to_board(on_screen);
        let zoom = self.view.zoom;
        let mut gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        match &mut gesture {
            Gesture::None => {}
            Gesture::Pan { at } => {
                self.view.scroll = add(self.view.scroll, scale(sub(on_screen, *at), 1. / zoom));
                *at = on_screen;
            }
            Gesture::Move(moving) => self.drag_move(moving, at, keys),
            Gesture::Box {
                from,
                before,
                hit,
                moved,
            } => {
                *moved |= *from != at;
                if *moved {
                    self.drag_box(Bounds::between(*from, at), before, hit.as_deref(), keys);
                }
            }
            Gesture::PointBox {
                from,
                before,
                moved,
                ..
            } => {
                *moved |= *from != at;
                self.drag_point_box(Bounds::between(*from, at), before, keys);
            }
            Gesture::Resize {
                handle,
                offset,
                start,
            } => {
                let ids: Vec<String> = self.selected.iter().cloned().collect();
                let image = ids
                    .iter()
                    .any(|id| start.get(id).is_some_and(Element::is_image));
                let hold = Hold {
                    ratio: keys.shift != image,
                    center: keys.alt,
                };
                resize(
                    &mut self.board,
                    start,
                    &ids,
                    *handle,
                    sub(at, *offset),
                    hold,
                );
            }
            Gesture::Turn { start } => {
                let ids: Vec<String> = self.selected.iter().cloned().collect();
                turn(&mut self.board, start, &ids, at, keys.shift);
            }
            Gesture::Make { id, from, moved } => {
                *moved |= *from != at;
                self.drag_make(id, *from, at, keys);
            }
            Gesture::Draw { id } => {
                self.board.change(id, |element| {
                    let to = sub(at, [element.x, element.y]);
                    let mut points = element.points().unwrap_or_default().to_vec();
                    if points.last() != Some(&to) {
                        points.push(to);
                        line::set_points(element, points);
                    }
                });
            }
            Gesture::Line { id, from, moved } => {
                *moved |= distance(*from, at) >= DRAG / zoom;
                if *moved {
                    let to = if keys.shift {
                        line::locked_to_angle(*from, at)
                    } else {
                        at
                    };
                    self.lay(id, 1, to);
                    self.suggest_for(id, &[*from, at], keys);
                }
            }
            Gesture::Points {
                id,
                last,
                offset,
                moved,
                ..
            } => {
                *moved = true;
                *last = self.drag_points(id, *last, sub(at, *offset), keys);
            }
            Gesture::Stretch {
                id,
                index,
                from,
                moved,
            } => {
                if *moved || distance(*from, at) >= DRAG / zoom {
                    *moved = true;
                    if self.board.get(id).is_some_and(Element::is_elbow) {
                        let mut next = *index;
                        self.board
                            .change(id, |arrow| next = elbow::move_stretch(arrow, next, at));
                        *index = next;
                        label::place(&mut self.board, id);
                    } else {
                        gesture = self.split(id, *index, at);
                    }
                }
            }
            Gesture::Erase { last } => {
                let steps = (distance(*last, at) * zoom / hit::REACH).ceil().max(1.);
                for step in 1..=steps as usize {
                    let along = scale(sub(at, *last), step as f64 / steps);
                    self.erase_at(add(*last, along), keys.alt);
                }
                *last = at;
            }
            Gesture::Write { id, from } => self.drag_text(id, *from, at),
            Gesture::Mark { words } => {
                if let Some(index) = self.index_at(at)
                    && let Some(writing) = &mut self.writing
                {
                    match words {
                        Some(first) => {
                            let word = writing.word_at(index);
                            let (start, end) = (first.start, first.end);
                            if word.start < start {
                                writing.select(end..start);
                                writing.head = word.start;
                            } else {
                                writing.select(start..word.end.max(end));
                            }
                        }
                        None => writing.place(index, true),
                    }
                }
            }
        }
        if matches!(self.gesture, Gesture::None) {
            self.gesture = gesture;
        }
    }

    pub fn release(&mut self, on_screen: Point, keys: Keys, clicks: usize) {
        let at = self.view.to_board(on_screen);
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        self.selecting = None;
        match gesture {
            Gesture::None => return,
            Gesture::Pan { .. } | Gesture::Mark { .. } => {
                self.hover(on_screen, keys);
                return;
            }
            Gesture::Move(moving) => self.release_move(moving, at, keys),
            Gesture::Box {
                before, hit, moved, ..
            } => {
                if !moved && let Some(hit) = hit {
                    self.click(&hit, at, keys, !before.contains(&hit));
                }
            }
            Gesture::PointBox { moved, on_line, .. } => {
                if !moved && !on_line {
                    self.stop_line();
                    self.commit();
                }
            }
            Gesture::Resize { .. } | Gesture::Turn { .. } => {
                let ids: Vec<String> = self.selected.iter().cloned().collect();
                self.keep_near(&ids, keys);
                self.remove_nothings(&ids);
            }
            Gesture::Make { id, from, moved } => {
                if let Some((_, size)) = self.image.take().filter(|_| !moved) {
                    let bounds = self.image_bounds(size, from);
                    self.board.change(&id, |image| {
                        (image.x, image.y) = (bounds.left, bounds.top);
                        (image.width, image.height) = (bounds.width(), bounds.height());
                    });
                } else if !moved || self.board.get(&id).is_none_or(is_nothing) {
                    self.remove(HashSet::from([id]));
                    self.board.take_before();
                    return;
                }
                self.made(id);
            }
            Gesture::Draw { id } => {
                self.board.change(&id, |element| {
                    let mut to = sub(at, [element.x, element.y]);
                    let mut points = element.points().unwrap_or_default().to_vec();
                    if to == points[0] {
                        to = add(to, [0.0001, 0.0001]);
                    }
                    if points.last() != Some(&to) || points.len() < 2 {
                        points.push(to);
                    }
                    if is_loop(&points, self.view.zoom) {
                        let last = points.len() - 1;
                        points[last] = points[0];
                    }
                    line::set_points(element, points);
                    if let Kind::Freedraw(stroke) = &mut element.kind {
                        stroke.last_committed = Some(to);
                    }
                });
            }
            Gesture::Line { id, moved, .. } => {
                if !moved {
                    self.laying = Some(Laying { id, placed: 1 });
                    return;
                }
                self.finish_line(&id, keys);
            }
            Gesture::Points {
                id,
                last,
                moved,
                was_selected,
                ..
            } => {
                self.release_points(&id, last, moved, was_selected, keys);
            }
            Gesture::Stretch { id, moved, .. } => {
                if moved {
                    self.keep_near(&[id], keys);
                }
            }
            Gesture::Erase { .. } => {
                let gone = std::mem::take(&mut self.erasing);
                self.remove(gone);
            }
            Gesture::Write { id, .. } => {
                self.write(id);
                self.tool = if self.locked { self.tool } else { Tool::Select };
                return;
            }
        }
        self.suggested.clear();
        self.commit();
        if clicks == 2 && self.tool == Tool::Select {
            self.double_click(at, keys);
        }
        self.hover(on_screen, keys);
    }

    /// Follows the pointer while no button is held.
    pub fn hover(&mut self, on_screen: Point, keys: Keys) {
        let at = self.view.to_board(on_screen);
        self.pointer = Pointer::Cross;
        if let Some(laying) = &self.laying {
            let (id, placed) = (laying.id.clone(), laying.placed);
            self.hover_laying(&id, placed, at, keys);
            return;
        }
        if self.writing.is_some() && self.index_at(at).is_some_and(|_| self.on_writing(at)) {
            self.pointer = Pointer::Text;
            return;
        }
        match self.tool {
            Tool::Hand => self.pointer = Pointer::Grab,
            Tool::Select => self.pointer = self.pointer_at(at, keys),
            Tool::Arrow => {
                let elbow = self.style.arrow == ArrowType::Elbow;
                self.suggested = bindable_at(&self.board, at, self.view.zoom, elbow)
                    .filter(|_| !keys.ctrl)
                    .map(|shape| shape.id.clone())
                    .into_iter()
                    .collect();
            }
            Tool::Text if hit::text_at(&self.board, at).is_some() => self.pointer = Pointer::Text,
            _ => {}
        }
    }

    fn pointer_at(&self, at: Point, keys: Keys) -> Pointer {
        if let Some(line) = self.selected_line() {
            if self.point_at(line, at).is_some() || self.middle_at(line, at).is_some() {
                return Pointer::Hand;
            }
            if line.is_elbow()
                && End::BOTH
                    .iter()
                    .any(|end| binding::binding(line, *end).is_some())
            {
                return Pointer::Plain;
            }
        }
        if let Some(frame) = self.frame()
            && let Some(handle) = frame.at(at, self.view.zoom)
        {
            let Handle::Edge(x, y) = handle else {
                return Pointer::Grab;
            };
            let [x, y] = rotate([f64::from(x), f64::from(y)], [0., 0.], frame.angle);
            let eighths = (y.atan2(x) / std::f64::consts::FRAC_PI_4).round() as i64;
            return match eighths.rem_euclid(4) {
                0 => Pointer::Across,
                1 => Pointer::Falling,
                2 => Pointer::Down,
                _ => Pointer::Rising,
            };
        }
        if !keys.ctrl && (self.in_box(at) || self.at(at).is_some()) {
            return Pointer::Move;
        }
        Pointer::Plain
    }

    fn press_select(&mut self, at: Point, keys: Keys) {
        if let Some(line) = self.selected_line() {
            let id = line.id.clone();
            let count = line.points().map_or(0, <[Point]>::len);
            if self.line.is_some() && keys.alt {
                let to = self.board.on_line(line, at);
                self.board.change(&id, |line| {
                    let mut points = line.points().unwrap_or_default().to_vec();
                    points.push(to);
                    line::set_points(line, points);
                });
                self.line_points = vec![count];
                self.gesture = Gesture::Points {
                    id,
                    last: count,
                    offset: [0., 0.],
                    moved: true,
                    was_selected: false,
                };
                return;
            }
            if let Some(point) = self.point_at(line, at) {
                let offset = sub(at, self.board.points(line)[point]);
                let was_selected = self.line_points.contains(&point);
                if !(keys.shift || was_selected) || self.line.is_none() {
                    self.line_points = vec![point];
                } else if !was_selected {
                    self.line_points.push(point);
                    self.line_points.sort_unstable();
                }
                self.gesture = Gesture::Points {
                    id,
                    last: point,
                    offset,
                    moved: false,
                    was_selected,
                };
                return;
            }
            if let Some(index) = self.middle_at(line, at) {
                self.gesture = Gesture::Stretch {
                    id,
                    index,
                    from: at,
                    moved: false,
                };
                return;
            }
        }
        if let Some(line) = self.line.clone() {
            let on_line = self.all_at(at, false).contains(&line);
            if !on_line || keys.shift {
                let before = self.line_points.clone();
                self.gesture = Gesture::PointBox {
                    from: at,
                    before,
                    moved: false,
                    on_line,
                };
                return;
            }
        } else if let Some(frame) = self.frame()
            && let Some(handle) = frame.at(at, self.view.zoom)
        {
            let start = self.start_of(&self.selected);
            self.gesture = match handle {
                Handle::Turn => Gesture::Turn { start },
                Handle::Edge(x, y) => {
                    let hold = frame.hold(handle);
                    let offset = sub(at, hold);
                    // Along a side only the way it moves counts.
                    Gesture::Resize {
                        handle: (x, y),
                        offset,
                        start,
                    }
                }
            };
            return;
        }
        let all = self.all_at(at, false);
        let hit = hit::at(&self.board, at, self.view.zoom, &all);
        let in_box = self.in_box(at);
        let on_selected = all.iter().any(|id| self.selected.contains(id));
        if !on_selected && !in_box && !keys.shift {
            let stays = self.group.take().filter(|group| {
                hit.as_deref()
                    .and_then(|hit| self.board.get(hit))
                    .is_some_and(|hit| is_in(hit, group))
            });
            self.select_none();
            self.group = stays;
        }
        let mut added = false;
        if let Some(id) = &hit
            && let Some(element) = self.board.get(id)
        {
            if keys.ctrl {
                added = !self.selected.contains(id);
                self.group = element.group_ids.first().cloned();
                self.selected = Selection::from([id.clone()]);
                let before = Selection::new();
                self.gesture = Gesture::Box {
                    from: at,
                    before,
                    hit,
                    moved: false,
                };
                if added {
                    self.line = None;
                }
                return;
            }
            if !self.selected.contains(id) {
                if self
                    .group
                    .as_deref()
                    .is_some_and(|group| !is_in(element, group))
                {
                    self.select_none();
                }
                if !on_selected && !in_box {
                    self.selected.insert(id.clone());
                    self.expand();
                    added = true;
                }
            }
        }
        let on_selected = on_selected || added;
        self.gesture = if on_selected || in_box {
            Gesture::Move(Moving {
                from: at,
                hit,
                added,
                in_box,
                moved: None,
            })
        } else {
            Gesture::Box {
                from: at,
                before: self.selected.clone(),
                hit,
                moved: false,
            }
        };
    }

    /// Elements and their labels as they are now.
    fn start_of(&self, ids: &Selection) -> Board {
        let ids = with_parts(&self.board, ids);
        Board::new(
            ids.iter()
                .filter_map(|id| self.board.get(id))
                .cloned()
                .collect(),
        )
    }

    fn drag_box(&mut self, area: Bounds, before: &Selection, hit: Option<&str>, keys: Keys) {
        self.selecting = Some(area);
        let mut inside: Selection = self
            .board
            .live()
            .filter(|element| !element.locked && element.container_id().is_none())
            .filter(|element| {
                let mut bounds = self.board.bounds(element);
                if let Some(frame) = element
                    .frame_id
                    .as_deref()
                    .and_then(|id| self.board.get(id))
                {
                    let frame = self.board.bounds(frame);
                    if !frame.meets(bounds) {
                        return false;
                    }
                    bounds = Bounds::new(
                        bounds.left.max(frame.left),
                        bounds.top.max(frame.top),
                        bounds.right.min(frame.right),
                        bounds.bottom.min(frame.bottom),
                    );
                }
                area.holds(bounds)
            })
            .map(|element| element.id.clone())
            .collect();
        // Several elements in a group are the group.
        let keep_group = self.group.clone().filter(|group| {
            keys.ctrl
                || inside.iter().any(|id| {
                    self.board
                        .get(id)
                        .is_some_and(|element| is_in(element, group))
                })
        });
        self.group = keep_group;
        if let Some(hit) = hit {
            if inside.is_empty() {
                inside.insert(hit.to_owned());
            } else {
                inside.remove(hit);
            }
        }
        if keys.shift {
            inside.extend(before.iter().cloned());
        }
        self.selected = inside;
        self.expand();
    }

    fn drag_point_box(&mut self, area: Bounds, before: &[usize], keys: Keys) {
        self.selecting = Some(area);
        let Some(line) = self.line.as_deref().and_then(|id| self.board.get(id)) else {
            return;
        };
        self.line_points = self
            .board
            .points(line)
            .into_iter()
            .enumerate()
            .filter(|(at, point)| area.contains(*point) || keys.shift && before.contains(at))
            .map(|(at, _)| at)
            .collect();
    }

    fn drag_move(&mut self, moving: &mut Moving, at: Point, keys: Keys) {
        let mut by = sub(at, moving.from);
        if moving.moved.is_none() {
            if by == [0., 0.] {
                return;
            }
            let ids: Vec<String> = with_parts(&self.board, &self.selected);
            let holds = |arrow: &Element, end: End| {
                binding::binding(arrow, end).map(|held| ids.contains(&held.element_id))
            };
            // An elbow arrow between two shapes goes where they go.
            let alone = self.selected.len() == 1;
            let ids: Vec<String> = ids
                .iter()
                .filter(|id| {
                    let Some(element) = self.board.get(id) else {
                        return false;
                    };
                    let held = End::BOTH.map(|end| holds(element, end));
                    !element.locked
                        && !(element.is_elbow()
                            && (alone && held.iter().any(Option::is_some)
                                || held.iter().all(Option::is_some)
                                    && !held.iter().all(|held| *held == Some(true))))
                })
                .cloned()
                .collect();
            let start = Board::new(
                ids.iter()
                    .filter_map(|id| self.board.get(id))
                    .cloned()
                    .collect(),
            );
            moving.moved = Some(Moved {
                ids,
                start,
                copied: false,
            });
        }
        let Some(moved) = &mut moving.moved else {
            return;
        };
        if keys.shift {
            let across = by[0].abs() >= by[1].abs();
            by[usize::from(across)] = 0.;
        }
        if keys.alt && !moved.copied {
            moved.copied = true;
            self.leave_copies(moved);
        }
        for id in &moved.ids {
            let Some(start) = moved.start.get(id) else {
                continue;
            };
            let to = add([start.x, start.y], by);
            self.board
                .change(id, |element| (element.x, element.y) = (to[0], to[1]));
        }
        for id in &moved.ids {
            binding::follow(&mut self.board, id, &|arrow| {
                moved.ids.iter().any(|id| id == arrow)
            });
        }
        let arrows: Vec<String> = moved
            .ids
            .iter()
            .filter(|id| self.board.get(id).is_some_and(Element::is_arrow))
            .cloned()
            .collect();
        self.suggested = arrows
            .iter()
            .filter_map(|id| self.board.get(id))
            .flat_map(|arrow| {
                End::BOTH.into_iter().filter_map(|end| {
                    binding::still_near(&self.board, arrow, end, self.view.zoom)
                        .then(|| binding::binding(arrow, end).map(|held| held.element_id.clone()))?
                })
            })
            .collect();
        self.pointer = Pointer::Move;
    }

    /// Leaves copies where moved elements were, which arrows left behind now
    /// hold on to.
    fn leave_copies(&mut self, moved: &Moved) {
        let elements: Vec<Element> = moved
            .ids
            .iter()
            .filter_map(|id| moved.start.get(id))
            .cloned()
            .collect();
        let copies = arrange::copies(&elements, self.group.as_deref());
        for (old, copy) in elements.iter().zip(copies) {
            let id = copy.id.clone();
            self.board.insert(copy, Some(&old.id));
            // The copy goes behind the one being moved.
            let mut order: Vec<String> =
                self.board.all().map(|element| element.id.clone()).collect();
            if let Some(at) = order.iter().position(|own| *own == id) {
                order.swap(at, at - 1);
                self.board.reorder(&order, &HashSet::from([id.clone()]));
            }
            let left: Vec<Bound> = old
                .bound_elements
                .iter()
                .filter(|bound| bound.kind == "arrow" && !moved.ids.contains(&bound.id))
                .cloned()
                .collect();
            for arrow in &left {
                self.board.change(&arrow.id, |arrow| {
                    let Some(line) = arrow.linear_mut() else {
                        return;
                    };
                    for held in [&mut line.start_binding, &mut line.end_binding] {
                        if let Some(held) = held
                            && held.element_id == old.id
                        {
                            held.element_id = id.clone();
                        }
                    }
                });
            }
            self.board.change(&old.id, |element| {
                element.bound_elements.retain(|bound| !left.contains(bound));
            });
            self.board
                .change(&id, |element| element.bound_elements.extend(left));
            binding::follow(&mut self.board, &id, &|_| false);
        }
    }

    fn release_move(&mut self, moving: Moving, at: Point, keys: Keys) {
        if let Some(moved) = moving.moved {
            self.keep_near(&moved.ids, keys);
            self.join_frames(&moved.ids, at);
            return;
        }
        match moving.hit {
            Some(hit) => self.click(&hit, at, keys, moving.added),
            None if moving.in_box => self.select_none(),
            None => {}
        }
    }

    /// A press and release on an element without moving it.
    fn click(&mut self, hit: &str, at: Point, keys: Keys, added: bool) {
        if added || keys.ctrl || self.line.is_some() {
            return;
        }
        let Some(element) = self.board.get(hit) else {
            return;
        };
        if keys.shift {
            if self.selected.contains(hit) {
                let group = group_of(element, self.group.as_deref()).map(str::to_owned);
                self.selected.retain(|id| {
                    id != hit
                        && !group.as_deref().is_some_and(|group| {
                            self.board
                                .get(id)
                                .is_some_and(|element| is_in(element, group))
                        })
                });
            } else {
                self.selected.insert(hit.to_owned());
                self.expand();
            }
            return;
        }
        // A click inside an empty shape, off its outline, lets go of it.
        let reach = hit::REACH / self.view.zoom;
        let on = hit::is_on(&self.board, element, at, reach)
            || self
                .board
                .label(element)
                .is_some_and(|label| hit::in_box(&self.board, label, at, 0.));
        if on || element.is_elbow() {
            self.select([hit.to_owned()]);
        } else {
            self.select_none();
        }
    }

    /// Lets moved arrows go of what they are no longer near.
    fn keep_near(&mut self, ids: &[String], keys: Keys) {
        for id in ids {
            for end in End::BOTH {
                let Some(arrow) = self.board.get(id).filter(|one| one.is_arrow()) else {
                    break;
                };
                let Some(held) = binding::binding(arrow, end) else {
                    continue;
                };
                let shape = held.element_id.clone();
                if !keys.ctrl && binding::still_near(&self.board, arrow, end, self.view.zoom) {
                    binding::bind(&mut self.board, id, &shape, end);
                } else {
                    binding::unbind(&mut self.board, id, end);
                }
            }
            reroute(&mut self.board, id, None);
        }
        self.suggested.clear();
    }

    /// Puts moved elements in the frame the pointer left them in, and takes
    /// them out of one they are no longer over.
    fn join_frames(&mut self, ids: &[String], at: Point) {
        let is_frame = |element: &Element| matches!(element.kind, Kind::Frame { .. });
        if !self.board.live().any(is_frame) {
            return;
        }
        let over = hit::frame_at(&self.board, at)
            .filter(|frame| !ids.contains(&frame.id))
            .map(|frame| (frame.id.clone(), self.board.bounds(frame)));
        for id in ids {
            let Some(element) = self.board.get(id).filter(|element| !is_frame(element)) else {
                continue;
            };
            let bounds = self.board.bounds(element);
            let own = element
                .frame_id
                .as_deref()
                .and_then(|frame| self.board.get(frame));
            if own.is_some_and(|frame| ids.contains(&frame.id)) {
                continue;
            }
            let next = match &over {
                Some((frame, area)) if area.meets(bounds) => Some(frame.clone()),
                _ => own
                    .filter(|frame| self.board.bounds(frame).meets(bounds))
                    .map(|frame| frame.id.clone()),
            };
            self.board.change(id, |element| element.frame_id = next);
        }
    }

    fn remove_nothings(&mut self, ids: &[String]) {
        let nothings = ids
            .iter()
            .filter(|id| self.board.get(id).is_some_and(is_nothing))
            .cloned()
            .collect::<HashSet<_>>();
        if !nothings.is_empty() {
            self.remove(nothings);
        }
    }

    fn remove(&mut self, ids: HashSet<String>) {
        arrange::remove(&mut self.board, &ids);
        self.drop_gone();
    }

    fn double_click(&mut self, at: Point, keys: Keys) {
        if let Some(line) = self.selected_line() {
            let id = line.id.clone();
            if line.is_elbow() {
                if let Some(index) = self.middle_at(line, at) {
                    self.board.change(&id, |line| {
                        if let Some(line) = line.linear_mut() {
                            line.fixed_segments = line.fixed_segments.take().and_then(|mut all| {
                                all.retain(|segment| segment.index != index);
                                (!all.is_empty()).then_some(all)
                            });
                        }
                    });
                    reroute(&mut self.board, &id, None);
                    self.commit();
                    return;
                }
            } else if keys.ctrl || self.point_at(line, at).is_some() {
                self.edit_line();
                return;
            }
        }
        let hit = self.at(at);
        if let Some(element) = hit.as_deref().and_then(|id| self.board.get(id))
            && self.selected.contains(&element.id)
            && let Some(group) = group_of(element, self.group.as_deref())
        {
            let id = element.id.clone();
            self.group = Some(group.to_owned());
            self.select([id]);
            return;
        }
        if keys.ctrl || self.line.is_some() || self.selection().iter().any(|one| one.is_image()) {
            return;
        }
        let zoom = self.view.zoom;
        let container = match self.selection().as_slice() {
            [one] => Some(*one).filter(|one| one.takes_label()),
            _ => hit::container_at(&self.board, at, zoom),
        };
        let mut to = at;
        if let Some(shape) = container
            && (shape.label_id().is_some()
                || !is_transparent(&shape.background_color)
                || hit::is_on(&self.board, shape, at, hit::REACH / zoom))
        {
            to = self.middle_for_label(shape);
        }
        let container = container.map(|container| container.id.clone());
        let id = self.text_for(to, container, !keys.alt);
        self.write(id);
    }

    // Writing.

    /// Where the middle of an element's label goes.
    fn middle_for_label(&self, element: &Element) -> Point {
        if !element.is_arrow() {
            return self.board.center(element);
        }
        let mut dot = element.clone();
        (dot.width, dot.height) = (0., 0.);
        self.board.label_place(element, &dot)
    }

    fn press_text(&mut self, at: Point, keys: Keys) {
        let zoom = self.view.zoom;
        let hit = self.at(at).and_then(|id| self.board.get(&id));
        let (to, container) = match hit.filter(|hit| self.board.label(hit).is_some()) {
            Some(hit) => (self.middle_for_label(hit), Some(hit)),
            None => (at, hit::container_at(&self.board, at, zoom)),
        };
        let container = container.map(|container| container.id.clone());
        let existed = hit::text_at(&self.board, to).is_some();
        let bound = container.is_some();
        let id = self.text_for(to, container, !keys.alt);
        let bound = bound
            && self
                .board
                .get(&id)
                .is_some_and(|text| text.container_id().is_some());
        if existed || bound {
            self.write(id);
            self.tool = if self.locked { self.tool } else { Tool::Select };
        } else {
            self.gesture = Gesture::Write { id, from: at };
        }
    }

    /// The text at a place, or new text there, or in the shape there when it
    /// is near its middle.
    fn text_for(&mut self, at: Point, container: Option<String>, centered: bool) -> String {
        let shape = container.as_deref().and_then(|id| self.board.get(id));
        let within = shape
            .filter(|shape| centered && distance(at, self.middle_for_label(shape)) < CENTER_REACH);
        let found = match self.selection().as_slice() {
            [one] if one.text().is_some() => Some(*one),
            _ => match within {
                Some(shape) => self.board.label(shape),
                None => hit::text_at(&self.board, at),
            },
        };
        if let Some(found) = found {
            return found.id.clone();
        }
        let (font, size) = (self.style.font, self.style.font_size);
        let mut text = Text {
            text: String::new(),
            original_text: String::new(),
            font_size: size,
            font_family: font,
            text_align: self.style.align,
            vertical_align: VerticalAlign::Top,
            container_id: None,
            auto_resize: true,
            line_height: text::line_height(font),
        };
        let Some(shape) = within else {
            let id = self.make(Kind::Text(text), at);
            label::refresh(&mut self.board, &id);
            return id;
        };
        (text.text_align, text.vertical_align) = (TextAlign::Center, VerticalAlign::Middle);
        text.container_id = Some(shape.id.clone());
        let (groups, angle, frame) = (shape.group_ids.clone(), shape.angle, shape.frame_id.clone());
        let (is_arrow, shape) = (shape.is_arrow(), shape.id.clone());
        let mut element = self.element(Kind::Text(text), at);
        (element.group_ids, element.angle, element.frame_id) = (groups, angle, frame);
        let least = label::least_size(&element);
        let id = element.id.clone();
        self.board.insert(element, Some(&shape));
        self.board.change(&shape, |shape| {
            if !is_arrow {
                shape.width = shape.width.max(least.0);
                shape.height = shape.height.max(least.1);
            }
            shape.bound_elements.push(Bound {
                id: id.clone(),
                kind: "text".into(),
            });
        });
        label::refresh(&mut self.board, &id);
        id
    }

    fn drag_text(&mut self, id: &str, from: Point, at: Point) {
        let wide = (at[0] - from[0]).abs() > WRAP_DRAG / self.view.zoom;
        self.board.change(id, |element| {
            let Some(text) = element.text_mut() else {
                return;
            };
            text.auto_resize = !wide;
            let least = text::least_wrap(text.font_family, text.font_size);
            let left = from[0].min(at[0]);
            (element.x, element.width) = if wide {
                (left, (at[0] - from[0]).abs().max(least))
            } else {
                (from[0], least)
            };
        });
    }

    /// Opens a text for writing.
    fn write(&mut self, id: String) {
        let Some(element) = self.board.get(&id) else {
            return;
        };
        let Some(written) = element.text() else {
            return;
        };
        let typed = text::normalize(&written.original_text);
        let differs = typed != written.original_text;
        let room = self
            .board
            .container(element)
            .map(|container| container.height);
        let mut writing = Writing::new(id, typed, room);
        writing.select(0..writing.text.len());
        self.select_none();
        self.writing = Some(writing);
        if differs {
            self.update_writing();
        }
    }

    /// Writes in what is selected, as Enter does.
    pub fn write_selected(&mut self) {
        let selected = self.selection();
        let [one] = selected.as_slice() else { return };
        if one.locked || !(one.text().is_some() || one.takes_label()) {
            return;
        }
        let container = one.takes_label().then(|| one.id.clone());
        let at = self.middle_for_label(one);
        let id = self.text_for(at, container, true);
        self.write(id);
    }

    /// Shows on the board what has been written.
    pub fn update_writing(&mut self) {
        let Some(writing) = &self.writing else { return };
        let (id, typed, room) = (writing.id.clone(), writing.text.clone(), writing.room);
        self.board.change(&id, |element| {
            if let Some(text) = element.text_mut() {
                text.original_text = typed;
            }
        });
        label::refresh(&mut self.board, &id);
        let container = self
            .board
            .get(&id)
            .and_then(|text| self.board.container(text));
        if let Some(container) = container.filter(|container| !container.is_arrow())
            && let Some(room) = room
        {
            // It shrinks back as text is taken away.
            let id = container.id.clone();
            let height = label::height_to_hold(&self.board, container).max(room);
            self.board
                .change(&id, |container| container.height = height);
            label::place(&mut self.board, &id);
            binding::follow(&mut self.board, &id, &|_| false);
        }
        binding::follow(&mut self.board, &id, &|_| false);
    }

    /// Ends writing; done with the keyboard, what was written is selected.
    pub fn stop_writing(&mut self, select: bool) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        let element = self.board.get(&writing.id);
        let lead = element
            .and_then(|text| text.container_id())
            .unwrap_or(&writing.id)
            .to_owned();
        if writing.text.trim().is_empty() {
            self.remove(HashSet::from([writing.id]));
            if let Some(room) = writing.room {
                self.board
                    .change(&lead, |container| container.height = room);
            }
            self.commit();
            return;
        }
        if select {
            self.select([lead]);
        }
        self.commit();
    }

    pub fn rows(&self) -> Option<Rows> {
        Rows::of(self.board.get(&self.writing.as_ref()?.id)?)
    }

    /// Changes the text being written.
    pub fn edit(&mut self, change: impl FnOnce(&mut Writing, &Rows)) {
        let Some(rows) = self.rows() else { return };
        let Some(writing) = &mut self.writing else {
            return;
        };
        let before = writing.text.clone();
        change(writing, &rows);
        if writing.text != before {
            self.update_writing();
        }
    }

    fn on_writing(&self, at: Point) -> bool {
        self.writing
            .as_ref()
            .and_then(|writing| self.board.get(&writing.id))
            .is_some_and(|text| hit::in_box(&self.board, text, at, 4. / self.view.zoom))
    }

    /// The place in the text being written nearest a point.
    pub fn index_at(&self, at: Point) -> Option<usize> {
        let text = self.board.get(&self.writing.as_ref()?.id)?;
        let extent = self.board.extent(text);
        let angle = if self.board.container(text).is_some_and(Element::is_arrow) {
            0.
        } else {
            text.angle
        };
        let [x, y] = rotate(at, extent.center(), -angle);
        Some(self.rows()?.index_at([x - extent.left, y - extent.top]))
    }

    fn press_writing(&mut self, at: Point, keys: Keys, clicks: usize) -> bool {
        if !self.on_writing(at) {
            return false;
        }
        let Some(index) = self.index_at(at) else {
            return false;
        };
        let Some(writing) = &mut self.writing else {
            return false;
        };
        let words = match clicks {
            2 => Some(writing.word_at(index)),
            n if n > 2 => Some(0..writing.text.len()),
            _ => None,
        };
        match &words {
            Some(word) => writing.select(word.clone()),
            None => writing.place(index, keys.shift),
        }
        self.gesture = Gesture::Mark { words };
        true
    }

    // Making.

    /// A new element with the look new ones have.
    fn element(&self, kind: Kind, at: Point) -> Element {
        let style = &self.style;
        let round = match &kind {
            Kind::Linear(line) if line.arrow => style.arrow == ArrowType::Round,
            Kind::Text(_) | Kind::Freedraw(_) | Kind::Image(_) => false,
            _ => style.round,
        };
        Element {
            id: new_id(),
            x: at[0],
            y: at[1],
            width: 0.,
            height: 0.,
            angle: 0.,
            stroke_color: match kind {
                Kind::Image(_) => "transparent".into(),
                _ => style.stroke.clone(),
            },
            background_color: style.background.clone(),
            fill_style: style.fill,
            stroke_width: style.width,
            stroke_style: match kind {
                Kind::Freedraw(_) => StrokeStyle::Solid,
                _ => style.dash,
            },
            roughness: style.roughness,
            opacity: style.opacity,
            group_ids: Vec::new(),
            frame_id: hit::frame_at(&self.board, at).map(|frame| frame.id.clone()),
            index: None,
            roundness: roundness(&kind, round),
            seed: nonce() as i32,
            version: 1,
            version_nonce: nonce(),
            is_deleted: false,
            bound_elements: Vec::new(),
            updated: now(),
            link: None,
            locked: false,
            other: serde_json::Map::new(),
            kind,
        }
    }

    fn make(&mut self, kind: Kind, at: Point) -> String {
        let element = self.element(kind, at);
        let id = element.id.clone();
        self.board.insert(element, None);
        id
    }

    /// Selects what was just made and goes back to selecting, unless the tool
    /// is to stay.
    fn made(&mut self, id: String) {
        if !self.locked {
            self.tool = Tool::Select;
            self.select([id]);
        }
    }

    fn drag_make(&mut self, id: &str, from: Point, to: Point, keys: Keys) {
        let [dx, dy] = sub(to, from);
        let (mut width, mut height) = (dx.abs(), dy.abs());
        if let Some((_, size)) = self.image.as_ref().filter(|_| !keys.shift) {
            let by = (width / size.0).max(height / size.1);
            (width, height) = (size.0 * by, size.1 * by);
        } else if keys.shift && self.image.is_none() {
            let most = width.max(height);
            (width, height) = (most, most);
        }
        let mut corner = [
            if dx < 0. { from[0] - width } else { from[0] },
            if dy < 0. { from[1] - height } else { from[1] },
        ];
        if keys.alt {
            corner = [from[0] - width, from[1] - height];
            (width, height) = (width * 2., height * 2.);
        }
        self.board.change(id, |element| {
            (element.x, element.y) = (corner[0], corner[1]);
            (element.width, element.height) = (width, height);
        });
    }

    /// Where an image goes around a place: as large as it is, up to about half
    /// of what is shown.
    fn image_bounds(&self, size: (f64, f64), [x, y]: Point) -> Bounds {
        let room = (self.view.size[1] - 120.).max(160.);
        let most = room.min((self.view.size[1] * 0.5).floor() / self.view.zoom);
        let height = size.1.min(most);
        let width = height * size.0 / size.1;
        Bounds::new(
            x - width / 2.,
            y - height / 2.,
            x + width / 2.,
            y + height / 2.,
        )
    }

    /// Puts an image on the board at a place on screen.
    pub fn add_image(&mut self, file: String, size: (f64, f64), on_screen: Point) {
        self.place_image(file, size, on_screen, None);
    }

    pub fn document(&self, on_screen: Option<Point>) -> Option<Document> {
        let id = if let Some(at) = on_screen {
            self.at(self.view.to_board(at))?
        } else {
            let [one] = self.selection()[..] else {
                return None;
            };
            one.id.clone()
        };
        let element = self.board.get(&id).filter(|one| !one.locked)?;
        Some(Document {
            id: Some(id),
            source: element.typst()?.to_owned(),
        })
    }

    pub fn typeset(
        &mut self,
        opened: &Document,
        source: String,
        file: String,
        size: (f64, f64),
        at: Point,
    ) -> anyhow::Result<()> {
        let Some(id) = &opened.id else {
            self.place_image(file, size, at, Some(source));
            return Ok(());
        };
        self.finish();
        let Some(original) = self.board.get(id) else {
            anyhow::bail!("The document was removed. Copy the source to a new document.");
        };
        anyhow::ensure!(!original.locked, "The document is now locked.");
        anyhow::ensure!(
            original.typst() == Some(&opened.source),
            "The document changed. Copy your edits before reopening it."
        );
        self.board.change(id, |element| {
            if let Kind::Image(image) = &mut element.kind {
                image.file_id = Some(file);
                image.crop = None;
                element.height = element.width * size.1 / size.0;
                element.other.get_mut("customData").unwrap()["typst"] = source.into();
            }
        });
        self.commit();
        Ok(())
    }

    fn place_image(
        &mut self,
        file: String,
        size: (f64, f64),
        on_screen: Point,
        source: Option<String>,
    ) {
        self.finish();
        let size = if source.is_some() {
            let room = (self.view.size[0] - 80.).max(80.) / self.view.zoom;
            let width = room.min(480.);
            (width, width * size.1 / size.0)
        } else {
            size
        };
        let bounds = self.image_bounds(size, self.view.to_board(on_screen));
        let image = Kind::Image(Image {
            file_id: Some(file),
            scale: [1., 1.],
            crop: None,
        });
        let id = self.make(image, [bounds.left, bounds.top]);
        self.board.change(&id, |image| {
            (image.width, image.height) = (bounds.width(), bounds.height());
            if let Some(source) = source {
                image
                    .other
                    .insert("customData".into(), serde_json::json!({"typst":source}));
            }
        });
        self.tool = Tool::Select;
        self.group = None;
        self.select([id]);
        self.commit();
    }

    // Lines.

    fn press_line(&mut self, at: Point, keys: Keys) {
        if let Some(laying) = &self.laying {
            let (id, placed) = (laying.id.clone(), laying.placed);
            let Some(line) = self.board.get(&id) else {
                self.laying = None;
                return;
            };
            let points = self.board.points(line);
            let closes = !line.is_arrow() && is_loop(&points, self.view.zoom);
            let ends = line.is_elbow() && points.len() > 1 || closes;
            if ends || placed > 1 && distance(at, points[placed - 1]) < CONFIRM {
                let placed = if ends { points.len() } else { placed };
                self.laying = Some(Laying {
                    id: id.clone(),
                    placed,
                });
                self.finish_line(&id, keys);
                self.commit();
                return;
            }
            self.laying = Some(Laying {
                id,
                placed: points.len(),
            });
            return;
        }
        let arrow = self.tool == Tool::Arrow;
        let elbowed = arrow && self.style.arrow == ArrowType::Elbow;
        let line = Linear {
            arrow,
            points: vec![[0., 0.]],
            start_binding: None,
            end_binding: None,
            start_arrowhead: self.style.start_head.filter(|_| arrow),
            end_arrowhead: self.style.end_head.filter(|_| arrow),
            elbowed,
            fixed_segments: None,
        };
        let id = self.make(Kind::Linear(line), at);
        self.gesture = Gesture::Line {
            id,
            from: at,
            moved: false,
        };
    }

    /// Puts the point after the placed ones of a line at a place.
    fn lay(&mut self, id: &str, placed: usize, to: Point) {
        let Some(line) = self.board.get(id) else {
            return;
        };
        let mut next = line.clone();
        let to = sub(to, [line.x, line.y]);
        let mut points = line.points().unwrap_or_default().to_vec();
        if line.is_elbow() {
            points = vec![points[0], to];
        } else {
            points.truncate(placed);
            points.push(to);
        }
        line::set_points(&mut next, points);
        if next.is_elbow() {
            elbow::route(&self.board, &mut next, Some(self.view.zoom));
        }
        self.board.change(id, |line| *line = next);
    }

    fn hover_laying(&mut self, id: &str, placed: usize, at: Point, keys: Keys) {
        let Some(line) = self.board.get(id) else {
            return;
        };
        let points = self.board.points(line);
        let last = points[placed.min(points.len()) - 1];
        if !line.is_elbow() && distance(at, last) < CONFIRM {
            self.pointer = Pointer::Hand;
            if points.len() > placed {
                self.board.change(id, |line| {
                    let mut points = line.points().unwrap_or_default().to_vec();
                    points.truncate(placed);
                    line::set_points(line, points);
                });
            }
            return;
        }
        let to = if keys.shift {
            line::locked_to_angle(last, at)
        } else {
            at
        };
        self.lay(id, placed, to);
        if let Some(line) = self.board.get(id)
            && is_loop(&self.board.points(line), self.view.zoom)
        {
            self.pointer = Pointer::Hand;
        }
        self.suggest_for(id, &[points[0], at], keys);
    }

    /// Ends the line being made, closing it if its ends meet and binding an
    /// arrow to what it touches.
    fn finish_line(&mut self, id: &str, keys: Keys) {
        let placed = self.laying.take().map(|laying| laying.placed);
        let zoom = self.view.zoom;
        self.board.change(id, |line| {
            let mut points = line.points().unwrap_or_default().to_vec();
            if let Some(placed) = placed {
                points.truncate(placed);
            }
            if !line.is_arrow() && is_loop(&points, zoom) {
                let last = points.len() - 1;
                points[last] = points[0];
            }
            line::set_points(line, points);
        });
        self.suggested.clear();
        if self.board.get(id).is_none_or(is_nothing) {
            self.remove(HashSet::from([id.to_owned()]));
            return;
        }
        if !keys.ctrl {
            for end in End::BOTH {
                binding::rebind(&mut self.board, id, end, zoom);
            }
            reroute(&mut self.board, id, None);
        }
        self.made(id.to_owned());
    }

    /// Shows what an arrow's moved ends would hold on to.
    fn suggest_for(&mut self, id: &str, ends: &[Point], keys: Keys) {
        self.suggested.clear();
        let Some(arrow) = self
            .board
            .get(id)
            .filter(|one| one.is_arrow() && !keys.ctrl)
        else {
            return;
        };
        let elbow = arrow.is_elbow();
        for end in ends {
            if let Some(shape) = bindable_at(&self.board, *end, self.view.zoom, elbow) {
                self.suggested.push(shape.id.clone());
            }
        }
        self.suggested.sort();
        self.suggested.dedup();
    }

    /// What of a line can be taken hold of, where it is on the board.
    pub fn line_handles(&self) -> Option<LineHandles> {
        if self.writing.is_some() || self.is_moving() {
            return None;
        }
        let line = self.selected_line()?;
        let points = self.board.points(line);
        let last = points.len() - 1;
        let editing = self.line.is_some();
        let shown = points
            .iter()
            .enumerate()
            .filter(|(at, _)| !line.is_elbow() || *at == 0 || *at == last)
            .map(|(at, point)| (*point, editing && self.line_points.contains(&at)))
            .collect();
        let zoom = self.view.zoom;
        let stretches = if line.is_elbow() {
            2..last.max(2)
        } else if editing || points.len() == 2 || line.label_id().is_some() {
            1..points.len()
        } else {
            1..1
        };
        let least = if line.is_elbow() { SHORT / 8. } else { SHORT };
        let middles = stretches
            .filter(|end| distance(points[end - 1], points[*end]) * zoom >= least)
            .map(|end| (end, self.board.stretch_middle(line, end)))
            .collect();
        Some(LineHandles {
            points: shown,
            middles,
            editing,
        })
    }

    fn point_at(&self, line: &Element, at: Point) -> Option<usize> {
        let points = self.board.points(line);
        let last = points.len() - 1;
        (0..points.len())
            .rev()
            .filter(|point| !line.is_elbow() || *point == 0 || *point == last)
            .find(|point| distance(points[*point], at) * self.view.zoom < POINT_REACH)
    }

    fn middle_at(&self, line: &Element, at: Point) -> Option<usize> {
        // A label sits on the middle it is written over.
        if self.line.is_none()
            && self
                .board
                .label(line)
                .is_some_and(|label| hit::in_box(&self.board, label, at, 0.))
        {
            return None;
        }
        self.line_handles()?
            .middles
            .into_iter()
            .find(|(_, middle)| distance(*middle, at) * self.view.zoom < POINT_REACH)
            .map(|(index, _)| index)
    }

    /// Bends a stretch of a line where it is dragged, by a new point.
    fn split(&mut self, id: &str, index: usize, at: Point) -> Gesture {
        if let Some(line) = self.board.get(id) {
            let to = self.board.on_line(line, at);
            self.board.change(id, |line| {
                let mut points = line.points().unwrap_or_default().to_vec();
                points.insert(index, to);
                line::set_points(line, points);
            });
            label::place(&mut self.board, id);
        }
        self.line_points = vec![index];
        Gesture::Points {
            id: id.to_owned(),
            last: index,
            offset: [0., 0.],
            moved: true,
            was_selected: false,
        }
    }

    /// Moves the selected points of a line by the one held, and tells which
    /// that is afterwards.
    fn drag_points(&mut self, id: &str, mut last: usize, at: Point, keys: Keys) -> usize {
        let Some(line) = self.board.get(id) else {
            return last;
        };
        let points = line.points().unwrap_or_default().to_vec();
        if last >= points.len() {
            return last;
        }
        let mut to = self.board.on_line(line, at);
        let selected: Vec<usize> = self
            .line_points
            .iter()
            .copied()
            .filter(|point| *point < points.len())
            .collect();
        if keys.shift && selected.len() == 1 && points.len() > 1 && !line.is_elbow() {
            to = line::locked_to_angle(points[if last == 0 { 1 } else { last - 1 }], to);
        }
        let by = sub(to, points[last]);
        let moves: Vec<_> = selected
            .iter()
            .map(|point| (*point, add(points[*point], by)))
            .collect();
        let mut next = line.clone();
        if next.is_elbow() {
            let end = points.len() - 1;
            let ends = [points[0], points[end]];
            let ends = if last == 0 {
                [to, ends[1]]
            } else {
                [ends[0], to]
            };
            if next
                .linear()
                .is_some_and(|line| line.fixed_segments.is_none())
            {
                line::set_points(&mut next, ends.to_vec());
            } else {
                line::move_points(&mut next, &[(last, to)]);
            }
            elbow::route(&self.board, &mut next, Some(self.view.zoom));
            // Its number of points changes on the way.
            let count = next.points().map_or(0, <[Point]>::len);
            if last != 0 {
                last = count - 1;
                self.line_points = vec![last];
            }
        } else {
            line::move_points(&mut next, &moves);
        }
        self.board.change(id, |line| *line = next);
        label::refit(&mut self.board, id, false);
        let Some(line) = self.board.get(id) else {
            return last;
        };
        let now = self.board.points(line);
        let ends: Vec<Point> = self
            .line_points
            .iter()
            .filter(|point| **point == 0 || **point + 1 == now.len())
            .map(|point| now[*point])
            .collect();
        self.suggest_for(id, &ends, keys);
        last
    }

    fn release_points(
        &mut self,
        id: &str,
        last: usize,
        moved: bool,
        was_selected: bool,
        keys: Keys,
    ) {
        if !moved {
            if self.line.is_none() {
                self.line_points.clear();
            } else if keys.shift && was_selected {
                self.line_points.retain(|point| *point != last);
            } else if !keys.shift {
                self.line_points = vec![last];
            }
            return;
        }
        let Some(line) = self.board.get(id) else {
            return;
        };
        let count = line.points().map_or(0, <[Point]>::len);
        let ends: Vec<End> = End::BOTH
            .into_iter()
            .filter(|end| self.line_points.contains(&end.at(count)))
            .collect();
        if !line.is_arrow()
            && ends.len() == 1
            && is_loop(line.points().unwrap_or_default(), self.view.zoom)
        {
            let start = ends[0] == End::Start;
            self.board.change(id, |line| {
                let points = line.points().unwrap_or_default().to_vec();
                let moved = if start {
                    (0, points[count - 1])
                } else {
                    (count - 1, points[0])
                };
                line::move_points(line, &[moved]);
            });
        }
        for end in ends {
            if keys.ctrl {
                binding::unbind(&mut self.board, id, end);
            } else {
                binding::rebind(&mut self.board, id, end, self.view.zoom);
            }
        }
        reroute(&mut self.board, id, None);
        if self.line.is_none() {
            self.line_points.clear();
        }
    }

    /// Whether the one selected element is a line whose points can be edited.
    pub fn can_edit_line(&self) -> bool {
        self.line.is_none() && self.selected_line().is_some_and(|line| !line.is_elbow())
    }

    pub fn edit_line(&mut self) {
        if self.can_edit_line() {
            self.line = self.selected_line().map(|line| line.id.clone());
            self.line_points.clear();
        }
    }

    // Erasing.

    fn erase_at(&mut self, at: Point, back: bool) {
        for id in self.all_at(at, false) {
            let Some(element) = self.board.get(&id) else {
                continue;
            };
            let group = element.group_ids.last().cloned();
            let ids: Vec<String> = self
                .board
                .live()
                .filter(|one| {
                    one.id == id || group.as_deref().is_some_and(|group| is_in(one, group))
                })
                .flat_map(|one| [Some(one.id.clone()), one.label_id().map(str::to_owned)])
                .flatten()
                .collect();
            for id in ids {
                if back {
                    self.erasing.remove(&id);
                } else {
                    self.erasing.insert(id);
                }
            }
        }
    }

    // Commands.

    /// Ends whatever is unfinished, keeping it.
    pub fn finish(&mut self) {
        self.release_all();
        if let Some(laying) = &self.laying {
            let id = laying.id.clone();
            self.finish_line(&id, Keys::default());
            self.commit();
        }
        self.stop_writing(false);
    }

    fn release_all(&mut self) {
        if !matches!(self.gesture, Gesture::None) {
            let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
            self.selecting = None;
            self.suggested.clear();
            self.erasing.clear();
            if let Gesture::Line { id, .. } = gesture {
                self.finish_line(&id, Keys::default());
            }
            self.commit();
        }
    }

    /// What Escape does: ends the line or the text, then the points, then the
    /// selection, then the tool.
    pub fn escape(&mut self) {
        if self.writing.is_some() {
            self.stop_writing(true);
        } else if self.laying.is_some() {
            self.finish();
        } else if self.line.is_some() {
            self.stop_line();
        } else {
            self.release_all();
            self.select_none();
            self.image = None;
            self.tool = Tool::Select;
        }
    }

    /// What Enter does: ends the line, or writes in what is selected.
    pub fn enter(&mut self) {
        if self.laying.is_some() {
            self.finish();
        } else if self.line.is_some() {
            self.stop_line();
        } else {
            self.write_selected();
        }
    }

    pub fn delete(&mut self) {
        if let Some(id) = self.line.clone() {
            let Some(line) = self.board.get(&id) else {
                return;
            };
            let count = line.points().map_or(0, <[Point]>::len);
            if self.line_points.is_empty() {
                return;
            }
            if count - self.line_points.len() < 2 {
                self.stop_line();
                self.remove(HashSet::from([id]));
            } else {
                for end in End::BOTH {
                    if self.line_points.contains(&end.at(count)) {
                        binding::unbind(&mut self.board, &id, end);
                    }
                }
                let points = std::mem::take(&mut self.line_points);
                self.board
                    .change(&id, |line| line::delete_points(line, &points));
                self.line_points = vec![points[0].saturating_sub(1)];
                label::place(&mut self.board, &id);
            }
            self.commit();
            return;
        }
        let ids: HashSet<String> = self.selected.iter().cloned().collect();
        let group = self.group.clone();
        self.remove(ids);
        // With a group open, the next one in it is selected.
        if let Some(group) = group {
            let rest: Vec<String> = self
                .board
                .live()
                .filter(|element| is_in(element, &group) && element.container_id().is_none())
                .map(|element| element.id.clone())
                .collect();
            if rest.len() < 2 {
                self.group = None;
            }
            self.select(rest.into_iter().next());
        }
        self.commit();
    }

    pub fn clear(&mut self) {
        self.finish();
        self.select_none();
        let ids: HashSet<String> = self
            .board
            .live()
            .map(|element| element.id.clone())
            .collect();
        self.remove(ids);
        self.commit();
    }

    pub fn duplicate(&mut self) {
        if let Some(id) = self.line.clone() {
            self.board.change(&id, |line| {
                let mut points = line.points().unwrap_or_default().to_vec();
                for at in self.line_points.iter().rev() {
                    let own = points[*at];
                    let beside = match points.get(at + 1) {
                        Some(next) => scale(add(own, *next), 0.5),
                        None => add(own, [30., 30.]),
                    };
                    points.insert(at + 1, beside);
                }
                line::set_points(line, points);
            });
            self.line_points = self
                .line_points
                .iter()
                .enumerate()
                .map(|(count, at)| at + count + 1)
                .collect();
        } else {
            let made = arrange::duplicate(
                &mut self.board,
                &self.selected,
                self.group.as_deref(),
                [10., 10.],
            );
            self.selected = self
                .selected
                .iter()
                .filter_map(|id| made.get(id).cloned())
                .collect();
        }
        self.commit();
    }

    /// Runs a change of what is selected as one step.
    pub fn arrange(&mut self, change: impl FnOnce(&mut Board, &Selection, Option<&str>)) {
        change(&mut self.board, &self.selected, self.group.as_deref());
        self.drop_gone();
        self.commit();
    }

    pub fn can_group(&self) -> bool {
        arrange::can_group(&self.board, &self.selected, self.group.as_deref())
    }

    pub fn can_ungroup(&self) -> bool {
        !arrange::selected_groups(&self.board, &self.selected, self.group.as_deref()).is_empty()
    }

    pub fn set_locked(&mut self, locked: bool) {
        for id in with_parts(&self.board, &self.selected) {
            self.board.change(&id, |element| element.locked = locked);
        }
        if locked {
            self.stop_line();
        }
        self.commit();
    }

    /// Moves what is selected by the arrow keys; `done` when they are lifted.
    pub fn nudge(&mut self, by: Point) {
        let ids: Vec<String> = with_parts(&self.board, &self.selected)
            .into_iter()
            .filter(|id| {
                self.board.get(id).is_some_and(|element| {
                    !element.locked
                        && !(element.is_elbow()
                            && End::BOTH.iter().any(|end| {
                                binding::binding(element, *end)
                                    .is_some_and(|held| !self.selected.contains(&held.element_id))
                            }))
                })
            })
            .collect();
        for id in &ids {
            self.board.change(id, |element| {
                (element.x, element.y) = (element.x + by[0], element.y + by[1])
            });
        }
        for id in &ids {
            binding::follow(&mut self.board, id, &|arrow| {
                ids.iter().any(|id| id == arrow)
            });
        }
        self.keep_near(&ids, Keys::default());
        self.commit();
    }

    /// The two selected elements a text can be put in the other of.
    pub fn bindable_pair(&self) -> Option<(String, String)> {
        let selected = self.selection();
        let [a, b] = selected.as_slice() else {
            return None;
        };
        let (text, shape) = if a.text().is_some() { (a, b) } else { (b, a) };
        (text.text().is_some() && shape.takes_label() && shape.label_id().is_none())
            .then(|| (text.id.clone(), shape.id.clone()))
    }

    pub fn bind_text(&mut self) {
        if let Some((text, shape)) = self.bindable_pair() {
            arrange::bind_text(&mut self.board, &text, &shape);
            self.select([shape]);
            self.commit();
        }
    }

    pub fn has_labels(&self) -> bool {
        self.selection()
            .iter()
            .any(|element| self.board.label(element).is_some())
    }

    pub fn unbind_text(&mut self) {
        for id in self.selected.clone() {
            self.selected
                .extend(arrange::unbind_text(&mut self.board, &id));
        }
        self.commit();
    }

    /// Whether only text is selected, to put a box around.
    pub fn is_all_text(&self) -> bool {
        let selected = self.selection();
        !selected.is_empty() && selected.iter().all(|element| element.text().is_some())
    }

    /// Puts each selected text in a box of its own.
    pub fn wrap_text(&mut self) {
        let mut boxes = Vec::new();
        for id in self.selected.clone() {
            let Some(text) = self.board.get(&id).cloned() else {
                continue;
            };
            let mut shape = self.element(Kind::Rectangle, [text.x - 5., text.y - 5.]);
            shape.width = label::size_to_hold(&shape, text.width);
            shape.height = label::size_to_hold(&shape, text.height);
            (shape.angle, shape.opacity) = (text.angle, 100.);
            (shape.group_ids, shape.frame_id) = (text.group_ids.clone(), text.frame_id.clone());
            shape.bound_elements = text.bound_elements.clone();
            let shape_id = shape.id.clone();
            self.board.insert(shape, Some(&id));
            for bound in &text.bound_elements {
                self.board.change(&bound.id, |arrow| {
                    let Some(line) = arrow.linear_mut() else {
                        return;
                    };
                    for held in [&mut line.start_binding, &mut line.end_binding] {
                        if let Some(held) = held
                            && held.element_id == id
                        {
                            held.element_id = shape_id.clone();
                        }
                    }
                });
            }
            self.board.change(&id, |text| text.bound_elements.clear());
            arrange::bind_text(&mut self.board, &id, &shape_id);
            boxes.push(shape_id);
        }
        self.select(boxes);
        self.commit();
    }

    // Looks.

    /// What a change of looks applies to.
    pub fn targets(&self) -> Vec<&Element> {
        if let Some(writing) = &self.writing {
            return self.board.get(&writing.id).into_iter().collect();
        }
        let selected = &self.selected;
        self.board
            .live()
            .filter(|element| {
                selected.contains(&element.id)
                    || element
                        .container_id()
                        .is_some_and(|id| selected.contains(id))
            })
            .collect()
    }

    /// What the targets that have something all have, what new elements get
    /// when there are none, or nothing when they differ.
    pub fn shared<T: PartialEq>(
        &self,
        get: impl Fn(&Element) -> Option<T>,
        otherwise: T,
    ) -> Option<T> {
        let targets = self.targets();
        let mut found = targets.iter().filter_map(|element| get(element));
        let Some(first) = found.next() else {
            return Some(otherwise);
        };
        found.all(|other| other == first).then_some(first)
    }

    /// Changes how the selection and new elements look; `done` once it is to
    /// be a step of its own.
    pub fn restyle(&mut self, change: &Change, done: bool) {
        self.style.set(change);
        let ids: Vec<String> = self
            .targets()
            .iter()
            .map(|element| element.id.clone())
            .collect();
        for id in ids {
            self.restyle_one(&id, change);
        }
        if done && self.writing.is_none() {
            self.commit();
        }
    }

    fn restyle_one(&mut self, id: &str, change: &Change) {
        if matches!(change, Change::Arrow(_)) {
            self.set_arrow_type(id, change);
            return;
        }
        let height = self.board.get(id).map_or(0., |element| element.height);
        if !self
            .board
            .change(id, |element| style::apply(element, change))
        {
            return;
        }
        let is_text = self
            .board
            .get(id)
            .is_some_and(|element| element.text().is_some());
        if !is_text
            || !matches!(
                change,
                Change::Font(_) | Change::FontSize(_) | Change::Align(_) | Change::Vertical(_)
            )
        {
            return;
        }
        label::refresh(&mut self.board, id);
        let container = self
            .board
            .get(id)
            .and_then(Element::container_id)
            .map(str::to_owned);
        if container.is_none() && matches!(change, Change::FontSize(_)) {
            self.board
                .change(id, |text| text.y += (height - text.height) / 2.);
        }
        for id in [Some(id.to_owned()), container].into_iter().flatten() {
            binding::follow(&mut self.board, &id, &|_| false);
        }
    }

    fn set_arrow_type(&mut self, id: &str, change: &Change) {
        let Some(arrow) = self.board.get(id).filter(|element| element.is_arrow()) else {
            return;
        };
        let was_elbow = arrow.is_elbow();
        self.board.change(id, |arrow| {
            style::apply(arrow, change);
            if arrow.is_elbow() || was_elbow {
                let points = arrow.points().unwrap_or_default();
                let ends = vec![points[0], points[points.len() - 1]];
                line::set_points(arrow, ends);
            }
        });
        self.stop_line();
        for end in End::BOTH {
            binding::rebind(&mut self.board, id, end, self.view.zoom);
        }
        reroute(&mut self.board, id, None);
        label::place(&mut self.board, id);
    }

    /// Makes text larger or smaller by a tenth.
    pub fn step_font(&mut self, larger: bool) {
        let sizes: Vec<(String, f64)> = self
            .targets()
            .iter()
            .filter_map(|element| Some((element.id.clone(), element.text()?.font_size)))
            .collect();
        for (id, size) in sizes {
            let next = if larger { size * 1.1 } else { size / 1.1 }.round().max(1.);
            self.style.font_size = next;
            self.restyle_one(&id, &Change::FontSize(next));
        }
        if self.writing.is_none() {
            self.commit();
        }
    }

    /// Text that wraps goes back to being as wide as it is.
    pub fn stop_wrapping(&mut self) {
        for id in self.selected.clone() {
            self.board.change(&id, |element| {
                if let Some(text) = element.text_mut() {
                    text.auto_resize = true;
                }
            });
            label::refresh(&mut self.board, &id);
        }
        self.commit();
    }

    pub fn copy_style(&mut self) {
        if let Some(first) = self.selection().first() {
            self.copied_style = style::of(first, self.board.label(first));
        }
    }

    pub fn can_paste_style(&self) -> bool {
        !self.copied_style.is_empty()
    }

    pub fn paste_style(&mut self) {
        let ids: Vec<String> = self
            .targets()
            .iter()
            .map(|element| element.id.clone())
            .collect();
        for change in self.copied_style.clone() {
            for id in &ids {
                self.restyle_one(id, &change);
            }
        }
        self.commit();
    }

    // Copying.

    /// What is selected with its labels, to be copied.
    pub fn copied(&self) -> Vec<Element> {
        with_parts(&self.board, &self.selected)
            .iter()
            .filter_map(|id| self.board.get(id))
            .cloned()
            .collect()
    }

    /// Puts copied elements in with their middle at a place on screen.
    pub fn paste(&mut self, elements: Vec<Element>, on_screen: Point) {
        self.finish();
        let elements: Vec<Element> = restore(elements, &Board::default())
            .into_iter()
            .filter(|element| !element.is_deleted)
            .collect();
        let copies = arrange::copies(&elements, None);
        let there = Board::new(copies.clone());
        let bounds = there.bounds_of(there.live());
        if bounds.is_none() {
            return;
        }
        let by = sub(self.view.to_board(on_screen), bounds.center());
        let mut ids = Vec::new();
        for mut copy in copies {
            (copy.x, copy.y) = (copy.x + by[0], copy.y + by[1]);
            if copy.container_id().is_none() {
                ids.push(copy.id.clone());
            }
            self.board.insert(copy, None);
        }
        self.tool = Tool::Select;
        self.group = None;
        self.select(ids);
        self.commit();
    }

    /// Puts pasted text in, wrapped if it is long.
    pub fn paste_text(&mut self, pasted: &str, on_screen: Point) {
        self.finish();
        let pasted = text::normalize(pasted.trim());
        if pasted.is_empty() {
            return;
        }
        let (font, size) = (self.style.font, self.style.font_size);
        let line_height = text::line_height(font);
        let (width, _) = text::measure(&pasted, font, size, line_height);
        let most = (self.view.size[0] * 0.5).clamp(200., 800.) / self.view.zoom.max(1.);
        let id = self.make(
            Kind::Text(Text {
                text: pasted.clone(),
                original_text: pasted,
                font_size: size,
                font_family: font,
                text_align: self.style.align,
                vertical_align: VerticalAlign::Top,
                container_id: None,
                auto_resize: width <= most,
                line_height,
            }),
            self.view.to_board(on_screen),
        );
        self.board.change(&id, |text| text.width = width.min(most));
        label::refresh(&mut self.board, &id);
        self.board.change(&id, |text| {
            (text.x, text.y) = (text.x - text.width / 2., text.y - text.height / 2.);
        });
        self.tool = Tool::Select;
        self.group = None;
        self.select([id]);
        self.commit();
    }

    // What is shown.

    pub fn zoom_by(&mut self, step: f64) {
        let zoom = ((self.view.zoom + step) * 10.).round() / 10.;
        self.zoom_to(zoom);
    }

    pub fn zoom_to(&mut self, zoom: f64) {
        self.view.zoom_at(zoom, scale(self.view.size, 0.5));
    }

    /// Shows everything, or all that is selected.
    pub fn zoom_to_fit(&mut self, selected: bool) {
        let bounds = if selected && !self.selected.is_empty() {
            self.board.bounds_of(self.selection())
        } else {
            self.board.bounds_of(self.board.live())
        };
        self.view.show(bounds);
    }

    /// Whether nothing of the board is in view though there is something.
    pub fn is_out_of_view(&self) -> bool {
        let view = self.view.bounds();
        let mut live = self.board.live().peekable();
        live.peek().is_some() && !live.any(|element| self.board.bounds(element).meets(view))
    }

    /// Runs a caret movement while writing.
    pub fn go(&mut self, go: Go, selecting: bool) {
        self.edit(|writing, rows| writing.go(go, selecting, rows));
    }

    pub fn is_resizing(&self) -> bool {
        matches!(self.gesture, Gesture::Resize { .. })
    }

    pub fn is_turning(&self) -> bool {
        matches!(self.gesture, Gesture::Turn { .. })
    }

    /// Unlocks everything, and selects what was locked.
    pub fn unlock_all(&mut self) {
        let locked: Vec<String> = self
            .board
            .live()
            .filter(|one| one.locked)
            .map(|one| one.id.clone())
            .collect();
        for id in &locked {
            self.board.change(id, |element| element.locked = false);
        }
        self.select(locked);
        self.commit();
    }
}
