//! What the user has said of parts of what the bot's features show, such as a
//! chart of a page: over the composer until their next message takes it along,
//! while the app is open.

use std::collections::HashMap;

use gpui::{App, AppContext as _, Entity, Global, SharedString};
use multibot_client::protocol::Comment;

/// By the thread they are for.
#[derive(Default)]
pub struct Comments(HashMap<SharedString, Vec<Comment>>);

struct Handle(Entity<Comments>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let comments = cx.new(|_| Comments::default());
    cx.set_global(Handle(comments));
}

/// For views to observe.
pub fn comments(cx: &App) -> Entity<Comments> {
    cx.global::<Handle>().0.clone()
}

pub fn of<'a>(thread: &SharedString, cx: &'a App) -> &'a [Comment] {
    let all = &cx.global::<Handle>().0.read(cx).0;
    all.get(thread).map_or(&[], Vec::as_slice)
}

pub fn change<R>(
    thread: &SharedString,
    cx: &mut App,
    change: impl FnOnce(&mut Vec<Comment>) -> R,
) -> R {
    comments(cx).update(cx, |comments, cx| {
        cx.notify();
        change(comments.0.entry(thread.clone()).or_default())
    })
}
