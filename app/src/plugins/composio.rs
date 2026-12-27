//! The apps the bot reaches through Composio, once the user gives their key.

use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, Global, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::{
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use multibot_client::protocol::Plugin;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    links::browse,
    settings::parts::{Doing, follow, hidden, input, labeled, stands},
    store,
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, boxed, headed, main_button, quiet_button, red_button, row},
};

#[derive(Clone, Deserialize)]
struct Page {
    plugins: Vec<Plugin>,
    cursor: Option<String>,
}

/// What a search found, as far as it was loaded.
#[derive(Clone)]
struct Found {
    query: String,
    page: Page,
}

/// The apps, which stay while the window is open, so coming back to the page
/// shows them at once while it asks again.
#[derive(Default)]
pub struct Apps {
    query: String,
    connected: Option<Vec<Plugin>>,
    found: Option<Found>,
    /// Why each couldn't be loaded, until it is.
    connected_failure: Option<SharedString>,
    found_failure: Option<SharedString>,
    /// Whose sign-ins were under way when those connected were last asked for.
    connecting: Option<Vec<String>>,
    asking: Option<Task<()>>,
    searching: Option<Task<()>>,
    more: Option<Task<()>>,
}

struct Handle(Entity<Apps>);
impl Global for Handle {}

/// For views to observe.
pub fn apps(cx: &mut App) -> Entity<Apps> {
    if let Some(handle) = cx.try_global::<Handle>() {
        return handle.0.clone();
    }
    let apps = cx.new(|_| Apps::default());
    cx.set_global(Handle(apps.clone()));
    apps
}

fn ask(
    search: &str,
    cursor: Option<&str>,
    connected: bool,
    cx: &App,
) -> Task<anyhow::Result<Page>> {
    let of = json!({ "connected": connected, "cursor": cursor, "search": search });
    store::ask("plugins", json!([of]), cx)
}

/// Whether an app is one the search names.
pub fn named(query: &str, name: &str, id: &str) -> bool {
    format!("{name} {id}")
        .to_lowercase()
        .contains(&query.trim().to_lowercase())
}

impl Apps {
    /// Asks again for what the page shows, as it opens.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.connecting = None;
        self.search(String::new(), Duration::ZERO, cx);
    }

    pub fn forget(&mut self, cx: &mut Context<Self>) {
        *self = Self::default();
        cx.notify();
    }

    /// Asks for those connected, again whenever a sign-in starts or ends.
    pub fn follow(&mut self, connecting: &[String], cx: &mut Context<Self>) {
        if self.connecting.as_deref() == Some(connecting) {
            return;
        }
        self.connecting = Some(connecting.to_vec());
        let asked = ask("", None, true, cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let asked = asked.await;
            this.update(cx, |this, cx| {
                match asked {
                    Ok(page) => {
                        this.connected = Some(page.plugins);
                        this.connected_failure = None;
                    }
                    Err(error) => this.connected_failure = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn search(&mut self, query: String, after: Duration, cx: &mut Context<Self>) {
        self.query.clone_from(&query);
        self.more = None;
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let asked = cx.update(|cx| ask(&query, None, false, cx)).await;
            this.update(cx, |this, cx| {
                match asked {
                    Ok(page) => {
                        this.found = Some(Found { query, page });
                        this.found_failure = None;
                    }
                    Err(error) => this.found_failure = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Loads what comes after, as the end comes near.
    pub fn more(&mut self, cx: &mut Context<Self>) {
        let Some(found) = self.ready().filter(|_| self.more.is_none()) else {
            return;
        };
        let Some(cursor) = found.page.cursor.clone() else {
            return;
        };
        let asked = ask(&found.query, Some(&cursor), false, cx);
        self.more = Some(cx.spawn(async move |this, cx| {
            let asked = asked.await;
            this.update(cx, |this, cx| {
                match (asked, &mut this.found) {
                    (Ok(next), Some(found)) => {
                        found.page.plugins.extend(next.plugins);
                        found.page.cursor = next.cursor;
                    }
                    (Err(error), Some(found)) => {
                        // A new search asks again.
                        found.page.cursor = None;
                        toast::error(&error, cx);
                    }
                    _ => {}
                }
                this.more = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// What was found of what the user searches for now.
    fn ready(&self) -> Option<&Found> {
        self.found
            .as_ref()
            .filter(|found| found.query == self.query && self.connected.is_some())
    }

    /// Those to show, connected ones first; none while they load. One Multibot
    /// connects itself is left to it, unless Composio has it connected.
    pub fn listed(&self, own: &dyn Fn(&str) -> bool) -> Option<Vec<Plugin>> {
        let found = self.ready()?;
        let connected = self.connected.as_ref()?;
        let rest = found.page.plugins.iter().filter(|plugin| {
            !own(&plugin.slug) && !connected.iter().any(|each| each.slug == plugin.slug)
        });
        Some(
            connected
                .iter()
                .filter(|plugin| named(&found.query, &plugin.name, &plugin.slug))
                .cloned()
                .chain(rest.map(|plugin| Plugin {
                    status: "notConnected".into(),
                    ..plugin.clone()
                }))
                .collect(),
        )
    }

    pub fn has(&self, slug: &str) -> bool {
        self.connected
            .iter()
            .flatten()
            .any(|plugin| plugin.slug == slug)
    }

    pub fn failure(&self) -> Option<SharedString> {
        self.connected_failure
            .clone()
            .or_else(|| self.found_failure.clone())
    }

    pub fn disconnect(&mut self, slug: &str, cx: &mut Context<Self>) {
        let had = self.connected.clone();
        if let Some(connected) = &mut self.connected {
            connected.retain(|plugin| plugin.slug != slug);
        }
        cx.notify();
        let done = store::ask::<Value>("disconnectPlugin", json!([slug]), cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = done.await {
                this.update(cx, |this, cx| {
                    this.connected = had;
                    toast::error(&error, cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }
}

/// The user's key, kept by this computer, whose bot uses it.
pub struct ApiKey {
    key: Entity<InputState>,
    saving: Doing,
}

impl ApiKey {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = hidden("", window, cx);
        cx.subscribe_in(&key, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.saving.problem = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => {}
        })
        .detach();
        Self {
            key,
            saving: Doing::default(),
        }
    }

    fn saving(&mut self) -> &mut Doing {
        &mut self.saving
    }

    fn hold(&self, cx: &App) -> Option<&'static str> {
        let server = store::state(cx)
            .is_some_and(|state| state.hosts.iter().any(|host| host.this && host.server));
        if !server {
            return Some("Turn on server mode in Settings to use Composio here");
        }
        let empty = self.key.read(cx).value().trim().is_empty();
        empty.then_some("Paste your key first")
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.busy || self.hold(cx).is_some() {
            return;
        }
        let key = self.key.read(cx).value();
        let kept = store::ask::<Value>("setComposioKey", json!([&*key]), cx);
        follow(
            self,
            Self::saving,
            kept,
            window,
            cx,
            |this, _, window, cx| {
                this.key.update(cx, |key, cx| key.set_value("", window, cx));
            },
        );
    }
}

impl Render for ApiKey {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let had = store::state(cx).is_some_and(|state| state.plugins.composio);
        if had {
            let remove = red_button("remove-key", "Remove", cx).on_click(|_, _, cx| {
                apps(cx).update(cx, Apps::forget);
                store::tell("setComposioKey", json!([""]), cx);
            });
            let kept = stands("API key", "Kept on this computer", None, cx);
            return headed("Composio", div()).child(boxed().child(row(kept).child(remove)));
        }
        let busy = self.saving.busy;
        let field = h_flex()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(&self.key, "Composio API key", busy)),
            )
            .child(
                main_button("save-key", "Save")
                    .loading(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    .held(self.hold(cx)),
            );
        let get = quiet_button("get-key", "Get a key")
            .ghost()
            .mr(px(-8.))
            .on_click(|_, _, cx| browse("https://platform.composio.dev", cx));
        let problem = self.saving.problem.clone();
        let problem = problem.map(|problem| div().text_color(cx.palette().red).child(problem));
        headed("Composio", get).child(
            boxed().child(
                v_flex()
                    .px(px(12.))
                    .py(px(10.))
                    .gap(px(8.))
                    .child(labeled("API key", field, cx))
                    .children(problem),
            ),
        )
    }
}
