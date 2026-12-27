//! The user's connectors: what the Plugins page and the card that asks for one
//! both read and do. Each signs in in the browser.

use std::collections::HashMap;

use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, FontWeight, Global, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, h_flex, input::InputState, tooltip::Tooltip, v_flex};
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::{Value, json};

use super::logos::logo;
use crate::{
    cards,
    links::browse,
    settings::parts::{input, written},
    store::{self, Key},
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, quiet_button},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Connected,
    NotConnected,
    /// Signing in is under way in the browser.
    Connecting,
    NeedsReconnecting,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Connector {
    pub id: String,
    pub name: String,
    /// Multibot's own catalog lists it before it is added.
    pub catalog: bool,
    pub url: Option<String>,
    /// The computer it runs on or is reached from, when only one can.
    computer: Option<String>,
    pub status: Status,
    /// Why the last sign-in failed, until the next.
    problem: Option<String>,
}

/// A sign-in for the browser, and the server that began it, where the browser
/// comes back to.
#[derive(Clone, Debug, Deserialize)]
pub struct SignIn {
    url: String,
    server: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub id: String,
    pub sign_in: Option<SignIn>,
}

/// Where connecting each stands in this window: asked of its server and not
/// yet answered, and the server whose sign-in the browser was last opened for.
#[derive(Clone, Default)]
struct Attempt {
    asking: bool,
    server: Option<String>,
}

#[derive(Default)]
pub struct Attempts(HashMap<String, Attempt>);

struct Handle(Entity<Attempts>);
impl Global for Handle {}

/// For views to observe.
pub fn attempts(cx: &mut App) -> Entity<Attempts> {
    if let Some(handle) = cx.try_global::<Handle>() {
        return handle.0.clone();
    }
    let attempts = cx.new(|_| Attempts::default());
    cx.set_global(Handle(attempts.clone()));
    attempts
}

impl Attempts {
    pub fn asking(&self, id: &str) -> bool {
        self.0.get(id).is_some_and(|attempt| attempt.asking)
    }

    fn server(&self, id: &str) -> Option<String> {
        self.0.get(id)?.server.clone()
    }
}

fn set(id: &str, asking: bool, server: Option<String>, cx: &mut App) {
    attempts(cx).update(cx, |attempts, cx| {
        attempts.0.insert(id.to_owned(), Attempt { asking, server });
        cx.notify();
    });
}

pub fn key() -> Key {
    Key::feature("connectors", "list", None, Value::Null)
}

pub fn list(cx: &mut App) -> Option<std::sync::Arc<Vec<Connector>>> {
    store::read(&key(), cx)
}

/// An attempt is over once the list says what came of it.
async fn settle(id: &str, server: Option<String>, cx: &mut AsyncApp) {
    let loaded = cx.update(|cx| {
        set(id, true, server.clone(), cx);
        store::reload(&key(), cx)
    });
    loaded.await.ok();
    cx.update(|cx| set(id, false, server, cx));
}

/// Opens a sign-in in the browser; none for one that needed none.
async fn sign_in(id: &str, sign_in: Option<SignIn>, cx: &mut AsyncApp) {
    if let Some(sign_in) = &sign_in {
        cx.update(|cx| browse(&sign_in.url, cx));
    }
    settle(id, sign_in.map(|sign_in| sign_in.server), cx).await;
}

pub fn open_sign_in(added: Added, cx: &mut App) {
    cx.spawn(async move |cx| sign_in(&added.id, added.sign_in, cx).await)
        .detach();
}

/// Connects one, signs in to it again, or opens its sign-in again. One the bot
/// asked for by its address is added first, under `name`.
pub fn connect(id: &str, name: Option<&str>, cx: &mut App) {
    let attempt = attempts(cx).read(cx).0.get(id).cloned().unwrap_or_default();
    if attempt.asking {
        return;
    }
    set(id, true, attempt.server.clone(), cx);
    let id = id.to_owned();
    if let Some(name) = name {
        let input = json!({ "name": name, "url": id });
        let added = store::call::<Added>(feature_command("connectors", "remote", None, input), cx);
        cx.spawn(async move |cx| match added.await {
            Ok(added) => {
                sign_in(&added.id, added.sign_in, cx).await;
                cx.update(|cx| set(&id, false, None, cx));
            }
            Err(error) => {
                cx.update(|cx| toast::error(&error, cx));
                settle(&id, attempt.server, cx).await;
            }
        })
        .detach();
        return;
    }
    let input = json!({ "id": id });
    let begun =
        store::call::<Option<SignIn>>(feature_command("connectors", "connect", None, input), cx);
    cx.spawn(async move |cx| match begun.await {
        Ok(begun) => sign_in(&id, begun, cx).await,
        Err(error) => {
            cx.update(|cx| toast::error(&error, cx));
            settle(&id, attempt.server, cx).await;
        }
    })
    .detach();
}

/// Asks the server a sign-in began on, which another can't finish or stop.
fn at(server: Option<String>, name: &str, input: Value) -> Value {
    let mut asks = feature_command("connectors", name, None, input);
    if let Some(server) = server {
        asks["hostId"] = server.into();
    }
    asks
}

pub fn cancel(id: &str, cx: &mut App) {
    store::patch::<Vec<Connector>>(&key(), cx, |list| {
        for each in list.iter_mut().filter(|each| each.id == id) {
            each.status = Status::NotConnected;
        }
    });
    let server = attempts(cx).read(cx).server(id);
    let asks = at(server, "cancel", json!({ "id": id }));
    store::send(asks, Some(key()), cx);
}

/// Signs out of one, and removes one the user added.
pub fn disconnect(id: &str, cx: &mut App) {
    store::patch::<Vec<Connector>>(&key(), cx, |list| {
        list.retain(|each| each.catalog || each.id != id);
        for each in list.iter_mut().filter(|each| each.id == id) {
            each.status = Status::NotConnected;
            each.problem = None;
        }
    });
    let asks = feature_command("connectors", "disconnect", None, json!({ "id": id }));
    store::send(asks, Some(key()), cx);
}

/// Where an app stands, in a few words, and whether that is a problem.
#[derive(Clone)]
pub struct Standing {
    pub text: SharedString,
    pub problem: bool,
}

pub fn says(text: impl Into<SharedString>) -> Option<Standing> {
    Some(Standing {
        text: text.into(),
        problem: false,
    })
}

impl Connector {
    pub fn standing(&self, asking: bool) -> Option<Standing> {
        match (&self.status, &self.problem, &self.computer) {
            (Status::Connecting, ..) => says("Finish in your browser"),
            _ if asking => says("Connecting"),
            (_, Some(problem), _) => Some(Standing {
                text: problem.clone().into(),
                problem: true,
            }),
            (Status::NeedsReconnecting, ..) => says("Sign in again"),
            (Status::Connected, _, Some(on)) => says(format!("Connected on {on}")),
            (Status::Connected, ..) => says("Connected"),
            (_, _, Some(on)) => says(format!("On {on}")),
            _ => None,
        }
    }
}

/// An app, by its logo and name, or its letter without one, with where it
/// stands under the name.
pub fn app_line(
    logo_of: Option<&str>,
    name: impl Into<SharedString>,
    standing: Option<Standing>,
    cx: &mut App,
) -> gpui::Div {
    let name = name.into();
    let colors = cx.palette();
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let picture = logo_of.and_then(|of| logo(of, cx));
    // Logos are drawn for a light background, so each sits on its own.
    let tile = h_flex()
        .size(px(28.))
        .flex_shrink_0()
        .justify_center()
        .rounded(px(8.))
        .bg(gpui::white())
        .border_1()
        .border_color(colors.tint(0.08));
    let tile = match picture {
        Some(picture) => tile.p(px(3.)).child(gpui::img(picture).size_full()),
        None => tile
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::rgb(0x52525b))
            .child(letter),
    };
    h_flex().min_w_0().w_full().gap(px(10.)).child(tile).child(
        v_flex()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(name))
            .children(standing.map(|Standing { text, problem }| {
                use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
                let whole = text.clone();
                div()
                    .id("standing")
                    .truncate()
                    .text_size(px(12.))
                    .text_color(if problem {
                        colors.red
                    } else {
                        colors.text_muted
                    })
                    .child(text)
                    .when(problem, |line| {
                        line.tooltip(move |window, cx| {
                            Tooltip::new(whole.clone()).build(window, cx)
                        })
                    })
            })),
    )
}

/// Whether a sign-in began on another computer, where the browser here can't
/// come back to.
pub fn ends_elsewhere(connector: &Connector, cx: &mut App) -> bool {
    let server = attempts(cx).read(cx).server(&connector.id);
    connector.status == Status::Connecting
        && server.is_some_and(|server| {
            !cards::hosts(cx)
                .iter()
                .any(|host| host.this && host.id == server)
        })
}

/// Finishes such a sign-in: the user pastes the address the browser ended on.
pub struct Finish {
    id: String,
    name: SharedString,
    address: Entity<InputState>,
    busy: bool,
}

impl Finish {
    pub fn new(connector: &Connector, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = written("", "Paste its address", window, cx);
        cx.subscribe(&address, |this, _, event, cx| match event {
            gpui_component::input::InputEvent::PressEnter { .. } => this.finish(cx),
            _ => cx.notify(),
        })
        .detach();
        Self {
            id: connector.id.clone(),
            name: connector.name.clone().into(),
            address,
            busy: false,
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        if self.busy || address.is_empty() {
            return;
        }
        self.busy = true;
        cx.notify();
        let server = attempts(cx).read(cx).server(&self.id);
        let input = json!({ "address": address, "id": self.id });
        let done = store::call::<Value>(at(server, "finish", input), cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(error) = done {
                    toast::error(&error, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Finish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
        let empty = self.address.read(cx).value().trim().is_empty();
        let label = format!("The address your browser ended on for {}", self.name);
        h_flex()
            .gap(px(6.))
            .child(
                div()
                    .id("address")
                    .flex_1()
                    .min_w_0()
                    .tooltip(|window, cx| {
                        Tooltip::new(
                            "The browser ends on a page that doesn't load. Copy its address here.",
                        )
                        .build(window, cx)
                    })
                    .child(input(&self.address, label, self.busy)),
            )
            .child(
                quiet_button("finish", "Finish")
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.finish(cx)))
                    .held(empty.then_some("Paste the address first")),
            )
    }
}
