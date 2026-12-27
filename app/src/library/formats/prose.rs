//! Markdown and HTML as a document, at a document's size rather than a
//! message's. It loads nothing from elsewhere and runs nothing of its own.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    AppContext as _, Context, Entity, Image, ImageFormat, ImageSource, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, SharedUri, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use gpui_component::text::{TextView, TextViewState};
use regex::Regex;

use super::super::viewer::width;
use crate::{
    links::browse,
    ui::{prose, prose_style},
};

const COLUMN: f32 = 760.;

/// The pictures a document brings with it, by where it says they are.
#[derive(Clone, Default)]
pub struct Pictures(Arc<Mutex<HashMap<SharedString, Arc<Image>>>>);

pub fn image_format(kind: &str) -> Option<ImageFormat> {
    ImageFormat::from_mime_type(kind.split(';').next().unwrap_or_default().trim())
}

fn from_data(url: &str) -> Option<Image> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(',')?;
    let format = image_format(kind)?;
    let data = if kind.ends_with(";base64") {
        let data: String = data.split_whitespace().collect();
        BASE64_STANDARD.decode(data).ok()?
    } else {
        percent(data)
    };
    Some(Image::from_bytes(format, data))
}

fn percent(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    out
}

impl Pictures {
    pub fn insert(&self, url: impl Into<SharedString>, image: Image) {
        self.0.lock().unwrap().insert(url.into(), Arc::new(image));
    }

    /// One it brings, or nothing.
    fn source(&self, url: &SharedUri) -> ImageSource {
        let url: &str = url.as_ref();
        let mut known = self.0.lock().unwrap();
        if let Some(image) = known.get(url) {
            return image.clone().into();
        }
        let image = Arc::new(from_data(url).unwrap_or_else(Image::empty));
        known.insert(url.to_owned().into(), image.clone());
        image.into()
    }
}

/// How a document's text is drawn, here and in the cells of a notebook.
pub fn drawn(state: &Entity<TextViewState>, pictures: &Pictures) -> TextView {
    let pictures = pictures.clone();
    prose(TextView::new(state))
        .selectable(true)
        .style(
            prose_style()
                .paragraph_gap(rems(0.75))
                .heading_font_size(|level, _| match level {
                    1 => px(24.),
                    2 => px(18.),
                    3 => px(15.),
                    _ => px(14.),
                }),
        )
        .image_source(move |url| pictures.source(url))
        .on_link_click(|url, _, _, cx| browse(url, cx))
}

pub struct Prose {
    state: Entity<TextViewState>,
    pictures: Pictures,
    /// Only as much room around it as an email has.
    letter: bool,
}

impl Prose {
    pub fn markdown(text: &str, cx: &mut Context<Self>) -> Self {
        Self {
            state: cx.new(|cx| TextViewState::markdown(text, cx)),
            pictures: Pictures::default(),
            letter: false,
        }
    }

    pub fn html(html: &str, pictures: Pictures, cx: &mut Context<Self>) -> Self {
        // A page's title names its tab in a browser, and isn't on the page.
        static TITLE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?is)<title\b[^>]*>.*?</title\s*>").unwrap());
        let html = TITLE.replace_all(html, "");
        Self {
            state: cx.new(|cx| TextViewState::html(&html, cx)),
            pictures,
            letter: false,
        }
    }

    pub fn letter(mut self) -> Self {
        self.letter = true;
        self
    }
}

/// The room beside a column that is in the middle of the viewer.
pub fn beside(window: &Window) -> Pixels {
    ((width(window) - px(COLUMN)) / 2.).max(px(0.)) + px(32.)
}

impl Render for Prose {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .text_size(px(14.))
            .line_height(gpui::relative(1.6))
            .child(
                drawn(&self.state, &self.pictures)
                    .scrollable(true)
                    .size_full()
                    .map(|text| {
                        if self.letter {
                            text.px(px(20.)).pt(px(8.)).pb(px(20.))
                        } else {
                            text.px(beside(window)).pt(px(28.)).pb(px(48.))
                        }
                    }),
            )
    }
}
