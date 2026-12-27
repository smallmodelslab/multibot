//! What a tool gave the bot, which opens whole.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde::Deserialize;

use super::{CardView, Look, Place};
use crate::{
    library::open_result,
    theme::ActivePalette as _,
    ui::{IconName, icon, strong},
};

#[derive(Deserialize)]
pub(super) struct Given {
    title: String,
    text: String,
    format: String,
}

pub(super) struct Found;

impl Look for Found {
    const FEATURE: &'static str = "library";
    type Data = Given;

    fn new(_: &Given, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let lines = this.data.text.trim().split('\n').count();
        let (count, one, mark) = if this.data.format == "csv" {
            (lines - 1, "row", IconName::Sheet)
        } else {
            (lines, "line", IconName::FileText)
        };
        let plural = if count == 1 { "" } else { "s" };
        h_flex()
            .id("result")
            .gap(px(10.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                let Given {
                    title,
                    text,
                    format,
                } = &this.data;
                open_result(title, text, format, window, cx);
            }))
            .child(
                div()
                    .text_color(colors.text_secondary)
                    .child(icon(mark).size(px(20.))),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(strong(this.data.title.clone()).truncate())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text_muted)
                            .child(format!("{count} {one}{plural}")),
                    ),
            )
            .into_any_element()
    }
}
