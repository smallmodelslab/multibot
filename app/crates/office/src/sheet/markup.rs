//! Workbooks written as a web page's tables, or as Excel's XML of 2003.

use std::collections::HashMap;

use quick_xml::escape::resolve_html5_entity;

use super::{Book, Formats, MOST_COLUMNS, MOST_ROWS, days, is_number, one_line, truth};
use crate::{
    bytes::{DAMAGED, Unreadable},
    numbers,
    xml::{self, Look as _, is_true},
};

pub fn read(text: &str, book: &mut Book) -> Result<(), Unreadable> {
    match xml::parse(text) {
        Ok(document) if document.root_element().name() == "Workbook" => {
            workbook(document.root_element(), book);
            Ok(())
        }
        _ => page(text, book),
    }
}

fn workbook(root: xml::Node, book: &mut Book) {
    let mut names = HashMap::new();
    let mut own = HashMap::new();
    let mut ids = Vec::new();
    for style in root
        .child("Styles")
        .into_iter()
        .flat_map(|node| node.all("Style"))
    {
        let code = style
            .child("NumberFormat")
            .and_then(|node| node.attr("Format"));
        names.insert(style.attr("ID").unwrap_or_default(), ids.len());
        // Above those that are known by a number.
        let id = 1_000 + ids.len() as u32;
        own.insert(id, named(code.unwrap_or_default()).to_owned());
        ids.push(id);
    }
    // What a date is written as when its cell doesn't say.
    let dates = ids.len();
    ids.push(22);
    let formats = Formats::new(&own, &ids, false);
    for sheet in root.all("Worksheet") {
        let is_hidden = sheet
            .at(&["WorksheetOptions", "Visible"])
            .is_some_and(|node| node.words() != "SheetVisible");
        let Some(table) = sheet.child("Table").filter(|_| !is_hidden) else {
            continue;
        };
        book.start(sheet.attr("Name").unwrap_or_default());
        let number = |node: xml::Node, name| node.attr(name)?.parse::<usize>().ok();
        let place = |node: xml::Node, next: usize| {
            number(node, "Index").map_or(next, |index| index.saturating_sub(1))
        };
        let mut column = 0;
        for node in table.all("Column") {
            column = place(node, column);
            let to = column + number(node, "Span").unwrap_or(0).min(MOST_COLUMNS) + 1;
            if node.attr("Hidden").is_some_and(is_true) {
                book.widen(column..to, 0.);
            } else if let Some(points) = node.number("Width") {
                book.widen(column..to, points * 96. / 72.);
            }
            column = to;
        }
        let mut row = 0;
        for node in table.all("Row") {
            row = place(node, row);
            let mut column = 0;
            for cell in node.all("Cell") {
                column = place(cell, column);
                let data = cell.child("Data");
                let words = data.map(xml::Look::words).unwrap_or_default();
                let style = cell
                    .attr("StyleID")
                    .or(node.attr("StyleID"))
                    .and_then(|name| names.get(name).copied());
                let kind = data.and_then(|data| data.attr("Type")).unwrap_or("String");
                let is_plain = |style: &usize| own[&ids[*style]] == "General";
                let style = match kind {
                    "DateTime" => style.filter(|style| !is_plain(style)).unwrap_or(dates),
                    _ => style.unwrap_or(usize::MAX),
                };
                let value = match kind {
                    "Number" => words.trim().parse().ok(),
                    "DateTime" => days(words.trim(), false),
                    _ => None,
                };
                let shown = match value {
                    Some(value) => formats.number(style, value),
                    None if kind == "Boolean" => truth(is_true(words.trim())).into(),
                    None => formats.words(style, &one_line(words)),
                };
                book.put(row, column, shown, value.is_some());
                let more = |name| number(cell, name).unwrap_or(0).min(MOST_ROWS) + 1;
                book.merge(row, column, more("MergeDown"), more("MergeAcross"));
                column += more("MergeAcross");
            }
            row += 1;
        }
    }
}

/// The formats this kind of file knows by name.
fn named(code: &str) -> &str {
    match code {
        "" => "General",
        "General Number" => "General",
        "General Date" => numbers::built_in(22),
        "Long Date" => "dddd, mmmm d, yyyy",
        "Medium Date" => "d-mmm-yy",
        "Short Date" => numbers::built_in(14),
        "Long Time" => "h:mm:ss AM/PM",
        "Medium Time" => "h:mm AM/PM",
        "Short Time" => "h:mm",
        "Currency" => numbers::built_in(8),
        "Euro Currency" => "[$€-2] #,##0.00_);[Red]([$€-2] #,##0.00)",
        "Fixed" => "0.00",
        "Standard" => "#,##0.00",
        "Percent" => "0.00%",
        "Scientific" => "0.00E+00",
        "Yes/No" => "\"Yes\";\"Yes\";\"No\"",
        "True/False" => "\"True\";\"True\";\"False\"",
        "On/Off" => "\"On\";\"On\";\"Off\"",
        code => code,
    }
}

/// All of a page's tables, one below the other, as Excel opens them.
fn page(text: &str, book: &mut Book) -> Result<(), Unreadable> {
    book.start("Sheet1");
    let mut page = Page {
        book,
        row: 0,
        column: 0,
        held: Vec::new(),
        cell: None,
        tables: 0,
    };
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        page.write(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or_default();
        let name = tag
            .split(|character: char| character.is_whitespace() || character == '>')
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        page.tag(&name, tag);
        if matches!(name.as_str(), "script" | "style" | "title") {
            // Not to be read as text, nor as tags.
            let close = format!("</{name}");
            let end = rest
                .char_indices()
                .find(|(at, character)| {
                    *character == '<'
                        && rest[*at..]
                            .get(..close.len())
                            .is_some_and(|it| it.eq_ignore_ascii_case(&close))
                })
                .map_or(rest.len(), |(at, _)| at);
            rest = &rest[end..];
        }
        if page.row > MOST_ROWS {
            break;
        }
    }
    page.end_cell();
    if page.tables == 0 {
        Err(DAMAGED)
    } else {
        Ok(())
    }
}

/// Where a tag ends, past any `>` within quotes.
fn tag_end(text: &str) -> usize {
    let mut quote = None;
    for (at, character) in text.char_indices() {
        match (character, quote) {
            ('>', None) => return at,
            ('"' | '\'', None) if text[..at].trim_end().ends_with('=') => quote = Some(character),
            (_, Some(open)) if character == open => quote = None,
            _ => {}
        }
    }
    text.len()
}

struct Page<'b> {
    book: &'b mut Book,
    row: usize,
    column: usize,
    /// For each column, how many more rows a cell from above reaches into.
    held: Vec<usize>,
    cell: Option<(String, usize, usize)>,
    tables: usize,
}

impl Page<'_> {
    fn write(&mut self, text: &str) {
        let Some((cell, ..)) = &mut self.cell else {
            return;
        };
        let mut words = decoded(text);
        if words.starts_with(char::is_whitespace) && !cell.is_empty() && !cell.ends_with(' ') {
            cell.push(' ');
        }
        let ends = words.ends_with(char::is_whitespace);
        words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        cell.push_str(&words);
        if ends && !words.is_empty() {
            cell.push(' ');
        }
    }

    fn tag(&mut self, name: &str, tag: &str) {
        match name {
            "table" => self.tables += 1,
            "tr" => self.start_row(),
            "td" | "th" => {
                self.end_cell();
                while self.held.get(self.column).is_some_and(|rows| *rows > 0) {
                    self.column += 1;
                }
                let span = |name| {
                    let most = if name == "colspan" { 1_000 } else { MOST_ROWS };
                    value(tag, name).unwrap_or(1).clamp(1, most)
                };
                self.cell = Some((String::new(), span("rowspan"), span("colspan")));
            }
            "/td" | "/th" | "/tr" | "/table" => self.end_cell(),
            "br" | "p" | "/p" | "div" | "/div" | "li" => self.write(" "),
            _ => {}
        }
    }

    fn start_row(&mut self) {
        self.end_cell();
        if self.column > 0 || self.held.iter().any(|rows| *rows > 0) {
            self.row += 1;
            for rows in &mut self.held {
                *rows = rows.saturating_sub(1);
            }
        }
        self.column = 0;
    }

    fn end_cell(&mut self) {
        let Some((text, rows, columns)) = self.cell.take() else {
            return;
        };
        let text = text.trim();
        self.book.put(
            self.row,
            self.column,
            text.to_owned().into(),
            is_number(text),
        );
        self.book.merge(self.row, self.column, rows, columns);
        let to = (self.column + columns).min(MOST_COLUMNS);
        if self.held.len() < to {
            self.held.resize(to, 0);
        }
        self.held[self.column.min(to)..to].fill(rows);
        self.column = to;
    }
}

/// A tag's attribute that is a number, quoted or not.
fn value(tag: &str, name: &str) -> Option<usize> {
    let at = tag.to_ascii_lowercase().find(name)? + name.len();
    let digits: String = tag
        .get(at..)?
        .chars()
        .skip_while(|character| matches!(character, '=' | '"' | '\'' | ' '))
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Text with what stands behind each `&name;` in it.
fn decoded(text: &str) -> String {
    let mut parts = text.split('&');
    let mut whole = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let known = part.split_once(';').and_then(|(name, rest)| {
            let text = match name.strip_prefix('#') {
                Some(code) => {
                    let code = match code.strip_prefix(['x', 'X']) {
                        Some(code) => u32::from_str_radix(code, 16),
                        None => code.parse(),
                    };
                    char::from_u32(code.ok()?)?.to_string()
                }
                None => resolve_html5_entity(name)?.to_owned(),
            };
            Some((text, rest))
        });
        match known {
            Some((text, rest)) => {
                whole.push_str(&text);
                whole.push_str(rest);
            }
            None => {
                whole.push('&');
                whole.push_str(part);
            }
        }
    }
    whole
}
