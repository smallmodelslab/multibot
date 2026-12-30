//! What the app and the runtime say to each other
//! (`packages/multibots-runtime/src/protocol.ts`), as far as the app shows it.

use std::{collections::HashMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The protocol the app speaks.
pub const PROTOCOL: u32 = 8;

/// The folder all the threads share, by its id among theirs.
pub const SHARED: &str = "shared";

/// Milliseconds since 1970, as the runtime counts time.
pub type Millis = f64;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    pub name: String,
    pub hue: f32,
    pub accessories: Accessories,
    pub instructions: String,
    pub voice: VoiceSettings,
    /// Its main thread, by id, which is always there.
    pub main: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct Accessories {
    pub hat: String,
    pub glasses: String,
}

impl Default for Accessories {
    fn default() -> Self {
        Self {
            hat: "none".into(),
            glasses: "none".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    pub voice: String,
    pub own_voice: Option<String>,
    pub speed: String,
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct RunsOn {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    /// The server running it now, or that would.
    pub server: String,
    /// None for the main one, and until it is named.
    pub title: Option<String>,
    /// By its name in Lucide; none for the main one, and until it has one.
    pub icon: Option<String>,
    pub instructions: String,
    pub created_at: Millis,
    pub pinned_at: Option<Millis>,
    pub runs_on: Option<RunsOn>,
    pub last: Option<Message>,
    /// How many of its drafts and cards wait for the user.
    pub drafts: usize,
    pub waiting: usize,
    /// What it works on while it runs, and the voice chat it is in.
    pub working: Option<String>,
    pub board_text: Option<String>,
    pub call: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Threads {
    pub bot: Bot,
    pub threads: Vec<Thread>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    User,
    Bot,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Attachment {
    pub name: String,
    /// In the thread's folder.
    pub path: String,
    pub size: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Named {
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub board: bool,
    pub board_at: Option<[f64; 2]>,
    pub at: Millis,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Files in the thread's folder the bot shows the user.
    #[serde(default)]
    pub files: Vec<Attachment>,
    pub reply_to: Option<Quote>,
    pub forwarded: Option<Forwarded>,
    #[serde(default)]
    pub reactions: Vec<String>,
    #[serde(default)]
    pub edited: bool,
    pub draft: Option<Draft>,
    #[serde(default)]
    pub cards: Vec<Card>,
    #[serde(default)]
    pub comments: Vec<Comment>,
    /// It shows what the user did themselves, so it is no news to them.
    #[serde(default)]
    pub known: bool,
    /// Another bot of the user's it came from or went to, while they had
    /// several.
    pub from: Option<Named>,
    pub to: Option<Named>,
}

impl Message {
    /// Whether the user wrote it, not another bot of theirs.
    pub fn mine(&self) -> bool {
        self.role == Role::User && self.from.is_none()
    }

    /// What it says: its draft's words, its own, or those it passes on.
    pub fn words(&self) -> &str {
        [
            self.draft.as_ref().map(|draft| draft.text.as_str()),
            Some(self.text.as_str()),
            self.forwarded.as_ref().map(|passed| passed.text.as_str()),
        ]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
    }

    /// What a reply quotes of it: its words, or for one of files alone, their
    /// names.
    pub fn quoted(&self) -> String {
        let words = self.words();
        if !words.is_empty() {
            return words.to_owned();
        }
        let names: Vec<_> = self.attachments.iter().map(|file| &*file.name).collect();
        names.join(", ")
    }
}

/// What the user said of one part of something a feature shows, such as a chart
/// of a page.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Comment {
    pub feature: String,
    pub on: String,
    pub text: String,
    /// What tells the bot alone which part it is.
    pub part: String,
    /// The part, as only the window that made it knows it.
    #[serde(skip)]
    pub key: String,
}

pub fn comments_text(comments: &[Comment]) -> String {
    let lines: Vec<_> = comments
        .iter()
        .map(|Comment { on, text, .. }| format!("{on}: {text}"))
        .collect();
    lines.join("\n")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardState {
    #[default]
    Waiting,
    Done,
}

/// Something a feature shows in a conversation for the user to decide. `data` is
/// its kind's own; `text` says it in plain words, for a kind the app doesn't
/// draw.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Card {
    pub id: String,
    pub kind: String,
    pub state: CardState,
    /// What the user chose, once they did.
    pub choice: Option<String>,
    pub at: Millis,
    pub text: String,
    pub data: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DraftState {
    Waiting,
    NotSent,
    Sending,
    Sent,
    Failed,
    Unsure,
}

/// A text to send from the user's Messages, which leaves only once they press
/// Send.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub to: String,
    pub address: Option<String>,
    pub text: String,
    /// The Mac that sends it, by its host's id.
    pub host_id: String,
    pub state: DraftState,
    pub at: Millis,
    pub error: Option<String>,
}

impl Draft {
    pub fn undecided(&self) -> bool {
        matches!(self.state, DraftState::Waiting | DraftState::Failed)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub message_id: String,
    pub role: Role,
    pub from: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Forwarded {
    pub author: String,
    pub text: String,
}

/// The reactions a message offers.
pub const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub title: String,
    pub instructions: String,
    pub schedule: Schedule,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    pub enabled: bool,
    pub next_run_at: Option<Millis>,
}

/// When a routine wakes the bot. Days are 0 for Sunday to 6 for Saturday, times
/// minutes after midnight.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Schedule {
    Once {
        at: Millis,
    },
    Weekly {
        days: Vec<u8>,
        hour: u32,
        minute: u32,
        time_zone: String,
    },
    Every {
        minutes: u32,
        days: Vec<u8>,
        from: u32,
        until: u32,
        time_zone: String,
    },
    Webhook,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Trigger {
    Schedule {
        schedule: Schedule,
    },
    Webhook {
        #[serde(flatten)]
        narrowed: Narrowed,
    },
    Event {
        on: String,
        words: String,
        spec: Value,
        #[serde(flatten)]
        narrowed: Narrowed,
    },
}

/// What narrows a trigger: conditions on what came, and words a model checks it
/// against.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Narrowed {
    #[serde(default, rename = "where", skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Condition {
    pub field: String,
    pub is: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineRun {
    pub id: String,
    pub at: Millis,
    pub by: String,
    pub ended_at: Option<Millis>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadFile {
    pub path: String,
    pub size: u64,
    pub modified_at: Millis,
}

/// Where a webhook routine is called, who calls it, and the secret that sender
/// proves itself with.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Webhook {
    pub url: String,
    pub sender: String,
    pub secret: Option<String>,
    pub registered: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThreadDetail {
    pub thread: Thread,
    pub messages: Vec<Arc<Message>>,
    /// What the bot wrote last of what it has in progress.
    pub recap: Option<String>,
    pub routines: Vec<Routine>,
    #[serde(default)]
    pub webhooks: HashMap<String, Webhook>,
    #[serde(default)]
    pub runs: HashMap<String, Vec<RoutineRun>>,
    pub files: Vec<ThreadFile>,
    /// The shell commands it ran most recently, newest last.
    pub commands: Vec<String>,
}

/// One of the user's computers, or Multibots Cloud.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub os: String,
    #[serde(rename = "self")]
    pub this: bool,
    pub online: bool,
    /// Not said by servers of protocols before this one's.
    #[serde(default)]
    pub serves: bool,
    pub running: usize,
    /// What its threads run on first; without one they can't answer.
    pub model: Option<String>,
    pub voice: Option<HostVoice>,
    /// `ready`, `blocked` until the system allows it, or none.
    pub screen: Option<String>,
    pub protocol: u32,
    #[serde(default)]
    pub cloud: bool,
    #[serde(default)]
    pub can: Vec<String>,
}

impl Host {
    pub fn can(&self, name: &str) -> bool {
        self.can.iter().any(|each| each == name)
    }

    /// Whether its release speaks another protocol, so it is no server to this
    /// app until it is updated.
    pub fn apart(&self) -> bool {
        self.protocol != PROTOCOL
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum HostVoice {
    Chatgpt,
    Own { voices: Vec<String> },
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub signed_in: bool,
    pub email: Option<String>,
    /// A sign-in waiting for its code to be entered.
    pub pending: Option<PendingSignIn>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PendingSignIn {
    pub code: String,
    pub url: String,
}

/// One of a list of models: ChatGPT's or Grok's place, or one the user hosts.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ModelPlace {
    BuiltIn(String),
    Own(OwnModel),
}

impl ModelPlace {
    pub fn id(&self) -> &str {
        match self {
            Self::BuiltIn(id) => id,
            Self::Own(model) => &model.id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OwnModel {
    pub id: String,
    pub kind: String,
    pub model: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct OwnModels {
    pub bots: Vec<ModelPlace>,
    pub voice: Vec<ModelPlace>,
    pub images: Vec<ModelPlace>,
    pub videos: Vec<ModelPlace>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Multidesktop {
    pub version: Option<String>,
    pub computers: Option<Vec<String>>,
    #[serde(default)]
    pub desktop_ids: HashMap<String, String>,
    pub signing_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chrome {
    pub set_up: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Plugin {
    pub slug: String,
    pub name: String,
    pub logo: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Plugins {
    pub composio: bool,
    pub connecting: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Pairing {
    pub code: String,
    pub unpaired: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiworkLink {
    pub url: String,
    pub email: String,
    pub user_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Multiwork {
    pub linked: Option<MultiworkLink>,
    pub linking: Option<String>,
    pub unlinking: bool,
    pub error: Option<String>,
}

/// Why the runtime hasn't started, while it waits.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub app_open: bool,
}

/// What the runtime tells of this computer and the user's.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeState {
    pub version: String,
    /// This computer's user, by name.
    pub user: String,
    /// This computer first.
    pub hosts: Vec<Host>,
    pub chatgpt: Account,
    pub grok: Account,
    pub own_models: OwnModels,
    pub plugins: Plugins,
    pub pairing: Pairing,
    /// `off`, `offline` or `online`.
    pub cloud: String,
    /// `running`, `stopped` or `missing`.
    pub tailscale: String,
    pub multidesktop: Multidesktop,
    pub chrome: Chrome,
    /// `none`, `off`, `needsDisk`, `needsMessages` or `ready`.
    pub imessage: String,
    pub multiwork: Multiwork,
    pub waiting: Option<Waiting>,
    pub analytics: bool,
}

impl RuntimeState {
    pub fn host(&self, id: &str) -> Option<&Host> {
        self.hosts.iter().find(|host| host.id == id)
    }
}

/// Something about the threads changed: one of them, only its whiteboard, or
/// the bot or which threads there are; or what a feature keeps.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub thread_id: Option<String>,
    pub board_text: Option<String>,
    #[serde(default)]
    pub whiteboard: bool,
    pub feature: Option<String>,
}

/// A command to the servers (`Commands` in protocol.ts).
pub fn command(kind: &str, mut args: Value) -> Value {
    args["type"] = kind.into();
    args
}

/// A command of a feature's, about a thread or about none.
pub fn feature_command(feature: &str, name: &str, thread: Option<&str>, input: Value) -> Value {
    let mut args = json!({ "feature": feature, "name": name, "input": input });
    if let Some(thread) = thread {
        args["threadId"] = thread.into();
    }
    command("feature", args)
}

/// How many files a message carries, and how large each may be, where the
/// server can't take larger ones in parts.
pub const UPLOAD_COUNT: usize = 10;
pub const UPLOAD_BYTES: u64 = 25 * 1024 * 1024;
