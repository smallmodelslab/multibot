//! Who calls a routine's webhook, where, and the secret they prove themselves
//! with: ours to copy, or theirs to paste.

use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    button::Button,
    h_flex,
    input::{InputEvent, InputState},
};
use multibot_client::protocol::{Webhook, command};
use serde_json::json;

use super::mono;
use crate::{
    settings::parts::{copy, hidden, input, pick},
    store::{self, Key},
    ui::{Held as _, IconName, boxed, icon_button, muted, quiet_button, section},
};

/// A kind of sender, as `packages/webhooks` checks each.
pub struct Sender {
    id: &'static str,
    pub label: &'static str,
    /// What its secret is called.
    secret: &'static str,
    /// Whether the webhook makes the secret, not the sender.
    ours: bool,
    setup: &'static str,
}

const SENDERS: [Sender; 5] = [
    Sender {
        id: "bearer",
        label: "Any (Bearer key)",
        secret: "Key",
        ours: true,
        setup: "Send it as Authorization: Bearer <key>.",
    },
    Sender {
        id: "github",
        label: "GitHub",
        secret: "Secret",
        ours: true,
        setup: "In GitHub's webhook settings, paste these as the Payload URL and the Secret, with content type application/json.",
    },
    Sender {
        id: "stripe",
        label: "Stripe",
        secret: "Signing secret",
        ours: false,
        setup: "In Stripe, add the URL as a webhook endpoint, then paste its signing secret here.",
    },
    Sender {
        id: "slack",
        label: "Slack",
        secret: "Signing secret",
        ours: false,
        setup: "Paste your Slack app's signing secret (Basic Information) here and save it, then, once this routine no longer says not registered yet, add the URL as its Event Subscriptions Request URL.",
    },
    Sender {
        id: "standard",
        label: "Standard Webhooks",
        secret: "Signing secret",
        ours: false,
        setup: "For Clerk, Resend, Polar, OpenAI and other senders of Standard Webhooks: add the URL as an endpoint there, then paste its signing secret here.",
    },
];

pub fn sender(id: &str) -> &'static Sender {
    SENDERS
        .iter()
        .find(|sender| sender.id == id)
        .unwrap_or(&SENDERS[0])
}

pub struct WebhookFields {
    thread: SharedString,
    routine: String,
    webhook: Webhook,
    /// The user asked to see the secret.
    shown: bool,
    pasted: Entity<InputState>,
    _writing: Subscription,
}

impl WebhookFields {
    pub fn new(
        thread: SharedString,
        routine: String,
        webhook: Webhook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pasted = hidden("Paste it here", window, cx);
        let saved = webhook.secret.clone().unwrap_or_default();
        pasted.update(cx, |field, cx| field.set_value(saved, window, cx));
        let writing = cx.subscribe(&pasted, |this: &mut Self, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.save(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        Self {
            thread,
            routine,
            webhook,
            shown: false,
            pasted,
            _writing: writing,
        }
    }

    /// Whether a secret pasted here has yet to be saved.
    pub fn unsaved(&self, cx: &App) -> bool {
        let pasted = self.pasted.read(cx).value();
        let pasted = pasted.trim();
        !pasted.is_empty() && self.webhook.secret.as_deref() != Some(pasted)
    }

    pub fn take(&mut self, webhook: &Webhook, window: &mut Window, cx: &mut Context<Self>) {
        if self.webhook == *webhook {
            return;
        }
        let saved = webhook.secret.clone().unwrap_or_default();
        let new = webhook.sender != self.webhook.sender;
        if new {
            self.shown = false;
        }
        // One saved elsewhere since takes the place of one not edited here.
        if new || !self.unsaved(cx) {
            self.pasted
                .update(cx, |field, cx| field.set_value(saved, window, cx));
        }
        self.webhook = webhook.clone();
        cx.notify();
    }

    fn set(&self, sender: &str, secret: Option<String>, cx: &mut App) {
        let mut set = json!({
            "routineId": self.routine,
            "sender": sender,
            "threadId": &*self.thread,
        });
        if let Some(secret) = secret {
            set["secret"] = secret.into();
        }
        let key = Key::Thread(self.thread.clone());
        store::send(command("routine.webhook", set), Some(key), cx);
    }

    /// Why what is pasted can't be saved.
    fn hold(&self, cx: &App) -> Option<String> {
        let pasted = self.pasted.read(cx).value();
        let pasted = pasted.trim();
        if pasted.is_empty() {
            let secret = sender(&self.webhook.sender).secret.to_lowercase();
            Some(format!("Paste the {secret} to save it"))
        } else {
            (self.webhook.secret.as_deref() == Some(pasted)).then(|| "Saved".into())
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.hold(cx).is_none() {
            let pasted = self.pasted.read(cx).value().trim().to_owned();
            self.set(&self.webhook.sender, Some(pasted), cx);
        }
    }

    fn line(label: &'static str, value: impl IntoElement, cx: &App) -> Div {
        h_flex()
            .h(px(42.))
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(8.))
            .child(muted(label, cx).w(px(94.)).flex_shrink_0())
            .child(div().flex_1().min_w_0().child(value))
    }

    fn secret(&self, sender: &Sender, cx: &mut Context<Self>) -> AnyElement {
        if !sender.ours {
            return Self::line(sender.secret, input(&self.pasted, sender.secret, false), cx)
                .child(
                    quiet_button("save-secret", "Save")
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        .held(self.hold(cx)),
                )
                .into_any_element();
        }
        let secret = SharedString::from(self.webhook.secret.clone().unwrap_or_default());
        let (name, does) = if self.shown {
            (IconName::EyeOff, "Hide")
        } else {
            (IconName::Eye, "Show")
        };
        let value = if self.shown {
            secret.clone()
        } else {
            "•".repeat(20).into()
        };
        Self::line(sender.secret, mono(value, cx), cx)
            .child(icon_button("show-secret", name, does).on_click(cx.listener(
                |this, _, _, cx| {
                    this.shown = !this.shown;
                    cx.notify();
                },
            )))
            .child(copy("copy-secret", "Copy the secret", secret))
            .into_any_element()
    }
}

impl Render for WebhookFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sender = sender(&self.webhook.sender);
        let url = SharedString::from(self.webhook.url.clone());
        let options = SENDERS
            .iter()
            .map(|sender| (sender.id, sender.label.into()))
            .collect();
        let this = cx.entity();
        let chosen = pick(
            Button::new("sender").ml(px(-8.)),
            "Sender",
            options,
            &sender.id,
            None,
            move |id, _, cx| {
                this.update(cx, |this, cx| {
                    if this.webhook.sender != id {
                        this.set(id, None, cx);
                    }
                });
            },
        );
        section("Webhook")
            .child(
                boxed()
                    .child(Self::line("Sender", h_flex().child(chosen), cx))
                    .child(Self::line("POST to", mono(url.clone(), cx), cx).child(copy(
                        "copy-url",
                        "Copy the URL",
                        url,
                    )))
                    .child(self.secret(sender, cx)),
            )
            .child(muted(sender.setup, cx))
    }
}
