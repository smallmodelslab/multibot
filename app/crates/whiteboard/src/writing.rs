//! Text being written: its caret, and where each place in it is.

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation as _;

use crate::geometry::Bounds;
use crate::scene::{Element, Point, TextAlign};
use crate::text::{self, Line};

/// How far a wrapped text's lines reach in the text as typed.
fn rows(typed: &str, shown: &str) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut at = 0;
    let mut lines = shown.split('\n').peekable();
    while let Some(line) = lines.next() {
        let start = at;
        at = (at + line.len()).min(typed.len());
        while !typed.is_char_boundary(at) {
            at += 1;
        }
        let rest = &typed[at..];
        let Some(next) = lines.peek() else {
            rows.push(start..typed.len());
            break;
        };
        // Spaces a break dropped belong to the line before it.
        let spaces = rest.len() - rest.trim_start_matches([' ', '\u{3000}']).len();
        if let Some(broken) = rest[spaces..].strip_prefix('\n') {
            rows.push(start..at + spaces);
            at = typed.len() - broken.len();
        } else {
            while !typed[at..].starts_with(next)
                && let Some(space) = typed[at..].chars().next().filter(|c| c.is_whitespace())
            {
                at += space.len_utf8();
            }
            rows.push(start..at);
        }
    }
    rows
}

/// A text's lines where they are, from its top left.
pub struct Rows {
    rows: Vec<(Range<usize>, String, Arc<Line>)>,
    size: f64,
    height: f64,
    width: f64,
    align: TextAlign,
}

impl Rows {
    pub fn of(element: &Element) -> Option<Self> {
        let written = element.text()?;
        let typed = &written.original_text;
        let rows = rows(typed, &written.text)
            .into_iter()
            .map(|row| {
                let line = typed[row.clone()].to_owned();
                let shaped = text::line(&line, written.font_family);
                (row, line, shaped)
            })
            .collect();
        Some(Self {
            rows,
            size: written.font_size,
            height: written.font_size * written.line_height,
            width: element.width,
            align: written.text_align,
        })
    }

    pub fn height(&self) -> f64 {
        self.height
    }

    fn left(&self, row: usize) -> f64 {
        let (_, line, shaped) = &self.rows[row];
        let mut width = shaped.width * self.size;
        // Spaces past a wrapped line's end hang over it.
        if width > self.width {
            width = shaped.caret(line.trim_end().len()) * self.size;
        }
        match self.align {
            TextAlign::Left => 0.,
            TextAlign::Center => (self.width - width) / 2.,
            TextAlign::Right => self.width - width,
        }
    }

    pub fn row_of(&self, index: usize) -> usize {
        self.rows
            .iter()
            .rposition(|(row, ..)| row.start <= index)
            .unwrap_or(0)
    }

    /// Where the caret before a byte has its top.
    pub fn caret(&self, index: usize) -> Point {
        let row = self.row_of(index);
        let (range, _, shaped) = &self.rows[row];
        let along = shaped.caret(index.min(range.end) - range.start) * self.size;
        [self.left(row) + along, row as f64 * self.height]
    }

    pub fn index_at(&self, [x, y]: Point) -> usize {
        let last = self.rows.len().saturating_sub(1);
        let row = ((y / self.height).max(0.) as usize).min(last);
        let (range, line, shaped) = &self.rows[row];
        let mut index = shaped.index_at((x - self.left(row)) / self.size, line);
        // The end of a wrapped line is before the space it broke at, for the
        // place after it is the next line's start.
        if row < last && range.end == self.rows[row + 1].0.start {
            index = index.min(line.trim_end().len());
        }
        range.start + index
    }

    /// The boxes a stretch of the text fills.
    pub fn boxes(&self, range: Range<usize>) -> Vec<Bounds> {
        (0..self.rows.len())
            .filter_map(|row| {
                let (own, _, shaped) = &self.rows[row];
                let (from, to) = (range.start.max(own.start), range.end.min(own.end));
                if from > to || from == to && !(range.start < own.start && own.end < range.end) {
                    return None;
                }
                let left = self.left(row);
                let at = |index: usize| left + shaped.caret(index - own.start) * self.size;
                let (a, b) = (at(from), at(to));
                let top = row as f64 * self.height;
                // An empty line within shows a sliver.
                let right = a.max(b).max(a.min(b) + 0.2 * self.size);
                Some(Bounds::new(a.min(b), top, right, top + self.height))
            })
            .collect()
    }

    pub fn row_range(&self, row: usize) -> Range<usize> {
        self.rows.get(row).map_or(0..0, |(range, ..)| range.clone())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

#[derive(Clone, PartialEq)]
struct Moment {
    text: String,
    anchor: usize,
    head: usize,
}

/// A way for the caret to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    RowStart,
    RowEnd,
    Start,
    End,
}

pub struct Writing {
    pub id: String,
    pub text: String,
    /// Where the selection started, and where the caret is.
    pub anchor: usize,
    pub head: usize,
    /// What an input method is still composing.
    pub marked: Option<Range<usize>>,
    /// How tall what it is written in was, to shrink back to.
    pub room: Option<f64>,
    done: Vec<Moment>,
    undone: Vec<Moment>,
    /// Whether the last change was one more character typed.
    typing: bool,
    /// How far along the caret stays while it goes up and down.
    along: Option<f64>,
}

impl Writing {
    pub fn new(id: String, text: String, room: Option<f64>) -> Self {
        let head = text.len();
        Self {
            id,
            text,
            anchor: head,
            head,
            marked: None,
            room,
            done: Vec::new(),
            undone: Vec::new(),
            typing: false,
            along: None,
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn moment(&self) -> Moment {
        Moment {
            text: self.text.clone(),
            anchor: self.anchor,
            head: self.head,
        }
    }

    /// Puts text in place of a stretch, leaving the caret after it.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        let one = range.is_empty() && with.graphemes(true).count() == 1 && with != "\n";
        if !(one && self.typing) && self.marked.is_none() {
            self.done.push(self.moment());
        }
        self.undone.clear();
        self.typing = one;
        self.text.replace_range(range.clone(), with);
        self.head = range.start + with.len();
        self.anchor = self.head;
        self.along = None;
    }

    pub fn insert(&mut self, with: &str) {
        self.replace(self.selection(), &text::normalize(with));
    }

    pub fn undo(&mut self, back: bool) {
        let now = self.moment();
        let (from, to) = if back {
            (&mut self.done, &mut self.undone)
        } else {
            (&mut self.undone, &mut self.done)
        };
        if let Some(moment) = from.pop() {
            to.push(now);
            (self.text, self.anchor, self.head) = (moment.text, moment.anchor, moment.head);
            self.typing = false;
        }
    }

    pub fn select(&mut self, range: Range<usize>) {
        (self.anchor, self.head) = (range.start, range.end);
        self.typing = false;
        self.along = None;
    }

    pub fn place(&mut self, index: usize, selecting: bool) {
        self.head = index;
        if !selecting {
            self.anchor = index;
        }
        self.typing = false;
        self.along = None;
    }

    fn before(&self, index: usize) -> usize {
        self.text[..index]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn after(&self, index: usize) -> usize {
        self.text[index..]
            .graphemes(true)
            .next()
            .map_or(index, |one| index + one.len())
    }

    /// The word, or run of spaces, around a place.
    pub fn word_at(&self, index: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(at, word)| at..at + word.len())
            .find(|word| word.contains(&index) || word.end == index && index == self.text.len())
            .unwrap_or(index..index)
    }

    pub fn target(&self, go: Go, rows: &Rows) -> usize {
        let row = rows.row_of(self.head);
        let range = rows.row_range(row);
        let words = |before: bool| {
            let mut bounds = self
                .text
                .split_word_bound_indices()
                .filter(|(_, word)| !word.trim().is_empty())
                .map(|(at, word)| if before { at } else { at + word.len() });
            if before {
                bounds.take_while(|at| *at < self.head).last().unwrap_or(0)
            } else {
                bounds.find(|at| *at > self.head).unwrap_or(self.text.len())
            }
        };
        match go {
            Go::Left => self.before(self.head),
            Go::Right => self.after(self.head),
            Go::WordLeft => words(true),
            Go::WordRight => words(false),
            Go::Up if row == 0 => 0,
            Go::Down if row + 1 == rows.len() => self.text.len(),
            Go::Up | Go::Down => {
                let [x, y] = rows.caret(self.head);
                let by = if go == Go::Up { -0.5 } else { 1.5 };
                rows.index_at([self.along.unwrap_or(x), y + by * rows.height()])
            }
            Go::RowStart => range.start,
            Go::RowEnd => {
                let next = rows.row_range(row + 1);
                // A wrapped line ends before the space it broke at.
                if row + 1 < rows.len() && next.start == range.end {
                    range.start + self.text[range.clone()].trim_end().len()
                } else {
                    range.end
                }
            }
            Go::Start => 0,
            Go::End => self.text.len(),
        }
    }

    pub fn go(&mut self, go: Go, selecting: bool, rows: &Rows) {
        let selection = self.selection();
        if !selecting && !selection.is_empty() && matches!(go, Go::Left | Go::Right) {
            self.place(
                if go == Go::Left {
                    selection.start
                } else {
                    selection.end
                },
                false,
            );
            return;
        }
        let along = matches!(go, Go::Up | Go::Down)
            .then(|| self.along.unwrap_or_else(|| rows.caret(self.head)[0]));
        self.place(self.target(go, rows), selecting);
        self.along = along;
    }

    /// Removes the selection, or what lies between the caret and a place.
    pub fn delete(&mut self, go: Go, rows: &Rows) {
        let mut range = self.selection();
        if range.is_empty() {
            let to = self.target(go, rows);
            range = self.head.min(to)..self.head.max(to);
        }
        if !range.is_empty() {
            self.replace(range, "");
        }
    }

    /// Moves the selected lines in by four spaces, or out.
    pub fn indent(&mut self, out: bool) {
        const STEP: &str = "    ";
        let selection = self.selection();
        let first = self.text[..selection.start]
            .rfind('\n')
            .map_or(0, |at| at + 1);
        let starts: Vec<usize> = std::iter::once(first)
            .chain(
                self.text[first..selection.end]
                    .match_indices('\n')
                    .map(|(at, _)| first + at + 1),
            )
            .collect();
        self.done.push(self.moment());
        self.undone.clear();
        self.typing = false;
        for at in starts.into_iter().rev() {
            let own = self.text[at..].len() - self.text[at..].trim_start_matches(' ').len();
            let (cut, put) = if out {
                (own.min(STEP.len()), "")
            } else {
                (0, STEP)
            };
            self.text.replace_range(at..at + cut, put);
            for caret in [&mut self.anchor, &mut self.head] {
                if *caret >= at {
                    *caret = (*caret + put.len()).saturating_sub(cut).max(at);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rows;

    #[test]
    fn wrapped_lines_cover_what_was_typed() {
        let typed = "one two  three\n\nfour ";
        assert_eq!(
            rows(typed, "one\ntwo\nthree\n\nfour "),
            [0..4, 4..9, 9..14, 15..15, 16..21]
        );
    }
}
