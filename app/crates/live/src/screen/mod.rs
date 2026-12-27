//! Another computer's screen, live, as its bots see and use it.

mod controls;
mod keys;
mod pointer;
pub(crate) mod session;

use std::{sync::Arc, time::Duration};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use futures::{StreamExt as _, channel::mpsc, future::join_all};
use gpui::{
    App, Bounds, Context, DevicePixels, DispatchPhase, Entity, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, InteractiveElement as _, IntoElement, KeyUpEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, Render, RenderImage, ScrollEvent, SharedString, Size, Styled as _, Subscription,
    Task, WeakEntity, Window, canvas, div, point, prelude::FluentBuilder as _, px, size, white,
};
use gpui_component::{ActiveTheme as _, Sizable as _, button::Button};
use image::{Frame, ImageFormat};
use serde_json::json;

use crate::{Begun, Runtime, ask};
use controls::Controls;
use pointer::Hidden;
use session::{Button as Pressed, Cursor, Said, Session, Told};

/// How a screen is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    /// As wide as there is room, as part of something else: only to watch. It
    /// tries again by itself. A screen shown large covers it: the app shows no
    /// two at once, which would stream the same screen at two qualities.
    Small,
    /// As large as there is room, to watch and to take over.
    Large,
}

enum State {
    Connecting,
    Live,
    Problem(SharedString),
}

/// The pointer where the user has the screen.
enum Pointer {
    /// The window's own, until that computer says how its looks.
    Own,
    /// The video draws it.
    InVideo,
    /// That computer's, drawn here.
    There {
        shape: Arc<RenderImage>,
        size: Size<Pixels>,
        tip: Point<Pixels>,
    },
}

/// Another computer's screen, watched, or with the user's mouse and keyboard
/// on it once they take it. It streams for as long as the entity is there,
/// only as sharp as it is shown: the app drops one that can't be seen.
pub struct Screen {
    runtime: Arc<dyn Runtime>,
    host: SharedString,
    showing: Showing,
    focus: FocusHandle,
    state: State,
    session: Option<Session>,
    /// The sessions the user had the screen in before they tried again, which
    /// keep it theirs until the next has it.
    kept: Vec<Begun>,
    frame: Option<Arc<RenderImage>>,
    /// The user wants the screen.
    wanted: bool,
    /// They have it.
    taken: bool,
    controls: Controls,
    pointer: Pointer,
    /// While the user's own pointer is over the screen and isn't to be seen.
    hidden: Option<Hidden>,
    /// Where the frame is, and how large there is room for it.
    painted: Bounds<Pixels>,
    room: Size<DevicePixels>,
    /// Where the pointer moved to, that wasn't sent.
    moved: Option<Point<Pixels>>,
    moving: Option<Task<()>>,
    settling: Option<Task<()>>,
    again: Option<Task<()>>,
    taking: Option<Task<()>>,
    running: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Screen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Screen {
    /// The screen of the server `host` names.
    pub fn new(
        runtime: Arc<dyn Runtime>,
        host: impl Into<SharedString>,
        showing: Showing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let keys = {
            let (this, focus) = (cx.weak_entity(), focus.clone());
            // Before the app's own shortcuts, which are that computer's while
            // the user has its screen.
            cx.intercept_keystrokes(move |event, window, cx| {
                let modifier = matches!(
                    &*event.keystroke.key,
                    "shift" | "control" | "alt" | "platform" | "function"
                );
                if modifier || !focus.is_focused(window) {
                    return;
                }
                let taken = this.update(cx, |this, cx| {
                    this.control(|controls, session| {
                        controls.key_down(&event.keystroke, window.modifiers(), session, cx);
                    })
                });
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                }
            })
        };
        let subscriptions = vec![
            keys,
            cx.on_focus(&focus, window, |this, window, _| {
                this.controls.capslock = window.capslock().on;
            }),
            cx.on_blur(&focus, window, |this, _, _| this.release()),
            // What is copied here next is copied in another window.
            cx.observe_window_activation(window, |this, _, cx| {
                this.controls.copied_there = false;
                cx.notify();
            }),
            cx.on_release(|this, cx| {
                this.set_pointer(Pointer::Own, cx);
                if let Some(frame) = this.frame.take() {
                    cx.drop_image(frame, None);
                }
            }),
            // Closed at its computer before the app is gone.
            cx.on_app_quit(|this, _| {
                let begun = this.session.take().and_then(|session| session.begun);
                let ended: Vec<_> = this.kept.iter().chain(&begun).map(Begun::end).collect();
                async {
                    join_all(ended).await;
                }
            }),
        ];
        let mut this = Self {
            runtime,
            host: host.into(),
            showing,
            focus,
            state: State::Connecting,
            session: None,
            kept: Vec::new(),
            frame: None,
            wanted: false,
            taken: false,
            controls: Controls::default(),
            pointer: Pointer::Own,
            hidden: None,
            painted: Bounds::default(),
            room: Size::default(),
            moved: None,
            moving: None,
            settling: None,
            again: None,
            taking: None,
            running: None,
            _subscriptions: subscriptions,
        };
        this.connect(cx);
        this
    }

    pub fn live(&self) -> bool {
        matches!(self.state, State::Live)
    }

    /// Why it can't be seen, in words for the user.
    pub fn problem(&self) -> Option<&SharedString> {
        match &self.state {
            State::Problem(problem) => Some(problem),
            State::Connecting | State::Live => None,
        }
    }

    /// Whether the user has the screen. Its bots wait meanwhile.
    pub fn taken(&self) -> bool {
        self.taken
    }

    /// Takes the screen, as soon as it is live, until this is dropped.
    pub fn take(&mut self, remote_mac: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.controls.mac = remote_mac;
        self.wanted = true;
        self.focus.focus(window, cx);
        self.have(cx);
    }

    /// Tries again after a problem.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.connect(cx);
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.state = State::Connecting;
        cx.notify();

        let (tell, mut told) = mpsc::unbounded();
        let fps = if self.showing == Showing::Small {
            30
        } else {
            0
        };
        let (session, sdp) = match Session::offer(fps, tell) {
            Ok(offered) => offered,
            Err(error) => return self.fail(error.to_string(), cx),
        };
        self.session = Some(session);
        let begun = Begun::begin(
            self.runtime.clone(),
            cx.background_executor().clone(),
            ("screen.view", json!({ "hostId": self.host, "sdp": sdp })),
            "session",
            ("screen.close", json!({ "hostId": self.host })),
        );
        self.running = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answered = async {
                let (begun, answer) = begun.await?;
                let sdp = answer["sdp"].as_str().unwrap_or_default().to_owned();
                let answered = this.update(cx, |this, _| {
                    let session = this.session.as_mut()?;
                    session.begun = Some(begun);
                    Some(session.answer(sdp))
                })?;
                match answered {
                    Some(answered) => answered.await,
                    None => Ok(()),
                }
            }
            .await;
            if let Err(error) = answered {
                let _ = this.update(cx, |this, cx| this.fail(error.to_string(), cx));
                return;
            }
            while let Some(told) = told.next().await {
                if this.update(cx, |this, cx| this.told(told, cx)).is_err() {
                    return;
                }
            }
        }));
    }

    /// Closes the session. Once the user had the screen in it, its computer
    /// still keeps the screen for them.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.taken = false;
        self.set_pointer(Pointer::Own, cx);
        self.controls = Controls::default();
        (self.running, self.taking, self.again) = (None, None, None);
        if let Some(session) = self.session.take()
            && session.had
        {
            self.kept.extend(session.begun);
        }
        if let Some(frame) = self.frame.take() {
            cx.drop_image(frame, None);
        }
    }

    fn fail(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.close(cx);
        self.state = State::Problem(problem.into());
        if self.showing == Showing::Small {
            self.again = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| this.connect(cx));
            }));
        }
        cx.notify();
    }

    fn told(&mut self, told: Told, cx: &mut Context<Self>) {
        let live = self.live();
        let Some(session) = &mut self.session else {
            return;
        };
        match told {
            Told::Open => session.opened(),
            Told::Failed if session.status.is_some() => self.fail("The screen closed.", cx),
            Told::Failed => self.fail("Can't reach the screen.", cx),
            Told::Frame => {
                let Some(frame) = session.frame() else { return };
                if let Some(old) = self.frame.replace(frame) {
                    cx.drop_image(old, None);
                }
                if matches!(self.state, State::Connecting) {
                    self.state = State::Live;
                    self.have(cx);
                }
                cx.notify();
            }
            Told::Said(Said::Status(status)) => {
                session.status = Some(status);
                session.fit(self.room);
            }
            Told::Said(Said::Reply { id, ok, error }) => {
                let error = (!ok).then(|| error.unwrap_or("The screen refused.".into()));
                let Some(problem) = session.replied(id, error) else {
                    return;
                };
                if !live {
                    return self.fail(problem, cx);
                }
                // The video goes on as it was. A still screen gives the new
                // one no picture to start with, until it changes.
                self.again = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let _ = this.update(cx, |this, _| {
                        if let Some(session) = &mut this.session {
                            session.set_quality();
                        }
                    });
                }));
            }
            Told::Said(Said::Cursor { cursor }) if self.taken => self.point_with(cursor, cx),
            Told::Said(Said::Clipboard) => self.controls.copied_there = self.taken,
            Told::Said(Said::Cursor { .. } | Said::Other) => {}
        }
    }

    /// Has that computer give the user the screen, once they want it and it is
    /// live.
    fn have(&mut self, cx: &mut Context<Self>) {
        if !self.wanted || self.taken || self.taking.is_some() || !self.live() {
            return;
        }
        let Some(begun) = self
            .session
            .as_ref()
            .and_then(|session| session.begun.as_ref())
        else {
            return;
        };
        let args = json!({
            "feature": "takeover",
            "name": "take",
            "hostId": self.host,
            "input": { "session": begun.args["session"] },
        });
        let asked = ask::<serde_json::Value>(&self.runtime, "feature", args);
        self.taking = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.taking = None;
                if let Err(error) = answer {
                    return this.fail(error.to_string(), cx);
                }
                let Some(session) = &mut this.session else {
                    return;
                };
                session.had = true;
                session.own_cursor();
                this.kept.clear();
                this.taken = true;
                cx.notify();
            });
        }));
    }

    /// Has the pointer look as it does there.
    fn point_with(&mut self, cursor: Option<Cursor>, cx: &mut Context<Self>) {
        cx.notify();
        let Some(cursor) = cursor else {
            return self.set_pointer(Pointer::InVideo, cx);
        };
        let Some(png) = cursor.png else {
            // Only where it is.
            if matches!(self.pointer, Pointer::InVideo) {
                self.set_pointer(Pointer::Own, cx);
            }
            return;
        };
        let Ok(png) = BASE64_STANDARD.decode(png) else {
            return;
        };
        let Ok(shape) = image::load_from_memory_with_format(&png, ImageFormat::Png) else {
            return;
        };
        let mut shape = shape.into_rgba8();
        for pixel in shape.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let sized = |length: f32| px(length.round().clamp(1., 128.));
        let pointer = Pointer::There {
            shape: Arc::new(RenderImage::new([Frame::new(shape)])),
            size: size(sized(cursor.width), sized(cursor.height)),
            tip: point(px(cursor.hotspot_x), px(cursor.hotspot_y)),
        };
        self.set_pointer(pointer, cx);
    }

    fn set_pointer(&mut self, pointer: Pointer, cx: &mut App) {
        if let Pointer::There { shape, .. } = std::mem::replace(&mut self.pointer, pointer) {
            cx.drop_image(shape, None);
        }
    }

    /// Does something on the screen, if the user has it.
    fn control(&mut self, act: impl FnOnce(&mut Controls, &mut Session)) -> bool {
        match &mut self.session {
            Some(session) if self.taken => {
                act(&mut self.controls, session);
                true
            }
            _ => false,
        }
    }

    fn release(&mut self) {
        self.moved = None;
        self.moving = None;
        self.control(Controls::release);
    }

    /// Moves the pointer there, at most every few milliseconds, and later
    /// while the screen is behind, rather than queue up behind it.
    fn move_to(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        self.moved = Some(to);
        if self.moving.is_some() {
            return;
        }
        self.moving = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                let more = this.update(cx, |this, _| {
                    let Some(to) = this.moved else {
                        this.moving = None;
                        return false;
                    };
                    let painted = this.painted;
                    this.control(|controls, session| {
                        if !session.behind() {
                            controls.point(to, painted, session);
                        }
                    });
                    if this
                        .session
                        .as_ref()
                        .is_none_or(|session| !session.behind())
                    {
                        this.moved = None;
                    }
                    true
                });
                if !more.unwrap_or(false) {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
            }
        }));
    }

    fn press(&mut self, button: MouseButton, down: bool, at: Point<Pixels>) {
        let button = match button {
            MouseButton::Left => Pressed::Left,
            MouseButton::Middle => Pressed::Middle,
            MouseButton::Right => Pressed::Right,
            MouseButton::Navigate(_) => return,
        };
        self.moved = None;
        let painted = self.painted;
        self.control(|controls, session| {
            controls.point(at, painted, session);
            controls.button(button, down, session);
        });
    }

    /// Where the frame goes in `room`, as large as fits, in the middle.
    fn place(&mut self, room: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        if let Some(frame) = &self.frame {
            let frame = frame.size(0).map(|length| length.0 as f32);
            let zoom = (f32::from(room.size.width) / frame.width)
                .min(f32::from(room.size.height) / frame.height);
            let shown = frame.map(|length| px(length * zoom));
            // On whole pixels, or it blurs.
            let whole = |from: Pixels| px((f32::from(from) * scale).round() / scale);
            let from = room.center() - point(shown.width / 2., shown.height / 2.);
            self.painted = Bounds::new(from.map(whole), shown);
        }
        let room = room
            .size
            .map(|length| DevicePixels((f32::from(length) * scale) as i32));
        if self.room == room {
            return;
        }
        self.room = room;
        self.settling = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, _| {
                if let Some(session) = &mut this.session {
                    session.fit(this.room);
                }
            });
        }));
    }

    fn paint(this: &Entity<Self>, hitbox: &Hitbox, window: &mut Window, cx: &mut App) {
        let screen = this.read(cx);
        if screen.live()
            && let Some(frame) = &screen.frame
        {
            let corners = if screen.showing == Showing::Small {
                px(8.)
            } else {
                px(0.)
            };
            let (at, frame) = (screen.painted, frame.clone());
            let _ = window.paint_image(at, at, corners.into(), frame, 0, false);
        }
        let mouse = window.mouse_position();
        let over = window.is_window_hovered() && hitbox.should_handle_scroll(window);
        let hidden = this.update(cx, |screen, _| {
            if screen.taken && over && !matches!(screen.pointer, Pointer::Own) {
                screen.hidden = screen.hidden.take().or_else(Hidden::begin);
            } else {
                screen.hidden = None;
            }
            screen.hidden.is_some()
        });
        if hidden && let Pointer::There { shape, size, tip } = &this.read(cx).pointer {
            let (at, shape) = (Bounds::new(mouse - *tip, *size), shape.clone());
            let _ = window.paint_image(at, at, px(0.).into(), shape, 0, false);
        }
        if !this.read(cx).taken {
            return;
        }

        // A button pressed on the screen goes on beyond it.
        let (screen, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let over = over.is_hovered(window);
                screen.update(cx, |screen, cx| {
                    if over || screen.controls.holds() {
                        screen.move_to(event.position, cx);
                    }
                    // It was let go of where nobody said so.
                    if event.pressed_button.is_none() {
                        screen.control(Controls::let_go);
                    }
                    let shaped = !matches!(screen.pointer, Pointer::Own);
                    if (over && shaped) || screen.hidden.is_some() {
                        cx.notify();
                    }
                });
            }
        });
        let screen = this.clone();
        window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
            screen.update(cx, |_, cx| cx.notify());
        });
        let (screen, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                screen.update(cx, |screen, cx| {
                    screen.focus.focus(window, cx);
                    screen.press(event.button, true, event.position);
                });
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let screen = this.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && screen.read(cx).controls.holds() {
                screen.update(cx, |screen, _| {
                    screen.press(event.button, false, event.position)
                });
            }
        });
        let (screen, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                screen.update(cx, |screen, _| {
                    screen.control(|controls, session| controls.scroll(event.delta, session));
                });
                cx.stop_propagation();
            }
        });
    }
}

impl Render for Screen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let small = self.showing == Showing::Small;
        let (placed, painted) = (cx.entity(), cx.entity());
        let frame = canvas(
            move |room, window, cx| {
                let picture = placed.update(cx, |this, cx| {
                    this.place(room, window, cx);
                    if this.live() && this.frame.is_some() {
                        this.painted
                    } else {
                        Bounds::default()
                    }
                });
                window.insert_hitbox(picture, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, cx| Self::paint(&painted, &hitbox, window, cx),
        );
        let notice = match &self.state {
            State::Live => None,
            State::Connecting => Some("Connecting…".into()),
            State::Problem(problem) => Some(problem.clone()),
        };
        let shape = self
            .frame
            .as_ref()
            .filter(|_| notice.is_none())
            .map(|frame| frame.size(0));

        div()
            .track_focus(&self.focus)
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                this.control(|controls, session| controls.key_up(&event.keystroke, session));
            }))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, _| {
                this.control(|controls, session| {
                    controls.modifiers(event.modifiers, session);
                    controls.capslock(event.capslock.on, session);
                });
            }))
            .relative()
            .w_full()
            .map(|screen| {
                if !small {
                    return screen.h_full();
                }
                let ratio = shape.map_or(1.6, |frame| frame.width.0 as f32 / frame.height.0 as f32);
                screen.aspect_ratio(ratio)
            })
            .child(frame.absolute().size_full())
            .children(notice.map(|notice| {
                let retry = !small && matches!(self.state, State::Problem(_));
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .text_center()
                    // One shown large is over a dark backdrop.
                    .text_color(if small {
                        cx.theme().muted_foreground
                    } else {
                        white()
                    })
                    .when(small, |notice| {
                        notice
                            .rounded(px(8.))
                            .bg(cx.theme().foreground.opacity(0.05))
                    })
                    .child(notice)
                    .when(retry, |notice| {
                        notice.child(
                            Button::new("again")
                                .label("Try again")
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                        )
                    })
            }))
    }
}
