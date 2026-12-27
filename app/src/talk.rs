//! Who the user talks with, and about what: the bot, in its main thread or one
//! of the others, or a team bot.

use std::sync::Arc;

use gpui::{App, SharedString};
use multibot_client::protocol::{Accessories, Host, Role, RuntimeState, Thread, Threads};

use crate::{
    attention::waits,
    avatar::{Avatar, Mood},
    nav::nav,
    store,
    team::{Team, teams},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub id: SharedString,
    /// Who answers.
    pub name: SharedString,
    pub hue: f32,
    pub accessories: Accessories,
    /// What the thread is called: the bot's name for its main one.
    pub title: SharedString,
    pub main: bool,
    pub thread: Thread,
    /// The servers don't have it yet: the first message starts it.
    pub starts: bool,
    pub team: Option<Team>,
}

/// What a thread is called until it has a name.
pub const UNNAMED: &str = "New thread";

pub fn title(thread: &Thread, threads: &Threads) -> SharedString {
    if thread.id == threads.bot.main {
        threads.bot.name.clone().into()
    } else {
        match thread.title.as_deref() {
            Some(title) if !title.is_empty() => title.to_owned().into(),
            _ => UNNAMED.into(),
        }
    }
}

fn own(threads: &Threads, thread: Thread, starts: bool) -> Talk {
    Talk {
        id: thread.id.clone().into(),
        name: threads.bot.name.clone().into(),
        hue: threads.bot.hue,
        accessories: threads.bot.accessories.clone(),
        title: title(&thread, threads),
        main: thread.id == threads.bot.main,
        thread,
        starts,
        team: None,
    }
}

fn shared(team: &Team) -> Talk {
    Talk {
        id: team.chat.id.clone().into(),
        name: team.name.clone().into(),
        hue: team.hue,
        accessories: team.accessories.clone(),
        title: team.name.clone().into(),
        main: false,
        thread: team.chat.clone(),
        starts: false,
        team: Some(team.clone()),
    }
}

/// The thread of an id, as long as there is one.
pub fn talk(id: &str, cx: &mut App) -> Option<Talk> {
    if let Some(threads) = store::threads(cx)
        && let Some(thread) = threads.threads.iter().find(|thread| thread.id == id)
    {
        return Some(own(&threads, thread.clone(), false));
    }
    let teams = teams(cx)?;
    teams.iter().find(|team| team.chat.id == id).map(shared)
}

/// The one on screen, or last there; the main one where that is gone.
pub fn current(cx: &mut App) -> Option<Talk> {
    let nav = nav(cx);
    let id = nav.read(cx).thread.clone();
    let starting = nav.read(cx).starting.clone();
    if let Some(id) = &id
        && let Some(talk) = talk(id, cx)
    {
        return Some(talk);
    }
    let threads = store::threads(cx)?;
    if let Some(id) = id.filter(|id| starting.as_ref() == Some(id)) {
        let thread = Thread {
            id: id.to_string(),
            server: store::state(cx)?.hosts.first()?.id.clone(),
            ..Thread::default()
        };
        return Some(own(&threads, thread, true));
    }
    talk(&threads.bot.main, cx)
}

/// The bot's other threads: the pinned ones first, then the newest.
pub fn arranged(threads: &Threads) -> Vec<Thread> {
    let mut others: Vec<_> = threads
        .threads
        .iter()
        .filter(|thread| thread.id != threads.bot.main)
        .cloned()
        .collect();
    let newest = |thread: &Thread| {
        thread
            .last
            .as_ref()
            .map_or(thread.created_at, |last| last.at.max(thread.created_at))
    };
    others.sort_by(|a, b| {
        b.pinned_at
            .is_some()
            .cmp(&a.pinned_at.is_some())
            .then_with(|| match (a.pinned_at, b.pinned_at) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                _ => newest(b).total_cmp(&newest(a)),
            })
    });
    others
}

pub fn mood(thread: &Thread) -> Mood {
    if thread.working.is_some() {
        Mood::Working
    } else if !waits(thread).is_empty() {
        Mood::Asking
    } else {
        Mood::Resting
    }
}

impl Talk {
    pub fn avatar(&self, id: &'static str, size: f32) -> Avatar {
        Avatar::of(id, self.hue, self.accessories.clone(), gpui::px(size)).mood(mood(&self.thread))
    }

    /// Who wrote a message, by its role.
    pub fn author(&self, role: Role, state: Option<&RuntimeState>) -> SharedString {
        match (role, state) {
            (Role::User, Some(state)) if !state.user.is_empty() => state.user.clone().into(),
            (Role::User, _) => "You".into(),
            _ => self.name.clone(),
        }
    }

    /// Why nothing can be said in it.
    pub fn hold(&self) -> Option<SharedString> {
        self.team.as_ref()?.hold()
    }

    pub fn host<'a>(&self, state: &'a RuntimeState) -> Option<&'a Host> {
        state.host(&self.thread.server)
    }

    /// The server that can't answer in it, for want of a model. Another one
    /// with a model runs what the bot is sent, though not in a voice chat,
    /// which stays with its server, nor in a thread kept on one.
    pub fn without_model<'a>(&self, state: &'a RuntimeState) -> Option<&'a Host> {
        let host = self.host(state)?;
        let stays = self.thread.call.is_some()
            || self
                .thread
                .runs_on
                .as_ref()
                .is_some_and(|on| on.id == host.id)
            // Without one, it waits for Multibot Cloud, which says so.
            || state.cloud != "offline"
                && !state
                    .hosts
                    .iter()
                    .any(|each| each.server && each.model.is_some());
        (host.model.is_none() && stays).then_some(host)
    }
}

/// The threads and team bots something can be sent on to.
pub fn targets(except: &str, cx: &mut App) -> Vec<Talk> {
    let mut all = Vec::new();
    if let Some(threads) = store::threads(cx) {
        let main = threads
            .threads
            .iter()
            .find(|thread| thread.id == threads.bot.main)
            .cloned();
        all.extend(
            main.into_iter()
                .chain(arranged(&threads))
                .map(|thread| own(&threads, thread, false)),
        );
    }
    let teams = teams(cx).unwrap_or_else(|| Arc::new(Vec::new()));
    all.extend(teams.iter().filter(|team| !team.gone).map(shared));
    all.retain(|talk| *talk.id != *except);
    all
}
