//! A thread's details, beside its conversation: the computer it runs on, its
//! library, and what the user sets of it.

use gpui::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

use crate::{
    nav::go,
    store,
    talk::{self, Talk},
    theme::{ActivePalette as _, SEMIBOLD},
    ui::{IconName, icon_button},
};

pub const WIDTH: f32 = 340.;

pub struct Details {
    talk: Talk,
    _subscriptions: Vec<Subscription>,
}

impl Details {
    pub fn new(talk: Talk, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            talk,
            _subscriptions: vec![cx.observe(&store::store(cx), |this: &mut Self, _, cx| {
                if let Some(talk) = talk::talk(&this.talk.id, cx) {
                    this.talk = talk;
                }
                cx.notify();
            })],
        }
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.palette().background_1)
            .child(
                h_flex().justify_end().p_2().child(
                    icon_button("close-details", IconName::X, "Close")
                        .on_click(|_, _, cx| go(cx, |nav| nav.details = false)),
                ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(self.talk.avatar("details-avatar", 72.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(SEMIBOLD)
                            .child(self.talk.title.clone()),
                    ),
            )
    }
}
