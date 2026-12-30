//! What of a thread's is for the user to look at: what it asks of them, and
//! what it said that they haven't seen (`src/shared/attention.ts`).

use std::collections::HashMap;

use gpui::App;
use multibot_client::protocol::{Role, Thread};
use serde::{Deserialize, Serialize};

use crate::{
    kept::{keep, kept},
    notifications,
    time::now,
};

/// What a thread says it is doing while it uses its server's screen.
pub const USING_SCREEN: &str = "Using the screen";
/// And between its tools: the typing dots say that with no words beside them.
pub const THINKING: &str = "Thinking";

/// How far the user has seen a thread's conversation: to the message that was
/// its newest at `at`, or none when they marked it unread then.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Seen {
    pub id: Option<String>,
    pub at: f64,
}

/// What of a thread's waits for the user: the drafts to send or not, and the
/// cards to decide.
pub fn waits(thread: &Thread) -> Vec<String> {
    let several = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(one.to_owned()),
        _ => Some(format!("{count} {many}")),
    };
    [
        several(
            thread.drafts,
            "A text waits for you to send it",
            "texts wait for you to send them",
        ),
        several(
            thread.waiting,
            "A card waits for your answer",
            "cards wait for your answer",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether a thread said something the user hasn't seen, or they marked it
/// unread and haven't written to it since. What shows what they did themselves
/// is no news to them.
pub fn is_unread(thread: &Thread, seen: Option<&Seen>) -> bool {
    let last = thread.last.as_ref();
    let theirs = last.is_some_and(|last| last.role == Role::User && last.from.is_none());
    match seen {
        Some(Seen { id: None, at }) => !(theirs && last.is_some_and(|last| last.at > *at)),
        _ => last.is_some_and(|last| {
            !theirs && !last.known && seen.and_then(|seen| seen.id.as_ref()) != Some(&last.id)
        }),
    }
}

pub fn unread(thread: &Thread, cx: &App) -> bool {
    is_unread(thread, kept(cx).seen.get(&thread.id))
}

/// Takes what is later than what the window has, as when the user saw a thread
/// on another computer. Whether anything was.
pub fn take_seen(taken: HashMap<String, Seen>, cx: &mut App) -> bool {
    let later: Vec<_> = taken
        .into_iter()
        .filter(|(id, seen)| kept(cx).seen.get(id).is_none_or(|had| seen.at > had.at))
        .collect();
    if later.is_empty() {
        return false;
    }
    keep(cx, |kept| kept.seen.extend(later));
    notifications::look(cx);
    true
}

/// When a change to what was kept is made: later than it, though another
/// computer's clock is ahead of this one's.
fn after(id: &str, cx: &App) -> f64 {
    kept(cx)
        .seen
        .get(id)
        .map_or(now(), |seen| now().max(seen.at + 1.))
}

pub fn mark_read(thread: &Thread, cx: &mut App) -> bool {
    let Some(last) = &thread.last else {
        return false;
    };
    let seen = kept(cx).seen.get(&thread.id);
    if seen.is_some_and(|seen| seen.id.as_ref() == Some(&last.id)) {
        return false;
    }
    let seen = Seen {
        id: Some(last.id.clone()),
        at: after(&thread.id, cx),
    };
    take_seen(HashMap::from([(thread.id.clone(), seen)]), cx)
}

pub fn mark_unread(thread: &Thread, cx: &mut App) {
    let seen = Seen {
        id: None,
        at: after(&thread.id, cx),
    };
    take_seen(HashMap::from([(thread.id.clone(), seen)]), cx);
}
