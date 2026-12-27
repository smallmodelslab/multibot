//! OpenDocument spreadsheets, whose cells hold the text they show.

use std::{collections::HashMap, io::BufRead};

use gpui::SharedString;
use quick_xml::events::{BytesStart, Event};

use super::{
    Book, MOST_COLUMNS, MOST_ROWS, one_line,
    stream::{Stream, attribute, collect},
};
use crate::{
    bytes::{LOCKED, Unreadable},
    numbers::general,
    package::Package,
};

pub fn read(package: &Package, book: &mut Book) -> Result<(), Unreadable> {
    let manifest = package.text("META-INF/manifest.xml").unwrap_or_default();
    if manifest.contains("encryption-data") {
        return Err(LOCKED);
    }
    package.stream("content.xml", |source| tables(source, book))
}

#[derive(Default)]
struct Cell {
    text: String,
    /// What it shows if there is no text.
    value: String,
    is_number: bool,
    /// How many columns in a row it stands in.
    times: usize,
    rows: usize,
    columns: usize,
}

impl Cell {
    fn new(tag: &BytesStart) -> Self {
        let kind = attribute(tag, "value-type").unwrap_or_default();
        let value = attribute(
            tag,
            match kind.as_str() {
                "string" => "string-value",
                "date" => "date-value",
                "time" => "time-value",
                "boolean" => "boolean-value",
                _ => "value",
            },
        )
        .unwrap_or_default();
        Self {
            text: String::new(),
            value: value.parse().map_or(value, general),
            is_number: !matches!(kind.as_str(), "" | "string" | "boolean"),
            times: count(tag, "number-columns-repeated").min(MOST_COLUMNS),
            rows: count(tag, "number-rows-spanned"),
            columns: count(tag, "number-columns-spanned"),
        }
    }
}

fn count(tag: &BytesStart, name: &str) -> usize {
    attribute(tag, name)
        .and_then(|text| text.parse().ok())
        .unwrap_or(1)
        .max(1)
}

fn tables(source: &mut dyn BufRead, book: &mut Book) -> Result<(), Unreadable> {
    let mut stream = Stream::new(source);
    let mut style = String::new();
    let mut widths: HashMap<String, f32> = HashMap::new();
    let mut hidden: Vec<String> = Vec::new();

    // How many tables what is read is in: one in a cell is left out.
    let mut deep = 0;
    let mut is_shown = false;
    let (mut row, mut rows) = (0usize, 1);
    let (mut column, mut columns) = (0, 0);
    let mut filled: Vec<(usize, SharedString, bool)> = Vec::new();
    let mut cell: Option<Cell> = None;
    // How far inside the cell, whose own paragraphs alone are its text.
    let mut inside = 0;
    let mut is_in = false;
    loop {
        match stream.next()? {
            Event::Eof => return Ok(()),
            Event::Start(tag) => {
                if let Some(cell) = &mut cell {
                    inside += 1;
                    match tag.local_name().as_ref() {
                        "p" | "h" if inside == 1 => {
                            if !cell.text.is_empty() {
                                cell.text.push(' ');
                            }
                            is_in = true;
                        }
                        "s" if is_in => {
                            let count = count(&tag, "c").min(1_000);
                            cell.text.extend(std::iter::repeat_n(' ', count));
                        }
                        "tab" | "line-break" if is_in => cell.text.push(' '),
                        _ => {}
                    }
                    continue;
                }
                match tag.local_name().as_ref() {
                    "style" => style = attribute(&tag, "name").unwrap_or_default(),
                    "table-column-properties" => {
                        let width = attribute(&tag, "column-width");
                        if let Some(width) = width.as_deref().and_then(length) {
                            widths.insert(style.clone(), width);
                        }
                    }
                    "table-properties"
                        if attribute(&tag, "display").as_deref() == Some("false") =>
                    {
                        hidden.push(style.clone());
                    }
                    "table" => {
                        deep += 1;
                        if deep == 1 {
                            is_shown = attribute(&tag, "style-name")
                                .is_none_or(|style| !hidden.contains(&style));
                            if is_shown {
                                book.start(&attribute(&tag, "name").unwrap_or_default());
                            }
                            (row, columns) = (0, 0);
                        }
                    }
                    "table-column" if deep == 1 && is_shown => {
                        let to = columns + count(&tag, "number-columns-repeated").min(MOST_COLUMNS);
                        let is_hidden =
                            attribute(&tag, "visibility").is_some_and(|it| it != "visible");
                        let width = attribute(&tag, "style-name")
                            .and_then(|style| widths.get(&style).copied());
                        if is_hidden {
                            book.widen(columns..to, 0.);
                        } else if let Some(width) = width {
                            book.widen(columns..to, width);
                        }
                        columns = to.min(MOST_COLUMNS);
                    }
                    "table-row" if deep == 1 => {
                        rows = count(&tag, "number-rows-repeated");
                        column = 0;
                    }
                    "table-cell" if deep == 1 && is_shown => {
                        cell = Some(Cell::new(&tag));
                        inside = 0;
                    }
                    "covered-table-cell" if deep == 1 => {
                        column += count(&tag, "number-columns-repeated").min(MOST_COLUMNS);
                    }
                    _ => {}
                }
            }
            Event::End(tag) => {
                if inside > 0 {
                    inside -= 1;
                    is_in &= inside > 0;
                    continue;
                }
                match tag.local_name().as_ref() {
                    "table" => deep -= 1,
                    "table-row" if deep == 1 => {
                        let to = row.saturating_add(rows).min(MOST_ROWS + 1);
                        'rows: for row in row..to {
                            for (column, text, is_number) in &filled {
                                if !book.put(row, *column, text.clone(), *is_number) {
                                    break 'rows;
                                }
                            }
                        }
                        filled.clear();
                        row = row.saturating_add(rows);
                    }
                    "table-cell" => {
                        let Some(cell) = cell.take() else {
                            continue;
                        };
                        let text = one_line(if cell.text.is_empty() {
                            cell.value
                        } else {
                            cell.text
                        });
                        if !text.is_empty() {
                            for column in column..(column + cell.times).min(MOST_COLUMNS) {
                                filled.push((column, text.clone(), cell.is_number));
                            }
                        }
                        book.merge(row, column, cell.rows, cell.columns);
                        column += cell.times;
                    }
                    _ => {}
                }
            }
            event if is_in => {
                if let Some(cell) = &mut cell {
                    collect(&event, &mut cell.text);
                }
            }
            _ => {}
        }
    }
}

/// A length such as `2.26cm`, in pixels.
fn length(text: &str) -> Option<f32> {
    let unit = text.find(|character: char| character.is_ascii_alphabetic())?;
    let scale = match &text[unit..] {
        "cm" => 96. / 2.54,
        "mm" => 96. / 25.4,
        "in" => 96.,
        "pt" => 96. / 72.,
        "pc" => 16.,
        "px" => 1.,
        _ => return None,
    };
    Some(text[..unit].parse::<f32>().ok()? * scale)
}
