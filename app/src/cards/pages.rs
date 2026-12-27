//! A page in the conversation, which opens it. Each change to it shows
//! another, so one before says that a later one is below.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, tooltip::Tooltip, v_flex};
use serde::Deserialize;

use super::{CardView, Look, Place};
use crate::{
    pages, store,
    theme::ActivePalette as _,
    ui::{IconName, icon, strong},
};

#[derive(Deserialize)]
pub(super) struct Made {
    page: String,
    title: String,
}

pub(super) struct Page;

impl CardView<Page> {
    fn updated(&self, cx: &mut Context<Self>) -> bool {
        let Some(detail) = store::thread(self.thread(), cx) else {
            return false;
        };
        let mut after = detail
            .messages
            .iter()
            .skip_while(|message| *message.id != *self.of.message)
            .skip(1);
        after.any(|message| {
            message.cards.iter().any(|card| {
                card.kind == "page" && card.data["page"].as_str() == Some(&self.data.page)
            })
        })
    }
}

impl Look for Page {
    const FEATURE: &'static str = "pages";
    type Data = Made;

    fn new(_: &Made, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let all = pages::all(this.thread(), cx);
        let page = all
            .as_ref()
            .and_then(|all| all.iter().find(|page| page.id == this.data.page));
        let gone = all.is_some() && page.is_none();
        let why = this
            .hold(cx)
            .or_else(|| gone.then(|| SharedString::from("This page was deleted.")));
        let title = page.map_or(&this.data.title, |page| &page.title).clone();
        let (thread, id) = (
            this.thread().clone(),
            SharedString::from(this.data.page.clone()),
        );
        let updated = this.updated(cx);
        h_flex()
            .id("page")
            .gap(px(10.))
            .child(icon(IconName::FileChartColumn).text_color(colors.text_secondary))
            .child(
                v_flex()
                    .min_w_0()
                    .child(strong(title).truncate())
                    .when(updated, |card| {
                        card.child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.text_muted)
                                .child("Updated below"),
                        )
                    }),
            )
            .map(|card| match why {
                Some(why) => card
                    .opacity(0.5)
                    .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)),
                None => card
                    .cursor_pointer()
                    .on_click(move |_, _, cx| pages::open(&thread, &id, cx)),
            })
            .into_any_element()
    }
}
