//! What a tool gave the bot, which opens whole.

use anyhow::Result;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use multibot_client::connect::data_folder;
use serde::Deserialize;

use super::{CardView, Look, Place};
use crate::{
    theme::ActivePalette as _,
    toast,
    ui::{IconName, icon, strong},
};

#[derive(Deserialize)]
pub(super) struct Given {
    title: String,
    text: String,
    format: String,
}

pub(super) struct Found;

impl CardView<Found> {
    /// Writes it to a file of its own, as the threads' files that aren't on
    /// this computer have, for the app that shows such files.
    fn open(&self, cx: &mut Context<Self>) {
        let ending = match self.data.format.as_str() {
            "markdown" => "md",
            "csv" => "csv",
            "json" => "json",
            _ => "txt",
        };
        let name: String = self
            .data
            .title
            .chars()
            .map(|letter| match letter {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
                _ if letter.is_control() => '-',
                _ => letter,
            })
            .collect();
        let folder = data_folder()
            .join("opened")
            .join("results")
            .join(&self.of.card.id);
        let text = self.data.text.clone();
        let written = cx.background_spawn(async move {
            std::fs::create_dir_all(&folder)?;
            let path = folder.join(format!("{name}.{ending}"));
            std::fs::write(&path, text)?;
            Result::<_>::Ok(path)
        });
        cx.spawn(async move |_, cx| {
            let written = written.await;
            cx.update(|cx| match written {
                Ok(path) => cx.open_with_system(&path),
                Err(error) => toast::error(&error, cx),
            });
        })
        .detach();
    }
}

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
            .on_click(cx.listener(|this, _, _, cx| this.open(cx)))
            .child(
                div()
                    .text_color(colors.text_secondary)
                    .child(icon(mark).size_5()),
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
