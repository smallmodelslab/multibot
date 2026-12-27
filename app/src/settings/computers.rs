//! The user's computers, the code they share, and whether this one is a server.

use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use multibot_client::protocol::{Host, RuntimeState};
use serde_json::{Value, json};

use super::parts::{
    Doing, copy, follow, form, input, on_escape, spinner, stands, start_in, switch, under, written,
};
use crate::{
    store,
    theme::ActivePalette as _,
    ui::{
        Held as _, IconName, boxed, confirm, icon, main_button, quiet_button, row, section, strong,
    },
};

pub struct Computers {
    /// Another computer's code, while this one's is changed.
    code: Entity<InputState>,
    changing: bool,
    pairing: Doing,
    serving: Doing,
    _subscriptions: Vec<Subscription>,
}

fn about(host: &Host) -> String {
    let place = if host.this {
        "This computer"
    } else {
        host.os.as_str()
    };
    match (&host.model, host.server) {
        (_, false) => place.to_owned(),
        (Some(model), true) => format!("{place}, a server on {model}"),
        (None, true) => format!("{place}, a server with no model set up"),
    }
}

impl Computers {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = written(
            "",
            "The code in Settings on your other computer",
            window,
            cx,
        );
        let subscriptions = vec![
            cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
            cx.subscribe_in(&code, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.pairing.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.pair(window, cx),
                _ => {}
            }),
        ];
        Self {
            code,
            changing: false,
            pairing: Doing::default(),
            serving: Doing::default(),
            _subscriptions: subscriptions,
        }
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changing = true;
        self.code
            .update(cx, |code, cx| code.set_value("", window, cx));
        start_in(&self.code, window, cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.pairing.busy {
            self.changing = false;
            self.pairing.clear();
            cx.notify();
        }
    }

    fn pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        if !code.is_empty() {
            self.share(json!([code]), window, cx);
        }
    }

    fn share(&mut self, code: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.pairing.busy {
            return;
        }
        let asked = store::ask::<Value>("pair", code, cx);
        follow(
            self,
            |this| &mut this.pairing,
            asked,
            window,
            cx,
            |this, _, _, _| this.changing = false,
        );
    }

    fn renew(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sure = confirm(
            "Make a new pairing code?",
            Some(
                "Your other computers and phone lose this computer's threads until you give them the new code."
                    .into(),
            ),
            "Make new code",
            true,
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if sure.await == Ok(true) {
                this.update_in(cx, |this, window, cx| {
                    this.share(json!([null]), window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn serve(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let set = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let asked = store::ask::<Value>("setServer", json!([on]), cx);
            follow(
                this,
                |this| &mut this.serving,
                asked,
                window,
                cx,
                |_, _, _, _| {},
            );
        };
        if on {
            return set(self, window, cx);
        }
        let sure = confirm(
            "Turn off server mode?",
            Some(
                "Multibot stops running on this computer, which removes its copies of your threads once your other servers have them."
                    .into(),
            ),
            "Turn off",
            true,
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if sure.await == Ok(true) {
                this.update_in(cx, set).ok();
            }
        })
        .detach();
    }

    fn code_row(
        &mut self,
        state: &RuntimeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.palette();
        let mono = cx.theme().mono_font_family.clone();
        let busy = self.pairing.busy;
        let typed = !self.code.read(cx).value().trim().is_empty();
        let title = v_flex().child(strong("Pairing code")).child(
            div()
                .text_size(px(12.))
                .text_color(colors.text_muted)
                .font_family(mono)
                .child(SharedString::from(state.pairing.code.clone())),
        );
        let row = row(title)
            .icon(icon(IconName::Link))
            .child(copy(
                "copy-code",
                "Copy pairing code",
                state.pairing.code.clone(),
            ))
            .children((!self.changing).then(|| {
                quiet_button("change-code", "Change")
                    .ghost()
                    .mr(px(-8.))
                    .on_click(cx.listener(|this, _, window, cx| this.change(window, cx)))
            }));
        let buttons = h_flex()
            .w_full()
            .gap(px(6.))
            .child(
                Button::new("new-code")
                    .ghost()
                    .small()
                    .label("Make a new code")
                    .on_click(cx.listener(|this, _, window, cx| this.renew(window, cx)))
                    .held(busy.then_some("Pairing…")),
            )
            .child(div().flex_1())
            .child(
                quiet_button("keep-code", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(
                main_button("pair", "Pair")
                    .loading(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pair(window, cx)))
                    .held((!typed).then_some("Enter the other computer's code first")),
            );
        let field = input(&self.code, "Another computer's pairing code", busy);
        let problem = self.pairing.problem.clone();
        let close = cx.listener(|this, (), _, cx| this.close(cx));
        let form = under(
            "change-code-form",
            self.changing,
            move |cx| {
                on_escape(
                    form([field.into_any_element()], problem.as_ref(), buttons, cx),
                    move |window, cx| close(&(), window, cx),
                )
                .into_any_element()
            },
            window,
            cx,
        );
        v_flex().child(row).children(form).into_any_element()
    }
}

impl Render for Computers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let server = state.hosts[0].server;
        let code = self.code_row(&state, window, cx);
        let turn = cx.listener(|this, on: &bool, window, cx| this.serve(*on, window, cx));
        let tailscale = match state.tailscale.as_str() {
            "missing" => Some("Install Tailscale to reach Multibot on your other computers."),
            "stopped" => Some("Turn on Tailscale to reach Multibot on your other computers."),
            _ => None,
        };
        section("Computers")
            .child(
                boxed()
                    .children(state.hosts.iter().map(|host| {
                        row(stands(host.name.clone(), about(host), None, cx)).icon(icon(
                            if host.cloud {
                                IconName::Cloud
                            } else if host.server {
                                IconName::Server
                            } else {
                                IconName::Monitor
                            },
                        ))
                    }))
                    .children(state.pairing.unpaired.iter().map(|name| {
                        row(stands(
                            name.clone(),
                            "Not paired: it has another pairing code",
                            None,
                            cx,
                        ))
                        .icon(icon(IconName::Unlink))
                    }))
                    .child(code)
                    .children(tailscale.map(|note| {
                        row(stands("Tailscale", note, None, cx)).icon(icon(IconName::Network))
                    }))
                    .child(
                        row(stands(
                            "Server mode",
                            if server {
                                "Runs Multibot, and keeps a copy of every thread."
                            } else {
                                "Shows the threads your servers run."
                            },
                            self.serving.problem.as_ref(),
                            cx,
                        ))
                        .icon(icon(IconName::Power))
                        .children(self.serving.busy.then(|| spinner(cx)))
                        .child(switch(
                            "server-mode",
                            "Server mode",
                            server,
                            self.serving.busy.then(|| {
                                if server {
                                    "Turning off…"
                                } else {
                                    "Turning on…"
                                }
                                .into()
                            }),
                            move |on, window, cx| turn(&on, window, cx),
                        )),
                    ),
            )
            .into_any_element()
    }
}
