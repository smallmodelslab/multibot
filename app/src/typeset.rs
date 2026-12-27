//! Typeset a self-contained document in the short-lived whiteboard renderer.
//! Only the submitted source and Typst's bundled fonts are available to it.

use anyhow::{Result, bail, ensure};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::Serialize;
use typst::{
    Library, LibraryExt as _, World, WorldExt as _,
    diag::{FileError, FileResult},
    foundations::{Bytes, Datetime, Duration},
    layout::Abs,
    syntax::{FileId, Source},
    text::{Font, FontBook},
    utils::{LazyHash, Scalar},
};
use typst_layout::PagedDocument;
use typst_render::{RenderOptions, render_merged};

struct Document {
    source: Source,
    fonts: Vec<Font>,
    book: LazyHash<FontBook>,
    library: LazyHash<Library>,
}

impl World for Document {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main() {
            Ok(self.source.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    fn file(&self, _: FileId) -> FileResult<Bytes> {
        Err(FileError::AccessDenied)
    }

    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

#[derive(Serialize, serde::Deserialize)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub png: String,
}

/// A document is one movable sheet, including any explicit page breaks. The
/// size on the board is independent of the resolution of this cached image.
pub fn render(source: &str) -> Result<Page> {
    ensure!(!source.trim().is_empty(), "Write some Typst first.");
    ensure!(
        source.len() <= 128 * 1024,
        "Split this into shorter documents."
    );
    let fonts = typst_assets::fonts()
        .flat_map(|data| Font::iter(Bytes::new(data)))
        .collect::<Vec<_>>();
    // The defaults take one line so diagnostics still point at the user's text.
    let source = Source::detached(format!(
        "#set page(width: 360pt, height: auto, margin: 18pt, fill: white);#set text(size: 12pt)\n{source}"
    ));
    let world = Document {
        source,
        book: LazyHash::new(FontBook::from_fonts(&fonts)),
        fonts,
        library: LazyHash::new(Library::default()),
    };
    let pages = match typst::compile::<PagedDocument>(&world).output {
        Ok(document) => document,
        Err(errors) => {
            let first = &errors[0];
            if let Some(line) = world
                .range(first.span)
                .and_then(|span| world.source.lines().byte_to_line(span.start))
            {
                bail!("Typst, line {}: {}", line.max(1), first.message);
            }
            bail!("Typst: {}", first.message);
        }
    };
    let gap = 8.;
    let mut width: f64 = 0.;
    let mut height = gap * pages.pages().len().saturating_sub(1) as f64;
    for page in pages.pages() {
        let size = page.frame.size();
        width = width.max(size.x.to_pt());
        height += size.y.to_pt();
    }
    ensure!(
        (1.0..=4096.).contains(&width)
            && (1.0..=8192.).contains(&height)
            && pages.pages().len() <= 16,
        "Use a smaller page or split this into shorter documents."
    );
    let scale = 3_f64
        .min(8100. / width.max(height))
        .min((12_000_000. / (width * height)).sqrt());
    let options = RenderOptions {
        pixel_per_pt: Scalar::new(scale),
        ..RenderOptions::default()
    };
    let image = render_merged(&pages, &options, Abs::pt(gap), None);
    let bytes = image.encode_png()?;
    ensure!(
        bytes.len() <= 4 * 1024 * 1024,
        "Split this into shorter documents."
    );
    Ok(Page {
        width: image.width(),
        height: image.height(),
        png: BASE64_STANDARD.encode(bytes),
    })
}
