use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use futures::{
    StreamExt as _,
    channel::mpsc::{self, UnboundedSender},
};
use gpui::{AppContext as _, Context, EventEmitter, SharedString, Task, WeakEntity};
use serde_json::json;

use crate::{
    Runtime, ask_voice,
    audio::{Device, Echo, Microphone},
    hearing::{self, Hearing, loudness, wav},
    memo::Recording,
};

/// A dictation shorter than this that heard nothing was a slip.
const SLIP: Duration = Duration::from_millis(1_500);

pub enum DictationEvent {
    /// Something the user said, written down, in the order they said it.
    Words(String),
    /// Something to tell the user, in words.
    Problem(SharedString),
}

/// The user dictating to a thread: what they say between pauses is written
/// down by its server as they go on, and once it stops, what they were saying
/// is too.
pub struct Dictation {
    runtime: Arc<dyn Runtime>,
    thread: SharedString,
    listening: Option<Listening>,
    /// How many times it started.
    starts: usize,
    /// It failed since it started, and said so.
    failed: bool,
    level: f32,
    /// How many things the user said are still being written down.
    unwritten: usize,
    /// What was said, in order, on its way to words, by when it started.
    write: UnboundedSender<(usize, Task<Result<String>>)>,
    _writing: Task<()>,
}

struct Listening {
    began: Instant,
    /// Whether the microphone has opened.
    open: bool,
    hearing: Hearing,
    heard: bool,
    _task: Task<()>,
}

impl EventEmitter<DictationEvent> for Dictation {}

impl Dictation {
    pub fn new(
        runtime: Arc<dyn Runtime>,
        thread: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Recording::watch(cx);
        let (write, mut written) = mpsc::unbounded::<(usize, Task<Result<String>>)>();
        let writing = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some((start, words)) = written.next().await {
                let words = words.await;
                let told = this.update(cx, |this, cx| {
                    this.unwritten -= 1;
                    match words {
                        Ok(words) if words.trim().is_empty() => {}
                        Ok(words) => cx.emit(DictationEvent::Words(words.trim().into())),
                        Err(error) if start == this.starts => this.fail(error.to_string(), cx),
                        // The user is dictating anew, which goes on.
                        Err(error) => {
                            cx.emit(DictationEvent::Problem(error.to_string().into()));
                        }
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        Self {
            runtime,
            thread: thread.into(),
            listening: None,
            starts: 0,
            failed: false,
            level: 0.,
            unwritten: 0,
            write,
            _writing: writing,
        }
    }

    pub fn listening(&self) -> bool {
        self.listening.is_some()
    }

    /// Something the user said is still being written down.
    pub fn writing(&self) -> bool {
        self.unwritten > 0
    }

    /// How loud the microphone is, as the root mean square of its samples.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Listens with the microphone the user picked.
    pub fn start(&mut self, microphone: Option<Device>, cx: &mut Context<Self>) {
        if self.listening() {
            return;
        }
        Recording::start(cx);
        let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (tell, mut told) = mpsc::unbounded();
            let heard = move |block: &[f32]| drop(tell.unbounded_send(block.to_vec()));
            let opened =
                Microphone::open(microphone, hearing::RATE, Echo::default(), heard, |_| {}).await;
            let _microphone = match opened {
                Ok(microphone) => microphone,
                Err(problem) => {
                    let _ = this.update(cx, |this, cx| this.fail(problem, cx));
                    return;
                }
            };
            while let Some(block) = told.next().await {
                if this.update(cx, |this, cx| this.hear(&block, cx)).is_err() {
                    return;
                }
            }
            // Unplugged, say: it ended by itself.
            let _ = this.update(cx, |this, cx| this.stop(cx));
        });
        self.starts += 1;
        self.failed = false;
        self.listening = Some(Listening {
            began: Instant::now(),
            open: false,
            hearing: Hearing::default(),
            heard: false,
            _task: task,
        });
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(mut listening) = self.listening.take() else {
            return;
        };
        Recording::stop(cx);
        self.level = 0.;
        if let Some(samples) = listening.hearing.pause() {
            listening.heard = true;
            self.write_down(samples, cx);
        }
        let slip = !listening.open || listening.began.elapsed() < SLIP;
        if !listening.heard && !self.failed && !slip {
            cx.emit(DictationEvent::Problem(
                "Multibot heard nothing. Check the microphone under Voice in Settings.".into(),
            ));
        }
        cx.notify();
    }

    fn hear(&mut self, block: &[f32], cx: &mut Context<Self>) {
        let Some(listening) = &mut self.listening else {
            return;
        };
        listening.open = true;
        self.level = loudness(block);
        if let Some(samples) = listening.hearing.hear(block) {
            listening.heard = true;
            self.write_down(samples, cx);
        }
        cx.notify();
    }

    fn write_down(&mut self, samples: Vec<f32>, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let thread = self.thread.clone();
        let words = cx.background_spawn(async move {
            let input = json!({ "audio": wav(&samples) });
            ask_voice(&runtime, &thread, "transcribe", input).await
        });
        self.unwritten += 1;
        let _ = self.write.unbounded_send((self.starts, words));
    }

    /// Says what went wrong, once, and stops.
    fn fail(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.failed, true) {
            cx.emit(DictationEvent::Problem(problem.into()));
        }
        self.stop(cx);
    }
}
