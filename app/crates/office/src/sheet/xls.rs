//! Excel's workbooks from before 2007, back to the first.

use std::{
    collections::HashMap,
    io::{Cursor, Read as _},
    sync::Arc,
};

use encoding_rs::{Encoding, WINDOWS_1252};
use gpui::SharedString;

use super::{
    Book, Formats, error, one_line,
    records::{Bytes, small, utf16},
    truth,
};
use crate::bytes::{DAMAGED, LOCKED, Unreadable};

/// What a cell's formula came to is text, in the next record.
const TEXT_FOLLOWS: u64 = 0xffff_0000_0000_0000;

/// The workbook inside a file, which has a small file system of its own.
pub fn workbook(bytes: &Arc<[u8]>) -> Result<Vec<u8>, Unreadable> {
    let mut file = cfb::CompoundFile::open(Cursor::new(bytes.clone())).map_err(|_| DAMAGED)?;
    let path = ["workbook", "book"]
        .iter()
        .find_map(|name| {
            file.read_root_storage()
                .find(|entry| entry.is_stream() && entry.name().eq_ignore_ascii_case(name))
                .map(|entry| entry.path().to_owned())
        })
        .ok_or(DAMAGED)?;
    let mut workbook = Vec::new();
    file.open_stream(path)
        .map_err(|_| DAMAGED)?
        .take(bytes.len() as u64)
        .read_to_end(&mut workbook)
        .map_err(|_| DAMAGED)?;
    Ok(workbook)
}

pub fn read(bytes: &[u8], book: &mut Book) -> Result<(), Unreadable> {
    let mut reader = Reader {
        version: 0,
        encoding: WINDOWS_1252,
        strings: Vec::new(),
        formats: Formats::new(&HashMap::new(), &[], false),
    };
    let sheets = reader.globals(bytes)?;
    for (at, name) in sheets {
        book.start(&name);
        reader.sheet(bytes.get(at..).ok_or(DAMAGED)?, book);
    }
    Ok(())
}

struct Reader {
    /// 2 to 5, or 8 for all since 1997.
    version: u8,
    /// What letters of one byte are in.
    encoding: &'static Encoding,
    strings: Vec<SharedString>,
    formats: Formats,
}

impl Reader {
    /// What all sheets share. Returns where each that is shown starts, and its
    /// name.
    fn globals(&mut self, bytes: &[u8]) -> Result<Vec<(usize, String)>, Unreadable> {
        let mut sheets = Vec::new();
        let mut own = HashMap::new();
        let mut styles = Vec::new();
        let mut is_1904 = false;
        let mut is_sheet = false;
        for (index, record) in Records::new(bytes).enumerate() {
            let mut data = Bytes(record.data);
            match record.kind {
                0x0009 | 0x0209 | 0x0409 | 0x0809 if index == 0 => {
                    let version = data.u16().ok_or(DAMAGED)?;
                    self.version = match record.kind >> 8 {
                        0 => 2,
                        2 => 3,
                        4 => 4,
                        _ if version >= 0x600 => 8,
                        _ => 5,
                    };
                    is_sheet = data.u16() != Some(5);
                }
                _ if index == 0 => return Err(DAMAGED),
                // The end, unless the sheet is all there is.
                0x000a if !is_sheet => break,
                0x002f => return Err(LOCKED),
                0x0042 => self.encoding = encoding(data.u16().unwrap_or(0)),
                0x0022 => is_1904 = data.u16() == Some(1),
                0x041e => {
                    let id = data.u16().map(u32::from);
                    let width = if self.version < 8 { 1 } else { 2 };
                    if let (Some(id), Some(code)) = (id, self.string(&mut data, width)) {
                        own.insert(id, code);
                    }
                }
                // Here a format's number is how many come before it.
                0x001e | 0x021e => {
                    if let Some(code) = self.string(&mut data, 1) {
                        own.insert(own.len() as u32, code);
                    }
                }
                0x00e0 => {
                    data.u16();
                    styles.push(data.u16().unwrap_or(0).into());
                }
                0x0243 | 0x0443 => {
                    data.u8();
                    styles.push(data.u8().unwrap_or(0).into());
                }
                0x0085 => {
                    let at = data.long().ok_or(DAMAGED)?;
                    let is_hidden = data.u8().unwrap_or(0) & 3 != 0;
                    // Others hold a chart, or macros.
                    let is_grid = data.u8() == Some(0);
                    let name = self.string(&mut data, 1).unwrap_or_default();
                    if is_grid && !is_hidden {
                        sheets.push((at, name));
                    }
                }
                0x00fc => self.strings = shared(bytes, record.at),
                _ => {}
            }
        }
        if self.version == 2 {
            // Whose cells name their format themselves.
            styles = (0..own.len() as u32).collect();
        }
        self.formats = Formats::new(&own, &styles, is_1904);
        if is_sheet {
            sheets = vec![(0, "Sheet1".into())];
        }
        Ok(sheets)
    }

    fn sheet(&self, bytes: &[u8], book: &mut Book) {
        let mut waiting = None;
        // Charts on the sheet stand within it.
        let mut deep = 0;
        for record in Records::new(bytes) {
            match record.kind {
                0x0009 | 0x0209 | 0x0409 | 0x0809 => deep += 1,
                0x000a if deep <= 1 => return,
                0x000a => deep -= 1,
                // One too short to be read is passed over.
                _ if deep == 1 => {
                    self.record(record.kind, Bytes(record.data), &mut waiting, book);
                }
                _ => {}
            }
        }
    }

    fn record(
        &self,
        kind: u16,
        mut data: Bytes,
        waiting: &mut Option<(usize, usize, usize)>,
        book: &mut Book,
    ) -> Option<()> {
        match kind {
            0x007d => {
                let (from, to) = (data.short()?, data.short()?);
                let width = f32::from(data.u16()?) / 256.;
                data.u16()?;
                let is_hidden = data.u16()? & 1 != 0;
                book.widen_by_characters(from..to + 1, width, is_hidden);
            }
            0x0024 => {
                let (from, to) = (data.u8()?.into(), usize::from(data.u8()?));
                book.widen_by_characters(from..to + 1, f32::from(data.u16()?) / 256., false);
            }
            0x00e5 => {
                for _ in 0..data.u16()? {
                    let (top, bottom) = (data.short()?, data.short()?);
                    let (left, right) = (data.short()?, data.short()?);
                    book.merge(
                        top,
                        left,
                        bottom.checked_sub(top)? + 1,
                        right.checked_sub(left)? + 1,
                    );
                }
            }
            0x0207 | 0x0007 => {
                let (row, column, style) = waiting.take()?;
                let width = if self.version < 3 { 1 } else { 2 };
                let text = one_line(self.string(&mut data, width)?);
                book.put(row, column, self.formats.words(style, &text), false);
            }
            0x00bd => {
                let row = data.short()?;
                let mut column = data.short()?;
                // The last column's number comes after the cells.
                while data.0.len() >= 6 {
                    let style = data.short()?;
                    let number = small(data.u32()?);
                    book.put(row, column, self.formats.number(style, number), true);
                    column += 1;
                }
            }
            0x0002..=0x0006 | 0x0203..=0x0206 | 0x0406 | 0x027e | 0x00fd | 0x00d6 => {
                let (row, column) = (data.short()?, data.short()?);
                let style = if self.version == 2 {
                    usize::from(data.take(3)?[1] & 0x3f)
                } else {
                    data.short()?
                };
                let number = |value| (self.formats.number(style, value), true);
                let words = |text| (self.formats.words(style, &one_line(text)), false);
                let (text, is_number) = match kind {
                    0x0002 => number(data.u16()?.into()),
                    0x0003 | 0x0203 => number(data.f64()?),
                    0x027e => number(small(data.u32()?)),
                    0x00fd => {
                        let shared = self.strings.get(data.long()?)?;
                        (self.formats.words(style, shared), false)
                    }
                    0x0004 => words(self.string(&mut data, 1)?),
                    0x0204 | 0x00d6 => words(self.string(&mut data, 2)?),
                    0x0005 | 0x0205 => {
                        let value = data.u8()?;
                        let is_error = data.u8()? != 0;
                        let text = if is_error {
                            error(value)
                        } else {
                            truth(value != 0)
                        };
                        (text.into(), false)
                    }
                    _ => {
                        let result = data.f64()?;
                        let bits = result.to_bits();
                        let value = (bits >> 16) as u8;
                        match bits as u8 {
                            _ if bits < TEXT_FOLLOWS => number(result),
                            0 => {
                                *waiting = Some((row, column, style));
                                return None;
                            }
                            1 => (truth(value != 0).into(), false),
                            2 => (error(value).into(), false),
                            _ => return None,
                        }
                    }
                };
                book.put(row, column, text, is_number);
            }
            _ => {}
        }
        Some(())
    }

    /// Text after its length, which takes one byte or two.
    fn string(&self, data: &mut Bytes, width: usize) -> Option<String> {
        let count = if width == 1 {
            data.u8()?.into()
        } else {
            data.short()?
        };
        if self.version < 8 {
            return Some(self.encoding.decode(data.take(count)?).0.into_owned());
        }
        if data.u8()? & 1 != 0 {
            data.wide(count)
        } else {
            Some(narrow(data.take(count)?))
        }
    }
}

/// Letters whose upper byte is left out, as it is nothing.
fn narrow(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

/// The texts cells share, from a record that goes on in those after it.
fn shared(bytes: &[u8], at: usize) -> Vec<SharedString> {
    let mut parts = Records::new(&bytes[at..]).enumerate();
    let mut next = || {
        let (index, record) = parts.next()?;
        (index == 0 || record.kind == 0x003c).then_some(Bytes(record.data))
    };
    let mut strings = Vec::new();
    let Some(mut data) = next() else {
        return strings;
    };
    data.take(4);
    let count = data.long().unwrap_or(0);
    let mut read = || {
        if data.0.is_empty() {
            data = next()?;
        }
        let mut left = data.short()?;
        let mut flags = data.u8()?;
        let runs = if flags & 8 != 0 { data.short()? } else { 0 };
        let more = if flags & 4 != 0 { data.long()? } else { 0 };
        let mut text = String::new();
        loop {
            let width = 1 + usize::from(flags & 1);
            let here = left.min(data.0.len() / width);
            let letters = data.take(here * width)?;
            text.push_str(&if width == 2 {
                utf16(letters)
            } else {
                narrow(letters)
            });
            left -= here;
            if left == 0 {
                break;
            }
            // What is left of it says anew how wide its letters are.
            data = next()?;
            flags = data.u8()?;
        }
        // How it looks, and is pronounced.
        let mut rest = runs * 4 + more;
        while rest > data.0.len() {
            rest -= data.0.len();
            data = next()?;
        }
        data.take(rest)?;
        Some(one_line(text))
    };
    while strings.len() < count
        && let Some(string) = read()
    {
        strings.push(string);
    }
    strings
}

struct Record<'a> {
    kind: u16,
    data: &'a [u8],
    at: usize,
}

struct Records<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Records<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut rest = Bytes(self.bytes.get(self.at..)?);
        let kind = rest.u16()?;
        let size = rest.short()?;
        let record = Record {
            kind,
            data: rest.take(size)?,
            at: self.at,
        };
        self.at += 4 + size;
        Some(record)
    }
}

fn encoding(page: u16) -> &'static Encoding {
    use encoding_rs::*;
    match page {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        866 => IBM866,
        10_000 | 0x8000 => MACINTOSH,
        10_007 => X_MAC_CYRILLIC,
        65_001 => UTF_8,
        _ => WINDOWS_1252,
    }
}
