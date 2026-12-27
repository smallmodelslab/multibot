//! Excel's workbooks, as XML.

use std::{collections::HashMap, io::BufRead};

use gpui::SharedString;
use quick_xml::events::Event;

use super::{
    Book, Formats, days, one_line, place,
    stream::{Stream, attribute, collect},
    truth,
};
use crate::{
    bytes::{DAMAGED, Unreadable},
    package::Package,
    xml::{self, Look as _, is_true},
};

pub fn read(package: &Package, book: &mut Book) -> Result<(), Unreadable> {
    let main = package.main("xl/workbook.xml");
    let text = package.text(&main)?;
    let document = xml::parse(&text)?;
    let workbook = document.root_element();
    let relations = package.relations(&main);
    let is_1904 = workbook
        .child("workbookPr")
        .and_then(|node| node.attr("date1904"))
        .is_some_and(is_true);
    let formats = match relations.of_kind("styles") {
        Some(part) => formats(&package.text(part)?, is_1904)?,
        None => Formats::new(&HashMap::new(), &[], is_1904),
    };
    let strings = match relations.of_kind("sharedStrings") {
        Some(part) => package.stream(part, strings)?,
        None => Vec::new(),
    };
    let sheets = workbook.child("sheets").ok_or(DAMAGED)?;
    for sheet in sheets.all("sheet") {
        let relation = sheet.relation("id").and_then(|id| relations.get(id));
        if let Some(relation) = relation
            && relation.kind == "worksheet"
            && sheet.attr("state").is_none_or(|state| state == "visible")
        {
            book.start(sheet.attr("name").unwrap_or_default());
            package.stream(&relation.target, |source| {
                cells(source, &strings, &formats, book)
            })?;
        }
    }
    Ok(())
}

fn formats(text: &str, is_1904: bool) -> Result<Formats, Unreadable> {
    let document = xml::parse(text)?;
    let root = document.root_element();
    let id = |text: Option<&str>| text.and_then(|text| text.parse::<u32>().ok());
    let own = root
        .child("numFmts")
        .into_iter()
        .flat_map(|node| node.all("numFmt"))
        .filter_map(|node| {
            Some((
                id(node.attr("numFmtId"))?,
                node.attr("formatCode")?.to_owned(),
            ))
        })
        .collect();
    let styles: Vec<u32> = root
        .child("cellXfs")
        .into_iter()
        .flat_map(|node| node.all("xf"))
        .map(|node| id(node.attr("numFmtId")).unwrap_or(0))
        .collect();
    Ok(Formats::new(&own, &styles, is_1904))
}

/// The texts cells share.
fn strings(source: &mut dyn BufRead) -> Result<Vec<SharedString>, Unreadable> {
    let mut stream = Stream::new(source);
    let mut strings = Vec::new();
    let mut text = String::new();
    let (mut is_in, mut is_aside) = (false, false);
    loop {
        match stream.next()? {
            Event::Eof => return Ok(strings),
            Event::Start(tag) => match tag.local_name().as_ref() {
                "si" => text.clear(),
                "t" => is_in = !is_aside,
                // How the text before it is pronounced.
                "rPh" => is_aside = true,
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                "si" => strings.push(one_line(unescape(&text))),
                "t" => is_in = false,
                "rPh" => is_aside = false,
                _ => {}
            },
            event if is_in => collect(&event, &mut text),
            _ => {}
        }
    }
}

fn cells(
    source: &mut dyn BufRead,
    strings: &[SharedString],
    formats: &Formats,
    book: &mut Book,
) -> Result<(), Unreadable> {
    let mut stream = Stream::new(source);
    // Where the next one is, unless it says so.
    let (mut row, mut column) = (0, 0);
    let (mut kind, mut style) = (None::<String>, 0);
    let mut text = String::new();
    let (mut is_in, mut is_aside) = (false, false);
    loop {
        match stream.next()? {
            Event::Eof => return Ok(()),
            Event::Start(tag) => {
                let number =
                    |name| attribute(&tag, name).and_then(|text| text.parse::<usize>().ok());
                match tag.local_name().as_ref() {
                    "row" => {
                        row = number("r")
                            .and_then(|row| row.checked_sub(1))
                            .unwrap_or(row);
                        column = 0;
                    }
                    "c" => {
                        if let Some(at) = attribute(&tag, "r").and_then(|name| place(&name)) {
                            (row, column) = at;
                        }
                        kind = attribute(&tag, "t");
                        style = number("s").unwrap_or(0);
                        text.clear();
                    }
                    "v" | "t" => is_in = !is_aside,
                    "rPh" => is_aside = true,
                    "col" => {
                        let width = attribute(&tag, "width").and_then(|text| xml::number(&text));
                        let is_hidden = attribute(&tag, "hidden").is_some_and(|it| is_true(&it));
                        if let (Some(from), Some(to)) = (number("min"), number("max"))
                            && (width.is_some() || is_hidden)
                        {
                            let columns = from.saturating_sub(1)..to.max(from);
                            book.widen_by_characters(columns, width.unwrap_or(0.), is_hidden);
                        }
                    }
                    "mergeCell" => {
                        let area = attribute(&tag, "ref").unwrap_or_default();
                        if let Some((from, to)) = area.split_once(':')
                            && let (Some(from), Some(to)) = (place(from), place(to))
                            && from.0 <= to.0
                            && from.1 <= to.1
                        {
                            book.merge(from.0, from.1, to.0 - from.0 + 1, to.1 - from.1 + 1);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                "v" | "t" => is_in = false,
                "rPh" => is_aside = false,
                "row" => row += 1,
                "c" => {
                    let is_number = matches!(kind.as_deref(), None | Some("n" | "d"));
                    let shown = match kind.as_deref() {
                        _ if text.is_empty() => SharedString::default(),
                        Some("s") => text
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|at| strings.get(at))
                            .map(|words| formats.words(style, words))
                            .unwrap_or_default(),
                        Some("str" | "inlineStr") => {
                            formats.words(style, &one_line(unescape(&text)))
                        }
                        Some("b") => truth(is_true(text.trim())).into(),
                        Some("e") => text.trim().to_owned().into(),
                        Some("d") => days(text.trim(), formats.is_1904).map_or_else(
                            || text.trim().to_owned().into(),
                            |days| formats.number(style, days),
                        ),
                        _ => text
                            .trim()
                            .parse()
                            .map(|value| formats.number(style, value))
                            .unwrap_or_default(),
                    };
                    book.put(row, column, shown, is_number);
                    column += 1;
                }
                _ => {}
            },
            event if is_in => collect(&event, &mut text),
            _ => {}
        }
    }
}

/// Characters XML has no way to hold are written `_x000D_`.
fn unescape(text: &str) -> String {
    let mut parts = text.split("_x");
    let mut whole = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let code = part
            .get(..5)
            .and_then(|code| code.strip_suffix('_'))
            .and_then(|code| u32::from_str_radix(code, 16).ok())
            .and_then(char::from_u32);
        match code {
            Some(character) => {
                whole.push(character);
                whole.push_str(&part[5..]);
            }
            None => {
                whole.push_str("_x");
                whole.push_str(part);
            }
        }
    }
    whole
}
