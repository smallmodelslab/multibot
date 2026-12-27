use std::{collections::HashSet, pin::pin, sync::Arc, time::Duration};

use anyhow::{Error, Result};
use futures::future::{Either, select};
use gpui::{
    App, AppContext as _, AsyncApp, Context, EntityId, EventEmitter, Global, SharedString, Task,
    WeakEntity,
};
use serde_json::json;

use crate::{
    Runtime, ask_voice,
    audio::{Device, Echo, Speaker},
    clip::{Clip, Tape},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playing {
    #[default]
    Stopped,
    Loading,
    Playing,
    Paused,
}

/// Why it couldn't play, in words for the user.
pub struct MemoProblem(pub SharedString);

/// Plays a voice memo, had from the runtime once it is first played. One
/// plays at a time: another playing, or the microphone opening, pauses it
/// where it is. Dropped, it stops.
pub struct MemoPlayer {
    runtime: Arc<dyn Runtime>,
    thread: SharedString,
    memo: SharedString,
    state: Playing,
    tape: Tape,
    running: Option<Task<()>>,
}

impl EventEmitter<MemoProblem> for MemoPlayer {}

/// The one that plays.
#[derive(Default)]
struct Current(Option<WeakEntity<MemoPlayer>>);

impl Global for Current {}

/// All calls and dictations using a microphone, across windows.
#[derive(Default)]
pub struct Recording(HashSet<EntityId>);

impl Global for Recording {}

impl Recording {
    pub(crate) fn watch<T: 'static>(cx: &mut Context<T>) {
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            cx.default_global::<Self>().0.remove(&id);
        })
        .detach();
    }

    pub(crate) fn start<T: 'static>(cx: &mut Context<T>) {
        let id = cx.entity_id();
        cx.default_global::<Self>().0.insert(id);
        pause_playing(cx);
    }

    pub(crate) fn stop<T: 'static>(cx: &mut Context<T>) {
        let id = cx.entity_id();
        cx.default_global::<Self>().0.remove(&id);
    }

    pub fn active(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|all| !all.0.is_empty())
    }
}

/// Pauses the voice memo that plays, as the microphone would hear it.
fn pause_playing(cx: &mut App) {
    if let Some(player) = cx.default_global::<Current>().0.take() {
        let _ = player.update(cx, |player, cx| player.pause(cx));
    }
}

impl MemoPlayer {
    /// For a thread's voice memo, by the memo's id.
    pub fn new(
        runtime: Arc<dyn Runtime>,
        thread: impl Into<SharedString>,
        memo: impl Into<SharedString>,
    ) -> Self {
        Self {
            runtime,
            thread: thread.into(),
            memo: memo.into(),
            state: Playing::Stopped,
            tape: Tape::default(),
            running: None,
        }
    }

    pub fn state(&self) -> Playing {
        self.state
    }

    /// How much of it has played, from 0 to 1.
    pub fn played(&self) -> f32 {
        match self.state {
            Playing::Playing | Playing::Paused => self.tape.played(),
            Playing::Stopped | Playing::Loading => 0.,
        }
    }

    /// Plays it, or goes on where it was paused, on the speaker the user
    /// picked.
    pub fn play(&mut self, speaker: Option<Device>, cx: &mut Context<Self>) {
        if Recording::active(cx) || matches!(self.state, Playing::Loading | Playing::Playing) {
            return;
        }
        let this = cx.weak_entity();
        if cx.default_global::<Current>().0.as_ref() != Some(&this) {
            pause_playing(cx);
            cx.set_global(Current(Some(this)));
        }
        let paused = self.state == Playing::Paused;
        self.set(
            if paused {
                Playing::Playing
            } else {
                Playing::Loading
            },
            cx,
        );
        self.running = Some(cx.spawn(async move |this, cx| {
            let played = Self::run(&this, paused, speaker, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.stop(cx);
                if let Err(error) = played {
                    cx.emit(MemoProblem(error.to_string().into()));
                }
            });
        }));
    }

    async fn run(
        this: &WeakEntity<Self>,
        loaded: bool,
        speaker: Option<Device>,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let tape = this.update(cx, |this, _| this.tape.clone())?;
        if !loaded {
            let clip = this.update(cx, |this, _| {
                let input = json!({ "id": this.memo });
                ask_voice::<Clip>(&this.runtime, &this.thread, "memo", input)
            })?;
            let clip = clip.await?;
            tape.load(cx.background_spawn(async { clip.decode() }).await?);
        }
        let mut done = pin!(tape.done());
        let _speaker = Speaker::open(speaker, Echo::default(), move |block| tape.fill(block))
            .await
            .map_err(Error::msg)?;
        this.update(cx, |this, cx| this.set(Playing::Playing, cx))?;
        // What shows how much has played keeps up with it.
        loop {
            let frame = cx.background_executor().timer(Duration::from_millis(33));
            if let Either::Left(_) = select(done.as_mut(), frame).await {
                break;
            }
            this.update(cx, |_, cx| cx.notify())?;
        }
        // The speaker is still to play the last of it.
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        Ok(())
    }

    /// Pauses it. Still on its way, it doesn't start.
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        match self.state {
            Playing::Loading => self.stop(cx),
            Playing::Playing => {
                self.running = None;
                self.set(Playing::Paused, cx);
            }
            Playing::Stopped | Playing::Paused => {}
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.set(Playing::Stopped, cx);
    }

    fn set(&mut self, state: Playing, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }
}
