//! What the bot asks the user to do on a screen it uses. Where the screen
//! isn't shown here, on that computer itself for one, they do it there and say
//! when they are done; from another they take it over.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Window};
use multibot_client::protocol::Host;
use serde::Deserialize;

use super::{CardView, Look, Place, frame, hosts};
use crate::ui::Held as _;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Step {
    step: String,
    /// The computer it is on, by name; its host's id for the server the bot
    /// ran on, none for another it reached from there.
    computer: String,
    host_id: Option<String>,
}

pub(super) struct Taking;

/// What a screen is taken over in is still to come to this window.
const TO_COME: &str = "Screens can't be taken over from here yet.";

impl Step {
    fn host<'a>(&self, hosts: &'a [Host]) -> Option<&'a Host> {
        hosts.iter().find(|host| match &self.host_id {
            Some(id) => host.id == *id,
            None => host.name == self.computer,
        })
    }

    /// Whether it is done at its computer itself: the one the user is at, or
    /// one whose screen can't be shown here.
    fn there(&self, host: Option<&Host>) -> bool {
        match host {
            Some(host) => host.this || host.screen.as_deref() != Some("ready"),
            None => self.host_id.is_none(),
        }
    }

    /// Why its screen can't be taken over from here now.
    fn hold(&self, host: Option<&Host>, hosts: &[Host]) -> Option<SharedString> {
        let Some(host) = host.filter(|host| host.online) else {
            return Some(format!("{} isn't online.", self.computer).into());
        };
        let here = hosts.iter().find(|host| host.this);
        here.into_iter()
            .chain([host])
            .find(|host| !host.can("takeover"))
            .map(|old| format!("Update Multibot on {} first.", old.name).into())
            .or(Some(TO_COME.into()))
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
            .action(if this.data.there(host) {
                this.main_button("done", "I'm done", cx, |this, _, cx| {
                    this.decide("done", None, cx);
                })
                .held(hold)
            } else {
                this.main_button("take", "Take over", cx, |_, _, _| {})
                    .held(hold.or_else(|| this.data.hold(host, &hosts)))
            })
            .into_any_element()
    }
}
