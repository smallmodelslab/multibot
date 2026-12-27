//! Everything the bot made, was sent and links to.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window};
use gpui_component::v_flex;

use crate::{store, theme::ActivePalette as _, ui::muted};

pub struct Library {
    _subscriptions: Vec<Subscription>,
}

impl Library {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            _subscriptions: vec![cx.observe(&store::store(cx), |_, _, cx| cx.notify())],
        }
    }
}

impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.palette().background_0)
            .items_center()
            .justify_center()
            .child(muted("Library", cx))
    }
}
