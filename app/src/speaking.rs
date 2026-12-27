//! Speaking to the bot from the composer: voice chats, and dictation, which
//! writes what the user says where their caret is.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext as _, Context, Entity, Global, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, Task, Window, div, px,
};
use gpui_component::{button::Button, h_flex};
use multibot_client::protocol::{Host, HostVoice};
use multibot_live::{Dictation, DictationEvent, Picked, VoiceChat, VoiceChatEvent, VoiceKind};

use crate::{
    composer::{Composer, write_later},
    kept::kept,
    sending,
    shortcuts::Dictate,
    store,
    talk::{self, Talk},
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, IconName, icon_button},
};

/// Held longer than this, the keys dictate only while they are.
const HELD: Duration = Duration::from_millis(400);

/// What a server that writes down what the user says outside a voice chat says
/// it can do, while it has what that takes.
const HEARS: &str = "voice:hears";

pub const WRITING_DOWN: &str = "Writing down what you said";

pub struct Speaking {
    /// What the thread's voice chats run on, or why there is nothing now; none
    /// for a team bot, which has no voice chats.
    chats: Option<Result<VoiceKind, SharedString>>,
    /// The thread whose server writes down what the user dictates, or why none
    /// does.
    hears: Result<SharedString, SharedString>,
    chat: Option<(Entity<VoiceChat>, [Subscription; 2])>,
    /// A new thread is started for the voice chat first.
    starting: Option<Task<()>>,
    dictation: Option<Dictating>,
    /// When the keys that dictate were pressed, until they are let go.
    pressed: Option<Instant>,
}

/// The thread that hears it, and what the composer takes of it.
type Dictating = (SharedString, Entity<Dictation>, [Subscription; 2]);

/// Where dictated words go: a thread's next message, or an edit there of the
/// message of this id.
type Place = (SharedString, Option<String>);

/// What was still being written down as the user left.
#[derive(Default)]
struct Left(HashMap<Place, (SharedString, Entity<Dictation>, Subscription)>);
impl Global for Left {}

impl Default for Speaking {
    fn default() -> Self {
        let connecting = SharedString::from("Multibot isn't connected.");
        Self {
            chats: Some(Err(connecting.clone())),
            hears: Err(connecting),
            chat: None,
            starting: None,
            dictation: None,
            pressed: None,
        }
    }
}

/// Has the composer write what is dictated.
fn writes(
    hears: SharedString,
    dictation: Entity<Dictation>,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Dictating {
    let subscriptions = [
        cx.observe(&dictation, |_, _, cx| cx.notify()),
        cx.subscribe_in(
            &dictation,
            window,
            |this, _, event, window, cx| match event {
                DictationEvent::Words(words) => this.insert(words, window, cx),
                DictationEvent::Problem(problem) => toast::failed(problem.clone(), cx),
            },
        ),
    ];
    (hears, dictation, subscriptions)
}

fn chats(host: Option<&Host>) -> Result<VoiceKind, SharedString> {
    let host = host.ok_or("The computer running this thread can't be reached")?;
    if host.cloud {
        return Err(
            "Voice chats run on your computers: pick one under Runs on in the details".into(),
        );
    }
    match &host.voice {
        Some(voice) if host.model.is_some() => Ok(match voice {
            HostVoice::Chatgpt => VoiceKind::ChatGpt,
            HostVoice::Own { .. } => VoiceKind::Own,
        }),
        _ => Err(add(
            host,
            "Voice chats need a ChatGPT sign-in, or transcription and speech models",
        )),
    }
}

fn hears(thread: &str, host: Option<&Host>) -> Result<SharedString, SharedString> {
    let host = host.ok_or("The computer that would write it down can't be reached")?;
    if host.cloud {
        Err("Dictation runs on your computers: pick one under Runs on in the details".into())
    } else if host.can(HEARS) {
        Ok(thread.to_owned().into())
    } else {
        Err(add(
            host,
            "Dictation needs a ChatGPT sign-in or a transcription model",
        ))
    }
}

fn add(host: &Host, needs: &str) -> SharedString {
    if host.this {
        format!("{needs}: add one in Settings").into()
    } else {
        format!("{needs} on {}: add one there in Settings", host.name).into()
    }
}

fn picked(cx: &App) -> Picked {
    Picked {
        microphone: kept(cx).microphone.clone(),
        speaker: None,
    }
}

impl Composer {
    /// Takes on what the servers say now of the thread and its call.
    pub fn speaks(&mut self, talk: &Talk, cx: &mut Context<Self>) {
        let Some(state) = store::state(cx) else {
            return;
        };
        let own = talk.team.is_none();
        self.speaking.chats = own.then(|| chats(talk.host(&state)));
        // What is said to a team bot, or in a thread that hasn't started, is
        // written down by the server of the bot's main one.
        let main = (talk.team.is_some() || talk.starts)
            .then(|| store::threads(cx).and_then(|threads| talk::talk(&threads.bot.main, cx)))
            .flatten();
        let heard = main.as_ref().unwrap_or(talk);
        self.speaking.hears = hears(&heard.id, heard.host(&state));
        if self.speaking.hears.is_err() {
            self.stop_dictating(cx);
        }
        if let Some((chat, _)) = &self.speaking.chat {
            let call = talk.thread.call.as_deref();
            chat.update(cx, |chat, cx| chat.follow(call, cx));
        }
    }

    pub fn chat(&self) -> Option<&Entity<VoiceChat>> {
        self.speaking.chat.as_ref().map(|(chat, _)| chat)
    }

    /// Whether the bot is saying something in a voice chat.
    pub fn talking(&self, cx: &App) -> bool {
        self.chat().is_some_and(|chat| chat.read(cx).bot_speaking())
    }

    /// Whom the user talks with, or writes to.
    pub fn hint(&self, cx: &App) -> String {
        match self.chat() {
            Some(chat) if chat.read(cx).live() => format!("Talking with {}", self.name),
            None if self.board && self.speaking.starting.is_none() => {
                format!("Ask {} to work on the board", self.name)
            }
            None if self.speaking.starting.is_none() => format!("Message {}", self.name),
            _ => "Connecting…".into(),
        }
    }

    fn call(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(kind)) = self.speaking.chats.clone() else {
            return;
        };
        self.stop_dictating(cx);
        let made = sending::make(&self.thread, self.starts, cx);
        self.speaking.starting = Some(cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            this.update_in(cx, |this, window, cx| {
                this.speaking.starting = None;
                match made {
                    Ok(()) => this.connect(kind, window, cx),
                    Err(error) => toast::error(&error, cx),
                }
                this.rehint(window, cx);
            })
            .ok();
        }));
        self.rehint(window, cx);
    }

    fn connect(&mut self, kind: VoiceKind, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = store::runtime(cx);
        let (thread, picked) = (self.thread.clone(), picked(cx));
        let chat = cx.new(|cx| VoiceChat::start(runtime, thread, kind, picked, cx));
        let subscriptions = [
            cx.observe_in(&chat, window, |this, _, window, cx| this.rehint(window, cx)),
            cx.subscribe_in(&chat, window, |this, _, event, window, cx| match event {
                VoiceChatEvent::Problem(problem) => toast::failed(problem.clone(), cx),
                VoiceChatEvent::Ended => {
                    this.speaking.chat = None;
                    this.rehint(window, cx);
                }
            }),
        ];
        self.speaking.chat = Some((chat, subscriptions));
    }

    /// Why the user can't dictate now.
    fn deaf(&self) -> Option<SharedString> {
        match &self.speaking.hears {
            Err(why) => Some(why.clone()),
            Ok(_) if self.speaking.chat.is_some() => Some("Hang up to dictate".into()),
            Ok(_) => None,
        }
    }

    fn dictating(&self, cx: &App) -> bool {
        let dictation = self.speaking.dictation.as_ref();
        dictation.is_some_and(|(_, dictation, _)| dictation.read(cx).listening())
    }

    /// Whether some of what the user said is still to come.
    pub fn writing_down(&self, cx: &App) -> bool {
        let dictation = self.speaking.dictation.as_ref();
        dictation.is_some_and(|(_, dictation, _)| {
            let dictation = dictation.read(cx);
            dictation.writing() && !dictation.listening()
        })
    }

    fn place(&self) -> Place {
        let edited = self.editing.as_ref().map(|message| message.id.clone());
        (self.thread.clone(), edited)
    }

    /// Takes on what is still being written down of what the user said here.
    pub fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let left = cx.default_global::<Left>().0.remove(&self.place());
        self.speaking.dictation =
            left.map(|(hears, dictation, _)| writes(hears, dictation, window, cx));
    }

    fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(thread) = self.speaking.hears.clone() else {
            return;
        };
        if self.deaf().is_some() {
            return;
        }
        if self
            .speaking
            .dictation
            .as_ref()
            .is_none_or(|(had, ..)| *had != thread)
        {
            let runtime = store::runtime(cx);
            let dictation = cx.new(|cx| Dictation::new(runtime, thread.clone(), cx));
            self.speaking.dictation = Some(writes(thread, dictation, window, cx));
        }
        let microphone = kept(cx).microphone.clone();
        if let Some((_, dictation, _)) = &self.speaking.dictation {
            dictation.update(cx, |dictation, cx| dictation.start(microphone, cx));
        }
    }

    pub fn stop_dictating(&mut self, cx: &mut Context<Self>) {
        if let Some((_, dictation, _)) = &self.speaking.dictation {
            dictation.update(cx, |dictation, cx| dictation.stop(cx));
        }
    }

    fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictating(cx) {
            self.stop_dictating(cx);
        } else {
            self.dictate(window, cx);
        }
    }

    /// The keys that dictate went down, or repeat while they are.
    pub fn press_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.speaking.pressed.is_some() {
            return;
        }
        self.toggle_dictation(window, cx);
        self.speaking.pressed = Some(Instant::now());
    }

    /// One of them went up, which ends it unless they were only tapped.
    pub fn release_dictation(&mut self, cx: &mut Context<Self>) {
        if let Some(pressed) = self.speaking.pressed.take()
            && pressed.elapsed() > HELD
        {
            self.stop_dictating(cx);
        }
    }

    /// Focus left with the keys down, so their release may not be heard.
    pub fn drop_dictation(&mut self, cx: &mut Context<Self>) {
        if self.speaking.pressed.take().is_some() {
            self.stop_dictating(cx);
        }
    }

    /// Ends dictation as the user leaves what they are writing: what they said
    /// is still written there.
    pub fn leave(&mut self, cx: &mut App) {
        let Some((hears, dictation, _)) = self.speaking.dictation.take() else {
            return;
        };
        let place = self.place();
        let writes = cx.subscribe(&dictation, {
            let (thread, edited) = place.clone();
            move |_, event, cx| match event {
                DictationEvent::Words(words) => {
                    write_later(&thread, edited.as_deref(), words, cx);
                }
                DictationEvent::Problem(problem) => toast::failed(problem.clone(), cx),
            }
        });
        dictation.update(cx, |dictation, cx| dictation.stop(cx));
        let left = (hears, dictation.clone(), writes);
        cx.default_global::<Left>().0.insert(place.clone(), left);
        cx.spawn(async move |cx| {
            while dictation.read_with(cx, |dictation, _| dictation.writing()) {
                let while_written = Duration::from_millis(200);
                cx.background_executor().timer(while_written).await;
            }
            cx.update(|cx| {
                let left = &mut cx.default_global::<Left>().0;
                if left
                    .get(&place)
                    .is_some_and(|(_, each, _)| *each == dictation)
                {
                    left.remove(&place);
                }
            });
        })
        .detach();
    }

    /// Mutes the microphone while there is a voice chat, or else dictates.
    pub fn microphone(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let round = |button: Button| button.size(px(30.)).rounded(px(15.));
        if let Some(chat) = self.chat() {
            let muted = chat.read(cx).muted();
            let (mark, label) = if muted {
                (IconName::MicOff, "Unmute")
            } else {
                (IconName::Mic, "Mute")
            };
            return round(icon_button("mute", mark, label)).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(chat) = this.chat() {
                        chat.update(cx, |chat, cx| chat.mute(!muted, cx));
                    }
                },
            ));
        }
        let listening = self.dictating(cx);
        let writing = self
            .speaking
            .dictation
            .as_ref()
            .is_some_and(|(_, dictation, _)| dictation.read(cx).writing());
        let label = if listening {
            "Stop voice input"
        } else if writing {
            WRITING_DOWN
        } else {
            "Start voice input"
        };
        let dictate = round(icon_button("dictate", IconName::Mic, label))
            .tooltip_with_action(label, &Dictate, None)
            .loading(writing && !listening)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)));
        let dictate = if listening {
            dictate.child(self.levels(cx))
        } else {
            dictate
        };
        dictate.held(self.deaf())
    }

    pub fn hang_up(&self, cx: &mut Context<Self>) -> Button {
        icon_button("hang-up", IconName::PhoneOff, "Hang up").on_click(cx.listener(
            |this, _, _, cx| {
                if let Some(chat) = this.chat().cloned() {
                    chat.update(cx, |chat, cx| chat.hang_up(cx));
                }
            },
        ))
    }

    /// Starts a voice chat, where the thread can have one.
    pub fn start_chat(&self, cx: &mut Context<Self>) -> Option<Button> {
        let chats = self.speaking.chats.clone()?;
        Some(
            icon_button("voice-chat", IconName::AudioLines, "Start voice chat")
                .loading(self.speaking.starting.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.call(window, cx)))
                .held(if self.board {
                    Some("Switch to Chat to start a voice chat.".into())
                } else {
                    chats.err()
                }),
        )
    }

    /// How loud the microphone is.
    fn levels(&self, cx: &App) -> impl IntoElement + use<> {
        let level = self
            .speaking
            .dictation
            .as_ref()
            .map_or(0., |(_, dictation, _)| dictation.read(cx).level());
        let level = (level * 6.).min(1.);
        let color = cx.palette().red;
        h_flex()
            .gap(px(2.))
            .children([0.6, 1., 0.8, 0.5].map(|reach| {
                div()
                    .w(px(2.))
                    .h(px(4. + 12. * level * reach))
                    .rounded_full()
                    .bg(color)
            }))
    }
}
