//! What the user sends, on its way there: its files first, in parts, then the
//! message. A thread's go one after another, so the bot reads them in the order
//! they were sent.

mod pending;
pub(crate) use pending::Drafts;

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{App, AppContext as _, AsyncApp, Entity, Global, Image, SharedString, Task};
use multibot_client::protocol::{
    Attachment, Comment, Message, Quote, Role, ThreadDetail, UPLOAD_COUNT, command, comments_text,
    feature_command,
};
use serde_json::{Value, json};

use crate::{nav, store, talk, team, time::now, toast};

/// A file crosses in parts of at most this many bytes.
const PART: usize = 4 * 1024 * 1024;
const MB: u64 = 1024 * 1024;
const COUNT: usize = 20;
const LARGEST: u64 = 200 * MB;
const LARGEST_IMAGE: u64 = 25 * MB;
/// All that a team bot takes with a message (`hostedLargest`).
const LARGEST_TEAM: u64 = 10 * MB;

/// A file the user picked, dropped or pasted.
#[derive(Clone, Debug)]
pub struct Picked {
    pub name: SharedString,
    pub kind: SharedString,
    pub size: u64,
    pub from: From,
    /// The thread that has it, of a message that didn't reach it, and what it is
    /// there, not to send it again.
    had: Option<(SharedString, Attachment)>,
}

#[derive(Clone, Debug)]
pub enum From {
    Path(PathBuf),
    /// Pasted, in no file.
    Memory(Arc<Image>),
}

impl Picked {
    pub fn path(path: &Path) -> Result<Self> {
        let about = path
            .metadata()
            .with_context(|| format!("{} can't be read.", path.display()))?;
        anyhow::ensure!(
            about.is_file(),
            "{} is a folder: send the files in it.",
            path.display()
        );
        Ok(Self::at(path, about.len()))
    }

    fn at(path: &Path, size: u64) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
                .into(),
            kind: mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string()
                .into(),
            size,
            from: From::Path(path.to_owned()),
            had: None,
        }
    }

    pub fn image(image: Image) -> Self {
        let kind = image.format.mime_type();
        let extension = kind.rsplit('/').next().unwrap_or("png");
        Self {
            name: format!("Pasted image.{extension}").into(),
            kind: kind.into(),
            size: image.bytes.len() as u64,
            from: From::Memory(Arc::new(image)),
            had: None,
        }
    }

    pub fn is_image(&self) -> bool {
        self.kind.starts_with("image/")
    }

    /// Why it can't go to a thread with those picked before it.
    pub fn refused(&self, picked: &[Self], thread: &str) -> Option<String> {
        if team::is_chat(thread) {
            // As the files come to in base64.
            let all = picked.iter().chain([self]);
            let all: u64 = all.map(|file| file.size.next_multiple_of(3)).sum();
            return if picked.len() >= UPLOAD_COUNT {
                Some(format!("A message carries at most {UPLOAD_COUNT} files."))
            } else if all > LARGEST_TEAM {
                let most = LARGEST_TEAM / MB;
                Some(format!(
                    "A team bot takes at most {most} MB of files with a message."
                ))
            } else {
                None
            };
        }
        let largest = if self.is_image() {
            LARGEST_IMAGE
        } else {
            LARGEST
        };
        if self.size > largest {
            Some(format!("{} is larger than {} MB.", self.name, largest / MB))
        } else if picked.len() >= COUNT {
            Some(format!("A message carries at most {COUNT} files."))
        } else if self.is_image()
            && picked
                .iter()
                .filter(|file| file.is_image())
                .fold(self.size, |sum, file| sum + file.size)
                > LARGEST
        {
            Some(format!(
                "A message carries at most {} MB of images.",
                LARGEST / MB
            ))
        } else {
            None
        }
    }

    /// The whole of it, in a command.
    pub fn upload(&self) -> Result<Value> {
        let data = match &self.from {
            From::Path(path) => fs::read(path)?,
            From::Memory(image) => image.bytes.clone(),
        };
        Ok(json!({
            "name": &*self.name,
            "type": &*self.kind,
            "data": BASE64_STANDARD.encode(data),
        }))
    }

    fn part(&self, at: u64) -> Result<Vec<u8>> {
        match &self.from {
            From::Memory(image) => {
                let at = at as usize;
                let end = image.bytes.len().min(at + PART);
                Ok(image.bytes[at..end].to_vec())
            }
            From::Path(path) => {
                let mut file = File::open(path)?;
                file.seek(SeekFrom::Start(at))?;
                let mut part = Vec::new();
                file.take(PART as u64).read_to_end(&mut part)?;
                Ok(part)
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    /// It may have reached the runtime as the window closed. Let the user
    /// check before putting it back in the field.
    pub recovered: bool,
    pub board: bool,
    pub board_at: Option<[f64; 2]>,
    pub text: String,
    pub files: Vec<Picked>,
    pub comments: Vec<Comment>,
    pub replied: Option<Arc<Message>>,
}

impl Outgoing {
    fn quote(&self) -> Option<Quote> {
        self.replied.as_ref().map(|replied| Quote {
            message_id: replied.id.clone(),
            role: replied.role,
            from: replied.from.as_ref().map(|from| from.name.clone()),
            text: replied.quoted(),
        })
    }
}

struct Queued {
    pending: Arc<Message>,
    outgoing: Outgoing,
    /// Whether it is of a thread the servers don't have yet, which it starts.
    starts: bool,
}

#[derive(Default)]
pub struct Sending {
    /// The messages still on their way, by thread, which the end of its
    /// conversation shows until they are there.
    waiting: HashMap<SharedString, Vec<Queued>>,
    /// What didn't reach a thread, until its composer takes it back.
    unsent: HashMap<SharedString, Vec<Outgoing>>,
    /// The edits of the user's messages that weren't taken, until it does.
    unedited: HashMap<SharedString, Vec<(Arc<Message>, String)>>,
    /// How much of a message's files is there, from 0 to 1, by its id.
    arrived: HashMap<String, f32>,
    count: usize,
}

struct Handle(Entity<Sending>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let unsent = pending::load(cx);
    let sending = cx.new(|_| Sending {
        unsent,
        ..Sending::default()
    });
    cx.set_global(Handle(sending));
}

pub(crate) fn unfinished(closing: bool, cx: &App) -> Option<Drafts> {
    let handle = cx.try_global::<Handle>()?;
    Some(pending::snapshot(handle.0.read(cx), closing, cx))
}

/// For views to observe.
pub fn sending(cx: &App) -> Entity<Sending> {
    cx.global::<Handle>().0.clone()
}

impl Sending {
    pub fn unsent(&self, thread: &SharedString, board: bool) -> bool {
        self.unsent
            .get(thread)
            .is_some_and(|items| items.iter().any(|item| item.board == board))
    }

    pub fn waiting(&self, thread: &SharedString) -> Vec<Arc<Message>> {
        self.waiting
            .get(thread)
            .into_iter()
            .flatten()
            .map(|each| each.pending.clone())
            .collect()
    }

    pub fn arrived(&self, message: &str) -> Option<f32> {
        self.arrived.get(message).copied()
    }
}

/// Whether a message is still on its way.
pub fn is_pending(message: &Message) -> bool {
    message.id.starts_with("pending-")
}

/// One message at a time, in the mode it came from. Keep a newer draft
/// separate, with its own attachments and quote.
pub fn take_unsent(
    thread: &SharedString,
    board: bool,
    manual: bool,
    instead: Option<Outgoing>,
    cx: &mut App,
) -> Option<Outgoing> {
    sending(cx).update(cx, |sending, _| {
        let messages = sending.unsent.get_mut(thread)?;
        let at = messages
            .iter()
            .position(|message| message.board == board && (manual || !message.recovered))?;
        let next = messages.remove(at);
        messages.extend(instead);
        Some(next)
    })
}

/// The last edit that wasn't taken.
pub fn take_unedited(thread: &SharedString, cx: &mut App) -> Option<(Arc<Message>, String)> {
    sending(cx).update(cx, |sending, _| sending.unedited.get_mut(thread)?.pop())
}

/// Has a message of the user's say something else.
pub fn edit(thread: SharedString, message: Arc<Message>, text: String, cx: &mut App) {
    let args = json!({ "threadId": &*thread, "messageId": message.id, "text": text });
    let edited = store::call::<Value>(command("message.edit", args), cx);
    cx.spawn(async move |cx| {
        let Err(error) = edited.await else {
            return;
        };
        cx.update(|cx| {
            toast::error(&error, cx);
            sending(cx).update(cx, |sending, cx| {
                let unedited = sending.unedited.entry(thread).or_default();
                unedited.push((message, text));
                cx.notify();
            });
        });
    })
    .detach();
}

pub fn send(thread: SharedString, starts: bool, outgoing: Outgoing, cx: &mut App) {
    let idle = sending(cx).update(cx, |sending, cx| {
        sending.count += 1;
        let text = if outgoing.text.is_empty() {
            comments_text(&outgoing.comments)
        } else {
            outgoing.text.clone()
        };
        let pending = Message {
            id: format!("pending-{}-{}", now(), sending.count),
            role: Role::User,
            board: outgoing.board,
            board_at: outgoing.board_at,
            text,
            at: now(),
            comments: outgoing.comments.clone(),
            reply_to: outgoing.quote(),
            attachments: outgoing
                .files
                .iter()
                .map(|file| Attachment {
                    name: file.name.to_string(),
                    path: match &file.from {
                        From::Path(path) => path.to_string_lossy().into_owned(),
                        From::Memory(_) => String::new(),
                    },
                    size: file.size,
                    kind: file.kind.to_string(),
                    width: None,
                    height: None,
                })
                .collect(),
            ..Message::default()
        };
        let queue = sending.waiting.entry(thread.clone()).or_default();
        let idle = queue.is_empty();
        queue.push(Queued {
            pending: Arc::new(pending),
            outgoing,
            starts,
        });
        cx.notify();
        idle
    });
    if idle {
        cx.spawn(async move |cx| drain(thread, cx).await).detach();
    }
}

/// Sends what waits for a thread, one after another.
async fn drain(thread: SharedString, cx: &mut AsyncApp) {
    loop {
        let next = cx.update(|cx| {
            let queued = sending(cx).read(cx).waiting.get(&thread)?.first()?;
            Some((
                queued.pending.clone(),
                queued.outgoing.clone(),
                queued.starts,
            ))
        });
        let Some((pending, mut outgoing, starts)) = next else {
            return;
        };
        let sent = deliver(&thread, &pending, &mut outgoing, starts, cx).await;
        cx.update(|cx| {
            sending(cx).update(cx, |sending, cx| {
                if let Some(queue) = sending.waiting.get_mut(&thread) {
                    queue.remove(0);
                }
                sending.arrived.remove(&pending.id);
                cx.notify();
            });
            if sent.is_err() {
                // This attempt failed here, so it can go straight back to
                // the field even when the first attempt was recovered.
                outgoing.recovered = false;
                // One that never started is nowhere to be opened, so its
                // message goes to the one the user can start now.
                let back = if starts && talk::talk(&thread, cx).is_none() {
                    nav::starting(thread.clone(), cx)
                } else {
                    thread.clone()
                };
                sending(cx).update(cx, |sending, cx| {
                    sending.unsent.entry(back).or_default().push(outgoing);
                    cx.notify();
                });
            } else if outgoing.recovered {
                // A crash after acknowledgement mustn't offer the same
                // quote and attachments again on the next launch.
                crate::kept::checkpoint(cx);
            }
            match sent {
                // The conversation, read again as it changes, has it from here
                // on.
                Ok(message) => store::patch_thread(&thread, cx, |detail: &mut ThreadDetail| {
                    if detail.messages.iter().all(|each| each.id != message.id) {
                        detail.messages.push(Arc::new(message));
                    }
                }),
                Err(error) => toast::error(&error, cx),
            }
        });
    }
}

/// Has the servers make a thread they don't have yet, if it `starts`.
pub fn make(thread: &str, starts: bool, cx: &App) -> Task<Result<()>> {
    if !starts {
        return Task::ready(Ok(()));
    }
    let made = store::call::<Value>(command("thread.create", json!({ "id": thread })), cx);
    cx.background_spawn(async move { made.await.map(|_| ()) })
}

async fn deliver(
    thread: &SharedString,
    pending: &Message,
    outgoing: &mut Outgoing,
    starts: bool,
    cx: &mut AsyncApp,
) -> Result<Message> {
    cx.update(|cx| make(thread, starts, cx)).await?;
    if outgoing.board {
        cx.update(|cx| crate::whiteboard::saved(thread, cx)).await?;
    }
    let mut input = json!({ "text": outgoing.text });
    if outgoing.board {
        input["board"] = true.into();
        if let Some(at) = outgoing.board_at {
            // Remote writers are checked by the local runtime. Older local
            // runtimes have no such check and would silently lose the pin.
            let ready = cx.update(|cx| {
                let state = store::state(cx)?;
                let local = state.hosts.iter().find(|host| host.this)?;
                Some(local.can(crate::whiteboard::GRID))
            });
            if !ready.context("Wait for Multibot to connect before sending a pinned prompt.")? {
                anyhow::bail!("Update Multibot on this computer to send a pinned prompt.");
            }
            input["boardAt"] = json!(at);
        }
    }
    if let Some(replied) = &outgoing.replied {
        input["replyTo"] = replied.id.clone().into();
    }
    if !outgoing.comments.is_empty() {
        input["comments"] = json!(outgoing.comments);
    }
    // A team bot takes them with the message.
    if outgoing.files.is_empty() || team::is_chat(thread) {
        let files = outgoing.files.clone();
        let uploads = cx.background_spawn(async move {
            let uploads = files.iter().map(Picked::upload);
            uploads.collect::<Result<Vec<_>>>()
        });
        input["threadId"] = json!(&**thread);
        input["uploads"] = uploads.await?.into();
        return cx
            .update(|cx| store::call(command("thread.send", input), cx))
            .await;
    }
    let mut files = Vec::new();
    let total = outgoing.files.iter().map(|file| file.size).sum::<u64>();
    let mut before = 0;
    for file in &mut outgoing.files {
        let arrived = |at: u64, cx: &mut AsyncApp| {
            let part = (before + at) as f32 / total.max(1) as f32;
            cx.update(|cx| {
                sending(cx).update(cx, |sending, cx| {
                    sending.arrived.insert(pending.id.clone(), part);
                    cx.notify();
                });
            });
        };
        arrived(0, cx);
        let had = file.had.as_ref().filter(|(at, _)| at == thread);
        let kept = match had {
            Some((_, kept)) => kept.clone(),
            None => match upload(thread, file, &arrived, cx).await {
                // Its server started again, or another writes the thread now:
                // what came before is gone with it.
                Err(_) if file.size > PART as u64 => upload(thread, file, &arrived, cx).await?,
                kept => kept?,
            },
        };
        file.had = Some((thread.clone(), kept.clone()));
        before += file.size;
        files.push(kept);
    }
    input["files"] = json!(files);
    let say = feature_command("library", "send", Some(thread), input);
    cx.update(|cx| store::call(say, cx)).await
}

/// A file, in parts, kept in the thread's folder with its last.
async fn upload(
    thread: &SharedString,
    file: &Picked,
    arrived: &impl Fn(u64, &mut AsyncApp),
    cx: &mut AsyncApp,
) -> Result<Attachment> {
    let id = uuid::Uuid::new_v4().to_string();
    let mut at = 0;
    loop {
        let part = cx.background_spawn({
            let file = file.clone();
            async move { file.part(at) }
        });
        let part = part.await?;
        anyhow::ensure!(
            !part.is_empty() || file.size == 0,
            "{} changed while it was sent.",
            file.name
        );
        let input = json!({
            "id": id,
            "name": &*file.name,
            "type": &*file.kind,
            "size": file.size,
            "at": at,
            "data": BASE64_STANDARD.encode(&part),
        });
        let kept: Option<Attachment> = cx
            .update(|cx| {
                store::call(
                    feature_command("library", "upload", Some(thread), input),
                    cx,
                )
            })
            .await?;
        at += part.len() as u64;
        arrived(at, cx);
        if let Some(kept) = kept {
            return Ok(kept);
        }
    }
}
