//! The thread must see a just-finished drawing before it gets the prompt
//! asking about it. Images arrive before the elements that refer to them.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};

use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Entity, Global, SharedString, Task, WeakEntity};
use multibot_client::{connect::data_folder, protocol::command};
use multibot_whiteboard::{BoardFile, Element, Whiteboard, merge_elements};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::RETRY;
use crate::{kept, store, team, toast};

#[derive(Default, Deserialize, Serialize)]
struct Outbox {
    elements: HashMap<String, Element>,
    files: HashMap<String, BoardFile>,
    #[serde(skip)]
    sending: bool,
    #[serde(skip)]
    failed: bool,
    #[serde(skip)]
    waiting: Vec<oneshot::Sender<Result<()>>>,
}

#[derive(Default)]
struct Boards {
    outboxes: HashMap<String, Outbox>,
    views: Vec<WeakEntity<Whiteboard>>,
}
impl Global for Boards {}

fn path() -> PathBuf {
    data_folder().join("unsaved-boards.json")
}

fn keep(cx: &App) -> Result<()> {
    let outboxes = &cx.global::<Boards>().outboxes;
    let file = path();
    if outboxes.is_empty() {
        if file.exists() {
            fs::remove_file(file)?;
        }
    } else {
        let partial = file.with_extension("json.part");
        fs::write(&partial, serde_json::to_vec(outboxes)?)?;
        fs::rename(partial, file)?;
    }
    Ok(())
}

pub fn init(cx: &mut App) {
    let mut boards = Boards::default();
    if path().exists() {
        match fs::read(path())
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
        {
            Ok(saved) => boards.outboxes = saved,
            Err(error) => toast::error(&error, cx),
        }
    }
    let mut pending: Vec<_> = boards.outboxes.keys().cloned().collect();
    cx.set_global(boards);
    if !pending.is_empty() {
        cx.observe(&store::store(cx), move |_, cx| {
            if store::status(cx) == store::Status::Connected {
                for thread in pending.drain(..) {
                    deliver(thread, cx);
                }
            }
        })
        .detach();
    }
    cx.on_app_quit(|cx| {
        for view in cx.global::<Boards>().views.clone() {
            view.update(cx, |view, cx| view.finish(cx)).ok();
        }
        if let Err(error) = keep(cx) {
            client_log::error(
                "whiteboard",
                "Could not keep pending board changes.",
                json!({"error":error.to_string()}),
            );
        }
        async {}
    })
    .detach();
}

pub(super) fn follow(view: &Entity<Whiteboard>, cx: &mut App) {
    let views = &mut cx.global_mut::<Boards>().views;
    views.retain(|view| view.upgrade().is_some());
    views.push(view.downgrade());
}

/// Only a fresh list from the server can confirm a thread is gone. A failed
/// save or a missing local cache alone must never discard a pending edit.
pub fn listed<'a>(teams: bool, threads: impl Iterator<Item = &'a str>, cx: &mut App) {
    let now = kept::kept(cx);
    if now.boards.is_empty()
        && now.board_points.is_empty()
        && cx.global::<Boards>().outboxes.is_empty()
    {
        return;
    }
    let known: HashSet<_> = threads.collect();
    let starting = now.starting.clone();
    let present = |id: &str| {
        team::is_chat(id) != teams || starting.as_deref() == Some(id) || known.contains(id)
    };
    if now
        .boards
        .iter()
        .chain(now.board_points.keys())
        .any(|id| !present(id))
    {
        kept::keep(cx, |state| {
            state.boards.retain(|id| present(id));
            state.board_points.retain(|id, _| present(id));
        });
    }
    let pending = &mut cx.global_mut::<Boards>().outboxes;
    let before = pending.len();
    pending.retain(|id, item| !item.failed || present(id));
    if pending.len() != before
        && let Err(error) = keep(cx)
    {
        toast::error(&error, cx);
    }
}

pub(super) fn shown(thread: &str, kept: &[Element], cx: &App) -> (Vec<Element>, Vec<BoardFile>) {
    let Some(outbox) = cx.global::<Boards>().outboxes.get(thread) else {
        return (kept.to_vec(), Vec::new());
    };
    (
        merge_elements(kept, outbox.elements.values().cloned()),
        outbox.files.values().cloned().collect(),
    )
}

pub(super) fn save(
    thread: &SharedString,
    elements: Vec<Element>,
    files: Vec<BoardFile>,
    cx: &mut App,
) {
    let outbox = cx
        .global_mut::<Boards>()
        .outboxes
        .entry(thread.to_string())
        .or_default();
    for element in elements {
        outbox.elements.insert(element.id.clone(), element);
    }
    for file in files {
        outbox.files.insert(file.id.clone(), file);
    }
    deliver(thread.to_string(), cx);
}

pub fn saved(thread: &str, cx: &mut App) -> Task<Result<()>> {
    let Some(outbox) = cx.global_mut::<Boards>().outboxes.get_mut(thread) else {
        return Task::ready(Ok(()));
    };
    if outbox.failed {
        return Task::ready(Err(anyhow!("Wait for the board to save, then send again.")));
    }
    let (signal, done) = oneshot::channel();
    outbox.waiting.push(signal);
    cx.background_spawn(async move { done.await? })
}

fn deliver(thread: String, cx: &mut App) {
    let Some(outbox) = cx.global_mut::<Boards>().outboxes.get_mut(&thread) else {
        return;
    };
    if outbox.sending {
        return;
    }
    outbox.sending = true;
    let elements: Vec<_> = outbox.elements.values().cloned().collect();
    let files: Vec<_> = outbox.files.values().cloned().collect();
    cx.spawn(async move |cx| {
        let result: Result<()> = async {
            for file in &files {
                let set = json!({ "threadId": thread, "file": file });
                cx.update(|cx| store::call::<Value>(command("whiteboard.addFile", set), cx))
                    .await?;
            }
            let set = json!({ "threadId": thread, "elements": elements });
            cx.update(|cx| store::call::<Value>(command("whiteboard.save", set), cx))
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = result {
            cx.update(|cx| {
                let Some(outbox) = cx.global_mut::<Boards>().outboxes.get_mut(&thread) else {
                    return;
                };
                for waiter in outbox.waiting.drain(..) {
                    waiter
                        .send(Err(anyhow!("Couldn't save the board. {error}")))
                        .ok();
                }
                if !std::mem::replace(&mut outbox.failed, true) {
                    toast::error(&error, cx);
                    if team::is_chat(&thread) {
                        store::refresh(&team::key(), cx);
                        team::teams(cx);
                    } else {
                        store::refresh(&store::Key::Threads, cx);
                        store::threads(cx);
                    }
                }
                if let Err(error) = keep(cx) {
                    toast::error(&error, cx);
                }
            });
            cx.background_executor().timer(RETRY).await;
        } else {
            cx.update(|cx| {
                let boards = cx.global_mut::<Boards>();
                let Some(outbox) = boards.outboxes.get_mut(&thread) else {
                    return;
                };
                outbox.failed = false;
                for file in files {
                    outbox.files.remove(&file.id);
                }
                for element in elements {
                    if outbox.elements.get(&element.id) == Some(&element) {
                        outbox.elements.remove(&element.id);
                    }
                }
                if outbox.elements.is_empty() && outbox.files.is_empty() {
                    for waiter in outbox.waiting.drain(..) {
                        waiter.send(Ok(())).ok();
                    }
                    boards.outboxes.remove(&thread);
                    if path().exists()
                        && let Err(error) = keep(cx)
                    {
                        toast::error(&error, cx);
                    }
                }
            });
        }
        cx.update(|cx| {
            if let Some(outbox) = cx.global_mut::<Boards>().outboxes.get_mut(&thread) {
                outbox.sending = false;
                deliver(thread, cx);
            }
        });
    })
    .detach();
}
