//! A thread's conversation: which it is over its top, what was said, and the
//! composer.

mod attachments;
mod board;
mod message;

use std::{collections::HashMap, rc::Rc, sync::Arc, time::Instant};

use gpui::{
    AppContext as _, Bounds, Context, Entity, ExternalPaths, FollowMode, InteractiveElement as _,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _, Pixels, Render,
    ScrollHandle, SharedString, Styled as _, Subscription, Window, div, list,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    live_region::LiveRegion,
    menu::DropdownMenu as _,
    text::TextViewState,
    v_flex,
};
use multibot_client::protocol::{Message, Role, command};
use serde_json::json;

use crate::{
    cards::Cards,
    composer::{Composer, ComposerEvent},
    kept::kept,
    nav::{go, nav, toggle_details},
    search::{Finder, FinderEvent},
    sending::{self, sending},
    sidebar,
    store::{self, Key},
    talk::{self, Talk},
    theme::{ActivePalette as _, DISPLAY, MEDIUM},
    ui::{
        Floating as _, Held as _, IconName, fade, icon, icon_button, moving, muted, pill,
        quiet_button,
    },
    whiteboard::Stage,
    window::STRIP,
};

/// A gap this long between messages starts a new stretch, headed by its time.
const STRETCH_MS: f64 = 30. * 60_000.;
/// Messages of one sender this close together join.
const JOINS_MS: f64 = 5. * 60_000.;
/// How far down the first message starts, past the strip and its fade.
const HEAD_ROOM: f32 = 64.;

/// What the list holds, one below the other.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Message {
        message: Arc<Message>,
        /// It starts a stretch, headed by its time.
        stamp: bool,
        /// It joins the one before, or the one after.
        before: bool,
        after: bool,
        first: bool,
    },
    /// The bot is at work.
    Working(SharedString),
    /// What the bot wrote last of what it has in progress.
    Recap(SharedString),
}

pub struct Conversation {
    talk: Talk,
    composer: Entity<Composer>,
    pub(crate) on_board: bool,
    stage: Option<Entity<Stage>>,
    stream: Option<SharedString>,
    stream_scroll: ScrollHandle,
    list: ListState,
    rows: Rc<Vec<Row>>,
    /// The bot's words, parsed once.
    texts: HashMap<String, Entity<TextViewState>>,
    cards: Cards,
    /// The message under the pointer, and the bar of actions under it.
    hovered: Option<String>,
    hovered_bar: Option<String>,
    /// The message whose menu is open.
    menu: Option<String>,
    /// The one just gone to, which is lit for a moment.
    lit: Option<(SharedString, Instant)>,
    /// Finds words in it, over its top, and whether that is open or on its way
    /// out.
    finder: Option<(Entity<Finder>, Subscription)>,
    finding: bool,
    /// How much of the strip's ends the window's own buttons take.
    pub strip: [Pixels; 2],
    _subscriptions: Vec<Subscription>,
}

impl Conversation {
    pub fn new(talk: Talk, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| Composer::new(talk.id.clone(), talk.name.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe(&store::store(cx), |this: &mut Self, _, change, cx| {
                if change.thread_id.as_deref() == Some(this.talk.id.as_ref())
                    && let Some(text) = &change.board_text
                {
                    this.stream = Some(text.clone().into());
                    this.stream_scroll.scroll_to_bottom();
                    cx.notify();
                }
            }),
            cx.observe_in(&store::store(cx), window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            cx.observe_in(&sending(cx), window, |this, _, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.take_back(window, cx));
                this.sync(window, cx);
            }),
            cx.observe_in(&nav(cx), window, |this, _, window, cx| {
                this.reveal(window, cx);
            }),
            cx.subscribe_in(&composer, window, Self::on_composer),
        ];
        let list = ListState::new(0, ListAlignment::Top, px(600.));
        list.set_follow_mode(FollowMode::Tail);
        list.set_scroll_handler({
            let this = cx.entity().downgrade();
            move |_, _, cx| {
                this.update(cx, |_, cx| cx.notify()).ok();
            }
        });
        composer.update(cx, |composer, cx| composer.take_back(window, cx));
        let mut this = Self {
            on_board: kept(cx).boards.contains(talk.id.as_ref()),
            stage: None,
            stream: None,
            stream_scroll: ScrollHandle::new(),
            talk,
            composer,
            list,
            rows: Rc::default(),
            texts: HashMap::new(),
            cards: Cards::default(),
            hovered: None,
            hovered_bar: None,
            menu: None,
            lit: None,
            finder: None,
            finding: false,
            strip: [px(0.); 2],
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        if this.on_board && this.talk.starts {
            this.start_board(window, cx);
        }
        this
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    /// Opens the finder, or has it take other words.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_board(false, window, cx);
        self.finding = true;
        cx.notify();
        if let Some((finder, _)) = &self.finder {
            finder.update(cx, |finder, cx| finder.focus(window, cx));
            return;
        }
        let finder = cx.new(|cx| Finder::new(self.talk.id.clone(), window, cx));
        let told = cx.subscribe_in(&finder, window, |this, _, event, window, cx| match event {
            FinderEvent::Show(id) => {
                // One that is drawn is brought into sight by its words.
                if let Some(index) = this.place_of(id)
                    && this.list.bounds_for_item(index).is_none()
                {
                    this.go_to(index);
                }
                cx.notify();
            }
            FinderEvent::Close => {
                this.finding = false;
                let field = this.composer.read(cx).field.clone();
                field.update(cx, |field, cx| field.focus(window, cx));
                cx.notify();
            }
        });
        self.finder = Some((finder, told));
    }

    /// Brings a line of what was found into sight, clear of what floats over
    /// the conversation's top and its fades.
    fn bring(&self, line: Bounds<Pixels>, cx: &mut Context<Self>) {
        let (this, list) = (cx.entity_id(), self.list.clone());
        // The list is still being laid out when a line says where it is.
        cx.defer(move |cx| {
            let room = list.viewport_bounds();
            if line.top() < room.top() + px(HEAD_ROOM) || line.bottom() > room.bottom() - px(30.) {
                list.scroll_by(line.top() - room.top() - room.size.height / 2.);
                cx.notify(this);
            }
        });
    }

    fn place_of(&self, id: &str) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, Row::Message { message, .. } if message.id == *id))
    }

    /// Goes to a row, with what came before it in sight.
    fn go_to(&self, index: usize) {
        self.list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(-HEAD_ROOM),
        });
    }

    /// The finder, on its way in or out.
    fn finder(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let near = moving("finder", f32::from(u8::from(self.finding)), 180, window, cx);
        if near < 0.01 && !self.finding && self.finder.take().is_some() {
            for text in self.texts.values() {
                text.update(cx, |text, cx| text.clear_range_highlights(cx));
            }
        }
        let (finder, _) = self.finder.as_ref()?;
        Some(
            div()
                .absolute()
                .top(STRIP + px(6. - 6. * (1. - near)))
                .right(px(14.))
                .w(px(300.))
                .max_w(gpui::relative(0.95))
                .opacity(near)
                .child(finder.clone())
                .into_any_element(),
        )
    }

    /// Takes on what the servers say of the thread now.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(talk) = talk::talk(&self.talk.id, cx) {
            if self.talk.thread.working.is_some() && talk.thread.working.is_none()
                || talk.thread.working.is_some() && talk.thread.board_text.is_none()
                || talk.thread.board_text.as_deref() == self.stream.as_deref()
            {
                self.stream = None;
            }
            self.talk = talk;
        }
        let talk = &self.talk;
        self.composer.update(cx, |composer, cx| {
            composer.board = self.on_board;
            composer.name = talk.name.clone();
            composer.starts = talk.starts;
            composer.working = talk.thread.working.is_some();
            composer.hold = self.hold(cx);
            composer.grid_hold = crate::whiteboard::grid_hold(Some(&talk.thread.server), cx);
            composer.speaks(talk, cx);
            composer.rehint(window, cx);
        });
        let rows = self.collect(cx);
        let (old, new) = (&self.rows, &rows);
        let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let left = old.len().min(new.len()) - start;
        let end = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(left)
            .take_while(|(a, b)| a == b)
            .count();
        let (was, is) = (old.len() - start - end, new.len() - start - end);
        if was == is {
            // The same places, of another height.
            self.list.remeasure_items(start..start + is);
        } else {
            self.list.splice(start..start + was, is);
        }
        if old.is_empty() {
            self.list.scroll_to_end();
        }
        self.rows = Rc::new(rows);
        self.reveal(window, cx);
        cx.notify();
    }

    fn collect(&mut self, cx: &mut Context<Self>) -> Vec<Row> {
        let detail = store::thread(&self.talk.id, cx);
        let mut messages: Vec<Arc<Message>> = detail
            .iter()
            .flat_map(|detail| detail.messages.iter().cloned())
            .collect();
        messages.extend(sending(cx).read(cx).waiting(&self.talk.id));
        // What another bot sent, or was sent, stands apart from what this one
        // and the user say to each other.
        let sender = |message: &Message| match (&message.from, &message.to) {
            (Some(from), _) => format!("from {}", from.name),
            (_, Some(to)) => format!("to {}", to.name),
            _ if message.role == Role::User => "user".into(),
            _ => "bot".into(),
        };
        let joins = |a: Option<&Arc<Message>>, b: Option<&Arc<Message>>| {
            let (Some(a), Some(b)) = (a, b) else {
                return false;
            };
            b.at >= a.at && b.at - a.at < JOINS_MS && sender(a) == sender(b)
        };
        let mut rows: Vec<Row> = messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                let previous = index.checked_sub(1).map(|index| &messages[index]);
                Row::Message {
                    message: message.clone(),
                    stamp: message.at - previous.map_or(0., |previous| previous.at) > STRETCH_MS,
                    before: joins(previous, Some(message)),
                    after: joins(Some(message), messages.get(index + 1)),
                    first: index == 0,
                }
            })
            .collect();
        if let Some(working) = &self.talk.thread.working {
            rows.push(Row::Working(working.clone().into()));
        }
        if let Some(recap) = detail.as_ref().and_then(|detail| detail.recap.clone()) {
            rows.push(Row::Recap(recap.into()));
        }
        rows
    }

    /// Goes to the message something else in the window opened, once it is
    /// here.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = nav(cx);
        if nav
            .read(cx)
            .thread
            .as_ref()
            .is_some_and(|id| *id != self.talk.id)
        {
            return;
        }
        if let Some(words) = nav.read(cx).words.clone() {
            self.composer
                .update(cx, |composer, cx| composer.offer(words, window, cx));
            cx.defer(|cx| go(cx, |nav| nav.words = None));
        }
        let Some(asked) = nav.read(cx).message.clone() else {
            return;
        };
        let Some(index) = self.place_of(&asked) else {
            return;
        };
        self.show_board(false, window, cx);
        self.go_to(index);
        self.lit = Some((asked, Instant::now()));
        cx.defer(|cx| go(cx, |nav| nav.message = None));
        cx.notify();
    }

    fn on_composer(
        &mut self,
        _: &Entity<Composer>,
        event: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ComposerEvent::Aim => {
                if let Some(stage) = &self.stage {
                    stage
                        .read(cx)
                        .view
                        .clone()
                        .update(cx, |board, cx| board.aim(window, cx));
                }
            }
            ComposerEvent::Send(outgoing) => {
                if outgoing.board {
                    self.flush_board(cx);
                    self.stream = Some(SharedString::default());
                }
                self.list.scroll_to_end();
                sending::send(self.talk.id.clone(), self.talk.starts, outgoing.clone(), cx);
            }
            ComposerEvent::Stop => store::send(
                command("thread.stop", json!({ "threadId": &*self.talk.id })),
                None,
                cx,
            ),
            ComposerEvent::Changed => cx.notify(),
        }
    }

    /// The conversation's part of the window's strip: which thread it is, with
    /// what can be done with it, and the way to its details.
    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let talk = &self.talk;
        let [left, right] = self.strip;
        let listening = self.composer.read(cx).busy(cx);
        let talking = self.composer.read(cx).talking(cx);
        let name = Button::new("thread-menu")
            .ghost()
            .occlude()
            .h(px(34.))
            .px(px(8.))
            .rounded(px(10.))
            .accessibility_label(talk.title.clone())
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        talk.avatar("head", 24.)
                            .listening(listening)
                            .talking(talking),
                    )
                    .child(
                        div()
                            .max_w(px(320.))
                            .truncate()
                            .font_family(DISPLAY)
                            .font_weight(MEDIUM)
                            .text_size(px(14.))
                            .child(talk.title.clone()),
                    )
                    .when(!talk.starts, |name| {
                        name.child(
                            icon(IconName::ChevronDown)
                                .size(px(12.))
                                .text_color(cx.palette().text_muted),
                        )
                    }),
            );
        let name = if talk.starts {
            name.into_any_element()
        } else {
            let talk = talk.clone();
            name.dropdown_menu(move |menu, _, cx| sidebar::menu(&talk, menu, cx))
                .into_any_element()
        };
        let place = nav(cx).read(cx);
        let open = place.details && place.beside.is_none() && !talk.starts;
        h_flex()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(STRIP)
            .pl(left)
            .pr(right)
            .justify_between()
            .child(div().min_w_0().overflow_hidden().child(name))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded(px(16.))
                            .bg(cx.palette().background_1)
                            .children([("Chat", false), ("Board", true)].map(|(label, on)| {
                                pill(label, self.on_board == on, cx).occlude().on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.show_board(on, window, cx)
                                    }),
                                )
                            })),
                    )
                    .child(
                        icon_button(
                            "toggle-details",
                            IconName::PanelRight,
                            if open {
                                "Hide the details"
                            } else {
                                "Show the details"
                            },
                        )
                        .size(px(30.))
                        .rounded(px(15.))
                        .occlude()
                        .on_click(|_, _, cx| toggle_details(None, cx))
                        .held(talk.starts.then_some("Write something first")),
                    ),
            )
    }

    fn row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(row) = self.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let colors = cx.palette();
        let (content, top) = match row {
            Row::Message {
                message,
                stamp,
                before,
                after,
                first,
            } => {
                let top = match (first, stamp, before) {
                    (true, ..) => HEAD_ROOM,
                    (_, true, _) => 0.,
                    (.., true) => 4.,
                    _ => 10.,
                };
                (
                    v_flex()
                        .when(stamp, |row| {
                            row.child(
                                h_flex()
                                    .justify_center()
                                    .pt(px(20.))
                                    .pb(px(12.))
                                    .text_size(px(12.))
                                    .text_color(colors.text_muted)
                                    .child(crate::time::moment(message.at)),
                            )
                        })
                        .child(self.message(message, before, after, window, cx))
                        .into_any_element(),
                    top,
                )
            }
            Row::Working(doing) => (self.working(doing, cx).into_any_element(), 10.),
            Row::Recap(recap) => (
                div()
                    .text_size(px(12.5))
                    .text_color(colors.text_muted)
                    .child(recap)
                    .into_any_element(),
                14.,
            ),
        };
        let last = index + 1 == self.rows.len();
        h_flex()
            .w_full()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .px(px(24.))
                    .pt(px(top))
                    .when(last, |row| row.pb(px(24.)))
                    .child(content),
            )
            .into_any_element()
    }

    /// Why the bot can't answer.
    fn notice(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        // The reconnect notice occupies this space while the runtime is away.
        if !matches!(store::status(cx), store::Status::Connected) {
            return None;
        }
        let line = |cx: &Context<Self>| {
            h_flex()
                .justify_center()
                .gap(px(8.))
                .px(px(24.))
                .pb(px(8.))
                .text_color(cx.palette().text_secondary)
        };
        if let Some(hold) = self.hold(cx) {
            if self.on_board && store::runtime_hint(cx).as_ref() == Some(&hold) {
                match store::runtime_update(cx) {
                    Some(store::RuntimeUpdate::Switch(change)) => {
                        let (from, to) = (change.from, change.to);
                        return Some(
                            line(cx)
                                .child(div().min_w_0().child(format!(
                                    "Board prompts need the {to} runtime. Switching from {from} also affects Multiwork."
                                )))
                                .child(crate::settings::runtime_button(to))
                                .into_any_element(),
                        );
                    }
                    Some(store::RuntimeUpdate::Interrupted { .. }) => {
                        return Some(
                            line(cx)
                                .child(div().min_w_0().child(hold))
                                .child(crate::settings::retry_runtime_button())
                                .into_any_element(),
                        );
                    }
                    _ => {}
                }
            }
            return Some(
                line(cx)
                    .child(div().min_w_0().child(hold))
                    .into_any_element(),
            );
        }
        let state = store::state(cx)?;
        let host = self.talk.without_model(&state)?;
        let name = &self.talk.name;
        Some(if host.this {
            line(cx)
                .child(
                    div()
                        .min_w_0()
                        .child(format!("Sign in to ChatGPT or Grok so {name} can answer.")),
                )
                .child(
                    quiet_button("model-settings", "Settings")
                        .on_click(|_, _, cx| crate::nav::open_pane(crate::nav::Pane::Settings, cx)),
                )
                .into_any_element()
        } else {
            line(cx)
                .child(div().min_w_0().child(format!(
                    "Sign in to ChatGPT or Grok on {} so {name} can answer.",
                    host.name
                )))
                .into_any_element()
        })
    }

    fn to_newest(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let away = !self.list.is_following_tail() && self.list.is_scrolled_to_end() == Some(false);
        let shown = moving("to-newest", f32::from(u8::from(away)), 200, window, cx);
        (shown > 0.01).then(|| {
            div()
                .absolute()
                .bottom(px(8. + 6. * shown))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .opacity(shown)
                .child(
                    icon_button("to-newest-button", IconName::ArrowDown, "Newest messages")
                        .size(px(30.))
                        .floating(px(15.), cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.list.set_follow_mode(FollowMode::Tail);
                            this.list.scroll_to_end();
                            cx.notify();
                        })),
                )
                .into_any_element()
        })
    }
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.palette().background_0;
        let progress = moving(
            "board-mode",
            if self.on_board { 1. } else { 0. },
            180,
            window,
            cx,
        );
        let pane = v_flex()
            .id("conversation")
            .size_full()
            .relative()
            .bg(page)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.drop_paths(paths, cx));
            }));
        if self.on_board {
            return pane.child(self.board(progress, window, cx));
        }
        let failure = store::failure(&Key::Thread(self.talk.id.clone()), cx)
            .filter(|_| self.rows.is_empty() && !self.talk.starts);
        let loaded = self.talk.starts || store::thread(&self.talk.id, cx).is_some();
        let empty = loaded && self.rows.is_empty() && self.talk.hold().is_none();
        let doing = self.talk.thread.working.clone().unwrap_or_default();
        pane.child(
            // For who can't see the dots, wherever the messages are scrolled.
            LiveRegion::new("working", doing)
                .absolute()
                .size_0()
                .overflow_hidden(),
        )
        .child(
            div()
                .opacity(1. - progress)
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    list(
                        self.list.clone(),
                        cx.processor(|this, index: usize, window, cx| this.row(index, window, cx)),
                    )
                    .size_full(),
                )
                .when(empty && self.talk.main, |scroll| {
                    scroll.child(
                        div()
                            .absolute()
                            .top(px(HEAD_ROOM + 80.))
                            .left_0()
                            .right_0()
                            .text_center()
                            .child(muted(format!("Say hello to {}.", self.talk.name), cx)),
                    )
                })
                .when_some(failure, |scroll, failure| {
                    let key = Key::Thread(self.talk.id.clone());
                    scroll.child(
                        v_flex()
                            .absolute()
                            .top(px(HEAD_ROOM + 40.))
                            .left_0()
                            .right_0()
                            .items_center()
                            .child(crate::ui::failure(
                                "thread-retry",
                                failure,
                                move |_, cx| store::refresh(&key, cx),
                                cx,
                            )),
                    )
                })
                // What goes by under the strip fades out below it.
                .child(fade(false, page, HEAD_ROOM, 0.7))
                .child(fade(true, page, 20., 0.))
                .children(self.to_newest(window, cx)),
        )
        .child(self.head(cx))
        .children(self.finder(window, cx))
        .children(self.notice(cx))
        .child(self.composer.clone())
    }
}
