use std::{
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Error, Result};
use futures::{
    FutureExt as _, StreamExt as _,
    channel::{
        mpsc::{self, UnboundedSender},
        oneshot,
    },
    future::{Either, Shared, join, select},
};
use gpui::{
    AppContext as _, AsyncApp, Context, EventEmitter, SharedString, Subscription, Task, WeakEntity,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Begun, Runtime, ask,
    audio::{BLOCK, Echo, Microphone, Picked, RATE, Speaker},
    clip::{Clip, Tape},
    hearing::{self, Hearing, wav},
    memo::Recording,
    opus,
    rtc::{Carries, Event, Peer},
    sound::{Meter, Voice},
};

/// How long past its own length what the bot says may take to play.
const LATE: Duration = Duration::from_secs(2);

/// Whose voice the bot speaks with: the host says which it has (`Host.voice`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceKind {
    /// ChatGPT's, over WebRTC.
    ChatGpt,
    /// The user's own models hear and speak.
    Own,
}

pub enum VoiceChatEvent {
    /// Something to tell the user, in words.
    Problem(SharedString),
    /// It is over: the app lets go of it.
    Ended,
}

/// A voice chat with a thread, one at a time: hung up once dropped. On
/// ChatGPT it is the microphone and speaker on a WebRTC call to OpenAI, which
/// the thread's host places with its ChatGPT sign-in and listens in on to
/// hand what the user says to the bot. On the user's own models the app hears
/// the user itself, sending each thing they say once they pause, and plays
/// what the bot says.
pub struct VoiceChat {
    thread: SharedString,
    runtime: Arc<dyn Runtime>,
    picked: Picked,
    /// The call, with its id.
    call: Option<(Begun, SharedString)>,
    live: bool,
    muted: Arc<AtomicBool>,
    bot_speaking: bool,
    user_speaking: bool,
    /// The host has shown the call as the thread's.
    seen: bool,
    microphone: Option<Microphone>,
    /// Tells that it ended at the host: what was heard of the bot plays out
    /// first.
    over: Option<oneshot::Sender<()>>,
    running: Option<(Task<()>, Task<()>)>,
    _quit: Subscription,
}

impl EventEmitter<VoiceChatEvent> for VoiceChat {}

/// What the microphone, the speaker and the connection tell from their
/// threads.
enum Told {
    Live,
    Dropped,
    BotSpeaking(bool),
    UserSpeaking(bool),
    MicrophoneEnded(String),
}

#[derive(Deserialize)]
struct Heard {
    clip: Option<Clip>,
    ended: bool,
}

type This = WeakEntity<VoiceChat>;

impl VoiceChat {
    pub fn start(
        runtime: Arc<dyn Runtime>,
        thread: impl Into<SharedString>,
        kind: VoiceKind,
        picked: Picked,
        cx: &mut Context<Self>,
    ) -> Self {
        Recording::watch(cx);
        Recording::start(cx);
        let (tell, mut told) = mpsc::unbounded();
        let (over, ended) = oneshot::channel();
        let ended = ended.map(|_| ()).shared();
        let telling = cx.spawn(async move |this: This, cx| {
            while let Some(told) = told.next().await {
                if this.update(cx, |this, cx| this.told(told, cx)).is_err() {
                    return;
                }
            }
        });
        let running = cx.spawn(async move |this: This, cx| {
            let ran = match kind {
                VoiceKind::ChatGpt => chatgpt(&this, tell, ended, cx).await,
                VoiceKind::Own => own(&this, None, tell, ended, cx).await,
            };
            let _ = this.update(cx, |this, cx| match ran {
                Ok(()) => this.hang_up(cx),
                Err(error) => this.fail(error.to_string(), cx),
            });
        });
        // Hung up at the host before the app is gone.
        let quit = cx.on_app_quit(|this, _| {
            this.running = None;
            let stopped = this.call.as_ref().map(|(call, _)| call.end());
            async {
                if let Some(stopped) = stopped {
                    let _ = stopped.await;
                }
            }
        });
        Self {
            thread: thread.into(),
            runtime,
            picked,
            call: None,
            live: false,
            muted: Arc::default(),
            bot_speaking: false,
            user_speaking: false,
            seen: false,
            microphone: None,
            over: Some(over),
            running: Some((running, telling)),
            _quit: quit,
        }
    }

    pub fn thread(&self) -> &SharedString {
        &self.thread
    }

    /// The call, once its host has placed it.
    pub fn call(&self) -> Option<&SharedString> {
        self.call.as_ref().map(|(_, id)| id)
    }

    /// Connected, rather than still connecting.
    pub fn live(&self) -> bool {
        self.live
    }

    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn bot_speaking(&self) -> bool {
        self.bot_speaking
    }

    pub fn user_speaking(&self) -> bool {
        self.user_speaking
    }

    pub fn mute(&mut self, muted: bool, cx: &mut Context<Self>) {
        self.muted.store(muted, Ordering::Relaxed);
        cx.notify();
    }

    pub fn hang_up(&mut self, cx: &mut Context<Self>) {
        if self.running.take().is_none() {
            return;
        }
        Recording::stop(cx);
        self.microphone = None;
        self.call = None;
        cx.emit(VoiceChatEvent::Ended);
        cx.notify();
    }

    /// Follows the thread's call as the runtime shows it (`Thread.call`). The
    /// host ends a call it can no longer hand on, such as when its own
    /// connection to it closes, or the thread goes: the app hangs up once the
    /// call it saw is no longer the thread's.
    pub fn follow(&mut self, call: Option<&str>, cx: &mut Context<Self>) {
        let Some((_, own)) = &self.call else { return };
        if call == Some(&**own) {
            self.seen = true;
        } else if self.seen {
            self.ended_there(cx);
        }
    }

    /// The microphone closes at once, while the bot's last words play.
    fn ended_there(&mut self, cx: &mut Context<Self>) {
        let Some(over) = self.over.take() else { return };
        self.microphone = None;
        self.user_speaking = false;
        let _ = over.send(());
        cx.emit(VoiceChatEvent::Problem("The voice chat ended.".into()));
        cx.notify();
    }

    fn fail(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        cx.emit(VoiceChatEvent::Problem(problem.into()));
        self.hang_up(cx);
    }

    fn told(&mut self, told: Told, cx: &mut Context<Self>) {
        match told {
            Told::Live => self.live = true,
            Told::Dropped => self.fail("The voice chat dropped.", cx),
            Told::BotSpeaking(speaking) => self.bot_speaking = speaking,
            Told::UserSpeaking(speaking) => self.user_speaking = speaking,
            Told::MicrophoneEnded(problem) => self.fail(problem, cx),
        }
        cx.notify();
    }
}

/// Asks the thread's host for the call. Hung up meanwhile, the call ends
/// there too, once it is placed.
async fn place(this: &This, sdp: Option<String>, cx: &mut AsyncApp) -> Result<Option<String>> {
    let placed = this.update(cx, |this, cx| {
        Begun::begin(
            this.runtime.clone(),
            cx.background_executor().clone(),
            (
                "voice.start",
                json!({ "threadId": this.thread, "sdp": sdp }),
            ),
            "callId",
            ("voice.stop", json!({ "threadId": this.thread })),
        )
    })?;
    let (call, answer) = placed.await?;
    let id = answer["callId"].as_str().unwrap_or_default().to_owned();
    this.update(cx, |this, cx| {
        this.call = Some((call, id.into()));
        cx.notify();
    })?;
    Ok(answer["sdp"].as_str().map(str::to_owned))
}

/// The call on ChatGPT: the microphone goes to OpenAI over WebRTC, and its
/// voice comes back the same way. An answer without one is the call the host
/// placed on the user's own models instead.
async fn chatgpt(
    this: &This,
    tell: UnboundedSender<Told>,
    ended: Shared<impl Future<Output = ()>>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let (picked, muted) = this.update(cx, |this, _| (this.picked.clone(), this.muted.clone()))?;
    let echo = Echo::default();
    let voice = Arc::new(Mutex::new(Voice::new()));

    let coming = voice.clone();
    let telling = tell.clone();
    let (peer, offer) = Peer::offer(Carries::Voice, move |event| match event {
        Event::Connected => drop(telling.unbounded_send(Told::Live)),
        Event::Failed => drop(telling.unbounded_send(Told::Dropped)),
        Event::Sound { at, packet } => coming.lock().unwrap().came(at, packet),
        Event::Frame { .. } | Event::Open | Event::Message(_) => {}
    })?;

    let line = peer.line().clone();
    let mut encoder = opus::Encoder::new();
    let mut frame = Vec::with_capacity(opus::FRAME);
    let telling = tell.clone();
    let mut meter = Meter::new(move |speaking| {
        let _ = telling.unbounded_send(Told::UserSpeaking(speaking));
    });
    let telling = tell.clone();
    let microphone = Microphone::open(
        picked.microphone,
        RATE,
        echo.clone(),
        move |block| {
            if muted.load(Ordering::Relaxed) {
                frame.resize(frame.len() + BLOCK, 0.);
                meter.hear(&[0.; BLOCK]);
            } else {
                frame.extend(block);
                meter.hear(block);
            }
            if let Some(whole) = frame.first_chunk() {
                line.sound(encoder.encode(whole));
                frame.clear();
            }
        },
        move |problem| drop(telling.unbounded_send(Told::MicrophoneEnded(problem))),
    )
    .await
    .map_err(Error::msg)?;
    this.update(cx, |this, _| this.microphone = Some(microphone))?;

    let Some(answer) = place(this, Some(offer), cx).await? else {
        drop(peer);
        let call = this.update(cx, |this, _| this.microphone = None);
        return own(this, call.ok(), tell, ended, cx).await;
    };
    let telling = tell.clone();
    let mut meter = Meter::new(move |speaking| {
        let _ = telling.unbounded_send(Told::BotSpeaking(speaking));
    });
    let _speaker = Speaker::open(picked.speaker, echo, move |block| {
        voice.lock().unwrap().play(block);
        meter.hear(block);
    })
    .await
    .map_err(Error::msg)?;
    peer.answer(answer).await?;
    ended.await;
    Ok(())
}

/// The call on the user's own models: the app cuts what the user says into
/// what they say between pauses and sends each, and plays what the bot says in
/// order. While the bot speaks, it does not hear, so that it does not hear the
/// bot.
async fn own(
    this: &This,
    placed: Option<()>,
    tell: UnboundedSender<Told>,
    ended: Shared<impl Future<Output = ()>>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let (picked, muted) = this.update(cx, |this, _| (this.picked.clone(), this.muted.clone()))?;
    let echo = Echo::default();
    // Until it is live, and while the bot speaks.
    let deaf = Arc::new(AtomicBool::new(true));

    let (say, mut said) = mpsc::unbounded();
    let mut hearing = Hearing::default();
    let telling = tell.clone();
    let mut meter = Meter::new(move |speaking| {
        let _ = telling.unbounded_send(Told::UserSpeaking(speaking));
    });
    let telling = tell.clone();
    let hears = deaf.clone();
    let microphone = Microphone::open(
        picked.microphone,
        hearing::RATE,
        echo.clone(),
        move |block| {
            const SILENCE: [f32; hearing::RATE / 100] = [0.; hearing::RATE / 100];
            if hears.load(Ordering::Relaxed) {
                hearing = Hearing::default();
                meter.hear(&SILENCE);
                return;
            }
            let block = if muted.load(Ordering::Relaxed) {
                &SILENCE
            } else {
                block
            };
            meter.hear(block);
            if let Some(samples) = hearing.hear(block) {
                let _ = say.unbounded_send(samples);
            }
        },
        move |problem| drop(telling.unbounded_send(Told::MicrophoneEnded(problem))),
    )
    .await
    .map_err(Error::msg)?;
    this.update(cx, |this, _| this.microphone = Some(microphone))?;

    if placed.is_none() {
        place(this, None, cx).await?;
    }
    let tape = Tape::default();
    let playing = tape.clone();
    let _speaker = Speaker::open(picked.speaker, echo, move |block| playing.fill(block))
        .await
        .map_err(Error::msg)?;
    deaf.store(false, Ordering::Relaxed);
    let _ = tell.unbounded_send(Told::Live);

    let (runtime, args) = this.update(cx, |this, _| {
        let args = this.call.as_ref().map(|(call, _)| call.args.clone());
        (this.runtime.clone(), args.unwrap_or_default())
    })?;

    // One at a time, so the bot hears what the user said in the order they
    // said it.
    let mut hear_args = args.clone();
    let hear_runtime = runtime.clone();
    let _sending = cx.spawn({
        let this = this.clone();
        async move |cx| {
            while let Some(samples) = said.next().await {
                hear_args["audio"] = wav(&samples).into();
                let heard = ask::<Value>(&hear_runtime, "voice.hear", hear_args.clone()).await;
                if let Err(error) = heard {
                    let problem = VoiceChatEvent::Problem(error.to_string().into());
                    let _ = this.update(cx, |_, cx| cx.emit(problem));
                }
            }
        }
    });

    let (bring, mut brought) = mpsc::unbounded::<Clip>();
    let executor = cx.background_executor().clone();
    let there = this.clone();
    let mut listening_cx = cx.clone();
    // A clip on its way when the call ends there plays too.
    let listening = async move {
        loop {
            let asked = pin!(ask::<Heard>(&runtime, "voice.listen", args.clone()));
            let mut over = pin!(
                ended
                    .clone()
                    .then(|()| executor.timer(Duration::from_secs(5)))
            );
            match select(asked, over.as_mut()).await {
                Either::Left((Ok(heard), _)) => {
                    if let Some(clip) = heard.clip {
                        let _ = bring.unbounded_send(clip);
                    }
                    if heard.ended {
                        let _ = there.update(&mut listening_cx, |this, cx| this.ended_there(cx));
                    }
                }
                Either::Left((Err(_), _)) => executor.timer(Duration::from_secs(2)).await,
                Either::Right(_) => return,
            }
            if ended.peek().is_some() || ended.clone().now_or_never().is_some() {
                return;
            }
        }
    };
    let playing = async {
        while let Some(clip) = brought.next().await {
            let samples = match cx.background_spawn(async { clip.decode() }).await {
                Ok(samples) => samples,
                Err(error) => {
                    let problem = VoiceChatEvent::Problem(error.to_string().into());
                    let _ = this.update(cx, |_, cx| cx.emit(problem));
                    continue;
                }
            };
            deaf.store(true, Ordering::Relaxed);
            let _ = tell.unbounded_send(Told::BotSpeaking(true));
            let length = Duration::from_secs_f32(samples.len() as f32 / RATE as f32);
            tape.load(samples);
            // A speaker that went away never plays it to its end.
            let late = cx.background_executor().timer(length + LATE);
            select(pin!(tape.done()), late).await;
            tape.load(Vec::new());
            deaf.store(false, Ordering::Relaxed);
            let _ = tell.unbounded_send(Told::BotSpeaking(false));
        }
        // The speaker is still to play the last of it.
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    };
    join(listening, playing).await;
    Ok(())
}
