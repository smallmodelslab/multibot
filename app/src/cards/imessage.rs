//! A text the bot wrote for the user to send from their Messages: to whom,
//! what it says, and whether to send it, then what came of that.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Window};
use gpui_base::SelectableText;
use multibot_client::protocol::{Draft, DraftState, Host, PROTOCOL, command};
use serde_json::{Value, json};

use super::{CardView, Look, Place, frame, hosts};
use crate::{
    store::{self, Key},
    time::{day_month, days_ago, now, time_of},
    toast,
    ui::Held as _,
};

pub(super) struct Texting;

/// What became of a draft, which its card says after who it is to.
fn outcome(draft: &Draft) -> Option<String> {
    match draft.state {
        DraftState::Waiting | DraftState::Failed => None,
        DraftState::NotSent => Some("Not sent".into()),
        DraftState::Sending => Some("Sending".into()),
        DraftState::Unsure => Some("It may not have been sent. Check Messages.".into()),
        DraftState::Sent if days_ago(draft.at, now()) == 0 => {
            Some(format!("Sent {}", time_of(draft.at)))
        }
        DraftState::Sent => Some(format!(
            "Sent {}, {}",
            day_month(draft.at),
            time_of(draft.at)
        )),
    }
}

/// Why it can't be sent now: its Mac sends it.
fn send_hold(draft: &Draft, hosts: &[Host]) -> Option<SharedString> {
    let mac = hosts.iter().find(|host| host.id == draft.host_id);
    Some(match mac {
        None => "The Mac that sends it isn't online.".into(),
        Some(mac) if !mac.online => format!("{} sends it, and isn't online.", mac.name).into(),
        Some(mac) if mac.protocol < PROTOCOL => {
            format!("{} sends it. Update Multibot there.", mac.name).into()
        }
        Some(mac) if !mac.serves => {
            format!("{} sends it. Turn on server mode there.", mac.name).into()
        }
        _ => return None,
    })
}

impl CardView<Texting> {
    fn answer(&mut self, send: bool, cx: &mut Context<Self>) {
        let answered = self.decides(if send { "send" } else { "decline" }, cx);
        let (thread, message, at) = (self.thread().clone(), self.of.message.clone(), self.data.at);
        let args = json!({ "threadId": &*thread, "messageId": &*message, "send": send });
        let done = store::call::<Value>(command("draft.decide", args), cx);
        cx.spawn(async move |_, cx| {
            let done = done.await;
            cx.update(|cx| match done {
                // It says so ahead of the servers, unless it moved on since.
                Ok(_) => store::patch_thread(&thread, cx, |detail| {
                    for each in &mut detail.messages {
                        if *each.id != *message
                            || each.draft.as_ref().is_none_or(|had| had.at != at)
                        {
                            continue;
                        }
                        if let Some(draft) = &mut std::sync::Arc::make_mut(each).draft {
                            draft.state = if send {
                                DraftState::Sending
                            } else {
                                DraftState::NotSent
                            };
                        }
                    }
                }),
                Err(error) => {
                    store::refresh(&Key::Thread(thread), cx);
                    toast::error(&error, cx);
                }
            });
            cx.update(|cx| super::decided(&answered, cx));
        })
        .detach();
    }
}

impl Look for Texting {
    const FEATURE: &'static str = "";
    type Data = Draft;

    fn new(_: &Draft, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let draft = &this.data;
        let head = match outcome(draft) {
            Some(outcome) => format!("iMessage to {} · {outcome}", draft.to),
            None => format!("iMessage to {}", draft.to),
        };
        let shown = frame()
            .head(head)
            .hint(draft.address.clone().filter(|address| *address != draft.to))
            .muted(draft.state == DraftState::NotSent)
            .child(SelectableText::new("text", draft.text.clone()));
        if !draft.undecided() {
            return shown.into_any_element();
        }
        let hosts = hosts(cx);
        let unreachable = !hosts
            .iter()
            .any(|host| host.id == this.of.talk.thread.server);
        let held = unreachable
            .then(|| SharedString::from("The computer running this thread can't be reached."));
        let error = draft.error.as_ref();
        shown
            .error(error.map(|error| format!("Not sent: {error}")))
            .action(
                this.button("decline", "Don't send", cx, |this, _, cx| {
                    this.answer(false, cx);
                })
                .held(held.clone()),
            )
            .action(
                this.main_button(
                    "send",
                    if error.is_some() {
                        "Send again"
                    } else {
                        "Send"
                    },
                    cx,
                    |this, _, cx| this.answer(true, cx),
                )
                .held(held.or_else(|| send_hold(draft, &hosts))),
            )
            .into_any_element()
    }
}
