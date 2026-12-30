//! A Jupyter notebook: its words, its code with how often it ran in the
//! margin, and what that gave under it.

use std::{collections::HashMap, sync::LazyLock};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Image, IntoElement, ListAlignment, ListState,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, img, list,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_base::SelectableText;
use gpui_component::{ActiveTheme as _, scroll::Scrollbar, text::TextViewState, v_flex};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

use super::{
    DAMAGED,
    prose::{Pictures, beside, drawn, image_format},
};
use crate::theme::ActivePalette as _;

/// The parts of <https://nbformat.readthedocs.io> that are drawn. Text is a
/// string or its lines.
#[derive(Deserialize)]
struct Written {
    cells: Vec<WrittenCell>,
}

#[derive(Deserialize)]
struct WrittenCell {
    cell_type: String,
    execution_count: Option<u64>,
    #[serde(default)]
    outputs: Vec<WrittenOutput>,
    #[serde(default)]
    source: Value,
}

#[derive(Deserialize)]
struct WrittenOutput {
    #[serde(default)]
    output_type: String,
    #[serde(default)]
    data: HashMap<String, Value>,
    #[serde(default)]
    text: Value,
    #[serde(default)]
    ename: String,
    #[serde(default)]
    evalue: String,
    #[serde(default)]
    traceback: Vec<String>,
}

pub struct Cell {
    marked: bool,
    source: String,
    count: Option<u64>,
    outputs: Vec<Output>,
}

enum Output {
    Picture(Arc<Image>),
    Html(String),
    Markdown(String),
    Error(String),
    Text(String),
}

fn join(lines: &Value) -> String {
    match lines {
        Value::String(text) => text.clone(),
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// Text without the colours a terminal would draw.
fn plain(text: &str) -> String {
    static COLORS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;?]*[A-Za-z]").unwrap());
    COLORS.replace_all(text, "").into_owned()
}

/// What code gave comes in several forms, of which the richest is drawn.
fn richest(output: &WrittenOutput) -> Output {
    let of = |kind: &str| output.data.get(kind).map(join);
    for kind in [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/svg+xml",
    ] {
        let (Some(data), Some(format)) = (of(kind), image_format(kind)) else {
            continue;
        };
        let bytes = if kind == "image/svg+xml" {
            Some(data.into_bytes())
        } else {
            let data: String = data.split_whitespace().collect();
            BASE64_STANDARD.decode(data).ok()
        };
        if let Some(bytes) = bytes {
            return Output::Picture(Arc::new(Image::from_bytes(format, bytes)));
        }
    }
    if let Some(html) = of("text/html") {
        Output::Html(html)
    } else if let Some(text) = of("text/markdown") {
        Output::Markdown(text)
    } else if output.output_type == "error" {
        Output::Error(plain(&if output.traceback.is_empty() {
            format!("{}: {}", output.ename, output.evalue)
        } else {
            output.traceback.join("\n")
        }))
    } else {
        let text = match &output.text {
            Value::Null => of("text/plain").unwrap_or_default(),
            text => join(text),
        };
        Output::Text(plain(text.trim_end()))
    }
}

pub fn read(text: &str) -> Result<Vec<Cell>, &'static str> {
    let written: Written = serde_json::from_str(text).map_err(|_| DAMAGED)?;
    Ok(written
        .cells
        .iter()
        .map(|cell| Cell {
            marked: cell.cell_type == "markdown",
            source: join(&cell.source),
            count: cell.execution_count,
            outputs: cell.outputs.iter().map(richest).collect(),
        })
        .collect())
}

/// One part under another, as drawn.
enum Part {
    Marked(Entity<TextViewState>),
    Code(SharedString, Option<u64>),
    Picture(Arc<Image>),
    /// Set in, as what code gave is.
    Given(Entity<TextViewState>),
    Error(SharedString),
    Text(SharedString),
}

pub struct Notebook {
    parts: Vec<Part>,
    list: ListState,
    pictures: Pictures,
}

impl Notebook {
    pub fn new(cells: Vec<Cell>, cx: &mut Context<Self>) -> Self {
        let mut parts = Vec::new();
        for cell in cells {
            if cell.marked {
                parts.push(Part::Marked(
                    cx.new(|cx| TextViewState::markdown(&cell.source, cx)),
                ));
                continue;
            }
            parts.push(Part::Code(
                cell.source.trim_end().to_owned().into(),
                cell.count,
            ));
            parts.extend(cell.outputs.into_iter().map(|output| match output {
                Output::Picture(image) => Part::Picture(image),
                Output::Html(html) => Part::Given(cx.new(|cx| TextViewState::html(&html, cx))),
                Output::Markdown(text) => {
                    Part::Given(cx.new(|cx| TextViewState::markdown(&text, cx)))
                }
                Output::Error(text) => Part::Error(text.into()),
                Output::Text(text) => Part::Text(text.into()),
            }));
        }
        Self {
            list: ListState::new(parts.len(), ListAlignment::Top, px(800.)),
            parts,
            pictures: Pictures::default(),
        }
    }

    fn part(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.palette();
        let mono = cx.theme().mono_font_family.clone();
        let code = |text: &SharedString| {
            div()
                .font_family(mono.clone())
                .text_size(px(12.))
                .line_height(relative(1.5))
                .child(SelectableText::new(("words", index), text.clone()))
        };
        let Some(part) = self.parts.get(index) else {
            return div().into_any_element();
        };
        let gives = !matches!(part, Part::Marked(_) | Part::Code(..));
        let follows = matches!(
            self.parts.get(index + 1),
            Some(next) if !matches!(next, Part::Marked(_) | Part::Code(..))
        );
        let part = match part {
            Part::Marked(state) => div()
                .text_size(px(14.))
                .line_height(relative(1.6))
                .child(drawn(state, &self.pictures, cx)),
            Part::Code(source, count) => div()
                .relative()
                .bg(colors.background_1)
                .rounded(px(8.))
                .px(px(14.))
                .py(px(10.))
                .child(code(source))
                .children(count.map(|count| {
                    div()
                        .absolute()
                        .top(px(10.))
                        .left(px(-38.))
                        .w(px(30.))
                        .text_right()
                        .font_family(mono.clone())
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .text_color(colors.text_muted)
                        .child(count.to_string())
                })),
            Part::Picture(image) => div().child(
                div()
                    .max_w_full()
                    .bg(gpui::white())
                    .child(img(image.clone()).max_w_full()),
            ),
            Part::Given(state) => div().child(drawn(state, &self.pictures, cx)),
            Part::Error(text) => div()
                .rounded(px(8.))
                .px(px(14.))
                .py(px(10.))
                .bg(colors.red.opacity(0.1))
                .text_color(colors.red)
                .child(code(text)),
            Part::Text(text) => div().child(code(text)),
        };
        // The numbers in the margin need their room in a narrow window.
        let side = beside(window).max(px(48.));
        div()
            .w_full()
            .px(side)
            .when(index == 0, |part| part.pt(px(28.)))
            .pb(px(if follows { 10. } else { 18. }))
            .when(index + 1 == self.parts.len(), |part| part.pb(px(48.)))
            .child(part.when(gives, |part| part.mx(px(14.))))
            .into_any_element()
    }
}

impl Render for Notebook {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, index: usize, window, cx| this.part(index, window, cx)),
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.list)),
            )
    }
}
