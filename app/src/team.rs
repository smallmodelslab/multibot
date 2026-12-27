//! Team bots: a bot shared with other people, each of whom has a chat of their
//! own with it (`src/shared/features/team.ts`).

use std::sync::Arc;

use gpui::{App, SharedString};
use multibot_client::protocol::{Accessories, Millis, Thread};
use serde::Deserialize;
use serde_json::Value;

use crate::store::{self, Key};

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
}

pub fn key() -> Key {
    Key::feature("team", "list", None, Value::Null)
}

/// Every team bot the user is in.
pub fn teams(cx: &mut App) -> Option<Arc<Vec<Team>>> {
    store::read(&key(), cx)
}
