//! Spreadsheets, read as the text their cells show.

mod delimited;
mod markup;
mod ods;
mod records;
mod stream;
mod view;
mod xls;
mod xlsb;
mod xlsx;

use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use gpui::SharedString;

use crate::{
    bytes::{self, Unreadable},
    numbers::{self, Format},
    package::Package,
};

pub use view::Sheet;

/// The most rows shown of a sheet.
const MOST_ROWS: usize = 20_000;
const MOST_COLUMNS: usize = 16_384;
/// The most cells kept of a file, as some repeat one without end.
const MOST_CELLS: usize = 3_000_000;

struct Cell {
    column: usize,
    text: SharedString,
    is_number: bool,
}

#[derive(Default)]
struct Grid {
    name: SharedString,
    /// The cells of each row that have any text, in order.
    rows: Vec<Vec<Cell>>,
    columns: usize,
    /// How wide each column is, where the file says so: nothing if it is
    /// hidden.
    widths: Vec<Option<f32>>,
    /// How many rows and columns cells cover that take more than their own
    /// place, by theirs.
    merges: HashMap<(usize, usize), (usize, usize)>,
    /// Whether the file has more rows than are here.
    is_cut: bool,
}

/// The sheets of a file as they are read, one after the other.
struct Book {
    grids: Vec<Grid>,
    room: usize,
}

impl Book {
    fn new() -> Self {
        Self {
            grids: Vec::new(),
            room: MOST_CELLS,
        }
    }

    /// Starts a sheet, which all that follows goes into.
    fn start(&mut self, name: &str) {
        self.grids.push(Grid {
            name: name.replace(['\n', '\r'], " ").into(),
            ..Grid::default()
        });
    }

    /// Puts text in a cell, unless there is no room for more.
    fn put(&mut self, row: usize, column: usize, text: SharedString, is_number: bool) -> bool {
        let Some(grid) = self.grids.last_mut() else {
            return false;
        };
        if text.is_empty() || column >= MOST_COLUMNS {
            return true;
        }
        if row >= MOST_ROWS || self.room == 0 {
            grid.is_cut = true;
            return false;
        }
        self.room -= 1;
        if grid.rows.len() <= row {
            grid.rows.resize_with(row + 1, Vec::new);
        }
        let cells = &mut grid.rows[row];
        let cell = Cell {
            column,
            text,
            is_number,
        };
        match cells.binary_search_by_key(&column, |cell| cell.column) {
            Ok(at) => cells[at] = cell,
            Err(at) => cells.insert(at, cell),
        }
        true
    }

    /// Makes columns as wide as the file says, in pixels, or hides them.
    fn widen(&mut self, columns: Range<usize>, width: f32) {
        // There is more room around the text here.
        let width = if width > 0. {
            width.min(2_000.) + 11.
        } else {
            0.
        };
        let Some(grid) = self.grids.last_mut() else {
            return;
        };
        let columns = columns.start.min(MOST_COLUMNS)..columns.end.min(MOST_COLUMNS);
        if grid.widths.len() < columns.end {
            grid.widths.resize(columns.end, None);
        }
        grid.widths[columns].fill(Some(width));
    }

    /// The same, of a width counted in characters of the file's own font.
    fn widen_by_characters(&mut self, columns: Range<usize>, characters: f32, is_hidden: bool) {
        self.widen(columns, if is_hidden { 0. } else { characters * 7.5 });
    }

    fn merge(&mut self, row: usize, column: usize, rows: usize, columns: usize) {
        if let Some(grid) = self.grids.last_mut()
            && (rows > 1 || columns > 1)
            && row < MOST_ROWS
            && column < MOST_COLUMNS
        {
            grid.merges.insert(
                (row, column),
                (
                    rows.clamp(1, MOST_ROWS - row),
                    columns.clamp(1, MOST_COLUMNS - column),
                ),
            );
        }
    }

    fn finish(mut self) -> Vec<Grid> {
        for grid in &mut self.grids {
            let cells = grid.rows.iter().filter_map(|cells| cells.last());
            grid.columns = cells.map(|cell| cell.column + 1).max().unwrap_or(0);
            // The rest of a merged cell can be empty, even at the sheet's edge.
            let mut rows = grid.rows.len();
            for (&(row, column), &(down, across)) in &grid.merges {
                if grid.rows.get(row).is_some_and(|cells| {
                    cells
                        .binary_search_by_key(&column, |cell| cell.column)
                        .is_ok()
                }) {
                    rows = rows.max(row + down);
                    grid.columns = grid.columns.max(column + across);
                }
            }
            grid.rows.resize_with(rows, Vec::new);
            grid.widths.resize(grid.columns, None);
        }
        self.grids
    }
}

/// How a file's cells write their numbers, by their style.
struct Formats {
    styles: Vec<Rc<Format>>,
    is_1904: bool,
}

impl Formats {
    /// From the formats a file has of its own, and the one of each style.
    fn new(own: &HashMap<u32, String>, styles: &[u32], is_1904: bool) -> Self {
        let mut made: HashMap<u32, Rc<Format>> = HashMap::new();
        let styles = styles
            .iter()
            .map(|id| {
                made.entry(*id)
                    .or_insert_with(|| {
                        let code = own.get(id).map_or(numbers::built_in(*id), String::as_str);
                        Rc::new(Format::new(code))
                    })
                    .clone()
            })
            .collect();
        Self { styles, is_1904 }
    }

    fn number(&self, style: usize, value: f64) -> SharedString {
        match self.styles.get(style) {
            Some(format) => format.show(value, self.is_1904),
            None => numbers::general(value),
        }
        .into()
    }

    fn words(&self, style: usize, words: &SharedString) -> SharedString {
        self.styles
            .get(style)
            .and_then(|format| format.words(words))
            .map_or_else(|| words.clone(), SharedString::from)
    }
}

/// Reads a workbook of any kind, told apart by what is in it.
fn read(bytes: &Arc<[u8]>) -> Result<Vec<Grid>, Unreadable> {
    bytes::refuse_locked(bytes)?;
    let mut book = Book::new();
    if bytes::is_zip(bytes) {
        let package = Package::open(bytes.clone())?;
        if package.has("content.xml") {
            ods::read(&package, &mut book)?;
        } else if package.main("").ends_with(".bin") {
            xlsb::read(&package, &mut book)?;
        } else {
            xlsx::read(&package, &mut book)?;
        }
    } else if bytes::is_compound(bytes) {
        xls::read(&xls::workbook(bytes)?, &mut book)?;
    } else if bytes.first() == Some(&9) && bytes.get(3) == Some(&0) {
        // From before they were put in a container.
        xls::read(bytes, &mut book)?;
    } else {
        // Exports are often a web page or plain text under a workbook's name.
        let text = bytes::decode(bytes)?;
        if text.trim_start().starts_with('<') {
            markup::read(&text, &mut book)?;
        } else {
            delimited::read(&text, None, &mut book);
        }
    }
    Ok(book.finish())
}

/// Reads text whose cells are parted by a sign: this one, or the likeliest.
fn read_delimited(bytes: &[u8], sign: Option<char>) -> Result<Vec<Grid>, Unreadable> {
    let mut book = Book::new();
    delimited::read(&bytes::decode(bytes)?, sign, &mut book);
    Ok(book.finish())
}

/// A place such as `BC12`, as its row and column.
fn place(name: &str) -> Option<(usize, usize)> {
    let digits = name.find(|character: char| character.is_ascii_digit())?;
    let column = name[..digits].bytes().try_fold(0usize, |column, letter| {
        let letter = letter.to_ascii_uppercase();
        (letter.is_ascii_uppercase() && column < 100_000)
            .then(|| column * 26 + usize::from(letter - b'A') + 1)
    })?;
    let row: usize = name[digits..].parse().ok()?;
    Some((row.checked_sub(1)?, column.checked_sub(1)?))
}

/// A date and time such as `2024-01-31T12:00:00`, as days counted from 1900
/// or 1904.
fn days(text: &str, is_1904: bool) -> Option<f64> {
    let (date, time) = text
        .trim_end_matches('Z')
        .split_once('T')
        .unwrap_or((text, ""));
    let mut date = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    if !(1_800..10_000).contains(&year) || !(1..13).contains(&month) || !(1..32).contains(&day) {
        return None;
    }
    // Years start in March here, so that a leap day comes last.
    let (year, month) = if month < 3 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let count = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    let mut days = (count - 693_900) as f64;
    // The 29th of February 1900, which there was none of, is counted too.
    if days < 61. {
        days -= 1.;
    }
    if is_1904 {
        days -= 1_462.;
    }
    let mut part = 1. / 24.;
    for number in time.split(':').filter(|part| !part.is_empty()) {
        days += number.parse::<f64>().ok()? * part;
        part /= 60.;
    }
    Some(days)
}

/// Whether text is a number, with the signs one may come with. One that
/// starts with zeros is a name.
fn is_number(text: &str) -> bool {
    const MONEY: [char; 4] = ['$', '€', '£', '¥'];
    let text = text.trim_end();
    let text = text
        .strip_suffix(['%', '€', ')'])
        .unwrap_or(text)
        .trim_end();
    let text = text
        .strip_prefix(['-', '+', '('])
        .unwrap_or(text)
        .trim_start();
    let text = text.strip_prefix(MONEY).unwrap_or(text).trim_start();
    let text = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (digits, power) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let power = power.strip_prefix(['-', '+']).unwrap_or(power);
    let bare = digits.as_bytes();
    let starts = match bare {
        [b'0', next, ..] => !next.is_ascii_digit(),
        [b'.', next, ..] => next.is_ascii_digit(),
        [first, ..] => first.is_ascii_digit(),
        [] => false,
    };
    starts
        && digits
            .chars()
            .all(|it| it.is_ascii_digit() || it.is_whitespace() || matches!(it, ',' | '.' | '\''))
        && !power.is_empty()
        && power.bytes().all(|it| it.is_ascii_digit())
}

/// What a cell shows whose formula failed.
fn error(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0f => "#VALUE!",
        0x17 => "#REF!",
        0x1d => "#NAME?",
        0x24 => "#NUM!",
        0x2a => "#N/A",
        0x2b => "#GETTING_DATA",
        _ => "#ERROR!",
    }
}

fn truth(is_true: bool) -> &'static str {
    if is_true { "TRUE" } else { "FALSE" }
}

/// Text long parted into lines is drawn on one.
fn one_line(text: String) -> SharedString {
    if text.contains(['\n', '\r', '\t']) {
        text.replace("\r\n", " ")
            .replace(['\n', '\r', '\t'], " ")
            .into()
    } else {
        text.into()
    }
}
