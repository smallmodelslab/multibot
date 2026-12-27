//! Team bots: a bot shared with other people, each of whom has a chat of their
//! own with it (`src/shared/features/team.ts`).

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use gpui::{App, SharedString, Task};
use multibot_client::protocol::{Accessories, Millis, Thread, feature_command};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    store::{self, Key},
    toast,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TeamRole {
    Owner,
    Member,
}

/// Someone a team bot is shared with, as its owner sees them: `link` is their
/// invitation's while they have yet to join.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub link: Option<String>,
}

/// Something a team bot was taught for everyone in it. One its owner didn't
/// teach is `waiting` until they approve it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Lesson {
    pub id: String,
    pub text: String,
    pub person: String,
    pub by: String,
    pub at: Millis,
    pub waiting: bool,
    pub replaces: Option<String>,
}

/// A team bot the user is in: as it is now, or as it last was while it is
/// `away`, when it can't be reached, without what is its owner's alone; or once
/// it is `gone`: deleted, or they were removed from it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub hue: f32,
    pub accessories: Accessories,
    pub role: TeamRole,
    pub you: String,
    pub owner: String,
    pub instructions: Option<String>,
    pub members: Option<Vec<Member>>,
    pub lessons: Option<Vec<Lesson>>,
    /// Their own chat with it, which nobody else in it sees.
    pub chat: Thread,
    pub away: bool,
    pub gone: bool,
    /// Their server hears of what changes; the window asks again by itself
    /// otherwise.
    pub live: bool,
}

impl Team {
    /// Why nothing can be said to it.
    pub fn hold(&self) -> Option<SharedString> {
        self.gone
            .then(|| format!("You're no longer in {}.", self.name).into())
    }

    /// Why nothing can be asked of it now, when what is its owner's alone isn't
    /// known either.
    pub fn away_hold(&self) -> Option<SharedString> {
        self.away
            .then(|| format!("{} can't be reached now", self.name).into())
    }

    pub fn owned(&self) -> bool {
        self.role == TeamRole::Owner && !self.gone
    }

    pub fn shared_with(&self) -> String {
        if self.role == TeamRole::Member {
            return format!("Shared by {}", self.owner);
        }
        match self.members.as_deref().unwrap_or_default() {
            _ if self.away => "Can't be reached now".into(),
            [] => "Not shared yet".into(),
            [member] => format!("Shared with {}", member.name),
            members => format!("Shared with {} people", members.len()),
        }
    }

    /// How many lessons wait for its owner to approve them.
    pub fn to_review(&self) -> usize {
        self.lessons
            .iter()
            .flatten()
            .filter(|lesson| lesson.waiting)
            .count()
    }
}

const CHAT: &str = "team-";

/// The thread a team bot's chat is, once the list has it.
pub fn chat(id: &str) -> String {
    format!("{CHAT}{id}")
}

pub fn is_chat(thread: &str) -> bool {
    thread.starts_with(CHAT)
}

pub fn key() -> Key {
    Key::feature("team", "list", None, Value::Null)
}

/// Every team bot the user is in.
pub fn teams(cx: &mut App) -> Option<Arc<Vec<Team>>> {
    store::read(&key(), cx)
}

/// Asks something of one; the list has what came of it once this settles.
pub fn ask(id: &str, path: &'static str, input: Value, cx: &App) -> Task<Result<()>> {
    let input = json!({ "id": id, "input": input, "path": path });
    let asked = store::call::<Value>(feature_command("team", "ask", None, input), cx);
    cx.spawn(async move |cx| {
        asked.await?;
        cx.update(|cx| store::reload(&key(), cx)).await.ok();
        Ok(())
    })
}

/// Asks something of one that shows at once, `ahead` of its answer.
pub fn ask_ahead(
    team: &Team,
    path: &'static str,
    input: Value,
    ahead: impl FnOnce(&mut Team),
    cx: &mut App,
) {
    store::patch::<Vec<Team>>(&key(), cx, |teams| {
        if let Some(team) = teams.iter_mut().find(|each| each.id == team.id) {
            ahead(team);
        }
    });
    let asked = ask(&team.id, path, input, cx);
    cx.spawn(async move |cx| {
        if let Err(error) = asked.await {
            cx.update(|cx| {
                store::refresh(&key(), cx);
                toast::error(&error, cx);
            });
        }
    })
    .detach();
}

/// Changes one of the user's own.
pub fn change(team: &Team, change: Value, ahead: impl FnOnce(&mut Team), cx: &mut App) {
    ask_ahead(team, "/owner/change", change, ahead, cx);
}

/// Asks how the team bots are before their server stops hearing from them, and
/// more often while it hears from one not at all.
pub fn init(cx: &mut App) {
    const LOOK: Duration = Duration::from_secs(10);
    const LOOKS_KEPT: u32 = 24;
    cx.spawn(async |cx| {
        let mut looks = 0;
        loop {
            cx.background_executor().timer(LOOK).await;
            looks += 1;
            cx.update(|cx| {
                let teams = teams(cx).unwrap_or_default();
                let deaf = teams.iter().any(|team| !team.gone && !team.live);
                if deaf || looks >= LOOKS_KEPT && !teams.is_empty() {
                    looks = 0;
                    store::refresh(&key(), cx);
                }
            });
        }
    })
    .detach();
}
