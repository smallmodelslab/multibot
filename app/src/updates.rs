//! The app's own release, the channel it follows, and moving to a newer one:
//! it checks soon after it starts and every four hours, downloads in the
//! background, and waits for the user to restart. A build from source has no
//! version and never updates.

use std::{path::PathBuf, time::Duration};

use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, AppContext as _, Context, Entity, Global, SharedString, Task};
use multibot_client::{
    io,
    update::{Update, find},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    kept::{keep, kept},
    toast,
};

/// This build's version, 0.0.0 from source.
pub const VERSION: &str = env!("MULTIBOT_VERSION");

/// Whether this is a signed release.
pub const RELEASED: bool = option_env!("MULTIBOT_RELEASE").is_some();

const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Nightly,
}

impl Channel {
    /// The one this build is of.
    fn own() -> Self {
        if VERSION.contains("nightly") {
            Self::Nightly
        } else {
            Self::Stable
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
        }
    }
}

/// The channel picked in the app, else its version's.
pub fn channel(cx: &App) -> Channel {
    kept(cx).channel.unwrap_or(Channel::own())
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// A build from source.
    Never,
    /// It hasn't looked yet.
    Waiting,
    Checking,
    Newest,
    /// How much of it there is, of 1.
    Downloading(f32),
    Ready(Update),
    Failed(SharedString),
}

pub struct Updates {
    pub state: State,
    /// Looks now and then, from the last time it was asked to.
    looking: Option<Task<()>>,
}

struct Handle(Entity<Updates>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let updates = cx.new(|cx| {
        let source = VERSION == "0.0.0";
        if !source {
            // What an earlier run of the app left there.
            std::fs::remove_dir_all(folder()).ok();
        }
        Updates {
            state: if source { State::Never } else { State::Waiting },
            looking: (!source).then(|| Updates::look(FIRST, cx)),
        }
    });
    cx.set_global(Handle(updates));
}

/// For views to observe.
pub fn updates(cx: &App) -> Entity<Updates> {
    cx.global::<Handle>().0.clone()
}

pub fn state(cx: &App) -> State {
    updates(cx).read(cx).state.clone()
}

/// Looks for a newer release now, unless it is at it.
pub fn check(cx: &mut App) {
    updates(cx).update(cx, |updates, cx| match updates.state {
        State::Never | State::Checking | State::Downloading(_) => {}
        _ => updates.looking = Some(Updates::look(Duration::ZERO, cx)),
    });
}

/// Follows a channel from now on, dropping what was downloaded of the other.
pub fn follow(channel: Channel, cx: &mut App) {
    keep(cx, |kept| kept.channel = Some(channel));
    updates(cx).update(cx, |updates, cx| {
        if updates.state != State::Never {
            updates.set(State::Checking, cx);
            updates.looking = Some(Updates::look(Duration::ZERO, cx));
        }
    });
}

/// Restarts into the release that was downloaded.
pub fn install(cx: &mut App) {
    let State::Ready(update) = state(cx) else {
        return;
    };
    match update.install() {
        Ok(None) => cx.quit(),
        Ok(Some(app)) => {
            cx.set_restart_path(app);
            cx.restart();
        }
        Err(error) => {
            client_log::error(
                "updates",
                "The update couldn't be installed.",
                json!({ "error": format!("{error:#}"), "version": update.version }),
            );
            toast::error(&error, cx);
            if !update.there() {
                check(cx);
            }
        }
    }
}

/// Where a release waits: a folder of the system's to clean, of the user's
/// own.
fn folder() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Multibot/update")
}

impl Updates {
    fn set(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }

    fn look(after: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut wait = after;
            loop {
                cx.background_executor().timer(wait).await;
                wait = EVERY;
                // One that is ready stays so meanwhile, and if this fails.
                let Ok(ready) = this.update(cx, |this, cx| match &this.state {
                    State::Ready(update) if update.there() => Some(update.clone()),
                    _ => {
                        this.set(State::Checking, cx);
                        None
                    }
                }) else {
                    return;
                };
                let channel = cx.update(|cx| channel(cx));
                let (told, mut parts) = mpsc::unbounded();
                let had = ready.clone();
                let looked = io().spawn(async move {
                    let own = channel == Channel::own();
                    let Some(found) = find(channel.name(), own, VERSION).await? else {
                        return Ok(None);
                    };
                    if had
                        .as_ref()
                        .is_some_and(|had| had.version == found.version())
                    {
                        return Ok(had);
                    }
                    found
                        .download(&folder(), RELEASED, |received, total| {
                            told.unbounded_send(received as f32 / total.max(1) as f32)
                                .ok();
                        })
                        .await
                        .map(Some)
                });
                while let Some(part) = parts.next().await {
                    let state = State::Downloading(part.min(1.));
                    if this.update(cx, |this, cx| this.set(state, cx)).is_err() {
                        return;
                    }
                }
                let state = match looked.await.map_err(Into::into).flatten() {
                    Ok(Some(update)) => State::Ready(update),
                    Ok(None) => State::Newest,
                    Err(error) => {
                        client_log::warn(
                            "updates",
                            "Looking for an update failed.",
                            json!({ "error": format!("{error:#}") }),
                        );
                        match ready.filter(Update::there) {
                            Some(update) => State::Ready(update),
                            None => State::Failed(error.to_string().into()),
                        }
                    }
                };
                if this.update(cx, |this, cx| this.set(state, cx)).is_err() {
                    return;
                }
            }
        })
    }
}
