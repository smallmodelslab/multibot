//! A table of commas or tabs, each value as it is written.

use std::{ops::Range, rc::Rc, sync::LazyLock};

use gpui::{
    Bounds, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, fill, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::{
    scroll::{Scrollbar, ScrollbarAxis},
    v_flex,
};
use regex::Regex;

use crate::{theme::ActivePalette as _, ui::muted};

const MOST_ROWS: usize = 20_000;
const HEAD: f32 = 24.;
const SIDE: f32 = 52.;
const ROW: f32 = 24.;
const NARROWEST: f32 = 64.;
const WIDEST: f32 = 320.;

/// A number however its place writes one, with what it is of; not a code that
/// starts with nought.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-+(]?\s*[$€£¥]?\s*[-+]?(\d[\d\s,.']*|\.\d+)([eE][-+]?\d+)?\s*[%€)]?$").unwrap()
});
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0\d").unwrap());

struct Cell {
    text: SharedString,
    number: bool,
}

pub struct Table {
    rows: Vec<Vec<Cell>>,
    columns: usize,
    cut: bool,
}

pub fn read(text: &str, tabs: bool) -> Result<Table, &'static str> {
    // Excel writes semicolons where the comma is a decimal's.
    let first = text.lines().next().unwrap_or_default();
    let count = |letter: char| first.matches(letter).count();
    let between = if tabs || count('\t') > count(',').max(count(';')) {
        b'\t'
    } else if count(';') > count(',') {
        b';'
    } else {
        b','
    };
    let mut rows = Vec::new();
    let mut cut = false;
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(between)
        .from_reader(text.as_bytes());
    for row in reader.records() {
        if rows.len() == MOST_ROWS {
            cut = true;
            break;
        }
        let row = row.map_err(|_| super::DAMAGED)?;
        rows.push(
            row.iter()
                .map(|value| {
                    let value = value.trim();
                    Cell {
                        number: NUMBER.is_match(value) && !CODE.is_match(value),
                        // A cell is one line of its row.
                        text: value.replace(['\n', '\r'], " ").into(),
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    Ok(Table {
        columns: rows.iter().map(Vec::len).max().unwrap_or(0),
        rows,
        cut,
    })
}

/// A column's letters: A to Z, then AA.
fn letters(mut column: usize) -> SharedString {
    let mut letters = Vec::new();
    loop {
        letters.push(b'A' + (column % 26) as u8);
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default().into()
}

pub struct Grid {
    table: Rc<Table>,
    /// Where each column starts, and the last one ends.
    starts: Option<Vec<f32>>,
    scroll: ScrollHandle,
}

impl Grid {
    pub fn new(table: Table, _: &mut Context<Self>) -> Self {
        Self {
            table: Rc::new(table),
            starts: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// As wide as what the first rows say.
    fn measure(&self, window: &Window) -> Vec<f32> {
        let style = window.text_style();
        let mut widest = vec![0f32; self.table.columns];
        for row in self.table.rows.iter().take(100) {
            for (width, cell) in widest.iter_mut().zip(row) {
                if cell.text.is_empty() || *width >= WIDEST {
                    continue;
                }
                let run = style.to_run(cell.text.len());
                let line =
                    window
                        .text_system()
                        .shape_line(cell.text.clone(), px(13.), &[run], None);
                *width = width.max(f32::from(line.width) + 20.);
            }
        }
        let mut at = 0.;
        let mut starts = vec![0.];
        for width in widest {
            at += width.clamp(NARROWEST, WIDEST).ceil();
            starts.push(at);
        }
        starts
    }

    fn seen(starts: &[f32], from: f32, to: f32) -> Range<usize> {
        let first = starts.partition_point(|at| *at <= from).max(1) - 1;
        let last = starts.partition_point(|at| *at < to);
        first..last.min(starts.len() - 1).max(first)
    }
}

impl Render for Grid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let table = self.table.clone();
        if table.rows.is_empty() || table.columns == 0 {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(muted("This sheet is empty.", cx));
        }
        if self.starts.is_none() {
            self.starts = Some(self.measure(window));
        }
        let starts = self.starts.clone().unwrap_or_default();
        let whole = size(
            starts.last().copied().unwrap_or(0.),
            table.rows.len() as f32 * ROW,
        );
        let room = self.scroll.bounds().size;
        // Before it was first drawn, as much as there could be.
        let room = if room.width > px(0.) {
            room
        } else {
            window.viewport_size()
        };
        let offset = self.scroll.offset();
        let (left, top) = (-f32::from(offset.x), -f32::from(offset.y));
        let columns = Self::seen(&starts, left, left + f32::from(room.width));
        let first = (top / ROW).max(0.) as usize;
        let last = ((top + f32::from(room.height)) / ROW).ceil().max(0.) as usize;
        let rows = first.min(table.rows.len())..last.min(table.rows.len());

        let mut cells = Vec::new();
        for index in rows.clone() {
            let row = &table.rows[index];
            // One before the first in sight may reach into it.
            let start = (0..=columns.start.min(row.len().saturating_sub(1)))
                .rev()
                .find(|column| row.get(*column).is_some_and(|cell| !cell.text.is_empty()))
                .unwrap_or(columns.start);
            for column in start..columns.end.min(row.len()) {
                let cell = &row[column];
                if cell.text.is_empty() {
                    continue;
                }
                // Words go on over the empty cells after them.
                let end = if cell.number {
                    column + 1
                } else {
                    (column + 1..table.columns)
                        .find(|next| row.get(*next).is_some_and(|next| !next.text.is_empty()))
                        .unwrap_or(table.columns)
                };
                cells.push(
                    div()
                        .absolute()
                        .left(px(starts[column]))
                        .top(px(index as f32 * ROW))
                        .w(px(starts[end] - starts[column]))
                        .h(px(ROW - 1.))
                        .line_height(px(ROW - 1.))
                        .px_2()
                        .truncate()
                        .when(cell.number, |cell| cell.text_right())
                        .child(cell.text.clone()),
                );
            }
        }
        let border = colors.border;
        let lines = {
            let rows = rows.clone();
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    for index in rows {
                        let at = bounds.origin.y + px((index + 1) as f32 * ROW - 1.);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, at),
                                size(bounds.size.width, px(1.)),
                            ),
                            border,
                        ));
                    }
                },
            )
            .absolute()
            .size_full()
        };
        let mark = |text: SharedString| {
            div()
                .absolute()
                .text_size(px(11.))
                .font_weight(FontWeight::NORMAL)
                .text_color(colors.text_muted)
                .child(text)
        };
        let head = div()
            .absolute()
            .top_0()
            .left(px(SIDE))
            .right_0()
            .h(px(HEAD))
            .overflow_hidden()
            .children(columns.clone().map(|column| {
                mark(letters(column))
                    .left(px(starts[column] - left))
                    .w(px(starts[column + 1] - starts[column]))
                    .line_height(px(HEAD))
                    .text_center()
            }));
        let side = div()
            .absolute()
            .top(px(HEAD))
            .left_0()
            .bottom_0()
            .w(px(SIDE))
            .overflow_hidden()
            .children(rows.map(|index| {
                mark((index + 1).to_string().into())
                    .top(px(index as f32 * ROW - top))
                    .right(px(10.))
                    .line_height(px(ROW - 1.))
            }));
        let wide = px(whole.width).max(room.width);
        let tall: Pixels = px(whole.height);
        v_flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .bg(colors.background_1)
                    .child(head)
                    .child(side)
                    .child(
                        div()
                            .absolute()
                            .top(px(HEAD))
                            .left(px(SIDE))
                            .right_0()
                            .bottom_0()
                            .bg(colors.background_0)
                            .child(
                                div()
                                    .id("grid")
                                    .size_full()
                                    .overflow_scroll()
                                    .track_scroll(&self.scroll)
                                    .child(
                                        div()
                                            .relative()
                                            .w(wide)
                                            .h(tall)
                                            .child(lines)
                                            .children(cells),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(Scrollbar::new(&self.scroll).axis(ScrollbarAxis::Both)),
                            ),
                    ),
            )
            .when(table.cut, |sheet| {
                sheet.child(muted("The first 20,000 rows.", cx).px(px(16.)).py(px(10.)))
            })
    }
}
