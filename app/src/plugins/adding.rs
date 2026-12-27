//! Adding a connector of the user's own: a server at an address, or a command
//! one of their computers runs.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Focusable as _,
    IntoElement as _, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState, Textarea, TextareaState},
    tab::{Tab, TabBar},
    v_flex,
};
use multibot_client::protocol::{Host, feature_command};
use serde_json::{Value, json};

use super::connectors::{Added, disconnect, open_sign_in};
use crate::{
    cards::hosts,
    settings::parts::{Doing, form, hidden, input, labeled, on_escape, written},
    store,
    theme::ActivePalette as _,
    ui::{Held as _, IconName, focus_soon, icon_button, main_button, quiet_button},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Remote,
    Command,
}

struct Header {
    name: Entity<InputState>,
    value: Entity<InputState>,
}

pub struct Adding {
    kind: Kind,
    name: Entity<InputState>,
    url: Entity<InputState>,
    headers: Vec<Header>,
    client: Entity<InputState>,
    secret: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    checking: Doing,
    /// Which check is under way. Cancel can't stop it, so what comes of it is
    /// removed again.
    turn: usize,
}

/// The form is done with; whether a connector was added.
pub struct Closed(pub bool);
impl EventEmitter<Closed> for Adding {}

/// The computer a command added here runs on: the one that takes what this
/// window asks of no thread. Multibot Cloud runs none.
fn runs_on(cx: &App) -> Option<Host> {
    let servers: Vec<_> = hosts(cx)
        .into_iter()
        .filter(|host| host.server && host.online && host.can("connectors"))
        .collect();
    let own = servers.iter().find(|host| host.this);
    own.or_else(|| servers.iter().find(|host| !host.cloud))
        .cloned()
}

impl Adding {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self {
            kind: Kind::Remote,
            name: written("", "", window, cx),
            url: written("", "https://example.com/mcp", window, cx),
            headers: Vec::new(),
            client: written("", "Optional", window, cx),
            secret: hidden("Optional", window, cx),
            command: written("", "npx", window, cx),
            args: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 7)
                    .placeholder("One per line")
            }),
            checking: Doing::default(),
            turn: 0,
        };
        for field in [
            &this.name,
            &this.url,
            &this.client,
            &this.secret,
            &this.command,
        ] {
            Self::follow(field, window, cx);
        }
        cx.subscribe(&this.args, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.checking.problem = None;
                cx.notify();
            }
        })
        .detach();
        focus_soon(this.name.focus_handle(cx), window);
        this
    }

    /// What went wrong before is gone once a field changes, and Enter adds.
    fn follow(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
            InputEvent::Change => {
                this.checking.problem = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.add(cx),
            _ => {}
        })
        .detach();
    }

    fn hold(&self, cx: &App) -> Option<SharedString> {
        if self.kind == Kind::Command && runs_on(cx).is_none() {
            return Some(
                "Turn on server mode on one of your computers: Multibot Cloud can't run commands"
                    .into(),
            );
        }
        let empty = |field: &Entity<InputState>| field.read(cx).value().trim().is_empty();
        let what = match self.kind {
            Kind::Remote => empty(&self.url).then_some("a server URL"),
            Kind::Command => empty(&self.command).then_some("a command"),
        };
        let missing: Vec<_> = [empty(&self.name).then_some("a name"), what]
            .into_iter()
            .flatten()
            .collect();
        (!missing.is_empty()).then(|| format!("Enter {} first", missing.join(" and ")).into())
    }

    fn typed(&self, cx: &App) -> Value {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let name = text(&self.name);
        match self.kind {
            Kind::Remote => {
                let headers: Vec<_> = self
                    .headers
                    .iter()
                    .map(|header| (text(&header.name), text(&header.value)))
                    .filter(|(name, value)| !name.is_empty() || !value.is_empty())
                    .map(|(name, value)| json!({ "name": name, "value": value }))
                    .collect();
                let client = text(&self.client);
                let secret = if client.is_empty() {
                    String::new()
                } else {
                    text(&self.secret)
                };
                json!({
                    "clientId": client,
                    "clientSecret": secret,
                    "headers": headers,
                    "name": name,
                    "type": "remote",
                    "url": text(&self.url),
                })
            }
            Kind::Command => {
                let args = self.args.read(cx).value();
                let args: Vec<_> = args.lines().filter(|arg| !arg.trim().is_empty()).collect();
                json!({
                    "args": args,
                    "command": text(&self.command),
                    "name": name,
                    "type": "command",
                })
            }
        }
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        if self.checking.busy || self.hold(cx).is_some() {
            return;
        }
        self.turn += 1;
        let turn = self.turn;
        self.checking.busy = true;
        self.checking.problem = None;
        cx.notify();
        let asks = feature_command("connectors", "add", None, self.typed(cx));
        let added = store::call::<Added>(asks, cx);
        // Its answer matters even once the form is gone.
        cx.spawn(async move |this, cx| {
            let added = added.await;
            let still = this
                .update(cx, |this, cx| {
                    if this.turn != turn {
                        return false;
                    }
                    this.checking.busy = false;
                    match &added {
                        Ok(_) => cx.emit(Closed(true)),
                        Err(error) => this.checking.problem = Some(error.to_string().into()),
                    }
                    cx.notify();
                    true
                })
                .unwrap_or_default();
            if let Ok(added) = added {
                cx.update(|cx| {
                    if still {
                        open_sign_in(added, cx);
                    } else {
                        disconnect(&added.id, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        cx.emit(Closed(false));
    }

    fn headers(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .items_start()
            .gap(px(6.))
            .children(self.headers.iter().enumerate().map(|(index, header)| {
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input(&header.name, "Header name", busy)),
                    )
                    .child(div().flex_1().min_w_0().child(input(
                        &header.value,
                        "Header value",
                        busy,
                    )))
                    .child(
                        icon_button(("remove-header", index), IconName::X, "Remove")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.headers.remove(index);
                                cx.notify();
                            })),
                    )
            }))
            .child(
                icon_button("add-header", IconName::Plus, "Add a header")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let header = Header {
                            name: written("", "Name", window, cx),
                            value: hidden("Value", window, cx),
                        };
                        Self::follow(&header.name, window, cx);
                        Self::follow(&header.value, window, cx);
                        focus_soon(header.name.focus_handle(cx), window);
                        this.headers.push(header);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn fields(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.checking.busy;
        let kinds = [Kind::Remote, Kind::Command];
        let one = |label: &'static str, field: &Entity<InputState>, cx: &App| {
            labeled(label, input(field, label, busy), cx).into_any_element()
        };
        let mut fields = vec![
            one("Name", &self.name, cx),
            labeled(
                "Type",
                h_flex().child(
                    TabBar::new("kind")
                        .segmented()
                        .small()
                        .selected_index(usize::from(self.kind == Kind::Command))
                        .child(Tab::new().label("Remote server"))
                        .child(Tab::new().label("Command"))
                        .on_click(cx.listener(move |this, index: &usize, _, cx| {
                            if !this.checking.busy {
                                this.kind = kinds[*index];
                                this.checking.problem = None;
                                cx.notify();
                            }
                        })),
                ),
                cx,
            )
            .into_any_element(),
        ];
        match self.kind {
            Kind::Remote => {
                fields.push(one("Server URL", &self.url, cx));
                let headers = self.headers(busy, cx);
                fields.push(
                    labeled("Headers", headers, cx)
                        .items_start()
                        .into_any_element(),
                );
                fields.push(one("Client ID", &self.client, cx));
                if !self.client.read(cx).value().trim().is_empty() {
                    fields.push(one("Client secret", &self.secret, cx));
                }
            }
            Kind::Command => {
                fields.push(one("Command", &self.command, cx));
                let args = Textarea::new(&self.args)
                    .aria_label("Arguments")
                    .disabled(busy)
                    .text_size(px(13.));
                fields.push(
                    labeled("Arguments", args, cx)
                        .items_start()
                        .into_any_element(),
                );
            }
        }
        fields
    }
}

impl Render for Adding {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let fields = self.fields(cx);
        let runs = (self.kind == Kind::Command)
            .then(|| runs_on(cx))
            .flatten()
            .map(|on| {
                div()
                    .flex_1()
                    .text_color(cx.palette().text_muted)
                    .child(format!("Runs on {}", on.name))
            });
        let buttons = h_flex()
            .w_full()
            .justify_end()
            .gap(px(6.))
            .children(runs)
            .child(
                quiet_button("cancel", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .child(
                main_button("add", "Add")
                    .loading(self.checking.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.add(cx)))
                    .held(self.hold(cx)),
            );
        let close = cx.listener(|this, (), _, cx| this.cancel(cx));
        on_escape(
            form(fields, self.checking.problem.as_ref(), buttons, cx),
            move |window, cx| close(&(), window, cx),
        )
    }
}
