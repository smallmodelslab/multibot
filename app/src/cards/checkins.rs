//! What the bot's check-ins come to: a routine it thought of, for the user to
//! add or not, and an app that signed them out, to sign in to again.

use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Subscription, Window,
    div, px,
};
use gpui_component::v_flex;
use multibot_client::protocol::{Plugin, Trigger};
use serde::Deserialize;
use serde_json::json;

use super::{CardView, Look, Place, frame};
use crate::{
    routines, store,
    theme::ActivePalette as _,
    ui::{Held as _, strong},
};

#[derive(Deserialize)]
pub(super) struct Routine {
    title: String,
    instructions: String,
    triggers: Vec<Trigger>,
}

pub(super) struct Suggested;

impl Look for Suggested {
    const FEATURE: &'static str = "checkins";
    type Data = Routine;

    fn new(_: &Routine, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let added = this.chose("add");
        let shown = frame()
            .child(v_flex().child(strong(this.data.title.clone())).children(
                this.data.triggers.iter().map(|trigger| {
                    div()
                        .text_size(px(12.5))
                        .text_color(colors.text_secondary)
                        .child(routines::trigger(trigger, None))
                }),
            ))
            .child(div().child(this.data.instructions.clone()));
        if !this.waiting() {
            return shown
                .head(if added {
                    "Suggested routine · Added"
                } else {
                    "Suggested routine · Dismissed"
                })
                .muted(!added)
                .into_any_element();
        }
        shown
            .head("Suggested routine")
            .action(this.declines("dismiss", "Dismiss", cx))
            .action(
                this.main_button("add", "Add", cx, |this, _, cx| {
                    this.decide("add", None, cx);
                })
                .held(this.hold(cx)),
            )
            .into_any_element()
    }
}

#[derive(Deserialize)]
pub(super) struct App {
    name: String,
    slug: String,
    /// It is connected again.
    #[serde(default)]
    back: bool,
}

/// The card asks its server whether the app is back once the sign-in ends, and
/// as it shows when this computer has the app connected, as from Plugins.
pub(super) struct SignedOut {
    connecting: bool,
    looked: bool,
    _watching: Subscription,
}

impl CardView<SignedOut> {
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(state) = store::state(cx) else {
            return;
        };
        let connecting = state.plugins.connecting.contains(&self.data.slug);
        let was = std::mem::replace(&mut self.look.connecting, connecting);
        if !self.waiting() || self.hold(cx).is_some() {
            return;
        }
        if was && !connecting {
            return self.decide("reconnect", None, cx);
        }
        if self.look.looked || !state.plugins.composio {
            return;
        }
        self.look.looked = true;
        #[derive(Deserialize)]
        struct Page {
            plugins: Vec<Plugin>,
        }
        let asked = store::ask::<Page>(
            "plugins",
            json!([{ "connected": true, "cursor": null, "search": self.data.name }]),
            cx,
        );
        cx.spawn(async move |this, cx| {
            // One that fails is asked again the next time the card shows.
            let Ok(page) = asked.await else {
                return;
            };
            this.update(cx, |this, cx| {
                let back = page
                    .plugins
                    .iter()
                    .any(|app| app.slug == this.data.slug && app.status == "connected");
                if back && this.waiting() {
                    this.decide("reconnect", None, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Look for SignedOut {
    const FEATURE: &'static str = "checkins";
    type Data = App;

    fn new(_: &App, _: &Place, _: &mut Window, cx: &mut Context<CardView<Self>>) -> Self {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            this.update(cx, CardView::look).ok();
        });
        Self {
            connecting: false,
            looked: false,
            _watching: cx.observe(&store::store(cx), |this, _, cx| this.look(cx)),
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let App { name, back, .. } = &this.data;
        let bot = this.name();
        let shown = frame()
            .head(if *back {
                format!("{name} · Connected again")
            } else {
                format!("{name} signed out")
            })
            .muted(!this.waiting())
            .child(if *back {
                format!("{bot} can use {name} again.")
            } else {
                format!("{bot} can't use {name} until you sign in again.")
            });
        if !this.waiting() {
            return shown.into_any_element();
        }
        let composio = store::state(cx).is_some_and(|state| state.plugins.composio);
        let hold = this.hold(cx).or_else(|| {
            if !composio {
                Some("Add your Composio key to this computer in Plugins first".into())
            } else if this.look.connecting {
                Some("Finish in your browser".into())
            } else {
                None
            }
        });
        shown
            .action(this.declines("dismiss", "Dismiss", cx))
            .action(
                this.main_button("reconnect", "Reconnect", cx, |this, _, cx| {
                    store::tell("connectPlugin", json!([this.data.slug]), cx);
                })
                .held(hold),
            )
            .into_any_element()
    }
}
