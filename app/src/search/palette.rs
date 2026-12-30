//! Search over everything: the threads, what the window can do, and across
//! every conversation the messages, files, links and routines, each opened
//! where it is.

use std::{collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Task,
    WeakEntity, Window, div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    WindowExt as _,
    dialog::DialogEntrance,
    h_flex,
    input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp},
    v_flex,
};
use multibot_client::protocol::{Role, feature_command};
use serde::Deserialize;
use serde_json::json;

use super::matching::{marked, matcher};
use crate::{
    icons,
    kept::keep,
    library::{
        kinds::{icon_of, type_of},
        name_of,
    },
    nav::{
        self, Pane, Tab, go, open_details, open_message, open_pane, open_thread, toggle_details,
    },
    shortcuts::{self, Search, label},
    store,
    talk::{Talk, targets},
    theme::{ActivePalette as _, MEDIUM},
    time::{list_time, now},
    ui::{IconName, focus_soon, icon, muted},
};

const WIDTH: f32 = 600.;
const TALLEST: f32 = 560.;

/// How long the user stops typing before the conversations are searched.
const SETTLED: Duration = Duration::from_millis(60);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundMessage {
    thread_id: SharedString,
    message_id: SharedString,
    at: f64,
    role: Role,
    from: Option<String>,
    to: Option<String>,
    /// The words around what was found.
    text: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundLink {
    thread_id: SharedString,
    message_id: SharedString,
    at: f64,
    url: String,
    title: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundFile {
    thread_id: SharedString,
    message_id: Option<SharedString>,
    at: f64,
    path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundRoutine {
    thread_id: SharedString,
    id: String,
    title: String,
}

/// How far back a search got, each none once it has been through it all.
#[derive(Clone, Debug, Deserialize, serde::Serialize)]
struct Reached {
    messages: Option<f64>,
    links: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
struct Found {
    messages: Vec<FoundMessage>,
    links: Vec<FoundLink>,
    #[serde(default)]
    files: Vec<FoundFile>,
    #[serde(default)]
    routines: Vec<FoundRoutine>,
    reached: Reached,
}

/// What the conversations have of some words.
struct Answer {
    query: String,
    found: Option<Arc<Found>>,
    failure: Option<SharedString>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Threads,
    Actions,
    Messages,
    Files,
    Links,
    Routines,
}

impl Group {
    fn name(self) -> &'static str {
        match self {
            Self::Threads => "Threads",
            Self::Actions => "Actions",
            Self::Messages => "Messages",
            Self::Files => "Files",
            Self::Links => "Links",
            Self::Routines => "Routines",
        }
    }

    /// How many show until the rest are asked for, so that each kind has its
    /// place on the first page of them.
    fn shows(self) -> usize {
        match self {
            Self::Messages => 5,
            _ => 3,
        }
    }

    /// Whether the window knows them without asking.
    fn here(self) -> bool {
        matches!(self, Self::Threads | Self::Actions)
    }
}

type Run = Rc<dyn Fn(&mut Palette, &mut Window, &mut Context<Palette>)>;

struct Row {
    group: Group,
    icon: AnyElement,
    title: AnyElement,
    /// Under its title.
    detail: Option<AnyElement>,
    /// At its end.
    aside: Option<SharedString>,
    /// It stays open.
    stays: bool,
    run: Run,
}

pub struct Palette {
    open: bool,
    field: Entity<InputState>,
    query: String,
    answer: Option<Answer>,
    /// Asks for what the conversations have of the words now.
    asking: Option<Task<()>>,
    /// Asks for older ones than it has.
    looking: Option<Task<()>>,
    chosen: usize,
    /// Enter was pressed before what it takes was there.
    entered: bool,
    /// The kinds shown whole.
    whole: Vec<Group>,
    scroll: ScrollHandle,
    /// Where each row is in what is scrolled, past the headings.
    places: Vec<usize>,
    _subscriptions: [Subscription; 2],
}

/// The one open last, whose view goes with its dialog.
struct Last(WeakEntity<Palette>);
impl Global for Last {}

/// Opens it, or closes it when it is what is open.
pub fn toggle(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        let open = cx.try_global::<Last>().and_then(|last| last.0.upgrade());
        if open.is_some_and(|palette| palette.read(cx).open) {
            close(window, cx);
        }
        return;
    }
    let palette = cx.new(|cx| Palette::new(window, cx));
    let focus = palette.focus_handle(cx);
    cx.set_global(Last(palette.downgrade()));
    window.open_dialog(cx, move |dialog, window, cx| {
        let palette = palette.clone();
        let float = cx.palette().float;
        let closed = palette.clone();
        dialog
            .p_0()
            .bg(float)
            .close_button(false)
            .entrance(DialogEntrance::FadeSlide)
            .w(px(WIDTH))
            .min_h(px(0.))
            .margin_top(top(window))
            .rounded(px(16.))
            .on_close(move |_, _, cx| closed.update(cx, |palette, _| palette.open = false))
            .content(move |content, _, _| content.child(palette.clone()))
    });
    focus_soon(focus, window);
}

fn close(window: &mut Window, cx: &mut App) {
    if let Some(palette) = cx.try_global::<Last>().and_then(|last| last.0.upgrade()) {
        palette.update(cx, |palette, _| palette.open = false);
    }
    window.close_dialog(cx);
}

fn top(window: &Window) -> Pixels {
    (window.viewport_size().height * 0.14).min(px(120.))
}

/// A name, its shortcut, its icon and what it does.
type Doing = (
    &'static str,
    &'static str,
    IconName,
    fn(&mut Window, &mut App),
);

/// What the window can do from here, in the order it lists them.
fn actions() -> [Doing; 7] {
    [
        ("New thread", "secondary-n", IconName::SquarePen, |_, cx| {
            nav::new_thread(cx);
        }),
        (
            "Hide or show the sidebar",
            "secondary-b",
            IconName::PanelLeft,
            |_, cx| {
                keep(cx, |kept| kept.sidebar_hidden = !kept.sidebar_hidden);
                go(cx, |_| {});
            },
        ),
        (
            "Library",
            "secondary-shift-l",
            IconName::LibraryBig,
            |_, cx| open_pane(Pane::Library, cx),
        ),
        (
            "Plugins",
            "secondary-shift-m",
            IconName::Grid2x2Plus,
            |_, cx| open_pane(Pane::Plugins, cx),
        ),
        (
            "Thread details",
            "secondary-alt-b",
            IconName::PanelRight,
            |_, cx| {
                if nav::nav(cx).read(cx).pane.is_some() {
                    go(cx, |nav| nav.pane = None);
                    open_details(None, cx);
                } else {
                    toggle_details(None, cx);
                }
            },
        ),
        ("Settings", "secondary-,", IconName::Settings, |_, cx| {
            open_pane(Pane::Settings, cx);
        }),
        (
            "Keyboard shortcuts",
            "secondary-/",
            IconName::Keyboard,
            shortcuts::show,
        ),
    ]
}

/// Where a link goes, without the start all of them have.
fn without_scheme(url: &str) -> &str {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
}

fn glyph(name: IconName) -> AnyElement {
    icon(name).into_any_element()
}

/// The face of one that is someone, as the sidebar has them; else a thread's
/// icon.
fn face(talk: &Talk) -> AnyElement {
    if talk.main || talk.team.is_some() {
        talk.avatar("palette-face", 24.).into_any_element()
    } else {
        glyph(icons::of(&talk.thread))
    }
}

impl Palette {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search threads, messages, files, links and routines")
        });
        let subscriptions = [
            cx.subscribe(&field, |this, field, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = field.read(cx).value().trim().to_owned();
                    this.search(cx);
                }
            }),
            cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        ];
        Self {
            open: true,
            field,
            query: String::new(),
            answer: None,
            asking: None,
            looking: None,
            chosen: 0,
            entered: false,
            whole: Vec::new(),
            scroll: ScrollHandle::new(),
            places: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Asks the servers for the words as they are now, once the user stops
    /// typing. Only results for these words may be opened.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.chosen = 0;
        self.entered = false;
        self.whole.clear();
        self.looking = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        if self.query.is_empty() {
            self.asking = None;
            self.answer = None;
            return;
        }
        let query = self.query.clone();
        self.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let input = json!({ "query": query });
            let found = cx
                .update(|cx| {
                    store::call::<Found>(feature_command("search", "find", None, input), cx)
                })
                .await;
            this.update(cx, |this, cx| {
                let (found, failure) = match found {
                    Ok(found) => (Some(Arc::new(found)), None),
                    Err(error) => (None, Some(error.to_string().into())),
                };
                this.answer = Some(Answer {
                    query,
                    found,
                    failure,
                });
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks for what is further back than the servers looked.
    fn older(&mut self, cx: &mut Context<Self>) {
        let Some(answer) = self.answer.as_ref().filter(|_| self.looking.is_none()) else {
            return;
        };
        let Some(before) = answer.found.clone() else {
            return;
        };
        let query = answer.query.clone();
        let input = json!({ "query": query, "reached": before.reached });
        let asked = store::call::<Found>(feature_command("search", "older", None, input), cx);
        self.looking = Some(cx.spawn(async move |this, cx| {
            let more = asked.await;
            this.update(cx, |this, cx| {
                this.looking = None;
                let (found, failure) = match more {
                    Ok(more) => {
                        let mut all = (*before).clone();
                        let had: HashSet<_> = before
                            .links
                            .iter()
                            .map(|link| (&link.thread_id, &link.url))
                            .collect();
                        all.links.extend(
                            more.links
                                .into_iter()
                                .filter(|link| !had.contains(&(&link.thread_id, &link.url))),
                        );
                        all.messages.extend(more.messages);
                        all.reached = more.reached;
                        (Arc::new(all), None)
                    }
                    Err(error) => (before, Some(error.to_string().into())),
                };
                this.answer = Some(Answer {
                    query,
                    found: Some(found),
                    failure,
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Whether what the conversations have is still of the words before.
    fn stale(&self) -> bool {
        !self.query.is_empty()
            && self
                .answer
                .as_ref()
                .is_none_or(|answer| answer.query != self.query)
    }

    /// The first few of a kind, over a way to the rest.
    fn cut(&self, group: Group, mut rows: Vec<Row>) -> Vec<Row> {
        if self.whole.contains(&group) || rows.len() <= group.shows() {
            return rows;
        }
        rows.truncate(group.shows());
        rows.push(Row {
            title: format!("Show more {}", group.name().to_lowercase()).into_any_element(),
            stays: true,
            ..Row::new(group, glyph(IconName::ChevronDown), move |this, _, cx| {
                this.whole.push(group);
                cx.notify();
            })
        });
        rows
    }

    fn rows(&self, cx: &mut Context<Self>) -> Vec<Row> {
        let found = matcher(&self.query);
        let found = found.as_ref();
        let talks = targets("", cx);
        let talk_of = |id: &SharedString| talks.iter().find(|talk| talk.id == *id);
        let now = now();
        let mut rows = Vec::new();

        let mut shown: Vec<_> = talks
            .iter()
            .filter(|talk| found.is_none_or(|found| found.within(&talk.title)))
            .collect();
        if let Some(found) = found {
            shown.sort_by_key(|talk| !found.starts(&talk.title));
        }
        rows.extend(shown.into_iter().map(|talk| {
            let id = talk.id.clone();
            Row {
                title: marked(talk.title.clone(), found, cx).into_any_element(),
                ..Row::new(Group::Threads, face(talk), move |_, _, cx| {
                    open_thread(id.clone(), cx);
                })
            }
        }));
        rows.extend(
            actions()
                .into_iter()
                .filter(|(name, ..)| found.is_none_or(|found| found.within(name)))
                .map(|(name, keys, mark, run)| Row {
                    title: marked(name, found, cx).into_any_element(),
                    aside: Some(label(keys, cx).into()),
                    ..Row::new(Group::Actions, glyph(mark), move |_, window, cx| {
                        run(window, cx);
                    })
                }),
        );

        let Some(answer) = self.answer.as_ref() else {
            return rows;
        };
        let Some(all) = answer.found.clone() else {
            return rows;
        };
        let mut messages = self.cut(
            Group::Messages,
            all.messages
                .iter()
                .filter_map(|message| {
                    let talk = talk_of(&message.thread_id)?;
                    let title = match (&message.from, &message.to) {
                        (Some(from), _) => format!("{from} to {}", talk.name),
                        (_, Some(to)) => format!("{} to {to}", talk.name),
                        _ if message.role != Role::User => talk.title.to_string(),
                        _ if talk.main || talk.team.is_some() => format!("You to {}", talk.name),
                        _ => format!("You in {}", talk.title),
                    };
                    let (thread, id) = (message.thread_id.clone(), message.message_id.clone());
                    Some(Row {
                        title: title.into_any_element(),
                        detail: Some(marked(message.text.clone(), found, cx).into_any_element()),
                        aside: Some(list_time(message.at, now).into()),
                        ..Row::new(Group::Messages, face(talk), move |_, _, cx| {
                            open_message(thread.clone(), id.clone(), cx);
                        })
                    })
                })
                .collect(),
        );
        // Where the older ones it finds will be.
        let further = all.reached.messages.is_some() || all.reached.links.is_some();
        if further && !self.stale() && !messages.last().is_some_and(|row| row.stays) {
            messages.push(Row {
                title: "Search older".into_any_element(),
                aside: Some(if self.looking.is_some() {
                    "Searching".into()
                } else {
                    "Searched recent messages".into()
                }),
                stays: true,
                ..Row::new(Group::Messages, glyph(IconName::Search), |this, _, cx| {
                    this.whole.push(Group::Messages);
                    this.older(cx);
                })
            });
        }
        rows.extend(messages);
        rows.extend(
            self.cut(
                Group::Files,
                all.files
                    .iter()
                    .filter_map(|file| {
                        let talk = talk_of(&file.thread_id)?;
                        let name = name_of(&file.path);
                        let shown = if found.is_some_and(|found| found.within(name)) {
                            name
                        } else {
                            &file.path
                        };
                        let file = file.clone();
                        Some(Row {
                            title: marked(shown.to_owned(), found, cx).into_any_element(),
                            detail: Some(talk.title.clone().into_any_element()),
                            aside: Some(list_time(file.at, now).into()),
                            ..Row::new(
                                Group::Files,
                                glyph(icon_of(name, &type_of(name))),
                                move |_, _, cx| {
                                    match &file.message_id {
                                        Some(id) => {
                                            open_message(file.thread_id.clone(), id.clone(), cx);
                                        }
                                        None => open_thread(file.thread_id.clone(), cx),
                                    }
                                    open_details(Some(Tab::Library), cx);
                                    let place = format!("file:{}", file.path).into();
                                    go(cx, |nav| nav.reveal = Some(place));
                                },
                            )
                        })
                    })
                    .collect(),
            ),
        );
        rows.extend(
            self.cut(
                Group::Links,
                all.links
                    .iter()
                    .filter_map(|link| {
                        let talk = talk_of(&link.thread_id)?;
                        let place = without_scheme(&link.url).to_owned();
                        let (title, detail) = match &link.title {
                            Some(title) => (title.clone(), marked(place, found, cx)),
                            None => (place, StyledText::new(talk.title.clone())),
                        };
                        let (thread, id) = (link.thread_id.clone(), link.message_id.clone());
                        Some(Row {
                            title: marked(title, found, cx).into_any_element(),
                            detail: Some(detail.into_any_element()),
                            aside: Some(list_time(link.at, now).into()),
                            ..Row::new(Group::Links, glyph(IconName::Link), move |_, _, cx| {
                                open_message(thread.clone(), id.clone(), cx);
                            })
                        })
                    })
                    .collect(),
            ),
        );
        rows.extend(
            self.cut(
                Group::Routines,
                all.routines
                    .iter()
                    .filter_map(|routine| {
                        let talk = talk_of(&routine.thread_id)?;
                        let thread = routine.thread_id.clone();
                        let place = SharedString::from(format!("routine:{}", routine.id));
                        Some(Row {
                            title: marked(routine.title.clone(), found, cx).into_any_element(),
                            detail: Some(talk.title.clone().into_any_element()),
                            ..Row::new(Group::Routines, glyph(IconName::Clock), move |_, _, cx| {
                                open_thread(thread.clone(), cx);
                                open_details(Some(Tab::Settings), cx);
                                go(cx, |nav| nav.reveal = Some(place.clone()));
                            })
                        })
                    })
                    .collect(),
            ),
        );
        rows
    }

    fn take(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        if !row.stays {
            self.open = false;
            window.close_dialog(cx);
        }
        (row.run)(self, window, cx);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.places.len().cast_signed();
        if count == 0 {
            return;
        }
        let next = (self.chosen.cast_signed() + by).rem_euclid(count);
        self.chosen = next.cast_unsigned();
        // The first shows its heading too.
        let to = if next == 0 {
            0
        } else {
            self.places[self.chosen]
        };
        self.scroll.scroll_to_item(to);
        cx.notify();
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        // What the conversations have isn't of these words yet.
        let row = rows.get(self.chosen.min(rows.len().saturating_sub(1)));
        if self.stale() && !row.is_some_and(|row| row.group.here()) {
            self.entered = true;
        } else if let Some(row) = row {
            self.take(row, window, cx);
        }
    }

    fn draw(
        &self,
        index: usize,
        row: Row,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.palette();
        let tall = row.detail.is_some();
        let stale = !row.group.here() && self.stale();
        let (run, stays) = (row.run.clone(), row.stays);
        h_flex()
            .id(index)
            .min_h(px(36.))
            .px(px(10.))
            .py(px(5.))
            .gap(px(10.))
            .rounded(px(10.))
            .when(stale, |line| line.opacity(0.5))
            .when(!stale, |line| {
                line.when(chosen, |line| line.bg(colors.hover))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.chosen != index {
                            this.chosen = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !stays {
                            this.open = false;
                            window.close_dialog(cx);
                        }
                        run(this, window, cx);
                    }))
            })
            .child(
                h_flex()
                    .w(px(24.))
                    .flex_shrink_0()
                    .justify_center()
                    .text_color(colors.text_secondary)
                    .child(row.icon),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .when(tall, |title| title.font_weight(MEDIUM))
                            .child(row.title),
                    )
                    .children(row.detail.map(|detail| {
                        div()
                            .truncate()
                            .text_color(colors.text_secondary)
                            .child(detail)
                    })),
            )
            .children(row.aside.map(|aside| {
                div()
                    .flex_shrink_0()
                    .when(tall, |aside| aside.self_start().mt(px(1.)))
                    .text_color(colors.text_muted)
                    .child(aside)
            }))
    }
}

impl Row {
    fn new(
        group: Group,
        icon: AnyElement,
        run: impl Fn(&mut Palette, &mut Window, &mut Context<Palette>) + 'static,
    ) -> Self {
        Self {
            group,
            icon,
            title: gpui::Empty.into_any_element(),
            detail: None,
            aside: None,
            stays: false,
            run: Rc::new(run),
        }
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.entered && !self.stale() {
            self.entered = false;
            cx.on_next_frame(window, |this, window, cx| this.enter(window, cx));
        }
        let rows = self.rows(cx);
        let count = rows.len();
        let chosen = self.chosen.min(count.saturating_sub(1));
        let colors = cx.palette();
        let mut lines = Vec::new();
        let mut places = Vec::new();
        let mut group = None;
        for (index, row) in rows.into_iter().enumerate() {
            if group != Some(row.group) {
                group = Some(row.group);
                lines.push(
                    div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(12.))
                        .text_color(colors.text_muted)
                        .child(row.group.name())
                        .into_any_element(),
                );
            }
            // Keep the previous results in place while typing, but only
            // the local matches can be selected until the new ones arrive.
            if row.group.here() || !self.stale() {
                places.push(lines.len());
            }
            lines.push(
                self.draw(index, row, index == chosen, cx)
                    .into_any_element(),
            );
        }
        self.places = places;
        let failure = self
            .answer
            .as_ref()
            .filter(|answer| answer.query == self.query)
            .and_then(|answer| answer.failure.clone());
        let note = failure
            .or_else(|| (count == 0 && !self.stale()).then(|| SharedString::from("Nothing found")));
        if let Some(note) = note {
            lines.push(muted(note, cx).p(px(10.)).into_any_element());
        }
        let tallest = (window.viewport_size().height - top(window) - px(24.)).min(px(TALLEST));
        v_flex()
            .max_h(tallest)
            .text_size(px(13.))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                this.enter(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx);
            }))
            .on_action(|_: &Search, window, cx| close(window, cx))
            .child(
                div().flex_shrink_0().p(px(8.)).pb(px(4.)).child(
                    Input::new(&self.field)
                        .aria_label("Search")
                        .focus_bordered(false)
                        .min_h(px(38.))
                        .rounded(px(10.))
                        .text_size(px(15.)),
                ),
            )
            .child(
                div()
                    .id("found")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(8.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .children(
                        lines
                            .into_iter()
                            .map(|line| div().flex_shrink_0().child(line)),
                    ),
            )
    }
}
