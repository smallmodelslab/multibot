//! Lines, set one at a time in the room there is, and strips of them.

use super::{
    Word,
    anchor::Wrap,
    build::{Block, Mark, Note, Paragraph},
    look::{Border, Pitch},
};
use crate::{
    page::{self, Item, Rect},
    text::{Align, Break, End, Stop, Stops, Tab},
};

/// The least room beside something that text is set in.
const LEAST: f32 = 96.;
/// The space around a paragraph that leaves it to Word.
const AUTO: f32 = 14. / 0.75;

/// A column, and the page around it.
pub struct Area {
    pub left: f32,
    pub right: f32,
    pub page: Rect,
    pub margins: Rect,
    /// How far lines are from one another, where they are held to a grid.
    pub grid: Option<f32>,
}

impl Area {
    /// A box or a cell, which is as good as a page of its own.
    pub fn plain(width: f32) -> Self {
        let all = Rect::new(0., 0., width, 1e6);
        Self {
            left: 0.,
            right: width,
            page: all,
            margins: all,
            grid: None,
        }
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }
}

/// What is drawn, and what is drawn under and over it.
#[derive(Clone, Default)]
pub struct Layers {
    pub under: Vec<(i64, Vec<Item>)>,
    pub text: Vec<Item>,
    pub over: Vec<(i64, Vec<Item>)>,
}

impl Layers {
    pub fn add(&mut self, other: Self, x: f32, y: f32) {
        let shift = |(z, items)| (z, page::shift(items, x, y));
        self.under.extend(other.under.into_iter().map(shift));
        self.text.extend(page::shift(other.text, x, y));
        self.over.extend(other.over.into_iter().map(shift));
    }

    pub fn into_items(mut self) -> Vec<Item> {
        self.under.sort_by_key(|(z, _)| *z);
        self.over.sort_by_key(|(z, _)| *z);
        let of = |layer: Vec<(i64, Vec<Item>)>| layer.into_iter().flat_map(|(_, items)| items);
        let mut items: Vec<Item> = of(self.under).collect();
        items.append(&mut self.text);
        items.extend(of(self.over));
        items
    }
}

/// A line of text or a row, that no page breaks inside of.
#[derive(Clone, Default)]
pub struct Piece<'a> {
    /// The space above it, which isn't kept at the top of a page.
    pub before: f32,
    pub height: f32,
    /// Whether it stays with the next.
    pub is_glued: bool,
    pub layers: Layers,
    /// What fills the space above, where that is kept.
    pub gap: Vec<Item>,
    pub notes: Vec<Note<'a>>,
}

pub struct Strip<'a> {
    pub pieces: Vec<Piece<'a>>,
    pub height: f32,
}

impl Strip<'_> {
    pub fn into_layers(self) -> Layers {
        let mut layers = Layers::default();
        let mut y = 0.;
        for piece in self.pieces {
            y += piece.before;
            layers.text.extend(page::shift(piece.gap, 0., y));
            layers.add(piece.layers, 0., y);
            y += piece.height;
        }
        layers
    }

    pub fn into_items(self) -> Vec<Item> {
        self.into_layers().into_items()
    }
}

/// The paragraphs right above and below one.
#[derive(Clone, Copy)]
pub struct Around<'p, 'a> {
    pub above: Option<&'p Paragraph<'a>>,
    pub below: Option<&'p Paragraph<'a>>,
}

impl<'p, 'a> Around<'p, 'a> {
    pub fn of(blocks: &'p [Block<'a>], index: usize) -> Self {
        let paragraph = |index: Option<usize>| match blocks.get(index?)? {
            Block::Paragraph(paragraph) => Some(&**paragraph),
            Block::Table(_) => None,
        };
        Self {
            above: paragraph(index.checked_sub(1)),
            below: paragraph(Some(index + 1)),
        }
    }
}

/// A line that was set.
pub struct Set<'a> {
    pub piece: Piece<'a>,
    /// Where the next one starts, unless this is the last.
    pub next: Option<usize>,
    pub asked: Option<Break>,
}

impl Paragraph<'_> {
    pub fn is_rtl(&self) -> bool {
        self.manner.rtl.unwrap_or(false)
    }

    /// How far it stays from the left and the right of its column.
    fn sides(&self) -> (f32, f32) {
        let (start, end) = (
            self.manner.left.unwrap_or(0.),
            self.manner.right.unwrap_or(0.),
        );
        if self.is_rtl() {
            (end, start)
        } else {
            (start, end)
        }
    }

    fn edges(&self) -> (f32, f32, [Option<Border>; 5]) {
        let first = self.manner.first.unwrap_or(0.).min(0.);
        let (left, right) = self.sides();
        let borders = self.manner.borders();
        if self.is_rtl() {
            (left, right + first, borders)
        } else {
            (left + first, right, borders)
        }
    }

    /// Whether one frame goes around it and another.
    fn is_joined(&self, other: Option<&Self>) -> bool {
        other.is_some_and(|other| {
            self.edges() == other.edges()
                && self.manner.shade.flatten() == other.manner.shade.flatten()
        })
    }

    /// Whether a line of it stays on the page of the next.
    pub fn is_glued(&self, is_first: bool, is_last: bool) -> bool {
        if is_last {
            self.manner.keep_next == Some(true)
        } else {
            self.manner.keep_lines == Some(true) || is_first && self.keeps_pairs()
        }
    }

    /// Whether its last line, too, has another one with it.
    pub fn keeps_pairs(&self) -> bool {
        self.manner.widow != Some(false)
    }
}

impl<'a> Word<'a, '_> {
    /// The space between a paragraph and the one above.
    pub fn gap(&self, above: Option<&Paragraph>, paragraph: &Paragraph) -> f32 {
        let is_alike = above.is_some_and(|above| above.style == paragraph.style);
        let manner = &paragraph.manner;
        let mut before = manner.before.unwrap_or(0.);
        if manner.auto_before == Some(true) {
            before = if above.is_none() || paragraph.is_listed {
                0.
            } else {
                AUTO
            };
        }
        if is_alike && manner.contextual == Some(true) {
            before = 0.;
        }
        let Some(above) = above else {
            return before.max(0.);
        };
        let mut after = Self::after(above);
        if is_alike && above.manner.contextual == Some(true)
            || above.is_listed && paragraph.is_listed && above.manner.auto_after == Some(true)
        {
            after = 0.;
        }
        if self.settings.adds_spaces {
            (before + after).max(0.)
        } else {
            before.max(after).max(0.)
        }
    }

    /// The space under a paragraph that nothing of its kind follows.
    pub fn after(paragraph: &Paragraph) -> f32 {
        if paragraph.manner.auto_after == Some(true) {
            AUTO
        } else {
            paragraph.manner.after.unwrap_or(0.).max(0.)
        }
    }

    /// Sets the line that starts at `at`, with its top at `y`.
    pub fn line(
        &self,
        paragraph: &Paragraph<'a>,
        around: Around<'_, 'a>,
        at: usize,
        y: f32,
        area: &Area,
        blocked: &[Rect],
    ) -> Set<'a> {
        let text = &paragraph.text;
        let manner = &paragraph.manner;
        let is_first = at == 0;
        let is_rtl = paragraph.is_rtl();
        let (indent_left, indent_right) = paragraph.sides();
        let (edge_left, edge_right, [_, top, _, bottom, between]) = paragraph.edges();
        let has_frame = manner.borders().iter().any(Option::is_some);

        // The frame around a paragraph is above its first line.
        let joins_above = paragraph.is_joined(around.above);
        let over = match (is_first, joins_above) {
            (true, false) => top,
            (true, true) if has_frame => between,
            _ => None,
        };
        let head = over.map_or(0., |border| border.space + border.width());

        let mut stops = Stops {
            tabs: paragraph.stops.tabs.clone(),
            every: paragraph.stops.every,
        };
        let room = area.width();
        if !paragraph.spread.is_empty() {
            stops.tabs = paragraph
                .spread
                .iter()
                .map(|kind| Tab {
                    at: match kind {
                        Stop::Center => room / 2.,
                        Stop::Right => room,
                        _ => 0.,
                    },
                    kind: *kind,
                    leader: None,
                })
                .collect();
        }
        // What stands at a stop past the margin is let out over it.
        let past = stops
            .tabs
            .iter()
            .filter(|tab| paragraph.has_tabs && tab.kind != Stop::Left)
            .map(|tab| tab.at)
            .fold(0., f32::max);

        let first = if is_first {
            manner.first.unwrap_or(0.)
        } else {
            0.
        };
        let mut skipped = 0.;
        let (mut height, _, _) = {
            let (ascent, descent, gap) = text.empty_heights();
            (ascent + descent + gap, 0., 0.)
        };
        let mut tries = 0;
        let (line, from, to, baseline) = loop {
            tries += 1;
            let top = y + head + skipped;
            let (left, right) = widest(blocked, (area.left, area.right), (top, top + height));
            if right - left < LEAST.min(room) - 0.5
                && let Some(next) = blocked
                    .iter()
                    .filter(|rect| rect.y < top + height && rect.bottom() > top + 0.01)
                    .map(Rect::bottom)
                    .min_by(f32::total_cmp)
                && tries < 200
            {
                skipped += next - top + 0.02;
                continue;
            }
            let mut from = indent_left + if is_rtl { 0. } else { first };
            let to =
                (area.right - indent_right).min(right) - left - if is_rtl { first } else { 0. };
            let to = to.max(past.min(area.page.right() - left));
            // Some room there has to be.
            if to - from < 4. {
                from = (to - 4.).max(0.);
            }
            let to = to.max(from + 4.);
            let line = text.line(at, from, to, &stops);
            let (tall, baseline) = self.pitch(paragraph, &line, area.grid);
            // Taller than was thought, it may run into something else.
            if tall > height + 0.5 && !blocked.is_empty() && tries < 200 {
                height = tall;
                let now = widest(blocked, (area.left, area.right), (top, top + tall));
                if now != (left, right) {
                    continue;
                }
            }
            height = tall;
            break (line, left + from, left + to, baseline);
        };

        let is_last = match line.end {
            End::Last => true,
            // Nothing is left for the next page but the paragraph's end.
            End::Asked(Break::Page | Break::Column) => line.to >= text.len(),
            _ => false,
        };
        let joins_below = is_last && paragraph.is_joined(around.below);
        let under = bottom.filter(|_| is_last && !joins_below);
        let foot = under.map_or(0., |border| border.space + border.width());
        let mut piece = Piece {
            height: head + skipped + height + foot,
            ..Piece::default()
        };

        let [side_left, _, side_right, _, _] = manner.borders();
        let box_left = area.left + edge_left - side_left.map_or(0., |it| it.space + it.width());
        let box_right = area.right - edge_right + side_right.map_or(0., |it| it.space + it.width());
        let items = &mut piece.layers.text;
        if let Some(shade) = manner.shade.flatten() {
            let across = |y: f32, height: f32| {
                Item::Fill(Rect::new(box_left, y, box_right - box_left, height), shade)
            };
            items.push(across(0., piece.height));
            if is_first && joins_above {
                let gap = self.gap(around.above, paragraph);
                piece.gap.push(across(-gap, gap));
            }
        }
        for (border, x) in [
            (
                side_left,
                box_left + side_left.map_or(0., |it| it.width() / 2.),
            ),
            (
                side_right,
                box_right - side_right.map_or(0., |it| it.width() / 2.),
            ),
        ] {
            let Some(border) = border else {
                continue;
            };
            border.draw((x, 0.), (x, piece.height), items);
            if is_first && joins_above {
                let gap = self.gap(around.above, paragraph);
                border.draw((x, -gap), (x, 0.), &mut piece.gap);
            }
        }
        if let Some(border) = over {
            let y = border.width() / 2.;
            border.draw((box_left, y), (box_right, y), items);
        }
        if let Some(border) = under {
            let y = piece.height - border.width() / 2.;
            border.draw((box_left, y), (box_right, y), items);
        }

        let top = head + skipped;
        let mut align = manner.align.unwrap_or_default();
        if align == Align::Justify
            && line.end == End::Asked(Break::Line)
            && !self.settings.keeps_broken
        {
            align = Align::Spread;
        }
        text.draw(
            &line,
            (from, to),
            top + baseline,
            (top, top + height),
            align,
            items,
        );
        for index in text.marks_in(&line) {
            match &paragraph.marks[index] {
                Mark::Note(note) => piece.notes.push(note.clone()),
                Mark::Place(name) => items.push(Item::Place(name.clone(), (from, top))),
                Mark::Rule(rule) => {
                    let width = (to - from) * rule.part;
                    let x = match rule.align {
                        Align::Center => from + (to - from - width) / 2.,
                        Align::Right => to - width,
                        _ => from,
                    };
                    let y = top + (height - rule.height) / 2.;
                    items.push(Item::Fill(Rect::new(x, y, width, rule.height), rule.color));
                }
                Mark::Float(_) => {}
            }
        }
        Set {
            piece,
            next: (!is_last).then_some(line.to),
            asked: match line.end {
                End::Asked(kind) => Some(kind),
                _ => None,
            },
        }
    }

    /// How tall a line is, and how far down its letters stand.
    fn pitch(
        &self,
        paragraph: &Paragraph,
        line: &crate::text::Line,
        grid: Option<f32>,
    ) -> (f32, f32) {
        let (mut ascent, descent) = (line.gap + line.ascent, line.descent);
        let letters = line.letters.unwrap_or_else(|| {
            // With no letters, it is as tall as the paragraph's own mark.
            let (above, below, gap) = paragraph.text.empty_heights();
            let mark = above + below + gap;
            ascent = ascent.max(mark - descent);
            mark
        });
        let natural = ascent + descent;
        let (mut height, mut baseline) = match paragraph.manner.pitch.unwrap_or(Pitch::Times(1.)) {
            Pitch::Times(times) if times < 1. => (natural * times, ascent * times),
            Pitch::Times(times) => (natural + (times - 1.) * letters, ascent),
            Pitch::AtLeast(least) => {
                let height = natural.max(least);
                (height, height - descent)
            }
            Pitch::Exactly(height) => return (height, height * 0.8),
        };
        if let Some(grid) = grid
            && paragraph.manner.snaps != Some(false)
        {
            let snapped = (height / grid - 0.01).ceil().max(1.) * grid;
            baseline += (snapped - height) / 2.;
            height = snapped;
        }
        (height.max(0.5), baseline)
    }

    /// Stands what is beside a paragraph that starts at `y`.
    pub fn floats(
        &self,
        paragraph: &Paragraph<'a>,
        area: &Area,
        y: f32,
        blocked: &mut Vec<Rect>,
    ) -> Layers {
        let mut layers = Layers::default();
        for mark in &paragraph.marks {
            let Mark::Float(float) = mark else {
                continue;
            };
            let rect = float.stand(area, y);
            blocked.extend(float.blocks(rect));
            let items = page::shift(float.items.clone(), rect.x, rect.y);
            if float.is_behind {
                layers.under.push((float.z, items));
            } else {
                layers.over.push((float.z, items));
            }
        }
        layers
    }

    /// Sets blocks one under the other, with no end to the room.
    pub fn strip(&self, blocks: &[Block<'a>], area: &Area, from: f32) -> Strip<'a> {
        let mut pieces: Vec<Piece<'a>> = Vec::new();
        let mut blocked = Vec::new();
        let mut y = from;
        // How far down what stands beside the text reaches.
        let mut lowest = from;
        for (index, block) in blocks.iter().enumerate() {
            let around = Around::of(blocks, index);
            match block {
                Block::Paragraph(paragraph) => {
                    let before = self.gap(around.above, paragraph);
                    y += before;
                    let mut floats = Some(self.floats(paragraph, area, y, &mut blocked));
                    for mark in &paragraph.marks {
                        if let Mark::Float(float) = mark
                            && float.wrap != Wrap::None
                        {
                            lowest = lowest.max(float.stand(area, y).bottom());
                        }
                    }
                    let mut at = Some(0);
                    let mut is_first = true;
                    while let Some(start) = at {
                        let set = self.line(paragraph, around, start, y, area, &blocked);
                        let mut piece = set.piece;
                        if let Some(floats) = floats.take() {
                            piece.before = before;
                            piece.layers.add(floats, 0., -y);
                        }
                        let is_last = set.next.is_none();
                        piece.is_glued = paragraph.is_glued(is_first, is_last);
                        if is_last
                            && !is_first
                            && paragraph.keeps_pairs()
                            && let Some(last) = pieces.last_mut()
                        {
                            last.is_glued = true;
                        }
                        is_first = false;
                        y += piece.height;
                        pieces.push(piece);
                        at = set.next;
                    }
                }
                Block::Table(table) => {
                    let set = self.set_table(table, area.width());
                    let mut before = around.above.map_or(0., Self::after);
                    for row in 0..set.rows.len() {
                        let mut piece = set.piece(row);
                        let layers = std::mem::take(&mut piece.layers);
                        piece.layers.add(layers, area.left + set.x, 0.);
                        piece.before = std::mem::take(&mut before);
                        y += piece.before + piece.height;
                        pieces.push(piece);
                    }
                }
            }
        }
        let after = match blocks.last() {
            Some(Block::Paragraph(paragraph)) => Self::after(paragraph),
            _ => 0.,
        };
        let rest = after.max(lowest - y);
        if rest > 0.
            && let Some(last) = pieces.last_mut()
        {
            y += rest;
            last.height += rest;
        }
        Strip {
            pieces,
            height: y - from,
        }
    }

    /// The least and the most room some text can use.
    pub fn widths(&self, block: &Block<'a>) -> (f32, f32) {
        match block {
            Block::Paragraph(paragraph) => {
                let (least, most) = paragraph.text.widths();
                let (left, right) = paragraph.sides();
                let first = paragraph.manner.first.unwrap_or(0.);
                let around = left + right;
                (
                    (least + around).max(0.),
                    most + (around + first).max(around.min(0.)) + 1.,
                )
            }
            Block::Table(table) => {
                let width: f32 = self.columns(table, 600.).iter().sum();
                (if table.gives_way() { 0. } else { width }, width)
            }
        }
    }
}

/// The widest stretch between `from` and `to` that nothing stands in.
fn widest(blocked: &[Rect], (from, to): (f32, f32), (top, bottom): (f32, f32)) -> (f32, f32) {
    let mut taken: Vec<(f32, f32)> = blocked
        .iter()
        .filter(|rect| rect.y < bottom - 0.01 && rect.bottom() > top + 0.01)
        .map(|rect| (rect.x, rect.right()))
        .filter(|(left, right)| *left < to && *right > from)
        .collect();
    taken.sort_by(|one, other| one.0.total_cmp(&other.0));
    let mut best = (from, from);
    let mut x = from;
    for (left, right) in taken.into_iter().chain([(to, to)]) {
        if left - x > best.1 - best.0 {
            best = (x, left);
        }
        x = x.max(right);
    }
    best
}
