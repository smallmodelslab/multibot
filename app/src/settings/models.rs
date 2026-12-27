//! What Multibot runs on: the user's ChatGPT and Grok subscriptions, and the
//! models they host behind an OpenAI-style API.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::{
    Account as SignedIn, ModelPlace, OwnModel, OwnModels, RuntimeState,
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::parts::{
    Doing, Forms, copy, follow, form, hidden, input, labeled, on_escape, pick_from, spinner,
    stands, start_in, under, written,
};
use crate::{
    links::browse,
    store,
    theme::{ActivePalette as _, MEDIUM},
    ui::{
        Held as _, IconName, boxed, headed, icon, icon_button, main_button, quiet_button,
        red_button, row,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Subscribed {
    Chatgpt,
    Grok,
}

impl Subscribed {
    fn name(self) -> &'static str {
        match self {
            Self::Chatgpt => "ChatGPT",
            Self::Grok => "Grok",
        }
    }

    fn does(self) -> &'static str {
        match self {
            Self::Chatgpt => "Runs chat and voice chats, and makes images, on your ChatGPT plan.",
            Self::Grok => "Runs chat on your Grok subscription.",
        }
    }

    fn of(self, state: &RuntimeState) -> &SignedIn {
        match self {
            Self::Chatgpt => &state.chatgpt,
            Self::Grok => &state.grok,
        }
    }
}

/// A subscription, signed in to with a code that finishes by itself once the
/// user entered it in their browser.
struct Account {
    which: Subscribed,
    starting: Doing,
    leaving: Doing,
    /// What is left is an account, not a sign-in under way.
    signing_out: bool,
    signed_in: bool,
    _subscription: Subscription,
}

impl Account {
    fn new(which: Subscribed, cx: &mut Context<Self>) -> Self {
        Self {
            which,
            starting: Doing::default(),
            leaving: Doing::default(),
            signing_out: false,
            signed_in: store::state(cx).is_some_and(|state| which.of(&state).signed_in),
            _subscription: cx.observe(&store::store(cx), |this, _, cx| {
                let now = store::state(cx).is_some_and(|state| this.which.of(&state).signed_in);
                if now != this.signed_in {
                    this.signed_in = now;
                    this.starting.problem = None;
                    this.leaving.problem = None;
                }
                cx.notify();
            }),
        }
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leaving.clear();
        let method = match self.which {
            Subscribed::Chatgpt => "signIn",
            Subscribed::Grok => "signInGrok",
        };
        let asked = store::ask::<Value>(method, json!([]), cx);
        follow(
            self,
            |this| &mut this.starting,
            asked,
            window,
            cx,
            |_, _, _, _| {},
        );
    }

    /// Signs out, or lets go of a sign-in under way.
    fn leave(&mut self, signing_out: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.starting.clear();
        self.signing_out = signing_out;
        let method = match self.which {
            Subscribed::Chatgpt => "signOut",
            Subscribed::Grok => "signOutGrok",
        };
        let asked = store::ask::<Value>(method, json!([]), cx);
        follow(
            self,
            |this| &mut this.leaving,
            asked,
            window,
            cx,
            |_, _, _, _| {},
        );
    }
}

impl Render for Account {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let colors = cx.palette();
        let account = self.which.of(&state);
        let waiting = self.starting.busy || account.pending.is_some();
        let leaving = self.leaving.busy;
        let signing_out = if leaving {
            self.signing_out
        } else {
            account.signed_in && !waiting
        };
        let problem = self
            .starting
            .problem
            .as_ref()
            .or(self.leaving.problem.as_ref());
        let note = if account.signed_in {
            account.email.as_deref().unwrap_or("Signed in")
        } else {
            self.which.does()
        };
        let name = self.which.name();
        let button = if account.signed_in || waiting || leaving {
            let button = if signing_out {
                red_button("leave", "Sign out", cx)
            } else {
                quiet_button("leave", "Cancel").ghost()
            };
            button
                .loading(leaving)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.leave(signing_out, window, cx)),
                )
                .held(leaving.then_some(if signing_out {
                    "Signing out…"
                } else {
                    "Cancelling…"
                }))
        } else {
            quiet_button(
                "sign-in",
                if problem.is_some() {
                    "Try again"
                } else {
                    "Sign in"
                },
            )
            .on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx)))
        }
        .accessibility_label(format!("{name}: sign in or out"));
        let mono = cx.theme().mono_font_family.clone();
        let code = account.pending.clone().map(|pending| {
            let url = pending.url.clone();
            v_flex()
                .gap(px(4.))
                .child(
                    h_flex()
                        .gap(px(4.))
                        .text_color(colors.text_secondary)
                        .child("Enter this code at")
                        .child(
                            div()
                                .id("sign-in-page")
                                .cursor_pointer()
                                .text_color(colors.link)
                                .hover(|link| link.underline())
                                .child(SharedString::from(
                                    pending.url.trim_start_matches("https://").to_owned(),
                                ))
                                .on_click(move |_, _, cx| browse(&url, cx)),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(mono)
                                .font_weight(MEDIUM)
                                .text_size(px(22.))
                                .line_height(px(30.))
                                .child(SharedString::from(pending.code.clone())),
                        )
                        .child(copy("copy-sign-in", "Copy the code", pending.code)),
                )
        });
        let had_code = code.is_some();
        let steps = under(
            "signing-in",
            waiting && !leaving,
            |cx| {
                v_flex()
                    .pl(px(40.))
                    .pr(px(12.))
                    .pb(px(10.))
                    .gap(px(4.))
                    .children(code)
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(cx.palette().text_muted)
                            .child(spinner(cx))
                            .child(if had_code {
                                "Waiting for the code"
                            } else {
                                "Getting a code"
                            }),
                    )
                    .into_any_element()
            },
            window,
            cx,
        );
        v_flex()
            .id(name)
            .child(
                row(stands(name, note.to_owned(), problem, cx))
                    .icon(icon(IconName::Sparkles))
                    .child(button),
            )
            .children(steps)
            .into_any_element()
    }
}

/// What a model of the user's own can be for, by its kind.
pub const USES: [(&str, &str); 5] = [
    ("bots", "Chat"),
    ("transcription", "Transcription"),
    ("speech", "Speech"),
    ("images", "Images"),
    ("videos", "Videos"),
];

/// Where a model's server is, as the user knows it.
pub fn host_of(address: &str) -> String {
    Url::parse(address)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| address.to_owned())
}

/// The other kind a voice chat on the user's models needs.
pub fn other_voice(kind: &str) -> Option<&'static str> {
    match kind {
        "speech" => Some("transcription"),
        "transcription" => Some("speech"),
        _ => None,
    }
}

pub fn own(models: &OwnModels) -> impl Iterator<Item = &OwnModel> {
    [&models.bots, &models.voice, &models.images, &models.videos]
        .into_iter()
        .flatten()
        .filter_map(|place| match place {
            ModelPlace::Own(model) => Some(model),
            ModelPlace::BuiltIn(_) => None,
        })
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Served {
    id: String,
    context_window: Option<u64>,
}

/// How much a chat model holds where neither the user nor its server says.
const USUAL_WINDOW: u64 = 128_000;

fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Adds a model the user hosts, once its server answers.
struct Connect {
    kind: &'static str,
    address: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    window: Entity<InputState>,
    /// What the server at the address says it has.
    served: Vec<Served>,
    looking: Option<Task<()>>,
    connecting: Doing,
    /// The check under way, by an id of its own, and whether it was let go of.
    attempt: Option<(String, Rc<Cell<bool>>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for Connect {}

impl Connect {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = written("", "http://localhost:8000/v1", window, cx);
        let model = written("", "The server's first model", window, cx);
        let key = hidden("Optional", window, cx);
        let size = written("", "", window, cx);
        start_in(&address, window, cx);
        let subscriptions = [&address, &model, &key, &size]
            .map(|field| {
                let of_server = field == &address || field == &key;
                cx.subscribe_in(
                    field,
                    window,
                    move |this, _, event, window, cx| match event {
                        InputEvent::Change => {
                            this.connecting.problem = None;
                            if of_server {
                                this.look(window, cx);
                            }
                            this.suggest(window, cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.connect(window, cx),
                        _ => {}
                    },
                )
            })
            .into();
        let mut this = Self {
            kind: USES[0].0,
            address,
            model,
            key,
            window: size,
            served: Vec::new(),
            looking: None,
            connecting: Doing::default(),
            attempt: None,
            _subscriptions: subscriptions,
        };
        this.suggest(window, cx);
        this
    }

    fn text(field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().trim().to_owned()
    }

    /// Asks the server what it has, once its address was left alone a while.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.served.clear();
        self.looking = None;
        let address = Self::text(&self.address, cx);
        if address.is_empty() {
            return;
        }
        let key = self.key.read(cx).value().to_string();
        self.looking = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let Ok(asked) = this.update(cx, |_, cx| {
                store::ask::<Vec<Served>>("servedModels", json!([address, key]), cx)
            }) else {
                return;
            };
            // One that doesn't answer has nothing to suggest.
            let served = asked.await.unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                this.served = served;
                this.suggest(window, cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// What the model and its size are when left empty.
    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let named = Self::text(&self.model, cx);
        let first = self.served.first();
        let model = first.map_or("The server's first model", |first| &first.id);
        let used = if named.is_empty() {
            first
        } else {
            self.served.iter().find(|each| each.id == named)
        };
        let size = match used.and_then(|used| used.context_window) {
            Some(size) => format!("{} tokens, as the server says", thousands(size)),
            None => format!("{} tokens unless the server says", thousands(USUAL_WINDOW)),
        };
        self.model.update(cx, |field, cx| {
            field.set_placeholder(model.to_owned(), window, cx);
        });
        self.window
            .update(cx, |field, cx| field.set_placeholder(size, window, cx));
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connecting.busy || Self::text(&self.address, cx).is_empty() {
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let gone = Rc::new(Cell::new(false));
        let asked = store::ask::<String>(
            "connectModel",
            json!([
                self.kind,
                {
                    "address": self.address.read(cx).value(),
                    "key": self.key.read(cx).value(),
                    "model": self.model.read(cx).value(),
                    "window": self.window.read(cx).value(),
                },
                id,
            ]),
            cx,
        );
        self.attempt = Some((id, gone.clone()));
        // One let go of too late to stop is taken out again.
        let kept = cx.spawn(async move |_, cx| {
            let model = asked.await?;
            if gone.get() {
                cx.update(|cx| store::tell("disconnectModel", json!([model]), cx));
            }
            Ok(())
        });
        follow(
            self,
            |this| &mut this.connecting,
            kept,
            window,
            cx,
            |this, (), _, cx| {
                this.attempt = None;
                cx.emit(DismissEvent);
            },
        );
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.connecting.busy
            && let Some((id, gone)) = self.attempt.take()
        {
            gone.set(true);
            store::tell("cancelConnectModel", json!([id]), cx);
        }
        self.connecting.clear();
        cx.emit(DismissEvent);
    }

    /// The model's name, with what the server has to pick from.
    fn model_field(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let caret =
            icon_button("served", IconName::ChevronDown, "The server's models").size(px(22.));
        let caret = if self.served.is_empty() {
            let why = if Self::text(&self.address, cx).is_empty() {
                "Enter the server's address first"
            } else if self.looking.is_some() {
                "The server lists no models yet"
            } else {
                "The server lists no models"
            };
            caret.held(Some(why)).into_any_element()
        } else {
            let field = self.model.clone();
            let served = self.served.clone();
            caret
                .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, cx| {
                    let named = Self::text(&field, cx);
                    served.iter().fold(
                        menu.min_w(px(220.)).max_h(px(320.)).scrollable(true),
                        |menu, each| {
                            let (field, id) = (field.clone(), each.id.clone());
                            menu.item(
                                PopupMenuItem::new(id.clone())
                                    .checked(named == id)
                                    .on_click(move |_, window, cx| {
                                        field.update(cx, |field, cx| {
                                            field.set_value(id.clone(), window, cx);
                                        });
                                    }),
                            )
                        },
                    )
                })
                .into_any_element()
        };
        input(&self.model, "Model", busy)
            .suffix(caret)
            .into_any_element()
    }
}

impl Render for Connect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.connecting.busy;
        let this = cx.entity();
        let uses = USES.map(|(kind, name)| (kind, name.into())).into();
        let used = pick_from(
            Anchor::TopLeft,
            Button::new("use").outline(),
            "Use for",
            uses,
            &self.kind,
            busy.then(|| "Connecting…".into()),
            move |kind, _, cx| {
                this.update(cx, |this, cx| {
                    this.kind = kind;
                    this.connecting.problem = None;
                    cx.notify();
                });
            },
        );
        let address = input(&self.address, "Address", busy);
        let model = self.model_field(busy, cx);
        let key = input(&self.key, "Key", busy);
        let size = input(&self.window, "Context window", busy);
        // Only a chat model has one.
        let size = under(
            "context-window",
            self.kind == "bots",
            |cx| {
                div()
                    .pt(px(8.))
                    .child(labeled("Context window", size, cx))
                    .into_any_element()
            },
            window,
            cx,
        );
        let last = v_flex()
            .child(labeled("Key", key, cx))
            .children(size)
            .into_any_element();
        let fields = [
            labeled("Use for", h_flex().child(used), cx).into_any_element(),
            labeled("Address", address, cx).into_any_element(),
            labeled("Model", model, cx).into_any_element(),
            last,
        ];
        let empty = Self::text(&self.address, cx).is_empty();
        let buttons = h_flex()
            .gap(px(6.))
            .child(
                quiet_button("cancel-model", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .child(
                main_button("save-model", "Add model")
                    .loading(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
                    .held(empty.then_some("Enter the server's address first")),
            );
        let cancel = cx.listener(|this, (), _, cx| this.cancel(cx));
        on_escape(
            form(fields, self.connecting.problem.as_ref(), buttons, cx),
            move |window, cx| cancel(&(), window, cx),
        )
    }
}

pub struct Models {
    accounts: [Entity<Account>; 2],
    forms: Forms,
    _subscriptions: Vec<Subscription>,
}

const NEW: &str = "new-model";

impl Models {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            accounts: [Subscribed::Chatgpt, Subscribed::Grok]
                .map(|which| cx.new(|cx| Account::new(which, cx))),
            forms: Forms::default(),
            _subscriptions: vec![cx.observe(&store::store(cx), |_, _, cx| cx.notify())],
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| Connect::new(window, cx));
        cx.subscribe(&form, |this, _, _: &DismissEvent, cx| {
            this.forms.close();
            cx.notify();
        })
        .detach();
        self.forms.open(NEW, form);
        cx.notify();
    }

    fn model(model: &OwnModel, all: &OwnModels, cx: &App) -> AnyElement {
        let used = USES
            .iter()
            .find(|(kind, _)| *kind == model.kind)
            .map_or("", |(_, name)| name);
        let mut note = format!("{used} · {}", host_of(&model.address));
        // A voice chat on the user's models needs one of each kind.
        if let Some(other) = other_voice(&model.kind)
            && !own(all).any(|each| each.kind == other)
        {
            note = format!("{note}. Voice chats need a {other} model too.");
        }
        let id = model.id.clone();
        row(stands(model.model.clone(), note, None, cx))
            .icon(icon(IconName::Server))
            .child(
                icon_button(
                    SharedString::from(format!("remove-{id}")),
                    IconName::Trash,
                    "Remove",
                )
                .accessibility_label(format!("Remove {}", model.model))
                .on_click(move |_, _, cx| store::tell("disconnectModel", json!([id]), cx)),
            )
            .into_any_element()
    }
}

impl Render for Models {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let adding = self.forms.is_open(NEW);
        let (_, form) = self.forms.of(NEW, window, cx);
        let add = icon_button(
            "add-model",
            IconName::Plus,
            "Add a model you host behind an OpenAI-style API, such as vLLM, Ollama or LM Studio",
        )
        .accessibility_label("Add model")
        .when(!adding, |button| {
            button.on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
        });
        headed("Models", add)
            .child(
                boxed()
                    .children(self.accounts.iter().cloned())
                    .children(
                        own(&state.own_models)
                            .map(|model| Self::model(model, &state.own_models, cx)),
                    )
                    .children(form),
            )
            .into_any_element()
    }
}
