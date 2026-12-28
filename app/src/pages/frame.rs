//! The page itself, the bot's own, in a frame that reaches nothing: in the
//! system's webview, or in the user's browser where the window can't hold one.
//! What it says is the bot's word.

#[cfg(any(windows, target_os = "macos"))]
use std::rc::Rc;
use std::time::Duration;

use futures::{StreamExt as _, channel::mpsc};
#[cfg(any(windows, target_os = "macos"))]
use gpui::{AnyElement, FocusHandle, InteractiveElement as _};
use gpui::{
    App, Bounds, Context, EventEmitter, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::v_flex;
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::{Value, json};

use super::browser;
#[cfg(any(windows, target_os = "macos"))]
use super::web;
use crate::{
    settings::parts::spinner,
    store,
    theme::ActivePalette as _,
    toast,
    ui::{muted, quiet_button},
};

/// What the webview or the browser asks and tells, taken in turn.
pub enum Heard {
    /// The page's document, or none, to answer with.
    Document(Box<dyn FnOnce(Option<String>) + Send>),
    /// What the shell around the page says.
    Said(String),
    #[cfg(any(windows, target_os = "macos"))]
    Loaded,
    /// The keyboard went into it.
    #[cfg(windows)]
    Focused,
}

/// What a page says, as from the bot rather than the user.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum FromPage {
    /// It shows its newest layout.
    Ready,
    /// One of its buttons was pressed, which runs this routine.
    Run {
        routine: String,
    },
    /// One of its links was, to this address.
    Open {
        url: String,
    },
    Picked {
        picked: Value,
    },
    Scrolled {
        top: f32,
    },
    /// A key that is the window's: "escape", or "comment" for its shortcut.
    Key {
        key: String,
    },
}

/// Something the page says, and whether the user just pressed in it.
pub struct Said {
    pub said: FromPage,
    pub pressed: bool,
}

/// What the shell says: with its key, or it isn't the shell.
#[derive(Deserialize)]
struct Shell {
    key: String,
    #[serde(default)]
    opened: bool,
    #[serde(default)]
    loaded: bool,
    #[serde(default)]
    pressed: bool,
    said: Option<Value>,
}

enum View {
    Opening,
    #[cfg(any(windows, target_os = "macos"))]
    Web(Rc<web::View>),
    Browser(browser::View),
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Whether for long enough to say so.
    Loading(bool),
    Shown,
    Failed,
}

pub struct Frame {
    thread: SharedString,
    page: SharedString,
    title: SharedString,
    key: String,
    /// The layout it shows.
    version: String,
    view: View,
    /// The shell takes what it is told.
    opened: bool,
    state: State,
    /// It has shown the page, which stays as another layout comes.
    #[cfg(any(windows, target_os = "macos"))]
    came: bool,
    #[cfg(any(windows, target_os = "macos"))]
    focus: FocusHandle,
    /// What the window has over it: a menu of its panel's, and a box at these
    /// bounds, with its corners this round.
    pub covered: bool,
    pub hole: Option<(Bounds<Pixels>, f32)>,
    #[cfg(windows)]
    pub(super) placing: web::Placing,
    hears: Task<()>,
    waits: Task<()>,
    data: Option<Task<()>>,
    needs_data: bool,
}

impl EventEmitter<Said> for Frame {}

impl Frame {
    pub fn new(
        thread: SharedString,
        page: SharedString,
        title: SharedString,
        version: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            thread,
            page,
            title,
            key: String::new(),
            version,
            view: View::Opening,
            opened: false,
            state: State::Loading(false),
            #[cfg(any(windows, target_os = "macos"))]
            came: false,
            #[cfg(any(windows, target_os = "macos"))]
            focus: cx.focus_handle(),
            covered: false,
            hole: None,
            #[cfg(windows)]
            placing: web::Placing::default(),
            hears: Task::ready(()),
            waits: Task::ready(()),
            data: None,
            needs_data: false,
        };
        this.open(window, cx);
        #[cfg(windows)]
        cx.on_release(|this, cx| {
            // It would take the keyboard with it.
            if let View::Web(view) = &this.view {
                web::act(view, cx, web::View::blur);
            }
        })
        .detach();
        this
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key = uuid::Uuid::new_v4().simple().to_string();
        self.view = View::Opening;
        self.opened = false;
        self.wait(cx);
        let (tell, mut heard) = mpsc::unbounded();
        let (title, key) = (self.title.to_string(), self.key.clone());
        #[cfg(any(windows, target_os = "macos"))]
        if !web::lacking() {
            let parent = web::Parent::of(window);
            let (dark, shared) = (cx.palette().dark, web::shared(cx));
            self.hears = cx.spawn_in(window, async move |this, cx| {
                let opened = match parent {
                    Some(parent) => {
                        let content = web::Content::Shown { title, key };
                        web::open(content, parent, dark, shared, tell).await
                    }
                    None => Err("There is no window for it.".into()),
                };
                #[cfg(target_os = "macos")]
                let opened = match opened {
                    Ok(view) => cx
                        .update(|window, cx| view.attach(window, cx))
                        .unwrap_or_else(|error| Err(error.to_string())),
                    failed => failed,
                };
                let there = this.update(cx, |this, cx| {
                    match opened {
                        Ok(view) => this.view = View::Web(Rc::new(view)),
                        Err(error) => this.fail(&error, cx),
                    }
                    cx.notify();
                });
                if there.is_err() {
                    return;
                }
                while let Some(heard) = heard.next().await {
                    let taken = this.update_in(cx, |this, window, cx| this.hear(heard, window, cx));
                    if taken.is_err() {
                        return;
                    }
                }
            });
            return;
        }
        match browser::View::open(&title, &key, tell) {
            Ok(view) => {
                cx.open_url(&view.address());
                self.view = View::Browser(view);
            }
            Err(error) => self.fail(&error.to_string(), cx),
        }
        self.hears = cx.spawn_in(window, async move |this, cx| {
            while let Some(heard) = heard.next().await {
                let taken = this.update_in(cx, |this, window, cx| this.hear(heard, window, cx));
                if taken.is_err() {
                    return;
                }
            }
        });
    }

    fn fail(&mut self, error: &str, cx: &mut Context<Self>) {
        client_log::error(
            "pages",
            "A page couldn't be opened.",
            json!({ "error": error }),
        );
        self.view = View::Failed;
        self.waits = Task::ready(());
        self.state = State::Failed;
        cx.notify();
    }

    /// Says that it loads once that takes a moment.
    fn wait(&mut self, cx: &mut Context<Self>) {
        self.data = None;
        self.state = State::Loading(false);
        self.waits = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            this.update(cx, |this, cx| {
                this.state = State::Loading(true);
                // A blocked script can prevent even the iframe's load event.
                if !this.elsewhere() {
                    this.timeout(Duration::from_secs(20), cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn timeout(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.waits = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                this.state = State::Failed;
                cx.notify();
            })
            .ok();
        });
    }

    fn run(&mut self, message: Value, cx: &mut Context<Self>) {
        #[cfg(windows)]
        self.placing.changes(cx);
        match &self.view {
            #[cfg(any(windows, target_os = "macos"))]
            View::Web(view) => web::act(view, cx, move |view| view.run(&message)),
            View::Browser(view) => view.run(&message),
            View::Opening | View::Failed => {}
        }
        #[cfg(not(windows))]
        let _ = cx;
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.wait(cx);
        self.run(json!({ "load": self.version }), cx);
    }

    /// Shows another layout of the page.
    pub fn show(&mut self, version: String, cx: &mut Context<Self>) {
        self.version = version;
        if self.opened {
            self.load(cx);
        }
    }

    /// A change can arrive after the document snapshot but before Ready.
    /// Fetch the latest data once the page can receive it.
    pub fn refresh_data(&mut self, cx: &mut Context<Self>) {
        // Let the current read finish even when changes arrive faster than
        // we can fetch them. One more read will cover all pending changes.
        self.needs_data = self.state != State::Shown || self.data.is_some();
        if self.needs_data {
            return;
        }
        let command = feature_command("pages", "data", Some(&self.thread), json!(&*self.page));
        let data = store::call::<Value>(command, cx);
        self.data = Some(cx.spawn(async move |this, cx| {
            let data = data.await;
            this.update(cx, |this, cx| {
                this.data = None;
                match data {
                    Ok(data) => this.tell(&json!({ "type": "data", "data": data }), cx),
                    Err(error) => toast::error(&error, cx),
                }
                if this.needs_data {
                    this.refresh_data(cx);
                }
            })
            .ok();
        }));
    }

    /// Hands the page something, once it is ready.
    pub fn tell(&mut self, message: &Value, cx: &mut Context<Self>) {
        if self.state == State::Shown {
            self.run(json!({ "message": message }), cx);
        }
    }

    /// Whether it is in the user's browser, where nothing can be over it.
    pub fn elsewhere(&self) -> bool {
        matches!(self.view, View::Browser(_))
    }

    /// Where the browser prints it.
    pub fn prints(&self) -> Option<String> {
        match &self.view {
            View::Browser(view) => Some(view.prints()),
            _ => None,
        }
    }

    fn hear(&mut self, heard: Heard, window: &mut Window, cx: &mut Context<Self>) {
        let said = match heard {
            Heard::Document(reply) => {
                document(&self.thread, &self.page, reply, cx);
                return;
            }
            Heard::Said(said) => said,
            #[cfg(any(windows, target_os = "macos"))]
            Heard::Loaded => return,
            #[cfg(windows)]
            Heard::Focused => {
                self.placing.focused();
                window.focus(&self.focus, cx);
                return;
            }
        };
        #[cfg(not(windows))]
        let _ = window;
        let Ok(said) = serde_json::from_str::<Shell>(&said) else {
            return;
        };
        if said.key != self.key {
            return;
        }
        if said.opened {
            self.opened = true;
            self.load(cx);
        } else if said.loaded {
            if self.state == State::Shown {
                return;
            }
            // One that came has said so by now, or is about to.
            self.timeout(Duration::from_secs(1), cx);
        } else if let Some(Ok(from)) = said.said.map(serde_json::from_value::<FromPage>) {
            if matches!(from, FromPage::Ready) {
                self.state = State::Shown;
                #[cfg(any(windows, target_os = "macos"))]
                {
                    self.came = true;
                }
                self.waits = Task::ready(());
                if self.needs_data {
                    self.refresh_data(cx);
                }
                cx.notify();
            }
            cx.emit(Said {
                said: from,
                pressed: said.pressed,
            });
        }
    }

    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opened {
            self.load(cx);
        } else {
            self.open(window, cx);
        }
    }

    /// The webview, or on Windows the picture in its place.
    #[cfg(any(windows, target_os = "macos"))]
    fn embedded(&self, view: &web::View, cx: &Context<Self>) -> AnyElement {
        let seen = match self.state {
            State::Shown => true,
            State::Loading(long) => self.came && !long,
            State::Failed => false,
        };
        let place = div().size_full().track_focus(&self.focus);
        #[cfg(target_os = "macos")]
        return {
            let _ = cx;
            place
                .children(seen.then(|| view.element()).flatten())
                .into_any_element()
        };
        #[cfg(windows)]
        {
            use gpui::{ObjectFit, StyledImage as _, img};
            let _ = view;
            let picture = self.placing.picture().filter(|_| seen);
            place
                .children(
                    picture.map(|picture| img(picture).size_full().object_fit(ObjectFit::Fill)),
                )
                .child(self.follow(seen, cx))
                .into_any_element()
        }
    }

    /// Has the webview follow the page's place in the window, as that is drawn
    /// and as the pointer moves.
    #[cfg(windows)]
    fn follow(&self, seen: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        use gpui::{DispatchPhase, HitboxBehavior, MouseMoveEvent, canvas};
        let frame = cx.weak_entity();
        #[cfg(feature = "capture")]
        let clicked = frame.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                let arrange = move |window: &mut Window, cx: &mut App| {
                    let frame = frame.clone();
                    window.defer(cx, move |window, cx| {
                        frame
                            .update(cx, |frame, cx| {
                                frame.arrange(seen.then_some(bounds), window, cx);
                            })
                            .ok();
                    });
                };
                arrange(window, cx);
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        arrange(window, cx);
                    }
                });
                #[cfg(feature = "capture")]
                window.on_mouse_event(move |down: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                        let at = down.position - bounds.origin;
                        clicked.update(cx, |frame, cx| frame.click(at, cx)).ok();
                    }
                });
                #[cfg(not(feature = "capture"))]
                let _ = hitbox;
            },
        )
        .absolute()
        .inset_0()
    }

    #[cfg(all(windows, feature = "capture"))]
    fn click(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if let View::Web(view) = &self.view {
            let view = view.clone();
            // Only one that is seen hears it.
            self.placing.changes(cx);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                view.click(at).await;
                this.update(cx, |this, cx| this.placing.changes(cx)).ok();
            })
            .detach();
        }
    }

    #[cfg(windows)]
    fn arrange(
        &mut self,
        seen: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let View::Web(view) = &self.view else {
            return;
        };
        let over = web::Over {
            hole: self.hole,
            covered: self.covered,
        };
        self.placing
            .arrange(&view.clone(), seen, over, &self.focus, window, cx);
    }
}

/// Answers for the page as its thread's server has it.
pub fn document(
    thread: &SharedString,
    page: &SharedString,
    reply: Box<dyn FnOnce(Option<String>) + Send>,
    cx: &App,
) {
    let command = feature_command("pages", "frame", Some(thread), json!(&**page));
    let asked = store::call::<String>(command, cx);
    cx.foreground_executor()
        .spawn(async move { reply(asked.await.ok()) })
        .detach();
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match &self.view {
            #[cfg(any(windows, target_os = "macos"))]
            View::Web(view) => self.embedded(view, cx),
            View::Browser(view) => {
                let address = view.address();
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        quiet_button("browser", "Show in your browser")
                            .on_click(move |_, _, cx| cx.open_url(&address)),
                    )
                    .into_any_element()
            }
            View::Opening | View::Failed => div().into_any_element(),
        };
        let over = v_flex()
            .absolute()
            .inset_0()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .bg(cx.palette().background_0);
        let over = match self.state {
            State::Loading(true) if !self.elsewhere() => Some(over.child(spinner(cx))),
            State::Failed => Some(
                over.child(muted("This page can’t be shown now.", cx))
                    .child(
                        quiet_button("again", "Try again")
                            .on_click(cx.listener(|this, _, window, cx| this.again(window, cx))),
                    ),
            ),
            _ => None,
        };
        div().relative().size_full().child(page).children(over)
    }
}
