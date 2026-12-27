//! Where the user is in the window: a thread or a page, and what is beside
//! it.

use gpui::{App, AppContext as _, Entity, Global, SharedString};

use crate::{
    kept::{keep, kept},
    sending::sending,
    talk,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Settings,
    Plugins,
    Library,
}

/// The parts of a thread's details.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Computer,
    Library,
    Settings,
    /// What a team bot learned, for its owner.
    Knowledge,
}

/// What is beside a thread's conversation in its details' place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Beside {
    /// A page of the bot's, by its id.
    Page(SharedString),
}

/// What something besides the user puts in a composer.
#[derive(Clone, Debug)]
pub enum Words {
    /// A whole message, unless the user has something there.
    Message(SharedString),
    /// The start of one the user goes on with, before what they had there.
    Start(SharedString),
}

#[derive(Debug, Default)]
pub struct Nav {
    /// The thread on screen or last there; none for the main one.
    pub thread: Option<SharedString>,
    /// A thread the user opened to start, by the id its first message gives it.
    pub starting: Option<SharedString>,
    /// A page in the conversation's place.
    pub pane: Option<Pane>,
    pub details: bool,
    pub tab: Tab,
    pub beside: Option<Beside>,
    /// The message to go to once its thread shows it.
    pub message: Option<SharedString>,
    /// What goes in the thread's composer.
    pub words: Option<Words>,
    /// The threads open before this one, and those gone back from.
    back: Vec<SharedString>,
    forward: Vec<SharedString>,
    /// The thread the user is to name, in its row.
    pub renaming: Option<SharedString>,
    /// What to light up once a page shows it, such as a file.
    pub reveal: Option<SharedString>,
}

struct Handle(Entity<Nav>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let nav = Nav {
        thread: kept(cx).thread.clone().map(Into::into),
        starting: kept(cx).starting.clone().map(Into::into),
        details: kept(cx).details,
        ..Nav::default()
    };
    let nav = cx.new(|_| nav);
    cx.set_global(Handle(nav));
}

/// For views to observe.
pub fn nav(cx: &App) -> Entity<Nav> {
    cx.global::<Handle>().0.clone()
}

pub fn go(cx: &mut App, change: impl FnOnce(&mut Nav)) {
    let (thread, starting, details) = nav(cx).update(cx, |nav, cx| {
        change(nav);
        cx.notify();
        (nav.thread.clone(), nav.starting.clone(), nav.details)
    });
    let now = kept(cx);
    if now.thread.as_deref() != thread.as_deref()
        || now.starting.as_deref() != starting.as_deref()
        || now.details != details
    {
        keep(cx, |kept| {
            kept.thread = thread.map(Into::into);
            kept.starting = starting.map(Into::into);
            kept.details = details;
        });
    }
}

pub fn open_thread(id: impl Into<SharedString>, cx: &mut App) {
    let id = id.into();
    go(cx, |nav| {
        if nav.thread.as_ref() != Some(&id) {
            nav.beside = None;
            nav.back.extend(nav.thread.take());
            nav.forward.clear();
        }
        nav.thread = Some(id);
        nav.pane = None;
    });
}

/// Goes to the thread open before this one that there still is, or forward to
/// the one gone back from.
pub fn revisit(back: bool, known: impl Fn(&str) -> bool, cx: &mut App) {
    go(cx, |nav| {
        let (from, to) = if back {
            (&mut nav.back, &mut nav.forward)
        } else {
            (&mut nav.forward, &mut nav.back)
        };
        while let Some(id) = from.pop() {
            if known(&id) {
                to.extend(nav.thread.replace(id));
                nav.pane = None;
                nav.beside = None;
                return;
            }
        }
    });
}

/// Whether there is somewhere to go back to, or forward.
pub fn revisits(back: bool, cx: &App) -> bool {
    let nav = nav(cx).read(cx);
    !if back { &nav.back } else { &nav.forward }.is_empty()
}

/// Has the user name a thread, in its row of the sidebar.
pub fn rename(id: SharedString, cx: &mut App) {
    keep(cx, |kept| kept.sidebar_hidden = false);
    go(cx, |nav| nav.renaming = Some(id));
}

/// The thread to start, one of this id unless there is one nothing was said in
/// yet.
pub fn starting(id: SharedString, cx: &mut App) -> SharedString {
    let now = nav(cx).read(cx).starting.clone();
    let now = now
        .filter(|id| talk::talk(id, cx).is_none() && sending(cx).read(cx).waiting(id).is_empty());
    let id = now.unwrap_or(id);
    go(cx, |nav| nav.starting = Some(id.clone()));
    id
}

/// Opens an empty thread, which its first message starts.
pub fn new_thread(cx: &mut App) {
    let id = starting(uuid::Uuid::new_v4().to_string().into(), cx);
    go(cx, |nav| {
        nav.thread = Some(id);
        nav.pane = None;
        nav.beside = None;
    });
}

pub fn open_message(thread: impl Into<SharedString>, message: SharedString, cx: &mut App) {
    open_thread(thread, cx);
    go(cx, |nav| nav.message = Some(message));
}

pub fn open_pane(pane: Pane, cx: &mut App) {
    go(cx, |nav| nav.pane = Some(pane));
}

pub fn toggle_details(tab: Option<Tab>, cx: &mut App) {
    let now = nav(cx);
    let now = now.read(cx);
    if now.details && now.beside.is_none() && tab.is_none_or(|tab| tab == now.tab) {
        go(cx, |nav| nav.details = false);
    } else {
        open_details(tab, cx);
    }
}

pub fn open_details(tab: Option<Tab>, cx: &mut App) {
    go(cx, |nav| {
        nav.details = true;
        nav.beside = None;
        nav.tab = tab.unwrap_or(nav.tab);
    });
}
