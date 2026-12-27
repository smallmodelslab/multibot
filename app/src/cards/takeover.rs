//! What the bot asks the user to do on a screen it uses. Where the screen
//! isn't shown here, on that computer itself for one, they do it there and say
//! when they are done; from another they take it over.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Window};
use multibot_client::protocol::Host;

use super::{CardView, Look, Place, frame, hosts};
use crate::{
    screens::{self, Step},
    ui::Held as _,
};

pub(super) struct Taking;

/// Whether a step is done at its computer itself: the one the user is at, or
/// one whose screen can't be shown here.
fn there(step: &Step, host: Option<&Host>) -> bool {
    match host {
        Some(host) => host.this || host.screen.as_deref() != Some("ready"),
        None => step.host_id.is_none(),
    }
}

impl Look for Taking {
    const FEATURE: &'static str = "takeover";
    type Data = Step;

    fn new(_: &Step, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let hosts = hosts(cx);
        let host = this.data.host(&hosts);
        let on = if host.is_some_and(|host| host.this) {
            "On this computer".to_owned()
        } else {
            format!("On {}", this.data.computer)
        };
        let done = this.chose("done");
        let shown = frame().child(this.data.step.clone());
        if !this.waiting() {
            return shown
                .head(format!("{on} · {}", if done { "Done" } else { "Skipped" }))
                .muted(!done)
                .into_any_element();
        }
        let hold = this.hold(cx);
        shown
            .head(on)
            .action(this.declines("skip", "Skip", cx))
            .action(if there(&this.data, host) {
                this.main_button("done", "I'm done", cx, |this, _, cx| {
                    this.decide("done", None, cx);
                })
                .held(hold)
            } else {
                let held = screens::hold(&this.data.computer, host, &hosts);
                let host = host.cloned();
                this.main_button("take", "Take over", cx, move |this, window, cx| {
                    if let Some(host) = host.clone() {
                        let (thread, card) = (this.thread().clone(), this.of.card.id.clone());
                        screens::open(thread, host, Some(card), true, window, cx);
                    }
                })
                .held(hold.or(held))
            })
            .into_any_element()
    }
}
