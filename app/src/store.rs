//! What the window knows of the bot: the runtime's state, and what it reads of
//! the threads and features, cached so moving between views never shows a
//! reload. Each entry loads when a view first reads it, and again when it is
//! read after a server said it changed.

use std::{
    any::Any,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, anyhow};
use futures::{
    StreamExt as _,
    channel::{mpsc, oneshot},
    future::BoxFuture,
};
use gpui::{App, AppContext as _, AsyncApp, Context, Entity, Global, SharedString, Task};
use multibot_client::{
    connect::{Connection, Event, Mismatch},
    install::{self, CatchUp, Progress},
    io,
    protocol::{Change, RuntimeState, SHARED, ThreadDetail, Threads, command, feature_command},
};
use multibot_live::Runtime;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{flags, links, toast, updates};

/// What an entry is of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Threads,
    Thread(SharedString),
    Whiteboard(SharedString),
    /// What a feature answers a command of its own: about a thread, or with
    /// none about them all.
    Feature {
        thread: Option<SharedString>,
        feature: &'static str,
        name: &'static str,
        input: String,
    },
}

impl Key {
    pub fn feature(
        feature: &'static str,
        name: &'static str,
        thread: Option<SharedString>,
        input: Value,
    ) -> Self {
        Self::Feature {
            thread,
            feature,
            name,
            input: input.to_string(),
        }
    }

    /// What it is of, as the log names it.
    fn name(&self) -> String {
        match self {
            Self::Threads => "threads".into(),
            Self::Thread(_) => "thread".into(),
            Self::Whiteboard(_) => "whiteboard".into(),
            Self::Feature { feature, name, .. } => format!("{feature}.{name}"),
        }
    }

    fn asks(&self) -> Value {
        match self {
            Self::Threads => command("threads.list", json!({})),
            Self::Thread(id) => command("thread.get", json!({ "threadId": &**id })),
            Self::Whiteboard(id) => command("whiteboard.get", json!({ "threadId": &**id })),
            Self::Feature {
                thread,
                feature,
                name,
                input,
            } => feature_command(
                feature,
                name,
                thread.as_deref(),
                serde_json::from_str(input).unwrap_or_default(),
            ),
        }
    }

    /// Whether a change makes it out of date: a thread's whiteboard only that,
    /// what a feature keeps only what that feature answers, and anything else
    /// of a thread's all of it but those, and the list. A change of which
    /// threads there are is one of everything.
    fn stale(&self, change: &Change) -> bool {
        let Some(changed) = change.thread_id.as_deref() else {
            return true;
        };
        let featured = change.feature.is_some() || changed == SHARED;
        match self {
            Self::Threads => !change.whiteboard && !featured,
            Self::Thread(id) => &**id == changed && !change.whiteboard && !featured,
            Self::Whiteboard(id) => &**id == changed && change.whiteboard,
            Self::Feature {
                thread, feature, ..
            } => {
                thread.as_deref().unwrap_or(SHARED) == changed
                    && featured
                    && change
                        .feature
                        .as_deref()
                        .is_none_or(|name| name == *feature)
            }
        }
    }
}

type Held = Arc<dyn Any + Send + Sync>;
type Parse = fn(Value) -> Result<Held>;

struct Entry {
    value: Option<Held>,
    /// Why the last load failed, until one succeeds or the servers change.
    failure: Option<SharedString>,
    stale: bool,
    parse: Parse,
    loading: Option<Task<()>>,
    /// Who waits for it to be up to date.
    waiting: Vec<oneshot::Sender<()>>,
}

/// How the app is getting the runtime going.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Doing(Progress),
    Connected,
    Failed {
        error: SharedString,
        update_app: bool,
    },
}

/// The board's running commentary does not invalidate the thread or its files.
impl gpui::EventEmitter<Change> for Store {}

pub struct Store {
    pub status: Status,
    pub state: Option<Rc<RuntimeState>>,
    connection: Option<Connection>,
    link: Link,
    entries: HashMap<Key, Entry>,
    /// Keeps the runtime connected.
    following: Task<()>,
    /// One task for the whole app, including across reconnects.
    staging: Option<Task<()>>,
    runtime_update: Option<RuntimeUpdate>,
}

/// The connection there is now, for what outlives one of them.
#[derive(Clone, Default)]
struct Link(Arc<Mutex<Option<Connection>>>);

impl Runtime for Link {
    fn ask(&self, method: &'static str, args: Value) -> BoxFuture<'static, Result<Value>> {
        let connection = self.0.lock().unwrap().clone();
        Box::pin(async move {
            let connection = connection.ok_or_else(away)?;
            connection.ask(method, args).await
        })
    }
}

fn away() -> anyhow::Error {
    anyhow!("Multibot isn't connected.")
}

struct Handle(Entity<Store>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let store = cx.new(|cx| Store {
        status: Status::Doing(Progress::Connecting),
        state: None,
        connection: None,
        link: Link::default(),
        entries: HashMap::new(),
        following: Store::follow(None, cx),
        staging: None,
        runtime_update: None,
    });
    cx.set_global(Handle(store));
}

/// For views to observe.
pub fn store(cx: &App) -> Entity<Store> {
    cx.global::<Handle>().0.clone()
}

/// The runtime, for what is live: voice, and other computers' screens.
pub fn runtime(cx: &App) -> Arc<dyn Runtime> {
    Arc::new(store(cx).read(cx).link.clone())
}

pub fn status(cx: &App) -> Status {
    store(cx).read(cx).status.clone()
}

/// The runtime's state, once it told it.
pub fn state(cx: &App) -> Option<Rc<RuntimeState>> {
    store(cx).read(cx).state.clone()
}

#[derive(Clone)]
pub enum RuntimeUpdate {
    Progress(SharedString),
    Failed(SharedString),
    Interrupted {
        note: SharedString,
        switch_from: Option<String>,
    },
    Switch(install::ChannelChange),
}

pub const WAITING_FOR_IDLE: &str = "Multibot will finish updating when all threads are idle.";

pub fn runtime_update(cx: &App) -> Option<RuntimeUpdate> {
    store(cx).read(cx).runtime_update.clone()
}

/// Why an action requiring a newer local runtime is still waiting.
pub fn runtime_hint(cx: &App) -> Option<SharedString> {
    runtime_update(cx).map(|status| match status {
        RuntimeUpdate::Progress(note)
        | RuntimeUpdate::Failed(note)
        | RuntimeUpdate::Interrupted { note, .. } => note,
        RuntimeUpdate::Switch(install::ChannelChange { from, to, .. }) => {
            format!("To switch from {from}, choose “Use {to} runtime” in Settings → Updates.")
                .into()
        }
    })
}

/// Retry a transfer on the live connection, keeping the board and its draft.
pub fn retry_runtime(cx: &mut App) {
    store(cx).update(cx, |this, cx| {
        let Some(RuntimeUpdate::Interrupted { switch_from, .. }) = &this.runtime_update else {
            return;
        };
        let switch_from = switch_from.clone();
        // Interrupted is only set between attempts. Cancel the backoff timer.
        this.staging = None;
        this.runtime_update = None;
        this.stage_runtime(switch_from, cx);
        cx.notify();
    });
}

/// A managed runtime can be shared with Multiwork. Only change its channel
/// when the user chooses the offered update for this particular release.
pub fn switch_runtime(cx: &mut App) {
    store(cx).update(cx, |this, cx| {
        let Some(RuntimeUpdate::Switch(change)) = &this.runtime_update else {
            return;
        };
        let change = change.clone();
        this.runtime_update = None;
        if this.connection.is_some() {
            this.stage_runtime(Some(change.running), cx);
        } else {
            this.status = Status::Doing(Progress::Connecting);
            this.following = Store::follow(Some(change), cx);
        }
        cx.notify();
    });
}

/// Tries again to get the runtime going after it failed.
pub fn retry(cx: &mut App) {
    store(cx).update(cx, |store, cx| {
        store.runtime_update = None;
        store.following = Store::follow(None, cx);
    });
}

/// An entry's value, loading it first or again where that is due. What it held
/// stays meanwhile.
pub fn read<T: DeserializeOwned + Send + Sync + 'static>(
    key: &Key,
    cx: &mut App,
) -> Option<Arc<T>> {
    store(cx).update(cx, |store, cx| {
        let entry = store.entries.entry(key.clone()).or_insert_with(|| Entry {
            value: None,
            failure: None,
            stale: true,
            parse: |value| Ok(Arc::new(serde_json::from_value::<T>(value)?)),
            loading: None,
            waiting: Vec::new(),
        });
        if entry.stale && entry.loading.is_none() && store.connection.is_some() {
            store.load(key.clone(), cx);
        }
        store.entries[key].value.clone()?.downcast().ok()
    })
}

pub fn threads(cx: &mut App) -> Option<Arc<Threads>> {
    read(&Key::Threads, cx)
}

pub fn thread(id: &SharedString, cx: &mut App) -> Option<Arc<ThreadDetail>> {
    read::<Option<Arc<ThreadDetail>>>(&Key::Thread(id.clone()), cx)?
        .as_ref()
        .clone()
}

/// Why an entry's last load failed.
pub fn failure(key: &Key, cx: &App) -> Option<SharedString> {
    store(cx).read(cx).entries.get(key)?.failure.clone()
}

/// Changes what an entry shows at once, ahead of what the servers will say.
pub fn patch<T: Clone + Send + Sync + 'static>(
    key: &Key,
    cx: &mut App,
    change: impl FnOnce(&mut T),
) {
    store(cx).update(cx, |store, cx| {
        let Some(entry) = store.entries.get_mut(key) else {
            return;
        };
        let Some(value) = entry
            .value
            .clone()
            .and_then(|value| value.downcast::<T>().ok())
        else {
            return;
        };
        let mut next = (*value).clone();
        change(&mut next);
        entry.value = Some(Arc::new(next));
        cx.notify();
    });
}

pub fn patch_thread(id: &SharedString, cx: &mut App, change: impl FnOnce(&mut ThreadDetail)) {
    patch::<Option<Arc<ThreadDetail>>>(&Key::Thread(id.clone()), cx, |detail| {
        if let Some(detail) = detail {
            change(Arc::make_mut(detail));
        }
    });
}

/// Has an entry loaded again, such as after a change it showed ahead of the
/// servers failed.
pub fn refresh(key: &Key, cx: &mut App) {
    store(cx).update(cx, |store, cx| {
        if let Some(entry) = store.entries.get_mut(key) {
            entry.stale = true;
            entry.failure = None;
            cx.notify();
        }
    });
}

/// Has an entry loaded again, and settles once what it holds is what the servers
/// have, or that failed.
pub fn reload(key: &Key, cx: &mut App) -> oneshot::Receiver<()> {
    let (loaded, wait) = oneshot::channel();
    refresh(key, cx);
    store(cx).update(cx, |store, cx| {
        if let Some(entry) = store.entries.get_mut(key) {
            entry.waiting.push(loaded);
            if entry.loading.is_none() {
                store.load(key.clone(), cx);
            }
        }
    });
    wait
}

/// Asks the runtime one of its methods, with its arguments as a JSON array.
pub fn ask<T: DeserializeOwned + Send + 'static>(
    method: &'static str,
    args: Value,
    cx: &App,
) -> Task<Result<T>> {
    let Some(connection) = store(cx).read(cx).connection.clone() else {
        return Task::ready(Err(away()));
    };
    cx.background_spawn(async move { connection.ask(method, args).await })
}

/// Sends the servers a command.
pub fn call<T: DeserializeOwned + Send + 'static>(command: Value, cx: &App) -> Task<Result<T>> {
    ask("call", json!([command]), cx)
}

/// Sends the servers a command whose answer says nothing, telling the user if
/// it fails, when what `key` showed ahead of them is taken back.
pub fn send(command: Value, key: Option<Key>, cx: &mut App) {
    let sent = call::<Value>(command, cx);
    cx.spawn(async move |cx| {
        if let Err(error) = sent.await {
            cx.update(|cx| {
                if let Some(key) = key {
                    refresh(&key, cx);
                }
                toast::error(&error, cx);
            });
        }
    })
    .detach();
}

/// Asks the runtime a method that answers nothing, telling the user if it
/// fails.
pub fn tell(method: &'static str, args: Value, cx: &mut App) {
    let told = ask::<Value>(method, args, cx);
    cx.spawn(async move |cx| {
        if let Err(error) = told.await {
            cx.update(|cx| toast::error(&error, cx));
        }
    })
    .detach();
}

impl Store {
    fn load(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let entry = self.entries.get_mut(&key).unwrap();
        entry.stale = false;
        let parse = entry.parse;
        let command = key.asks();
        let asked = cx.background_spawn(async move {
            parse(connection.ask::<Value>("call", json!([command])).await?)
        });
        entry.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = asked.await;
            this.update(cx, |this, cx| {
                let Some(entry) = this.entries.get_mut(&key) else {
                    return;
                };
                entry.loading = None;
                if !entry.stale {
                    entry.waiting.clear();
                }
                match loaded {
                    Ok(value) => {
                        if !entry.stale {
                            if key == Key::Threads
                                && let Some(list) = value.downcast_ref::<Threads>()
                            {
                                crate::whiteboard::listed(
                                    false,
                                    list.threads.iter().map(|thread| thread.id.as_str()),
                                    cx,
                                );
                            } else if key == crate::team::key()
                                && let Some(teams) = value.downcast_ref::<Vec<crate::team::Team>>()
                            {
                                crate::whiteboard::listed(
                                    true,
                                    teams
                                        .iter()
                                        .filter(|team| !team.gone)
                                        .map(|team| team.chat.id.as_str()),
                                    cx,
                                );
                            }
                        }
                        entry.value = Some(value);
                        entry.failure = None;
                    }
                    Err(error) => {
                        client_log::error(
                            "store",
                            "Something of the servers couldn't be loaded.",
                            json!({ "error": format!("{error:#}"), "key": key.name() }),
                        );
                        entry.failure = Some(error.to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        if change.board_text.is_some() {
            cx.emit(change.clone());
            return;
        }
        for (key, entry) in &mut self.entries {
            if key.stale(change) {
                entry.stale = true;
                entry.failure = None;
            }
        }
        cx.notify();
    }

    fn connect(&mut self, connection: Option<Connection>) {
        // A replacement connection must check its own release immediately,
        // even when the previous one was waiting for a download retry.
        if connection.is_none()
            && matches!(self.runtime_update, Some(RuntimeUpdate::Interrupted { .. }))
        {
            self.staging = None;
        }
        if connection.is_none()
            || self.staging.is_none()
            || connection
                .as_ref()
                .is_some_and(|c| c.runtime.version == updates::VERSION)
        {
            self.runtime_update = None;
        }
        *self.link.0.lock().unwrap() = connection.clone();
        self.connection = connection;
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    /// Leave the connection usable during the download and try again after
    /// a network failure. Each attempt checks the release now running.
    fn stage_runtime(&mut self, switch_from: Option<String>, cx: &mut Context<Self>) {
        if self.staging.is_some() || !updates::RELEASED {
            return;
        }
        self.staging = Some(cx.spawn(async move |this, cx| {
            let mut backoff = [60, 300].into_iter();
            loop {
                let Ok(Some((running, options))) = this.update(cx, |this, cx| {
                    let running = this.connection.as_ref()?.runtime.version.clone();
                    if running == updates::VERSION {
                        return None;
                    }
                    if matches!(this.runtime_update, Some(RuntimeUpdate::Interrupted { .. })) {
                        this.runtime_update = None;
                        cx.notify();
                    }
                    Some((running, options(cx)))
                }) else {
                    break;
                };
                let from = running.clone();
                let change_channel = switch_from.as_ref() == Some(&running);
                let (doing, mut done) = mpsc::unbounded();
                let task = io().spawn(async move {
                    install::catch_up(&options, &from, change_channel, |progress| {
                        doing.unbounded_send(progress).ok();
                    })
                    .await
                });
                let mut last = None;
                while let Some(progress) = done.next().await {
                    let hint: SharedString = match progress {
                        Progress::Downloading { received, total } => {
                            let percent = received.saturating_mul(100) / total.max(1);
                            if last == Some(percent) {
                                continue;
                            }
                            last = Some(percent);
                            format!("Downloading the Multibot runtime… {percent}%").into()
                        }
                        Progress::Updating => "Checking for a compatible Multibot runtime…".into(),
                        Progress::Installing => "Installing the Multibot runtime…".into(),
                        _ => continue,
                    };
                    this.update(cx, |this, cx| {
                        if this
                            .connection
                            .as_ref()
                            .is_some_and(|c| c.runtime.version == running)
                        {
                            this.runtime_update = Some(RuntimeUpdate::Progress(hint));
                            cx.notify();
                        }
                    })
                    .ok();
                }
                let result = task.await.unwrap_or_else(|error| Err(error.into()));
                let Ok(Some(delay)) = this.update(cx, |this, cx| {
                    if this.connection.as_ref()?.runtime.version != running {
                        return Some(0);
                    }
                    cx.notify();
                    match result {
                        Ok(outcome) => {
                            this.runtime_update = match outcome {
                                CatchUp::Current | CatchUp::Unmanaged => None,
                                CatchUp::AnotherChannel(change) => {
                                    Some(RuntimeUpdate::Switch(change))
                                }
                                CatchUp::Rejected => Some(RuntimeUpdate::Failed(
                                    install::Rejected.to_string().into(),
                                )),
                                CatchUp::Staged => {
                                    Some(RuntimeUpdate::Progress(WAITING_FOR_IDLE.into()))
                                }
                            };
                            None
                        }
                        Err(error) => {
                            client_log::warn(
                                "runtime",
                                "Couldn't download the runtime for this version of Multibot.",
                                json!({ "error": format!("{error:#}") }),
                            );
                            if !install::interrupted(&error) {
                                this.runtime_update = Some(RuntimeUpdate::Failed(
                                    install::failure_hint(&error).into(),
                                ));
                                return None;
                            }
                            let delay = backoff.next();
                            let note = if delay.is_some() {
                                "Download interrupted. Multibot will try again automatically."
                            } else {
                                "Download failed. Check your connection."
                            };
                            this.runtime_update = Some(RuntimeUpdate::Interrupted {
                                note: note.into(),
                                switch_from: switch_from.clone(),
                            });
                            delay
                        }
                    }
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_secs(delay))
                    .await;
            }
            this.update(cx, |this, _| this.staging = None).ok();
        }));
    }

    /// Gets the runtime going and stays connected to it: one that ends, as on
    /// moving to a newer release, is connected to again, and only one that
    /// fails a few times over is told to the user.
    fn follow(mut approved: Option<install::ChannelChange>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut tries = 0;
            loop {
                let Err(error) = Self::stay(&this, &mut tries, &mut approved, cx).await else {
                    return;
                };
                tries += 1;
                let attempt = approved.take();
                let switching = attempt.is_some();
                let change = error
                    .downcast_ref::<install::ChannelChange>()
                    .cloned()
                    .or_else(|| attempt.filter(|_| install::interrupted(&error)));
                let update_app = change.is_some()
                    || error.is::<install::Rejected>()
                    || error
                        .downcast_ref::<Mismatch>()
                        .is_some_and(|m| !m.runtime_older());
                let failed = tries > 3 || update_app || switching;
                let updated = this.update(cx, |this, cx| {
                    this.connect(None);
                    if failed {
                        if let Some(change) = change {
                            this.runtime_update = Some(RuntimeUpdate::Switch(change));
                        } else {
                            client_log::error(
                                "runtime",
                                "Multibot's runtime could not be reached.",
                                json!({ "error": format!("{error:#}") }),
                            );
                        }
                        this.set_status(
                            Status::Failed {
                                error: error.to_string().into(),
                                update_app,
                            },
                            cx,
                        );
                    } else {
                        this.set_status(Status::Doing(Progress::Connecting), cx);
                    }
                });
                if updated.is_err() || failed {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(tries))
                    .await;
            }
        })
    }

    /// Connects, and follows what the runtime tells until it ends.
    async fn stay(
        this: &gpui::WeakEntity<Self>,
        tries: &mut u64,
        approved: &mut Option<install::ChannelChange>,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let (doing, mut done) = mpsc::unbounded();
        let options = cx.update(|cx| options(cx));
        let switch_from = approved.as_ref().map(|change| change.running.clone());
        let connecting = io().spawn(async move {
            install::ensure(&options, switch_from.as_deref(), |progress| {
                doing.unbounded_send(progress).ok();
            })
            .await
        });
        while let Some(progress) = done.next().await {
            this.update(cx, |this, cx| this.set_status(Status::Doing(progress), cx))?;
        }
        let (connection, mut events) = connecting.await??;
        *approved = None;
        // The AppImage, whose mount moves at each launch.
        let exe = std::env::var_os("APPIMAGE")
            .map_or_else(std::env::current_exe, |app| Ok(app.into()))?;
        let mut command = vec![json!(exe)];
        // The runtime can be a service without the window's environment.
        // Preserve extraction mode on Linux computers without FUSE.
        #[cfg(target_os = "linux")]
        if std::env::var_os("APPIMAGE").is_some()
            && (std::env::var_os("APPIMAGE_EXTRACT_AND_RUN").is_some()
                || std::env::var_os("APPDIR").is_some_and(|dir| {
                    std::path::Path::new(&dir).file_name().is_some_and(|name| {
                        name.as_encoded_bytes().starts_with(b"appimage_extracted_")
                    })
                }))
        {
            command.push(json!("--appimage-extract-and-run"));
        }
        command.push(json!("render-whiteboard"));
        connection
            .ask::<Value>("registerRenderer", json!([command, { "typst": true }]))
            .await?;
        let flags = cx.update(|cx| flags::on(cx));
        connection.ask::<Value>("setFlags", json!([flags])).await?;
        connection
            .ask::<Value>("windowCan", json!([FEATURES]))
            .await?;
        let state: RuntimeState = connection.ask("state", json!([])).await?;
        *tries = 0;
        this.update(cx, |this, cx| {
            this.connect(Some(connection));
            this.state = Some(Rc::new(state));
            this.status = Status::Connected;
            this.stage_runtime(None, cx);
            this.changed(&Change::default(), cx);
        })?;
        while let Some(event) = events.next().await {
            match event {
                Event::State(state) => this.update(cx, |this, cx| {
                    this.state = Some(Rc::new(*state));
                    cx.notify();
                })?,
                Event::Change(change) => this.update(cx, |this, cx| this.changed(&change, cx))?,
                Event::Open(url) => cx.update(|cx| links::browse(&url, cx)),
            }
        }
        Err(anyhow!("Multibot's runtime ended."))
    }
}

/// The features this window shows, which the runtime tells the bot of.
const FEATURES: [&str; 19] = [
    "approvals",
    "connectors",
    "drafts",
    "email",
    "library",
    "media",
    "memory",
    "notifications",
    "pages",
    "primary",
    "search",
    "skills",
    "takeover",
    "team",
    "triggers",
    "vault",
    "voice",
    crate::whiteboard::REPL,
    crate::whiteboard::GRID,
];

fn options(cx: &App) -> install::Options {
    install::Options {
        client: format!("Multibot {}", updates::VERSION),
        channel: updates::channel(cx).name(),
        release: updates::RELEASED.then_some(updates::VERSION),
        runtime: std::env::var("MULTIBOTS_RUNTIME")
            .unwrap_or_default()
            .split_whitespace()
            .map(Into::into)
            .collect(),
    }
}
