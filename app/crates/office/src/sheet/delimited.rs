//! Text whose cells are parted by a sign. It is shown as written: 007 isn't 7.

use super::{Book, MOST_ROWS, is_number, one_line};

pub fn read(text: &str, book: &mut Book) {
    book.start("Sheet1");
    // Excel's own way to say which sign it is.
    let (sign, text) = match text.strip_prefix("sep=").and_then(|rest| {
        let sign = rest.chars().next()?;
        let rest = &rest[sign.len_utf8()..];
        let rest = rest
            .strip_prefix("\r\n")
            .or(rest.strip_prefix(['\r', '\n']))?;
        Some((sign, rest))
    }) {
        Some(given) => given,
        None => (likely_sign(text), text),
    };
    let (mut row, mut column) = (0, 0);
    let mut cell = String::new();
    let mut is_quoted = false;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if is_quoted {
            match character {
                '"' if characters.next_if_eq(&'"').is_some() => cell.push('"'),
                '"' => is_quoted = false,
                _ => cell.push(character),
            }
            continue;
        }
        let ends_row = matches!(character, '\n' | '\r');
        if character == '"' && cell.is_empty() {
            is_quoted = true;
        } else if character == sign || ends_row {
            put(book, row, column, &mut cell);
            column += 1;
            if ends_row {
                if character == '\r' {
                    characters.next_if_eq(&'\n');
                }
                (row, column) = (row + 1, 0);
                if row > MOST_ROWS {
                    return;
                }
            }
        } else {
            cell.push(character);
        }
    }
    put(book, row, column, &mut cell);
}

fn put(book: &mut Book, row: usize, column: usize, cell: &mut String) {
    let text = one_line(std::mem::take(cell));
    let is_number = is_number(&text);
    book.put(row, column, text, is_number);
}

/// The sign there are most of at the start, outside of quotes.
fn likely_sign(text: &str) -> char {
    let mut counts = [('|', 0), (';', 0), ('\t', 0), (',', 0)];
    let mut is_quoted = false;
    for character in text.chars().take(1_024) {
        if character == '"' {
            is_quoted = !is_quoted;
        } else if !is_quoted
            && let Some((_, count)) = counts.iter_mut().find(|(sign, _)| *sign == character)
        {
            *count += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map_or(',', |(sign, _)| sign)
}
