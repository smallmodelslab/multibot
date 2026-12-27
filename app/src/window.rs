//! The window: the threads down the left, the chosen one's conversation, and
//! its details beside it, each a column running the window's height, told
//! apart by their backgrounds.

use std::time::Duration;

use gpui::{
    AnyView, App, AppContext as _, Context, CursorStyle, Decorations, Entity, ExternalPaths,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, ParentElement as _, Pixels, PlatformInput, Render, SharedString, Styled as _,
    Subscription, Task, Window, deferred, div, prelude::FluentBuilder as _, px, transparent_black,
};
use gpui_component::{TitleBar, WindowExt as _};

use crate::{
    attention::mark_read,
    conversation::Conversation,
    details::{self, Details},
    kept::{keep, kept},
    library::Library,
    nav::{self, Beside, Nav, Pane, Tab, nav, open_pane, open_thread, revisit, toggle_details},
    pages,
    plugins::Plugins,
    search,
    settings::Settings,
    shortcuts::{
        Back, CloseWindow, CommentOnPage, CycleThreads, CycleThreadsBack, Find, FocusComposer,
        Forward, FullScreen, Minimize, NewThread, NextThread, OpenLibrary, OpenNth, OpenPlugins,
        OpenSettings, PreviousThread, Search, SendMessage, ShowShortcuts, ThreadSettings,
        ToggleDetails, ToggleSidebar, show,
    },
    sidebar::{Sidebar, order},
    starting, store,
    talk::{self, Talk},
    theme::{self, ActivePalette as _},
    ui::{IconName, icon_button, moving},
};

/// The strip across the top of the window, which each of its columns has a part
/// of and which moves the window.
pub const STRIP: Pixels = px(48.);

/// Where the button that closes the sidebar is, from the window's left: past
/// the Mac's own buttons, which a full screen has none of.
pub fn toggle_at(window: &Window) -> f32 {
    if cfg!(target_os = "macos") && !window.is_fullscreen() {
        80.
    } else {
        11.
    }
}

/// How much of the strip's right end the window's own buttons take.
fn own_buttons(window: &Window) -> f32 {
    let theirs = matches!(window.window_decorations(), Decorations::Server);
    if cfg!(target_os = "macos") || cfg!(target_os = "linux") && theirs {
        0.
    } else {
        102.
    }
}

const NARROWEST: f32 = 220.;
const WIDEST: f32 = 420.;
/// Dragged narrower than this, the sidebar goes.
const GOES: f32 = 150.;

pub struct MainView {
    focus: FocusHandle,
    sidebar: Entity<Sidebar>,
    conversation: Option<(SharedString, Entity<Conversation>)>,
    details: Option<(SharedString, Entity<Details>)>,
    /// A page of a thread's in the details' place, which stays as it closes.
    beside: Option<(SharedString, Beside, Entity<pages::Panel>)>,
    pane: Option<(Pane, AnyView)>,
    /// While a board fills the window, whether we put it in full screen.
    board_fullscreen: Option<bool>,
    screen_change: Option<Task<()>>,
    resizing: bool,
    /// The thread last seen, and its newest message then.
    seen: Option<(SharedString, Option<String>)>,
    _subscriptions: Vec<Subscription>,
}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&crate::updates::updates(cx), |_, _, cx| {
                if matches!(
                    store::status(cx),
                    store::Status::Failed {
                        update_app: true,
                        ..
                    }
                ) {
                    cx.notify();
                }
            }),
            cx.observe_in(&store::store(cx), window, |this, _, window, cx| {
                this.see(window, cx);
                cx.notify();
            }),
            cx.observe_in(&nav(cx), window, |this, _, window, cx| {
                this.see(window, cx);
                cx.notify();
            }),
            cx.observe_window_activation(window, Self::see),
            // What had the focus went, as a thread's box does behind a page,
            // and the shortcuts are to work all the same.
            cx.on_focus_lost(window, |this, window, cx| {
                if !window.has_active_dialog(cx) {
                    window.focus(&this.focus, cx);
                }
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                theme::set(window.appearance(), cx);
            }),
            cx.observe_window_bounds(window, |_, window, cx| {
                if window.is_fullscreen() {
                    return;
                }
                let bounds = window.window_bounds().get_bounds();
                let (at, size) = (bounds.origin, bounds.size);
                keep(cx, |kept| {
                    kept.window = Some([at.x, at.y, size.width, size.height].map(f32::from));
                });
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            sidebar: cx.new(|cx| Sidebar::new(window, cx)),
            conversation: None,
            details: None,
            beside: None,
            pane: None,
            board_fullscreen: None,
            screen_change: None,
            resizing: false,
            seen: None,
            _subscriptions: subscriptions,
        }
    }

    /// A conversation on screen, while the window has the user's attention,
    /// means its newest message is seen: as each comes, and on coming to it, so
    /// marking it unread meanwhile holds.
    fn see(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if nav(cx).read(cx).pane.is_some() {
            self.seen = None;
            return;
        }
        if !window.is_window_active() {
            return;
        }
        let Some(talk) = talk::current(cx) else {
            return;
        };
        let newest = talk.thread.last.as_ref().map(|last| last.id.clone());
        let place = Some((talk.id.clone(), newest));
        if self.seen == place {
            return;
        }
        self.seen = place;
        if mark_read(&talk.thread, cx) {
            self.sidebar.update(cx, |_, cx| cx.notify());
        }
    }

    /// The conversation of a thread, kept while it is the one open.
    fn conversation(
        &mut self,
        talk: &Talk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Conversation> {
        match &self.conversation {
            Some((id, view)) if *id == talk.id => view.clone(),
            _ => {
                let view = cx.new(|cx| Conversation::new(talk.clone(), window, cx));
                self.conversation = Some((talk.id.clone(), view.clone()));
                view
            }
        }
    }

    /// Follow the visible thread, including one restored at launch. Leave a
    /// window that was already full screen alone when returning to chat.
    fn board_mode(&mut self, board: bool, window: &mut Window, cx: &mut Context<Self>) {
        if board == self.board_fullscreen.is_some() {
            return;
        }
        let ours = if board {
            self.resizing = false;
            let enter = self.screen_change.is_some() || !window.is_fullscreen();
            self.board_fullscreen = Some(enter);
            enter
        } else {
            self.board_fullscreen.take() == Some(true)
        };
        if !ours {
            return;
        }
        if window.is_fullscreen() != board {
            window.toggle_fullscreen();
        }
        // Native toggles are asynchronous. macOS can ignore a second one
        // during the animation. Only the most recent request may retry.
        self.screen_change = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            this.update_in(cx, |this, window, _| {
                if window.is_fullscreen() != board {
                    window.toggle_fullscreen();
                }
                this.screen_change = None;
            })
            .ok();
        }));
    }

    fn leave_board(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((_, view)) = &self.conversation
            && view.read(cx).on_board
        {
            view.update(cx, |view, cx| view.show_board(false, window, cx));
            return true;
        }
        false
    }

    fn show_details(&self, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_board(window, cx) {
            nav::open_details(tab, cx);
        } else {
            toggle_details(tab, cx);
        }
    }

    fn page(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        match &self.pane {
            Some((open, view)) if *open == pane => view.clone(),
            _ => {
                let view: AnyView = match pane {
                    Pane::Settings => cx.new(|cx| Settings::new(window, cx)).into(),
                    Pane::Plugins => cx.new(|cx| Plugins::new(window, cx)).into(),
                    Pane::Library => cx.new(|cx| Library::new(window, cx)).into(),
                };
                self.pane = Some((pane, view.clone()));
                view
            }
        }
    }

    /// The thread after the one shown, or before it, in the order the sidebar
    /// has them: past its end to the other when they go `round`.
    fn beside(step: isize, round: bool, cx: &mut App) {
        let order = order(cx);
        let count = order.len().cast_signed();
        if count == 0 {
            return;
        }
        let now = talk::current(cx).and_then(|talk| order.iter().position(|id| *id == talk.id));
        let next = match now {
            None if step > 0 => 0,
            None => count - 1,
            Some(now) if round => (now.cast_signed() + step).rem_euclid(count),
            Some(now) => now.cast_signed() + step,
        };
        if let Some(id) = usize::try_from(next).ok().and_then(|next| order.get(next)) {
            open_thread(id.clone(), cx);
        }
    }

    fn resizer(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("sidebar-resizer")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(width - 3.))
            .w(px(6.))
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.resizing = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.resizing {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.resizing = false;
            cx.notify();
            return;
        }
        let at = f32::from(event.position.x);
        keep(cx, |kept| {
            kept.sidebar_hidden = at < GOES;
            if !kept.sidebar_hidden {
                kept.sidebar_width = at.clamp(NARROWEST, WIDEST);
            }
        });
        cx.notify();
    }
}

impl Focusable for MainView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = store::status(cx);
        let root = div()
            .size_full()
            .relative()
            .bg(cx.palette().background_0)
            .text_color(cx.palette().text)
            // Nothing takes a drop while the keyboard was used last, and a file
            // dragged in from another app isn't counted as the mouse.
            .on_drag_move::<ExternalPaths>(|drag, window, cx| {
                if window.last_input_was_keyboard() {
                    let moved = PlatformInput::MouseMove(drag.event.clone());
                    window.defer(cx, |window, cx| {
                        window.dispatch_event(moved, cx);
                    });
                }
            });
        // Until the runtime first answers; after, what the window showed stays
        // as the connection comes and goes.
        if store::state(cx).is_none() {
            return root
                .child(starting::screen(&status, cx))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .child(TitleBar::new()),
                )
                .into_any_element();
        }
        let pane = nav(cx).read(cx).pane;
        let talk = talk::current(cx);
        let page = match (pane, &talk) {
            (Some(pane), _) => {
                self.conversation = None;
                Some(self.page(pane, window, cx))
            }
            (None, Some(talk)) => {
                self.pane = None;
                Some(self.conversation(talk, window, cx).into())
            }
            (None, None) => {
                self.conversation = None;
                None
            }
        };
        let board = self
            .conversation
            .as_ref()
            .is_some_and(|(_, view)| view.read(cx).on_board);
        self.board_mode(board, window, cx);
        let composer = self
            .conversation
            .as_ref()
            .map(|(_, view)| view.read(cx).composer().clone());
        let root = root
            .key_context("Multibot")
            .track_focus(&self.focus)
            .on_action(|_: &NewThread, _, cx| nav::new_thread(cx))
            .on_action(|_: &Search, window, cx| search::toggle(window, cx))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                if let Some((_, view)) = &this.conversation
                    && !window.has_active_dialog(cx)
                {
                    view.update(cx, |view, cx| view.find(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                let board = this.leave_board(window, cx);
                keep(cx, |kept| {
                    kept.sidebar_hidden = !board && !kept.sidebar_hidden
                });
                cx.notify();
            }))
            .on_action({
                let composer = composer.clone();
                move |_: &FocusComposer, window, cx| {
                    if let Some(composer) = &composer {
                        composer.update(cx, |composer, cx| {
                            composer
                                .field
                                .update(cx, |field, cx| field.focus(window, cx));
                        });
                    }
                }
            })
            .on_action(move |_: &SendMessage, window, cx| {
                if let Some(composer) = &composer {
                    composer.update(cx, |composer, cx| composer.send(window, cx));
                }
            })
            .on_action(|_: &PreviousThread, _, cx| Self::beside(-1, false, cx))
            .on_action(|_: &NextThread, _, cx| Self::beside(1, false, cx))
            .on_action(|_: &CycleThreads, _, cx| Self::beside(1, true, cx))
            .on_action(|_: &CycleThreadsBack, _, cx| Self::beside(-1, true, cx))
            .on_action(cx.listener(|this, _: &Back, window, cx| {
                if !this.leave_board(window, cx) {
                    let known = order(cx);
                    revisit(true, |id| known.iter().any(|each| **each == *id), cx);
                }
            }))
            .on_action(|_: &Forward, _, cx| {
                let known = order(cx);
                revisit(false, |id| known.iter().any(|each| **each == *id), cx);
            })
            .on_action(|OpenNth(place): &OpenNth, _, cx| {
                if let Some(id) = order(cx).get(*place) {
                    open_thread(id.clone(), cx);
                }
            })
            .on_action(|_: &OpenLibrary, _, cx| open_pane(Pane::Library, cx))
            .on_action(|_: &OpenPlugins, _, cx| open_pane(Pane::Plugins, cx))
            .on_action(|_: &OpenSettings, _, cx| open_pane(Pane::Settings, cx))
            .on_action(cx.listener(|this, _: &ToggleDetails, window, cx| {
                this.show_details(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ThreadSettings, window, cx| {
                this.show_details(Some(Tab::Settings), window, cx);
            }))
            .on_action(cx.listener(|this, _: &CommentOnPage, _, cx| {
                if this.board_fullscreen.is_none()
                    && let Some((.., page)) = &this.beside
                {
                    page.update(cx, |page, cx| page.toggle_commenting(cx));
                }
            }))
            .on_action(|_: &ShowShortcuts, window, cx| {
                if !window.has_active_dialog(cx) {
                    show(window, cx);
                }
            })
            .on_action(cx.listener(|this, _: &FullScreen, window, _| {
                this.screen_change = None;
                window.toggle_fullscreen();
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window());
        // Above dialogs too, but never over a full-screen drawing surface.
        let buttons = (!board || !window.is_fullscreen()).then(|| {
            deferred(
                div()
                    .id("own-buttons")
                    .absolute()
                    .top_0()
                    .right_0()
                    .occlude()
                    .child(TitleBar::new().h(STRIP).pl_0().bg(transparent_black())),
            )
            .with_priority(usize::MAX)
        });
        let notice = starting::notice(&status, cx);
        let root = root.when(board, |root| {
            root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && !event.is_held
                    && !event.keystroke.modifiers.modified()
                    && !window.has_active_dialog(cx)
                {
                    let unpinned = this.conversation.as_ref().is_some_and(|(_, view)| {
                        view.read(cx)
                            .composer()
                            .clone()
                            .update(cx, |composer, cx| composer.unpin(cx))
                    });
                    if !unpinned {
                        this.leave_board(window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
        });
        // Slide both columns away without changing the user's chat layout.
        // The usual close path also releases a page's native view at rest.
        let Nav { details, .. } = *nav(cx).read(cx);
        let opened = nav(cx).read(cx).beside.clone();
        let shown = talk.as_ref().filter(|_| !board && pane.is_none());
        let hidden = board || kept(cx).sidebar_hidden;
        let width = kept(cx).sidebar_width;
        let pace = if self.resizing { 1 } else { 280 };
        let sidebar = moving("sidebar", if hidden { 0. } else { width }, pace, window, cx);
        let room = f32::from(window.viewport_size().width)
            - if kept(cx).sidebar_hidden { 0. } else { width };
        let page_width = pages::width(room);
        let page_beside = shown.zip(opened);
        let shows = details && shown.is_some_and(|talk| !talk.starts);
        let beside = moving(
            "details",
            match &page_beside {
                Some(_) => page_width,
                None if shows => details::WIDTH,
                None => 0.,
            },
            280,
            window,
            cx,
        );
        if let Some((talk, Beside::Page(page))) = &page_beside {
            let place = (talk.id.clone(), Beside::Page(page.clone()));
            if self
                .beside
                .as_ref()
                .is_none_or(|(id, of, _)| (id, of) != (&place.0, &place.1))
            {
                let view =
                    cx.new(|cx| pages::Panel::new((*talk).clone(), page.clone(), window, cx));
                self.beside = Some((place.0, place.1, view));
            }
        } else if shows
            || (!board && beside < 0.5)
            || talk.as_ref().map(|talk| &talk.id) != self.beside.as_ref().map(|(id, ..)| id)
        {
            self.beside = None;
        }
        if let Some((_, view)) = &self.conversation {
            let from = (toggle_at(window) + 38. - sidebar).max(12.);
            let to = (own_buttons(window) + 8. - beside).max(11.);
            view.update(cx, |view, _| view.strip = [from, to].map(px));
        }
        let aside = match &talk {
            Some(talk) if beside > 0.5 && self.beside.is_none() => {
                if self.details.as_ref().is_none_or(|(id, _)| *id != talk.id) {
                    let view = cx.new(|cx| Details::new(talk.clone(), window, cx));
                    self.details = Some((talk.id.clone(), view));
                }
                self.details.as_ref().map(|(_, view)| view.clone().into())
            }
            _ => {
                self.details = None;
                let page = self.beside.as_ref().filter(|_| beside >= 0.5);
                page.map(|(.., view)| AnyView::from(view.clone()))
            }
        };
        if let Some((.., page)) = &self.beside {
            let inset = px((own_buttons(window) + 8.).max(11.));
            page.update(cx, |page, cx| {
                page.inset = inset;
                page.suspend(board && beside < 0.5, window, cx);
            });
        }
        let paged = self.beside.is_some();
        let aside_width = if paged { page_width } else { details::WIDTH };
        root.on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.resizing = false;
                    cx.notify();
                }),
            )
            .when(self.resizing, |root| root.cursor(CursorStyle::ResizeColumn))
            // Under what is in the strip. A control there occludes it, or Windows
            // would move the window by a press on it.
            .children((!board).then(|| {
                div()
                    .id("drag")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .child(TitleBar::new().window_controls(false).h(STRIP))
            }))
            .child(
                div()
                    .size_full()
                    .flex()
                    // The sidebar keeps its width as its column closes over it.
                    .child(
                        div()
                            .h_full()
                            .flex_shrink_0()
                            .w(px(sidebar))
                            .overflow_hidden()
                            .when(sidebar > 0.5, |slot| {
                                slot.child(div().h_full().w(px(width)).child(self.sidebar.clone()))
                            }),
                    )
                    .child(div().relative().h_full().flex_1().min_w_0().children(page))
                    .child(
                        div()
                            .h_full()
                            .flex_shrink_0()
                            .w(px(beside))
                            .overflow_hidden()
                            .children(aside.map(|view| {
                                div()
                                    .h_full()
                                    .w(px(aside_width))
                                    .map(|column| {
                                        let colors = cx.palette();
                                        if paged {
                                            column
                                                .border_l_1()
                                                .border_color(colors.border)
                                                .bg(colors.background_0)
                                        } else {
                                            column.bg(colors.background_1)
                                        }
                                    })
                                    .child(view)
                            })),
                    ),
            )
            .children(buttons)
            .children((!board).then(|| {
                div()
                    .absolute()
                    .top(px(9.))
                    .left(px(toggle_at(window)))
                    .child(
                        icon_button(
                            "toggle-sidebar",
                            IconName::PanelLeft,
                            if hidden {
                                "Show the sidebar"
                            } else {
                                "Hide the sidebar"
                            },
                        )
                        .size(px(30.))
                        .rounded(px(15.))
                        .occlude()
                        .on_click(cx.listener(|_, _, _, cx| {
                            keep(cx, |kept| kept.sidebar_hidden = !kept.sidebar_hidden);
                            cx.notify();
                        })),
                    )
            }))
            .when(!hidden, |root| root.child(self.resizer(sidebar, cx)))
            .children(notice)
            .into_any_element()
    }
}
