//! What on this server Multibot may use: the user's Chrome, Messages and other
//! computers, and their Multiwork.

use std::path::Path;

use gpui::{
    App, Context, IntoElement, ParentElement as _, Render, SharedString, Subscription, Window, div,
};
use gpui_component::button::ButtonVariants as _;
use multibot_client::protocol::RuntimeState;
use serde_json::{Value, json};

use super::parts::{Doing, follow, spinner, stands};
use crate::{
    store,
    ui::{Held as _, IconName, Row, boxed, icon, quiet_button, red_button, row, section},
};

const MAC: bool = cfg!(target_os = "macos");
const WINDOWS: bool = cfg!(windows);

pub struct Connections {
    chrome: Doing,
    imessage: Doing,
    multidesktop: Doing,
    multiwork: Doing,
    _subscription: Subscription,
}

/// Shows the folder of the extension, and the page of Chrome's it is loaded
/// from.
fn show_extension(folder: &str, cx: &App) {
    cx.reveal_path(&Path::new(folder).join("manifest.json"));
    let (program, args): (&str, &[&str]) = if MAC {
        ("open", &["-a", "Google Chrome", "chrome://extensions"])
    } else {
        ("google-chrome", &["chrome://extensions"])
    };
    // Without it the user still has the folder, and the note says where to go.
    std::process::Command::new(program).args(args).spawn().ok();
}

impl Connections {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            chrome: Doing::default(),
            imessage: Doing::default(),
            multidesktop: Doing::default(),
            multiwork: Doing::default(),
            _subscription: cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        }
    }

    fn ask(
        &mut self,
        method: &'static str,
        doing: fn(&mut Self) -> &mut Doing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = store::ask::<Value>(method, json!([]), cx);
        follow(self, doing, asked, window, cx, |_, _, _, _| {});
    }

    fn chrome(&self, state: &RuntimeState, cx: &mut Context<Self>) -> Row {
        let chrome = &state.chrome;
        let note = if chrome.connected {
            "Connected. Multibot uses tabs of its own, signed in where you are."
        } else if chrome.set_up {
            "In Chrome's extensions page, turn on Developer mode, choose Load unpacked and pick the folder Multibot showed, then choose Allow on the page the extension opens."
        } else {
            "Lets threads on this server use tabs of their own in your Chrome."
        };
        let problem = self.chrome.problem.as_ref();
        row(stands("Chrome", note, problem, cx))
            .icon(icon(IconName::Globe))
            .children((!chrome.connected).then(|| {
                let label = if chrome.set_up {
                    "Set up again"
                } else {
                    "Set up"
                };
                quiet_button("set-up-chrome", label)
                    .loading(self.chrome.busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.chrome.busy {
                            return;
                        }
                        let asked = store::ask::<String>("setUpChrome", json!([]), cx);
                        follow(
                            this,
                            |this| &mut this.chrome,
                            asked,
                            window,
                            cx,
                            |_, folder, _, cx| show_extension(&folder, cx),
                        );
                    }))
                    .held(WINDOWS.then_some(
                        "Not on Windows yet. Set it up on a Mac or Linux server to use Chrome there",
                    ))
            }))
    }

    fn imessage(&self, state: &RuntimeState, cx: &mut Context<Self>) -> Row {
        let (note, ready) = match state.imessage.as_str() {
            "needsDisk" => (
                "In System Settings, turn on Multibot Messages under Full Disk Access. If it isn't listed, drag it there from the Finder.",
                false,
            ),
            "needsMessages" => (
                "Multibot can read your texts. Let Multibot Messages use Messages so it can write ones for you to send.",
                false,
            ),
            "ready" => (
                "Multibot reads your texts. One it writes goes out only when you press Send.",
                true,
            ),
            _ => (
                "Lets Multibot read all your texts, and write ones that go out only when you press Send.",
                false,
            ),
        };
        let hold = (state.imessage == "none").then_some(if MAC {
            "This build of Multibot can't read your texts"
        } else {
            "Only on a Mac. Allow it on a Mac server to use your texts there"
        });
        let problem = self.imessage.problem.as_ref().filter(|_| !ready);
        row(stands("iMessage", note, problem, cx))
            .icon(icon(IconName::MessageCircle))
            .children((!ready).then(|| {
                quiet_button("allow-imessage", "Allow")
                    .loading(self.imessage.busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask("allowImessage", |this| &mut this.imessage, window, cx);
                    }))
                    .held(hold)
            }))
    }

    fn multidesktop(&self, state: &RuntimeState, cx: &mut Context<Self>) -> Row {
        let there = &state.multidesktop;
        // From the click, before the runtime says it is signing in.
        let busy = there.signing_in || self.multidesktop.busy;
        let note: SharedString = match &there.computers {
            None => "Sign in to Multidesktop so Multibot can use your other computers.".into(),
            Some(names) if names.is_empty() => {
                "None of your other computers is on Multidesktop.".into()
            }
            Some(names) => names.join(", ").into(),
        };
        let hold = there.version.is_none().then_some(
            "Multibot's runtime on this computer carries no Multidesktop. It gets one as it updates itself, except on an Intel Mac",
        );
        let problem = self.multidesktop.problem.as_ref();
        row(stands("Other computers", note, problem, cx))
            .icon(icon(IconName::MonitorSmartphone))
            .children((busy || there.computers.is_none()).then(|| {
                quiet_button(
                    "sign-in-multidesktop",
                    if busy { "Signing in" } else { "Sign in" },
                )
                .loading(busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ask(
                        "signInMultidesktop",
                        |this| &mut this.multidesktop,
                        window,
                        cx,
                    );
                }))
                .held(hold)
            }))
    }

    fn multiwork(&self, state: &RuntimeState, cx: &mut Context<Self>) -> Row {
        let there = &state.multiwork;
        let error = there.error.clone().map(SharedString::from);
        let problem = self.multiwork.problem.as_ref().or(error.as_ref());
        let linking = there.linking.as_deref();
        let waiting = if there.unlinking {
            Some("Taking Multibot off Multiwork")
        } else if linking == Some("browser") {
            Some("Allow Multibot in the browser")
        } else if linking == Some("publishing") && problem.is_none() {
            Some("Adding Multibot to Multiwork")
        } else {
            None
        };
        let note: SharedString = match (waiting, &there.linked) {
            (Some(waiting), _) => waiting.into(),
            (None, Some(linked)) => linked.email.clone().into(),
            (None, None) => {
                "Multibot answers what you ask it under an email, and the mail it watches, in Multiwork."
                    .into()
            }
        };
        let row = row(stands(
            "Multiwork",
            note,
            problem.filter(|_| waiting.is_none()),
            cx,
        ))
        .icon(icon(IconName::Mail))
        .children(waiting.map(|_| spinner(cx)));
        if there.linked.is_some() || linking.is_some() || there.unlinking {
            let button = if linking.is_some() {
                quiet_button("unlink-multiwork", "Cancel").ghost()
            } else {
                red_button("unlink-multiwork", "Unlink", cx)
            };
            row.child(
                button
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask("unlinkMultiwork", |this| &mut this.multiwork, window, cx);
                    }))
                    .held(there.unlinking.then_some("Unlinking…")),
            )
        } else {
            let label = if problem.is_some() {
                "Try again"
            } else {
                "Link"
            };
            row.child(quiet_button("link-multiwork", label).on_click(cx.listener(
                |this, _, window, cx| {
                    this.ask("linkMultiwork", |this| &mut this.multiwork, window, cx);
                },
            )))
        }
    }
}

impl Render for Connections {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        section("Connections")
            .child(
                boxed()
                    .child(self.chrome(&state, cx))
                    .child(self.imessage(&state, cx))
                    .child(self.multidesktop(&state, cx))
                    .child(self.multiwork(&state, cx)),
            )
            .into_any_element()
    }
}
