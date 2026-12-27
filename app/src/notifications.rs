//! Tells the user, on the computer they are at, when a thread has answered or
//! waits for them: a system notification that opens it, unless its
//! conversation is on screen in front of them, they saw it on another computer,
//! or they turned the thread's off. Every open app hears of every thread,
//! whichever server runs it, so each tells once.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{App, AppContext as _, Context, Entity, Global, SystemNotification, Task};
use multibot_client::protocol::{Thread, feature_command};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    attention::{Seen, USING_SCREEN, is_unread, take_seen, waits},
    kept::kept,
    links,
    nav::{nav, open_thread},
    store::{self, Key},
    talk,
    toast::main_window,
    words,
};

/// How long the computer is left alone before the user isn't at it, and how
/// often it is looked whether they are back while something waits for them.
const AWAY: Duration = Duration::from_secs(120);
const BACK: Duration = Duration::from_secs(5);
/// A thread that asks something goes on with its run; one still running this
/// long after is told of at once, rather than with its answer.
const ASKED: Duration = Duration::from_secs(10);
/// What another computer of theirs has in front of them is told of here first:
/// it has this long to say they saw it.
const ELSEWHERE: Duration = Duration::from_secs(1);

/// What the servers keep of a thread for all the user's computers: its switch,
/// once it was turned, and how far its conversation was seen.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Shared {
    #[serde(default)]
    pub on: Option<bool>,
    #[serde(default)]
    pub seen: Option<Seen>,
}
pub type AllShared = HashMap<String, Shared>;

fn key() -> Key {
    Key::feature("notifications", "get", None, Value::Null)
}

/// Whether a thread's are on, as they are until turned off.
pub fn on(thread: &str, cx: &mut App) -> bool {
    store::read::<AllShared>(&key(), cx)
        .is_none_or(|all| all.get(thread).is_none_or(|kept| kept.on != Some(false)))
}

pub fn turn(thread: &str, on: bool, cx: &mut App) {
    let key = key();
    store::patch::<AllShared>(&key, cx, |all| {
        all.entry(thread.to_owned()).or_default().on = Some(on);
    });
    let input = json!({ "on": on, "threadId": thread });
    store::send(
        feature_command("notifications", "turn", None, input),
        Some(key),
        cx,
    );
}

/// What a thread has to tell.
struct News {
    /// It asks once more without a word, as of a draft that couldn't be sent:
    /// its message may be seen, so it is news until nothing waits.
    again: bool,
    asked: Option<Instant>,
    /// Since when there is nothing more to wait for from it.
    ready: Option<Instant>,
}

pub struct Notifier {
    /// What each thread last said and how much of it waited, when last looked:
    /// what came before the app first looked is no news.
    known: Option<HashMap<String, (Option<String>, usize)>>,
    news: HashMap<String, News>,
    posted: HashMap<String, bool>,
    /// When the bot last used this computer's screen: its clicks and keys count
    /// as the user's, who may be nowhere near.
    used: Option<Instant>,
    /// What of the seen threads the servers were told.
    told: HashMap<String, Seen>,
    telling: Option<Task<()>>,
    later: Option<Task<()>>,
}

struct Handle(Entity<Notifier>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    cx.on_system_notification_response(|response, cx| {
        open_thread(response.tag.clone(), cx);
        links::show(cx);
    });
    let notifier = cx.new(|cx| {
        cx.observe(&store::store(cx), |this: &mut Notifier, _, cx| {
            this.look(cx)
        })
        .detach();
        cx.observe(&nav(cx), |this: &mut Notifier, _, cx| this.look(cx))
            .detach();
        Notifier {
            known: None,
            news: HashMap::new(),
            posted: HashMap::new(),
            used: None,
            told: HashMap::new(),
            telling: None,
            later: None,
        }
    });
    cx.set_global(Handle(notifier));
}

/// Looks again, as once the user saw a thread.
pub fn look(cx: &mut App) {
    if let Some(Handle(notifier)) = cx.try_global::<Handle>() {
        let notifier = notifier.clone();
        cx.defer(move |cx| notifier.update(cx, |this, cx| this.look(cx)));
    }
}

/// Whether a thread's conversation is on screen in front of the user.
fn in_front(thread: &Thread, cx: &mut App) -> bool {
    let window = main_window(cx).map(Into::into);
    window.is_some()
        && cx.active_window() == window
        && nav(cx).read(cx).pane.is_none()
        && talk::current(cx).is_some_and(|talk| *talk.id == thread.id)
}

impl Notifier {
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(threads) = store::threads(cx) else {
            return;
        };
        let shared = store::read::<AllShared>(&key(), cx).unwrap_or_default();
        self.hear(&threads.threads, cx);
        self.tell(&threads.threads, &shared, cx);
    }

    /// Notes what is new since it last looked.
    fn hear(&mut self, threads: &[Thread], cx: &App) {
        let here = store::state(cx).and_then(|state| {
            state
                .hosts
                .iter()
                .find(|host| host.this)
                .map(|host| host.id.clone())
        });
        let now = |thread: &Thread| {
            (
                thread.last.as_ref().map(|last| last.id.clone()),
                thread.drafts + thread.waiting,
            )
        };
        let next = threads
            .iter()
            .map(|thread| (thread.id.clone(), now(thread)))
            .collect();
        if threads.iter().any(|thread| {
            Some(&thread.server) == here.as_ref() && thread.working.as_deref() == Some(USING_SCREEN)
        }) {
            self.used = Some(Instant::now());
        }
        let Some(known) = self.known.replace(next) else {
            return;
        };
        for thread in threads {
            let Some((last, waited)) = known.get(&thread.id) else {
                continue;
            };
            let (said, waiting) = now(thread);
            if waiting > *waited {
                let again =
                    said == *last && self.news.get(&thread.id).is_none_or(|news| news.again);
                let news = News {
                    again,
                    asked: Some(Instant::now()),
                    ready: None,
                };
                self.news.insert(thread.id.clone(), news);
            } else if said != *last {
                self.news
                    .entry(thread.id.clone())
                    .or_insert(News {
                        again: false,
                        asked: None,
                        ready: None,
                    })
                    .again = false;
            }
        }
    }

    /// Tells what there is to tell, and looks again later for what must wait.
    fn tell(&mut self, threads: &[Thread], shared: &AllShared, cx: &mut Context<Self>) {
        self.later = None;
        let here = self.used.is_none_or(|used| used.elapsed() > AWAY) && idle() < AWAY;
        let mut again: Option<Duration> = None;
        let mut wait = |left: Duration| again = Some(again.map_or(left, |had| had.min(left)));
        // What another of the user's computers saw, this one did too.
        take_seen(
            shared
                .iter()
                .filter_map(|(id, kept)| Some((id.clone(), kept.seen.clone()?)))
                .collect(),
            cx,
        );
        if self.unshared(shared, cx).is_some() {
            if here {
                self.share(shared, cx);
            } else {
                // A window left open sees what nobody does.
                wait(BACK);
            }
        }
        let listed: HashSet<_> = threads.iter().map(|thread| &thread.id).collect();
        self.news.retain(|id, _| listed.contains(id));
        let gone: Vec<_> = self
            .posted
            .keys()
            .filter(|id| !listed.contains(id))
            .cloned()
            .collect();
        for id in gone {
            self.withdraw(&id, cx);
        }
        for thread in threads {
            let over = |asks: bool, cx: &mut App| {
                in_front(thread, cx)
                    || if asks {
                        waits(thread).is_empty()
                    } else {
                        let seen = if here {
                            kept(cx).seen.get(&thread.id)
                        } else {
                            shared.get(&thread.id).and_then(|kept| kept.seen.as_ref())
                        };
                        !is_unread(thread, seen)
                    }
            };
            if let Some(&asks) = self.posted.get(&thread.id)
                && over(asks, cx)
            {
                self.withdraw(&thread.id, cx);
            }
            let Some(news) = self.news.get_mut(&thread.id) else {
                continue;
            };
            let off = shared
                .get(&thread.id)
                .is_some_and(|kept| kept.on == Some(false));
            // In a voice chat, they hear it.
            if off || thread.call.is_some() || over(news.again, cx) {
                self.news.remove(&thread.id);
                continue;
            }
            if thread.working.is_some() {
                let Some(asked) = news.asked else {
                    continue;
                };
                let left = ASKED.saturating_sub(asked.elapsed());
                if !left.is_zero() {
                    wait(left);
                    continue;
                }
            }
            if !here {
                wait(BACK);
                continue;
            }
            let ready = *news.ready.get_or_insert_with(Instant::now);
            let left = ELSEWHERE.saturating_sub(ready.elapsed());
            if !left.is_zero() {
                wait(left);
                continue;
            }
            let asks = news.again;
            self.news.remove(&thread.id);
            self.post(thread, asks, cx);
        }
        self.later = again.map(|again| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(again).await;
                this.update(cx, |this, cx| this.look(cx)).ok();
            })
        });
    }

    fn post(&mut self, thread: &Thread, asks: bool, cx: &mut Context<Self>) {
        let Some(talk) = talk::talk(&thread.id, cx) else {
            return;
        };
        let mut body = waits(thread);
        let said: String = words::thread_preview(thread).chars().take(300).collect();
        body.push(said);
        self.posted.insert(thread.id.clone(), asks);
        cx.show_system_notification(SystemNotification {
            tag: thread.id.clone().into(),
            title: talk.name,
            body: body.join("\n").into(),
            actions: Vec::new(),
        });
    }

    fn withdraw(&mut self, id: &str, cx: &App) {
        if self.posted.remove(id).is_some() {
            cx.dismiss_system_notification(id).detach();
        }
    }

    /// What this window saw later than the servers have it.
    fn unshared(&self, shared: &AllShared, cx: &App) -> Option<HashMap<String, Seen>> {
        let later: HashMap<_, _> = kept(cx)
            .seen
            .iter()
            .filter(|(id, seen)| {
                let had = shared.get(*id).and_then(|kept| kept.seen.as_ref());
                had.is_none_or(|had| seen.at > had.at) && self.told.get(*id) != Some(seen)
            })
            .map(|(id, seen)| (id.clone(), seen.clone()))
            .collect();
        (!later.is_empty()).then_some(later)
    }

    /// Tells the servers what this window saw. What they can't be told now
    /// waits for the next change.
    fn share(&mut self, shared: &AllShared, cx: &mut Context<Self>) {
        if self.telling.is_some() {
            return;
        }
        let Some(saw) = self.unshared(shared, cx) else {
            return;
        };
        let told = store::call::<Value>(
            feature_command("notifications", "see", None, json!(saw)),
            cx,
        );
        self.telling = Some(cx.spawn(async move |this, cx| {
            let told = told.await;
            this.update(cx, |this, cx| {
                this.telling = None;
                if told.is_ok() {
                    this.told.extend(saw);
                    this.look(cx);
                }
            })
            .ok();
        }));
    }
}

/// How long since the user last touched this computer; nothing where the system
/// can't say, which counts as just now.
#[cfg(windows)]
fn idle() -> Duration {
    use windows_sys::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` says its own size, as the call asks.
    if unsafe { GetLastInputInfo(&raw mut last) } == 0 {
        return Duration::ZERO;
    }
    let now = unsafe { GetTickCount() };
    Duration::from_millis(now.wrapping_sub(last.dwTime).into())
}

#[cfg(target_os = "macos")]
fn idle() -> Duration {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    }
    /// `kCGEventSourceStateCombinedSessionState` and `kCGAnyInputEventType`.
    const SESSION: i32 = 0;
    const ANY: u32 = !0;
    // SAFETY: it only reads the session's clock.
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, ANY) };
    Duration::from_secs_f64(seconds.max(0.))
}

#[cfg(target_os = "linux")]
fn idle() -> Duration {
    Duration::ZERO
}
