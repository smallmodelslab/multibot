//! The user's Multibot Cloud, a server of theirs on the internet, for all the
//! computers that share their pairing code.

use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use serde_json::{Value, json};

use super::parts::{
    Doing, follow, form, hidden, info, input, labeled, on_escape, stands, start_in, under, written,
};
use crate::{
    flags::{self, Flag},
    store,
    ui::{
        Held as _, IconName, boxed, confirm, headed, icon, main_button, quiet_button, red_button,
        row,
    },
};

pub struct Cloud {
    invite: Entity<InputState>,
    /// The Anthropic API key it runs on.
    key: Entity<InputState>,
    /// The key of one that is on is changed.
    changing: bool,
    sending: Doing,
    leaving: Doing,
    _subscriptions: Vec<Subscription>,
}

pub fn shown(cx: &gpui::App) -> bool {
    !Cloud::off(cx) || flags::enabled(Flag::Cloud, cx)
}

impl Cloud {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let invite = written("", "", window, cx);
        let key = hidden("sk-ant-…", window, cx);
        let mut subscriptions = vec![cx.observe(&store::store(cx), |_, _, cx| cx.notify())];
        subscriptions.extend([&invite, &key].map(|field| {
            cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.sending.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.send(window, cx),
                _ => {}
            })
        }));
        Self {
            invite,
            key,
            changing: false,
            sending: Doing::default(),
            leaving: Doing::default(),
            _subscriptions: subscriptions,
        }
    }

    fn off(cx: &gpui::App) -> bool {
        store::state(cx).is_none_or(|state| state.cloud == "off")
    }

    /// What is still to be written before it can be turned on, or its key
    /// changed.
    fn missing(&self, cx: &gpui::App) -> Option<&'static str> {
        let empty = |field: &Entity<InputState>| field.read(cx).value().trim().is_empty();
        if Self::off(cx) && empty(&self.invite) {
            Some("Enter your invite code first")
        } else if empty(&self.key) {
            Some("Enter an Anthropic API key first")
        } else {
            None
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.busy || self.missing(cx).is_some() {
            return;
        }
        let invite = self.invite.read(cx).value().trim().to_owned();
        let key = self.key.read(cx).value().trim().to_owned();
        let asked = if Self::off(cx) {
            store::ask::<Value>("turnOnCloud", json!([invite, key]), cx)
        } else {
            store::ask::<Value>("changeCloudKey", json!([key]), cx)
        };
        follow(
            self,
            |this| &mut this.sending,
            asked,
            window,
            cx,
            |this, _, window, cx| {
                this.changing = false;
                for field in [&this.invite, &this.key] {
                    field.update(cx, |field, cx| field.set_value("", window, cx));
                }
            },
        );
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.sending.busy {
            self.changing = false;
            self.sending.clear();
            cx.notify();
        }
    }

    fn turn_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sure = confirm(
            "Turn off Multibot Cloud?",
            Some(
                "Multibot runs only on your computers again. Once one of them has every thread, the cloud deletes its copies, and the files over 10 MB made there."
                    .into(),
            ),
            "Turn off",
            true,
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if sure.await == Ok(true) {
                this.update_in(cx, |this, window, cx| {
                    let asked = store::ask::<Value>("turnOffCloud", json!([]), cx);
                    follow(
                        this,
                        |this| &mut this.leaving,
                        asked,
                        window,
                        cx,
                        |_, _, _, _| {},
                    );
                })
                .ok();
            }
        })
        .detach();
    }

    fn form(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.sending.busy;
        let mut fields = Vec::new();
        if off {
            let invite = input(&self.invite, "Invite code", busy);
            fields.push(labeled("Invite code", invite, cx).into_any_element());
        }
        let key = input(&self.key, "Anthropic API key", busy);
        fields.push(labeled("Anthropic API key", key, cx).into_any_element());
        let buttons = h_flex()
            .gap(px(6.))
            .children((!off).then(|| {
                quiet_button("keep-key", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            }))
            .child(
                main_button("send-key", if off { "Turn on" } else { "Save" })
                    .loading(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                    .held(self.missing(cx)),
            );
        let close = cx.listener(|this, (), _, cx| this.close(cx));
        on_escape(
            form(fields, self.sending.problem.as_ref(), buttons, cx),
            move |window, cx| close(&(), window, cx),
        )
        .into_any_element()
    }
}

impl Render for Cloud {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let off = state.cloud == "off";
        let head = headed(
            "Multibot Cloud",
            info(
                "about-cloud",
                "Runs Multibot while your computers sleep. It keeps a copy of every thread and your pairing code.",
                cx,
            ),
        );
        if off {
            return head
                .child(boxed().child(self.form(true, cx)))
                .into_any_element();
        }
        // Why it can't be turned off now.
        let hold: Option<SharedString> = if self.leaving.busy {
            Some("Turning off…".into())
        } else if state.cloud == "offline" {
            Some("Multibot Cloud can't be reached now".into())
        } else if state.hosts.iter().any(|host| host.server && !host.cloud) {
            None
        } else {
            Some(
                "Turn on server mode on one of your computers first, so it keeps your threads"
                    .into(),
            )
        };
        let note = if state.cloud == "online" {
            "On, for every computer with your pairing code"
        } else {
            "Can't be reached now. Trying again."
        };
        let status = row(stands("Status", note, self.leaving.problem.as_ref(), cx))
            .icon(icon(IconName::Cloud))
            .children((!self.changing).then(|| {
                quiet_button("change-key", "Change key")
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.changing = true;
                        start_in(&this.key, window, cx);
                        cx.notify();
                    }))
            }))
            .child(
                red_button("turn-off-cloud", "Turn off", cx)
                    .loading(self.leaving.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.turn_off(window, cx)))
                    .held(hold),
            );
        let form = self.form(false, cx);
        let form = under("change-key-form", self.changing, |_| form, window, cx);
        head.child(boxed().child(v_flex().child(status).children(form)))
            .into_any_element()
    }
}
