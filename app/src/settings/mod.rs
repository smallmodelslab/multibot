//! The app's and the servers' settings.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window};
use gpui_component::v_flex;

use crate::{store, theme::ActivePalette as _, ui::muted};

pub struct Settings {
    _subscriptions: Vec<Subscription>,
}

impl Settings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            _subscriptions: vec![cx.observe(&store::store(cx), |_, _, cx| cx.notify())],
        }
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.palette().background_0)
            .items_center()
            .justify_center()
            .child(muted("Settings", cx))
    }
}
