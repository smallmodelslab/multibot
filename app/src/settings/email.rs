//! The email address Multibot receives and sends at: one claimed for good, or
//! one at a domain of the user's own that Resend receives and sends for.

use std::{collections::HashSet, sync::LazyLock};

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parts::{
    Doing, copy, follow, form, hidden, info, input, labeled, respell, stands, written,
};
use crate::{
    store::{self, Key},
    theme::ActivePalette as _,
    ui::{Held as _, IconName, boxed, headed, icon, main_button, row},
};

/// `src/shared/features/email.ts`.
#[derive(Clone, Debug, Deserialize)]
struct EmailState {
    address: Option<String>,
    /// Its mail is at the user's own Resend.
    resend: bool,
    /// The domain a new one is at, none while it can't be known, which `error`
    /// says.
    domain: Option<String>,
    /// Why the user can't claim one now.
    closed: Option<String>,
    error: Option<String>,
}

const LONGEST_NAME: usize = 64;

/// What would pass for us or for someone answering for the domain, as a whole
/// name or a part of one.
static RESERVED: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abuse account accounts admin administrator anthropic billing contact help helpdesk hostmaster info legal mailer mod moderator mold multibot multibots multifactory multiwork noreply official openai openbots owner payments postmaster press privacy relay root sales security smallmodelslab staff support system team unsubscribe verify webmaster wrkrsh"
        .split(' ')
        .collect()
});

/// Why a name can't be had, as the runtime judges it too.
fn fault(name: &str) -> Option<&'static str> {
    let mark = |c: char| matches!(c, '.' | '_' | '-');
    let ends = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let spelled = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || mark(c));
    if name.is_empty() {
        Some("Type a name first")
    } else if name.len() > LONGEST_NAME {
        Some("A name has at most 64 characters.")
    } else if !spelled
        || !ends(name.chars().next())
        || !ends(name.chars().last())
        || name.contains("..")
    {
        Some(
            "Use lowercase letters, digits, dots, hyphens and underscores, with a letter or digit at each end.",
        )
    } else if name.split(mark).any(|part| RESERVED.contains(part))
        || RESERVED.contains(name.replace(mark, "").as_str())
    {
        Some("That name is reserved.")
    } else {
        None
    }
}

fn key() -> Key {
    Key::feature("email", "state", None, Value::Null)
}

fn keep(name: &str, input: Value, cx: &mut App) -> gpui::Task<anyhow::Result<()>> {
    let kept = store::call::<Value>(feature_command("email", name, None, input), cx);
    cx.spawn(async move |cx| {
        kept.await?;
        cx.update(|cx| store::reload(&key(), cx)).await.ok();
        Ok(())
    })
}

pub struct Email {
    name: Entity<InputState>,
    /// The name was left as it is, so what is wrong with it is said.
    left: bool,
    claiming: Doing,
    address: Entity<InputState>,
    /// The API key of the user's Resend.
    resend_key: Entity<InputState>,
    linking: Doing,
    _subscriptions: Vec<Subscription>,
}

impl Email {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx).validate(|name, _| name.chars().count() <= LONGEST_NAME)
        });
        let address = written("", "multibot@example.com", window, cx);
        let resend_key = hidden("", window, cx);
        let mut subscriptions = vec![
            cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
            cx.subscribe_in(&name, window, |this, name, event, window, cx| {
                match event {
                    InputEvent::Change => {
                        respell(name, str::to_ascii_lowercase, window, cx);
                        this.claiming.problem = None;
                        this.left = false;
                    }
                    InputEvent::Blur => this.left = true,
                    InputEvent::PressEnter { .. } => {
                        this.left = true;
                        this.claim(window, cx);
                    }
                    InputEvent::Focus => {}
                }
                cx.notify();
            }),
        ];
        subscriptions.extend([&address, &resend_key].map(|field| {
            cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    respell(&this.address.clone(), str::to_ascii_lowercase, window, cx);
                    this.linking.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.link(window, cx),
                _ => {}
            })
        }));
        Self {
            name,
            left: false,
            claiming: Doing::default(),
            address,
            resend_key,
            linking: Doing::default(),
            _subscriptions: subscriptions,
        }
    }

    fn text(field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().trim().to_owned()
    }

    /// Why no address can be claimed now.
    fn claim_hold(&self, cx: &mut App) -> Option<SharedString> {
        let state = store::read::<EmailState>(&key(), cx);
        match state {
            Some(state) => state.closed.clone().map(Into::into),
            None => {
                Some(store::failure(&key(), cx).unwrap_or_else(|| "Reading your address…".into()))
            }
        }
        .or_else(|| fault(&Self::text(&self.name, cx)).map(Into::into))
    }

    fn claim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.claiming.busy || self.claim_hold(cx).is_some() {
            return;
        }
        let name = Self::text(&self.name, cx);
        let claimed = keep("claim", json!({ "name": name }), cx);
        follow(
            self,
            |this| &mut this.claiming,
            claimed,
            window,
            cx,
            |_, (), _, _| {},
        );
    }

    /// The address a key is for: the one linked, or the one being written.
    fn linked(&self, cx: &mut App) -> (bool, String) {
        let state = store::read::<EmailState>(&key(), cx);
        match state.and_then(|state| state.address.clone()) {
            Some(address) => (true, address),
            None => (false, Self::text(&self.address, cx)),
        }
    }

    fn link_hold(&self, cx: &mut App) -> Option<&'static str> {
        if !self.linked(cx).1.contains('@') {
            Some("Type an address at your Resend domain")
        } else if Self::text(&self.resend_key, cx).is_empty() {
            Some("Paste a Resend API key with full access")
        } else {
            None
        }
    }

    fn link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.linking.busy || self.link_hold(cx).is_some() {
            return;
        }
        let (_, address) = self.linked(cx);
        let resend_key = self.resend_key.read(cx).value();
        let input = json!({ "address": address, "key": resend_key });
        let linked = keep("linkResend", input, cx);
        follow(
            self,
            |this| &mut this.linking,
            linked,
            window,
            cx,
            |this, (), window, cx| {
                this.resend_key
                    .update(cx, |field, cx| field.set_value("", window, cx));
            },
        );
    }

    fn claim_form(&self, state: Option<&EmailState>, cx: &mut Context<Self>) -> gpui::Div {
        let failure = store::failure(&key(), cx).filter(|_| state.is_none());
        let closed = state.is_none_or(|state| state.closed.is_some());
        let busy = self.claiming.busy;
        let hold = self.claim_hold(cx);
        let name = Self::text(&self.name, cx);
        let problem = self
            .claiming
            .problem
            .clone()
            .or_else(|| {
                fault(&name)
                    .filter(|_| self.left && !name.is_empty())
                    .map(Into::into)
            })
            .or_else(|| state.and_then(|state| state.error.clone()).map(Into::into))
            .or(failure);
        let domain = state.and_then(|state| state.domain.clone());
        let field = h_flex()
            .gap(px(6.))
            .child(
                div()
                    .w(px(200.))
                    .child(input(&self.name, "Name", busy || closed)),
            )
            .children(domain.map(|domain| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.palette().text_secondary)
                    .child(SharedString::from(format!("@{domain}")))
            }));
        let button = main_button("claim", "Create address")
            .tooltip("It can't be changed later")
            .loading(busy)
            .on_click(cx.listener(|this, _, window, cx| this.claim(window, cx)))
            .held(hold);
        form(
            [labeled("Choose a name", field, cx).into_any_element()],
            problem.as_ref(),
            button,
            cx,
        )
    }

    fn resend_form(&self, linked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let busy = self.linking.busy;
        let mut fields = Vec::new();
        if !linked {
            let address = input(&self.address, "Address", busy);
            fields.push(labeled("Address", address, cx).into_any_element());
        }
        let resend_key = input(&self.resend_key, "Resend API key", busy);
        fields.push(labeled("API key", resend_key, cx).into_any_element());
        let button = main_button("link-resend", if linked { "Replace" } else { "Link" })
            .loading(busy)
            .on_click(cx.listener(|this, _, window, cx| this.link(window, cx)))
            .held(self.link_hold(cx));
        form(fields, self.linking.problem.as_ref(), button, cx)
    }
}

impl Render for Email {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::read::<EmailState>(&key(), cx);
        let state = state.as_deref();
        let address = state.and_then(|state| state.address.clone());
        let own = state.is_some_and(|state| state.resend);
        let email = match &address {
            Some(address) => boxed().child(
                row(stands(
                    address.clone(),
                    if own {
                        "Through your Resend account"
                    } else {
                        ""
                    },
                    None,
                    cx,
                ))
                .icon(icon(IconName::Mail))
                .child(copy("copy-address", "Copy the address", address.clone())),
            ),
            None => boxed().child(self.claim_form(state, cx)),
        };
        let resend = (state.is_some() && (address.is_none() || own)).then(|| {
            headed(
                "Resend",
                info(
                    "about-resend",
                    if own {
                        "If you replace its API key in Resend, paste the new one here."
                    } else {
                        "Or use an address at your own domain: Resend receives and sends its mail, on your API key."
                    },
                    cx,
                ),
            )
            .child(boxed().child(self.resend_form(own, cx)))
        });
        v_flex()
            .gap(px(28.))
            .child(
                headed(
                    "Email",
                    info(
                        "about-email",
                        "One address for all your threads to receive, read, search and send mail at, and at its aliases, such as name+receipts@.",
                        cx,
                    ),
                )
                .child(email),
            )
            .children(resend)
    }
}
