//! The settings: the bot's own, then the servers' and the app's.

mod app;
mod approvals;
mod bot;
mod cloud;
mod computers;
mod connections;
mod csv;
mod email;
mod memory;
mod models;
mod order;
pub mod parts;
mod vault;

use gpui::{
    AnyView, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    linear_color_stop, linear_gradient, px,
};
use gpui_component::v_flex;

use self::{
    app::AppSettings, approvals::Approvals, bot::BotSettings, cloud::Cloud, computers::Computers,
    connections::Connections, email::Email, memory::Memory, models::Models, order::Order,
    vault::VaultSettings,
};
use crate::{store, theme::ActivePalette as _};

pub struct Settings {
    first: Vec<AnyView>,
    cloud: AnyView,
    /// What only a server has.
    server: Vec<AnyView>,
    last: Vec<AnyView>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl Settings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        Self {
            first: vec![
                cx.new(|cx| BotSettings::new(window, cx)).into(),
                cx.new(|cx| Computers::new(window, cx)).into(),
            ],
            cloud: cx.new(|cx| Cloud::new(window, cx)).into(),
            server: vec![
                cx.new(Models::new).into(),
                cx.new(Order::new).into(),
                cx.new(Connections::new).into(),
            ],
            last: vec![
                cx.new(|cx| Approvals::new(scroll.clone(), cx)).into(),
                cx.new(|cx| Memory::new(window, cx)).into(),
                cx.new(|cx| VaultSettings::new(window, cx)).into(),
                cx.new(|cx| Email::new(window, cx)).into(),
                cx.new(AppSettings::new).into(),
            ],
            scroll,
            _subscription: cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        }
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.palette().background_0;
        let cloud = cloud::shown(cx);
        let server = store::state(cx).is_some_and(|state| state.hosts[0].server);
        div()
            .size_full()
            .relative()
            .bg(page)
            .child(
                div()
                    .id("settings")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(720.))
                            .mx_auto()
                            .px_6()
                            .pt(px(56.))
                            .pb(px(48.))
                            .gap(px(28.))
                            .children(
                                self.first
                                    .iter()
                                    .chain(cloud.then_some(&self.cloud))
                                    .chain(server.then_some(&self.server).into_iter().flatten())
                                    .chain(&self.last)
                                    .cloned(),
                            ),
                    ),
            )
            // What scrolls goes under the window's top.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right(px(12.))
                    .h(px(56.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(page, 0.4),
                        linear_color_stop(page.opacity(0.), 1.),
                    )),
            )
    }
}
