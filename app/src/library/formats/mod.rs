//! What a file shows by its format: read apart from the window, then a view.

mod email;
mod notebook;
mod pdf;
mod picture;
mod prose;
mod text;

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use futures::channel::oneshot;
use gpui::{
    AnyView, App, AppContext as _, Entity, Focusable, Render, RenderImage, SharedString,
    SvgRenderer, Window,
};
use multibot_office::{Pages, Sheet};

pub use picture::{Beside, Picture, read as read_picture};

use super::kinds::Format;
use crate::{ui::focus_soon, words::bytes};

const DAMAGED: &str = "This file can’t be read. It may be damaged.";
const LOCKED: &str = "This file is locked with a password.";

/// How much of a text there is to read, and of one with marks to draw.
const LONGEST: usize = 2_000_000;
const LONGEST_MARKED: usize = 300_000;

/// How many bytes a format needs of a file.
pub fn needs(format: Format) -> u64 {
    match format {
        Format::Text => LONGEST as u64,
        _ => u64::MAX,
    }
}

/// Text in whichever encoding it is in, which may be cut anywhere.
fn decode(bytes: &[u8]) -> Result<String, &'static str> {
    if let Some((encoding, _)) = Encoding::for_bom(bytes)
        && encoding != UTF_8
    {
        return Ok(encoding.decode(bytes).0.into_owned());
    }
    if bytes.contains(&0) {
        return Err("This file isn’t text.");
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    Ok(match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        // Only its last character was cut.
        Err(error) if error.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
        }
        Err(_) => WINDOWS_1252.decode(bytes).0.into_owned(),
    })
}

/// A file once read.
pub enum Read {
    Picture(Arc<RenderImage>),
    Pdf(pdf::Paper),
    Text(String, Option<SharedString>),
    Markdown(String),
    Html(String),
    /// An Office file, which its view reads.
    Office(Format, Vec<u8>),
    /// Rows as text, with the sign that parts their cells where its name says it.
    Table(Vec<u8>, Option<char>),
    Email(Box<email::Letter>),
    Notebook(Vec<notebook::Cell>),
}

fn read(
    name: &str,
    format: Format,
    data: Vec<u8>,
    size: u64,
    svg: SvgRenderer,
) -> Result<Read, &'static str> {
    match format {
        Format::Image => picture::read(name, data, svg).map(Read::Picture),
        Format::Pdf => pdf::read(data).map(Read::Pdf),
        Format::Markdown if data.len() <= LONGEST_MARKED => decode(&data).map(Read::Markdown),
        Format::Html => decode(&data).map(Read::Html),
        Format::Word | Format::Sheet | Format::Slides => Ok(Read::Office(format, data)),
        Format::Table => {
            let sign = name.to_lowercase().ends_with(".tsv").then_some('\t');
            Ok(Read::Table(data, sign))
        }
        Format::Email => email::read(&data).map(|letter| Read::Email(Box::new(letter))),
        Format::Notebook => notebook::read(&decode(&data)?).map(Read::Notebook),
        _ => {
            let cut = &data[..data.len().min(LONGEST)];
            let note = (size > LONGEST as u64)
                .then(|| format!("The first {} of {}.", bytes(LONGEST as u64), bytes(size)));
            Ok(Read::Text(decode(cut)?, note.map(Into::into)))
        }
    }
}

/// Reads a file on a thread of its own, with room for one that nests deeply. One
/// that brings it down is damaged, and takes nothing with it.
pub fn read_apart(
    name: SharedString,
    format: Format,
    data: Vec<u8>,
    size: u64,
    cx: &App,
) -> impl Future<Output = Result<Read, &'static str>> + use<> {
    let svg = cx.svg_renderer();
    let (done, wait) = oneshot::channel();
    let started = std::thread::Builder::new()
        .name("viewer".into())
        .stack_size(32 << 20)
        .spawn(move || {
            let read = AssertUnwindSafe(|| read(&name, format, data, size, svg));
            done.send(catch_unwind(read).unwrap_or(Err(DAMAGED))).ok();
        });
    async move {
        if started.is_err() {
            return Err(DAMAGED);
        }
        wait.await.unwrap_or(Err(DAMAGED))
    }
}

/// A view that takes the keys as it opens.
fn focused<V: Focusable + Render>(view: Entity<V>, window: &mut Window, cx: &App) -> AnyView {
    focus_soon(view.focus_handle(cx), window);
    view.into()
}

impl Read {
    pub fn show(self, window: &mut Window, cx: &mut App) -> AnyView {
        match self {
            Self::Picture(image) => cx.new(|cx| Picture::new(image, cx)).into(),
            Self::Pdf(paper) => focused(cx.new(|cx| pdf::Pages::new(paper, cx)), window, cx),
            Self::Text(text, note) => cx
                .new(|cx| text::Lines::new(&text, note, window, cx))
                .into(),
            Self::Markdown(text) => cx.new(|cx| prose::Prose::markdown(&text, cx)).into(),
            Self::Html(html) => cx
                .new(|cx| prose::Prose::html(&html, prose::Pictures::default(), cx))
                .into(),
            Self::Office(Format::Word, data) => {
                focused(cx.new(|cx| Pages::word(data, window, cx)), window, cx)
            }
            Self::Office(Format::Slides, data) => {
                focused(cx.new(|cx| Pages::slides(data, window, cx)), window, cx)
            }
            Self::Table(data, sign) => focused(
                cx.new(|cx| Sheet::delimited(data, sign, window, cx)),
                window,
                cx,
            ),
            Self::Office(_, data) => {
                focused(cx.new(|cx| Sheet::workbook(data, window, cx)), window, cx)
            }
            Self::Email(letter) => cx.new(|cx| email::Email::new(*letter, window, cx)).into(),
            Self::Notebook(cells) => cx.new(|cx| notebook::Notebook::new(cells, cx)).into(),
        }
    }
}
