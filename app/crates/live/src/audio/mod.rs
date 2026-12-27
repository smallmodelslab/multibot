//! The computer's microphones and speakers: what the user picked while it is
//! connected, else the system's, followed as either changes.

mod microphone;
mod speaker;
#[cfg_attr(target_os = "linux", path = "pulse.rs")]
#[cfg_attr(not(target_os = "linux"), path = "native.rs")]
mod system;

use std::{
    collections::VecDeque,
    fmt,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use gpui::{AppContext as _, Context, Task};
use serde::{Deserialize, Serialize};

#[cfg(test)]
pub(crate) use microphone::Cleaner;
pub(crate) use microphone::Microphone;
pub(crate) use speaker::Speaker;

/// The rate sound is mixed and sent at.
pub(crate) const RATE: usize = 48_000;
/// Sound is worked on 10 ms at a time.
pub(crate) const BLOCK: usize = RATE / 100;

/// A microphone or a speaker, as the app keeps the one the user picked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// What the user picked, none for the system's own choice. One that isn't
/// connected leaves the system's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    pub microphone: Option<Device>,
    pub speaker: Option<Device>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Microphone,
    Speaker,
}

/// Why a microphone or a speaker can't be used, in words for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    /// The system keeps the microphone from the app.
    Denied,
    /// There is none.
    Missing(Kind),
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Denied if cfg!(target_os = "macos") => {
                "Multibot isn't allowed to use the microphone. Allow it in System Settings › Privacy & Security › Microphone."
            }
            Self::Denied => "Multibot isn't allowed to use the microphone.",
            Self::Missing(Kind::Microphone) => {
                "No microphone was found. Connect one and try again."
            }
            Self::Missing(Kind::Speaker) => "No speaker was found. Connect one and try again.",
            Self::Other(problem) => problem,
        })
    }
}

impl std::error::Error for Failure {}

/// What the app plays, for the microphone to leave out of what it hears.
#[derive(Clone, Default)]
pub(crate) struct Echo(Arc<Mutex<VecDeque<f32>>>);

impl Echo {
    pub fn played(&self, block: &[f32]) {
        let mut played = self.0.lock().unwrap();
        played.extend(block);
        // No microphone is listening yet.
        let extra = played.len().saturating_sub(RATE / 2);
        played.drain(..extra);
    }

    pub fn next(&self, block: &mut [f32; BLOCK]) -> bool {
        let mut played = self.0.lock().unwrap();
        if played.len() < BLOCK {
            return false;
        }
        for (sample, played) in block.iter_mut().zip(played.drain(..BLOCK)) {
            *sample = played;
        }
        true
    }
}

enum Signal {
    Stop,
    /// The device went away, of the opening with this number.
    Lost(usize),
}

/// How often the system is asked whether its choice is another one now.
const LOOK: Duration = Duration::from_secs(2);

/// A device held open on a thread of its own, until dropped.
struct Held(mpsc::Sender<Signal>);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.send(Signal::Stop);
    }
}

/// What is told until the system is asked again, of one opening alone: a
/// device that was let go of may say so too.
fn signalled(signals: &mpsc::Receiver<Signal>, opening: Option<usize>) -> Option<Signal> {
    let until = Instant::now() + LOOK;
    loop {
        match signals.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Signal::Lost(of)) if Some(of) != opening => {}
            told => return told.ok(),
        }
    }
}

/// Holds a device open, opening the one that takes its place when it goes
/// away or the system's choice changes. `open` is given what tells that it
/// went away; `ended` hears that no other microphone takes its place, while
/// a speaker is waited for.
async fn hold(
    kind: Kind,
    picked: Option<Device>,
    mut open: impl FnMut(Option<&str>, Box<dyn Fn() + Send + Sync>) -> Result<system::Stream, Failure>
    + Send
    + 'static,
    ended: impl FnOnce(Failure) + Send + 'static,
) -> Result<Held, Failure> {
    let (signal, signals) = mpsc::channel();
    let (opened, opening) = oneshot::channel();
    let lost = signal.clone();
    thread::Builder::new()
        .name(format!("multibot {kind:?}").to_lowercase())
        .spawn(move || {
            let id = picked.as_ref().map(|device| device.id.as_str());
            let mut opened = Some(opened);
            let mut waited = false;
            for opening in 0.. {
                let system = system::default(kind);
                let lost = lost.clone();
                let stream = open(
                    id,
                    Box::new(move || {
                        let _ = lost.send(Signal::Lost(opening));
                    }),
                );
                let failure = match stream {
                    Ok(_stream) => {
                        if opened
                            .take()
                            .is_some_and(|opened| opened.send(Ok(())).is_err())
                        {
                            return;
                        }
                        waited = false;
                        loop {
                            match signalled(&signals, Some(opening)) {
                                Some(Signal::Lost(_)) => break,
                                Some(Signal::Stop) => return,
                                None if id.is_none() && system::default(kind) != system => break,
                                None => {}
                            }
                        }
                        continue;
                    }
                    Err(failure) => failure,
                };
                if let Some(opened) = opened.take() {
                    let _ = opened.send(Err(failure));
                    return;
                }
                if waited && kind == Kind::Microphone {
                    return ended(failure);
                }
                waited = true;
                if signalled(&signals, None).is_some() {
                    return;
                }
            }
        })
        .map_err(|error| Failure::Other(error.to_string()))?;
    opening
        .await
        .unwrap_or_else(|_| Err(Failure::Other("The sound system stopped.".into())))?;
    Ok(Held(signal))
}

/// The microphones and speakers connected, kept current for as long as the
/// entity is, as while the user picks one.
#[derive(Default)]
pub struct Devices {
    pub microphones: Vec<Device>,
    pub speakers: Vec<Device>,
    _looking: Option<Task<()>>,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let looking = cx.spawn(async move |this, cx| {
            loop {
                let (microphones, speakers) = cx
                    .background_spawn(async {
                        (
                            system::devices(Kind::Microphone),
                            system::devices(Kind::Speaker),
                        )
                    })
                    .await;
                let shown = this.update(cx, |this, cx| {
                    if this.microphones != microphones || this.speakers != speakers {
                        this.microphones = microphones;
                        this.speakers = speakers;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOK).await;
            }
        });
        Self {
            _looking: Some(looking),
            ..Self::default()
        }
    }
}
