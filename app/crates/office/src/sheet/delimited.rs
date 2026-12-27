//! Text whose cells are parted by a sign. It is shown as written: 007 isn't 7.

use super::{Book, MOST_ROWS, is_number, one_line};

/// Reads it by the sign its name says parts them, if it does.
pub fn read(text: &str, sign: Option<char>, book: &mut Book) {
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
        None => (sign.unwrap_or_else(|| likely_sign(text)), text),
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

/// The sign that parts most of the first rows alike, outside of quotes. Of two,
/// it is the comma that numbers and words have too.
fn likely_sign(text: &str) -> char {
    const SIGNS: [char; 4] = [',', ';', '|', '\t'];
    let mut rows = Vec::new();
    let mut row = [0; SIGNS.len()];
    let mut is_quoted = false;
    for character in text.chars().take(100_000) {
        if character == '"' {
            is_quoted = !is_quoted;
        } else if is_quoted {
        } else if matches!(character, '\n' | '\r') {
            rows.push(std::mem::take(&mut row));
            if rows.len() == 20 {
                break;
            }
        } else if let Some(sign) = SIGNS.iter().position(|sign| *sign == character) {
            row[sign] += 1;
        }
    }
    rows.push(row);
    let alike = |sign: usize| {
        let same = |row: &[usize; SIGNS.len()]| {
            let count = row[sign];
            rows.iter()
                .filter(|other| count > 0 && other[sign] == count)
                .count()
        };
        rows.iter().map(same).max()
    };
    (0..SIGNS.len())
        .max_by_key(|sign| alike(*sign))
        .map_or(',', |sign| SIGNS[sign])
}

#[cfg(test)]
mod tests {
    use super::likely_sign;

    #[test]
    fn a_sign_is_told_from_what_cells_say() {
        for (text, sign) in [
            ("id,notes\n1,a; b; c; d\n2,e; f\n", ','),
            ("price;change\r\n1,50;0,25\r\n2,10;0,05\r\n", ';'),
            (
                "Sales; first quarter\nmonth,sum\nJanuary,10\nMarch,12\n",
                ',',
            ),
            ("name\tnotes\nAda\tred, green, blue\nBob\tred, blue\n", '\t'),
        ] {
            assert_eq!(likely_sign(text), sign, "{text}");
        }
    }
}
