//! Excel's workbooks, in their binary form.

use std::collections::HashMap;

use gpui::SharedString;

use super::{
    Book, Formats, error, one_line,
    records::{Bytes, small},
    truth,
};
use crate::{
    bytes::{DAMAGED, Unreadable},
    package::Package,
};

pub fn read(package: &Package, book: &mut Book) -> Result<(), Unreadable> {
    let main = package.main("xl/workbook.bin");
    let workbook = package.bytes(&main)?;
    let relations = package.relations(&main);
    let mut is_1904 = false;
    let mut sheets = Vec::new();
    for (kind, mut record) in Records(Bytes(&workbook)) {
        match kind {
            153 => is_1904 = record.u32().is_some_and(|flags| flags & 1 != 0),
            156 => {
                let mut read = || {
                    let state = record.u32()?;
                    record.u32()?;
                    let part = string(&mut record)?;
                    Some((state, part, string(&mut record)?))
                };
                let (state, part, name) = read().ok_or(DAMAGED)?;
                if state == 0 {
                    sheets.push((part, name));
                }
            }
            _ => {}
        }
    }
    let formats = match relations.of_kind("styles") {
        Some(part) => formats(&package.bytes(part)?, is_1904),
        None => Formats::new(&HashMap::new(), &[], is_1904),
    };
    let strings: Vec<SharedString> = match relations.of_kind("sharedStrings") {
        Some(part) => Records(Bytes(&package.all_bytes(part)?))
            .filter(|(kind, _)| *kind == 19)
            .map(|(_, mut record)| {
                record.u8();
                one_line(string(&mut record).unwrap_or_default())
            })
            .collect(),
        None => Vec::new(),
    };
    for (part, name) in sheets {
        let relation = relations.get(&part).ok_or(DAMAGED)?;
        if relation.kind == "worksheet" {
            book.start(&name);
            let bytes = package.all_bytes(&relation.target)?;
            let mut place = (0, 0);
            for (kind, record) in Records(Bytes(&bytes)) {
                // One too short to be read is passed over.
                cell(kind, record, &mut place, &strings, &formats, book);
            }
        }
    }
    Ok(())
}

fn formats(bytes: &[u8], is_1904: bool) -> Formats {
    let mut own = HashMap::new();
    let mut styles = Vec::new();
    // Others come before those cells use.
    let mut is_cells = false;
    for (kind, mut record) in Records(Bytes(bytes)) {
        match kind {
            44 => {
                if let (Some(id), Some(code)) = (record.u16(), string(&mut record)) {
                    own.insert(u32::from(id), code);
                }
            }
            617 => is_cells = true,
            618 => is_cells = false,
            47 if is_cells => {
                record.u16();
                styles.push(record.u16().unwrap_or(0).into());
            }
            _ => {}
        }
    }
    Formats::new(&own, &styles, is_1904)
}

fn cell(
    kind: u32,
    mut record: Bytes,
    (row, next): &mut (usize, usize),
    strings: &[SharedString],
    formats: &Formats,
    book: &mut Book,
) -> Option<()> {
    match kind {
        0 => (*row, *next) = (record.long()?, 0),
        60 => {
            let (from, to) = (record.long()?, record.long()?);
            let width = record.u32()? as f32 / 256.;
            record.u32()?;
            let is_hidden = record.u16()? & 1 != 0;
            book.widen_by_characters(from..to.saturating_add(1), width, is_hidden);
        }
        176 => {
            let (top, bottom) = (record.long()?, record.long()?);
            let (left, right) = (record.long()?, record.long()?);
            book.merge(
                top,
                left,
                bottom.checked_sub(top)?.saturating_add(1),
                right.checked_sub(left)?.saturating_add(1),
            );
        }
        1..=18 | 62 => {
            // A short one doesn't say its column, which is the next.
            let (kind, column) = match kind {
                12..=18 => (kind - 11, *next),
                _ => (kind, record.long()?),
            };
            *next = column + 1;
            let style = (record.u32()? & 0xff_ffff) as usize;
            let number = match kind {
                2 => Some(small(record.u32()?)),
                5 | 9 => Some(record.f64()?),
                _ => None,
            };
            let shown = match kind {
                1 => return Some(()),
                3 | 11 => error(record.u8()?).into(),
                4 | 10 => truth(record.u8()? != 0).into(),
                7 => formats.words(style, strings.get(record.long()?)?),
                6 | 8 => formats.words(style, &one_line(string(&mut record)?)),
                62 => {
                    record.u8()?;
                    formats.words(style, &one_line(string(&mut record)?))
                }
                _ => formats.number(style, number?),
            };
            book.put(*row, column, shown, number.is_some());
        }
        _ => {}
    }
    Some(())
}

/// Text after its length, which may say that there is none.
fn string(record: &mut Bytes) -> Option<String> {
    match record.u32()? {
        u32::MAX => Some(String::new()),
        count => record.wide(count as usize),
    }
}

/// The records of a part: what each is, and what is in it.
struct Records<'a>(Bytes<'a>);

impl Records<'_> {
    /// A number of up to so many bytes, seven bits in each.
    fn number(&mut self, most: u32) -> Option<u32> {
        let mut number = 0;
        for at in 0..most {
            let byte = self.0.u8()?;
            number |= u32::from(byte & 0x7f) << (7 * at);
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some(number)
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = (u32, Bytes<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let kind = self.number(2)?;
        let size = self.number(4)?;
        Some((kind, Bytes(self.0.take(size as usize)?)))
    }
}
