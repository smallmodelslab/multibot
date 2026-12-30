//! The window's left: the bot itself, whose main thread is always there, then
//! the other threads, then the team bots, and the user with their menu, the
//! library, plugins and settings.

use gpui::{
    Action, AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex,
};
use multibot_client::protocol::command;
use serde_json::{Value, json};

use crate::{
    attention::{mark_read, mark_unread, unread, waits},
    cards::{self, hosts},
    details::{join, new_team},
    icons,
    links::web_link,
    nav::{self, Pane, nav, open_details, open_pane, open_thread},
    search,
    settings::parts::feature_hold,
    shortcuts,
    store::{self, Key},
    talk::{self, Talk, UNNAMED, arranged},
    team::{self, Team, TeamRole, teams},
    theme::{ActivePalette as _, MEDIUM, SEMIBOLD, bot_focus},
    ui::{Held as _, IconName, confirm, failure, focus_soon, icon, icon_button, menu_icon},
    updates::{self, State},
    window::{STRIP, toggle_at},
};

/// Past a round button at the right, so that its icon ends where the rows' words
/// do.
const EDGE: Pixels = px(11.);

pub struct Sidebar {
    /// The thread being renamed, with the name as it is written.
    renaming: Option<(SharedString, Entity<InputState>, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

/// The threads as the sidebar has them, for the keys that go between them.
pub fn order(cx: &mut App) -> Vec<SharedString> {
    let Some(threads) = store::threads(cx) else {
        return Vec::new();
    };
    let mut ids = vec![SharedString::from(threads.bot.main.clone())];
    ids.extend(
        arranged(&threads)
            .into_iter()
            .map(|thread| thread.id.into()),
    );
    let teams = teams(cx);
    ids.extend(
        teams
            .iter()
            .flat_map(|teams| teams.iter())
            .map(|team| team.chat.id.clone().into()),
    );
    ids
}

/// What deleting a thread or leaving a team bot asks first.
fn removal(talk: &Talk) -> (&'static str, String, Option<SharedString>) {
    let title = &talk.title;
    match &talk.team {
        None => (
            "Delete",
            format!("Delete {title}?"),
            Some("Its conversation, routines and files go with it.".into()),
        ),
        Some(Team { gone: true, .. }) => ("Remove", format!("Remove {title}?"), None),
        Some(Team {
            role: TeamRole::Owner,
            ..
        }) => (
            "Delete",
            format!("Delete {title}?"),
            Some("It's deleted for everyone, and everyone's chats with it.".into()),
        ),
        Some(_) => (
            "Leave",
            format!("Leave {title}?"),
            Some("Your chat with it is deleted.".into()),
        ),
    }
}

fn remove(talk: &Talk, window: &mut Window, cx: &mut App) {
    let (action, title, detail) = removal(talk);
    let answered = confirm(title, detail, action, true, window, cx);
    let id = talk.id.clone();
    let list = if talk.team.is_some() {
        team::key()
    } else {
        Key::Threads
    };
    cx.spawn(async move |cx| {
        if answered.await == Ok(true) {
            cx.update(|cx| {
                let args = json!({ "threadId": &*id });
                store::send(command("thread.delete", args), Some(list), cx);
            });
        }
    })
    .detach();
}

/// Changes what the user sets of a thread.
pub fn update(talk: &Talk, mut change: Value, cx: &mut App) {
    change["threadId"] = json!(&*talk.id);
    let list = if talk.team.is_some() {
        team::key()
    } else {
        Key::Threads
    };
    store::send(command("thread.update", change), Some(list), cx);
}

/// What can be done with a thread, from its row or over its conversation.
pub fn menu(talk: &Talk, menu: PopupMenu, cx: &App) -> PopupMenu {
    let pinned = talk.thread.pinned_at.is_some();
    let own = talk.team.is_none();
    let with = |run: fn(&Talk, &mut Window, &mut App)| {
        let talk = talk.clone();
        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            run(&talk, window, cx);
        }
    };
    let menu = menu.min_w(px(170.));
    let menu = if talk.main {
        menu
    } else {
        menu.item(
            PopupMenuItem::new(if pinned { "Unpin" } else { "Pin" })
                .icon(menu_icon(if pinned {
                    IconName::PinOff
                } else {
                    IconName::Pin
                }))
                .on_click(with(|talk, _, cx| {
                    let pinned = talk.thread.pinned_at.is_none();
                    update(talk, json!({ "pinned": pinned }), cx);
                })),
        )
        .when(own, |menu| {
            menu.item(
                PopupMenuItem::new("Rename")
                    .icon(menu_icon(IconName::Pencil))
                    .on_click(with(|talk, _, cx| nav::rename(talk.id.clone(), cx))),
            )
            .item(
                PopupMenuItem::new("Change icon")
                    .icon(menu_icon(icons::of(&talk.thread)))
                    .disabled(cards::hold("icons", talk, &hosts(cx)).is_some())
                    .on_click(with(icons::open)),
            )
        })
    };
    let news = unread(&talk.thread, cx);
    let id = talk.id.clone();
    let menu = menu
        .item(
            PopupMenuItem::new(if news {
                "Mark as read"
            } else {
                "Mark as unread"
            })
            .icon(menu_icon(IconName::MailOpen))
            .disabled(talk.thread.last.is_none())
            .on_click(move |_, _, cx| {
                let Some(talk) = talk::talk(&id, cx) else {
                    return;
                };
                if news {
                    mark_read(&talk.thread, cx);
                } else {
                    mark_unread(&talk.thread, cx);
                }
                store::store(cx).update(cx, |_, cx| cx.notify());
            }),
        )
        .item(
            PopupMenuItem::new("Copy link")
                .icon(menu_icon(IconName::Link))
                .on_click(with(|talk, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(web_link(&talk.id)));
                })),
        );
    if talk.main {
        menu.item(
            PopupMenuItem::new("Details")
                .icon(menu_icon(IconName::PanelRight))
                .on_click(with(|talk, _, cx| {
                    open_thread(talk.id.clone(), cx);
                    open_details(None, cx);
                })),
        )
    } else {
        menu.separator().item(
            PopupMenuItem::new(removal(talk).0)
                .icon(menu_icon(IconName::Trash))
                .danger()
                .on_click(with(remove)),
        )
    }
}

impl Sidebar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            renaming: None,
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe_in(&nav(cx), window, |this, nav, window, cx| {
                    let asked = nav.update(cx, |nav, _| nav.renaming.take());
                    if let Some(talk) = asked.and_then(|id| talk::talk(&id, cx)) {
                        this.rename(&talk, window, cx);
                    }
                    cx.notify();
                }),
                cx.observe(&updates::updates(cx), |_, _, cx| cx.notify()),
            ],
        }
    }

    fn rename(&mut self, talk: &Talk, window: &mut Window, cx: &mut Context<Self>) {
        let title = talk.thread.title.clone().unwrap_or_default();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(UNNAMED)
                .default_value(title.clone())
        });
        let done = cx.subscribe(&field, {
            let talk = talk.clone();
            move |this, field, event, cx| {
                if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    return;
                }
                // Once, though the field loses the focus as it goes.
                if this.renaming.take().is_none() {
                    return;
                }
                let name = field.read(cx).value().trim().to_owned();
                if !name.is_empty() && name != title {
                    store::patch::<multibot_client::protocol::Threads>(
                        &Key::Threads,
                        cx,
                        |threads| {
                            for thread in &mut threads.threads {
                                if *thread.id == *talk.id {
                                    thread.title = Some(name.clone());
                                }
                            }
                        },
                    );
                    update(&talk, json!({ "title": name }), cx);
                }
                cx.notify();
            }
        });
        // Once the menu that asked for it has given the focus back.
        focus_soon(field.focus_handle(cx), window);
        self.renaming = Some((talk.id.clone(), field, done));
        cx.notify();
    }

    /// One thread: its name, and at its end that it waits for the user, is at
    /// work or said something new. Those that are someone, the bot itself and
    /// the team bots, show their face, and the others their icon.
    fn row(&self, talk: &Talk, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.palette();
        // What the conversation on screen says is seen as it comes; marked
        // unread by the user, it stays so until they come back to it.
        let marked = crate::kept::kept(cx)
            .seen
            .get(&*talk.id)
            .is_some_and(|seen| seen.id.is_none());
        let news = unread(&talk.thread, cx) && (!on || marked);
        let mut asks = waits(&talk.thread);
        match talk.team.as_ref().map_or(0, Team::to_review) {
            0 => {}
            1 => asks.push("A suggestion waits for your review".into()),
            many => asks.push(format!("{many} suggestions wait for your review")),
        }
        let dot = |color| div().flex_shrink_0().size(px(8.)).rounded_full().bg(color);
        let (mark, hint) = if !asks.is_empty() {
            (
                Some(dot(colors.amber).into_any_element()),
                Some(asks.join("\n")),
            )
        } else if let Some(working) = &talk.thread.working {
            let spinner = Spinner::new().with_size(px(12.)).color(colors.text_muted);
            (Some(spinner.into_any_element()), Some(working.clone()))
        } else if news {
            (Some(dot(bot_focus(talk.hue, cx)).into_any_element()), None)
        } else {
            (None, None)
        };
        let renaming = self
            .renaming
            .as_ref()
            .filter(|(id, ..)| *id == talk.id)
            .map(|(_, field, _)| field.clone());
        let faced = talk.main || talk.team.is_some();
        let row = line(format!("row-{}", talk.id), on, cx)
            .child(if faced {
                talk.avatar("face", 20.).into_any_element()
            } else {
                h_flex()
                    .flex_shrink_0()
                    .size(px(20.))
                    .justify_center()
                    .text_color(colors.text_secondary)
                    .child(icon(icons::of(&talk.thread)))
                    .into_any_element()
            })
            .child(match renaming {
                Some(field) => Input::new(&field)
                    .appearance(false)
                    .p_0()
                    .h(px(20.))
                    .flex_1()
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(news, |name| name.font_weight(SEMIBOLD))
                    .child(talk.title.clone())
                    .into_any_element(),
            })
            .children(mark)
            .when_some(hint, |row, hint| {
                row.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            })
            .on_click({
                let id = talk.id.clone();
                move |_, _, cx| open_thread(id.clone(), cx)
            });
        div()
            .id(SharedString::from(format!("slot-{}", talk.id)))
            .child(row)
            .context_menu({
                let talk = talk.clone();
                move |shown, _, cx| menu(&talk, shown, cx)
            })
            // Or the row's hint shows over its menu.
            .occlude(true)
            .into_any_element()
    }

    /// Makes a team bot, or joins one of someone else's.
    fn add_team(cx: &App) -> AnyElement {
        let add = icon_button("add-team", IconName::Plus, "Add a team bot");
        let hold = store::state(cx).and_then(|state| feature_hold("team", &state));
        if hold.is_some() {
            return add.held(hold).into_any_element();
        }
        add.dropdown_menu_with_anchor(gpui::Anchor::TopRight, |menu, _, _| {
            menu.item(
                PopupMenuItem::new("New team bot")
                    .icon(menu_icon(IconName::Users))
                    .on_click(|_, window, cx| new_team::open(window, cx)),
            )
            .item(
                PopupMenuItem::new("Join a team bot")
                    .icon(menu_icon(IconName::Link))
                    .on_click(|_, window, cx| join::open(window, cx)),
            )
        })
        .into_any_element()
    }

    fn user(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = store::state(cx).unwrap_or_default();
        let name = state.user.clone();
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let colors = cx.palette();
        let server = state.hosts.first().is_some_and(|host| host.serves);
        let model = state.hosts.first().is_some_and(|host| host.model.is_some());
        let (chatgpt, grok) = (state.chatgpt.signed_in, state.grok.signed_in);
        Button::new("user")
            .ghost()
            .w_full()
            .h(px(40.))
            .px(px(10.))
            .rounded(px(10.))
            .accessibility_label(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .size(px(28.))
                            .justify_center()
                            .rounded_full()
                            .bg(colors.tint(0.12))
                            .font_weight(MEDIUM)
                            .child(initial),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .line_height(px(16.))
                            .child(div().w_full().truncate().text_left().child(name))
                            .when(server && !model, |text| {
                                text.child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_left()
                                        .text_size(px(12.))
                                        .text_color(colors.amber)
                                        .child("Connect a model"),
                                )
                            }),
                    ),
            )
            .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                let item = |label: &str, name: IconName| {
                    PopupMenuItem::new(label.to_owned()).icon(menu_icon(name))
                };
                menu.min_w(px(220.))
                    .item(
                        item("Settings", IconName::Settings)
                            .on_click(|_, _, cx| open_pane(Pane::Settings, cx)),
                    )
                    .item(
                        item("Keyboard shortcuts", IconName::Keyboard)
                            .on_click(|_, window, cx| shortcuts::show(window, cx)),
                    )
                    .item(
                        item("Report a problem", IconName::Bug)
                            .on_click(|_, _, cx| cx.open_url(crate::REPORT)),
                    )
                    .when(server && !(chatgpt || grok), |menu| {
                        menu.separator().item(
                            item("Connect a model", IconName::LogIn)
                                .on_click(|_, _, cx| open_pane(Pane::Settings, cx)),
                        )
                    })
                    .when(server && (chatgpt || grok), |menu| {
                        menu.separator()
                            .when(chatgpt, |menu| {
                                menu.item(
                                    item("Sign out of ChatGPT", IconName::LogOut)
                                        .danger()
                                        .on_click(|_, _, cx| store::tell("signOut", json!([]), cx)),
                                )
                            })
                            .when(grok, |menu| {
                                menu.item(
                                    item("Sign out of Grok", IconName::LogOut)
                                        .danger()
                                        .on_click(|_, _, cx| {
                                            store::tell("signOutGrok", json!([]), cx)
                                        }),
                                )
                            })
                    })
            })
    }
}

/// A line of the sidebar, lit where the user is.
fn line(id: impl Into<SharedString>, on: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.palette();
    h_flex()
        .id(id.into())
        .w_full()
        .h(px(32.))
        .gap(px(10.))
        .px(px(10.))
        .rounded(px(8.))
        .when(on, |line| line.bg(colors.tint(0.09)))
        .when(!on, |line| line.hover(|line| line.bg(colors.tint(0.05))))
}

/// What the lines under it are, and the way to add one.
fn heading(name: &'static str, add: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .justify_between()
        .pl(px(10.))
        .pr(px(5.))
        .pt(px(16.))
        .pb(px(2.))
        .text_size(px(12.))
        .text_color(cx.palette().text_secondary)
        .child(name)
        .child(add)
}

/// An update on its way or waiting for the user, if any.
fn newer(cx: &App) -> Option<AnyElement> {
    let colors = cx.palette();
    let row = |name: IconName| {
        h_flex()
            .w_full()
            .gap(px(8.))
            .child(icon(name).text_color(colors.text_secondary))
    };
    match updates::state(cx) {
        State::Downloading(part) => Some(
            row(IconName::ArrowDown)
                .h(px(34.))
                .px(px(10.))
                .text_color(colors.text_secondary)
                .child(div().flex_1().child("Downloading update"))
                .child(format!("{:.0}%", part * 100.))
                .into_any_element(),
        ),
        State::Ready(ready) => Some(
            Button::new("update")
                .ghost()
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .rounded(px(10.))
                .tooltip(format!("Install Multibot {}", ready.version))
                .child(row(IconName::RefreshCw).child("Restart to update"))
                .on_click(|_, _, cx| updates::install(cx))
                .into_any_element(),
        ),
        _ => None,
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let place = nav(cx);
        let pane = place.read(cx).pane;
        let current = talk::current(cx);
        let on = |id: &str| pane.is_none() && current.as_ref().is_some_and(|talk| *talk.id == *id);
        let threads = store::threads(cx);
        let failed = store::failure(&Key::Threads, cx);
        let ids: Vec<_> = threads
            .iter()
            .flat_map(|threads| arranged(threads))
            .map(|thread| thread.id)
            .collect();
        let main = threads
            .as_ref()
            .and_then(|threads| talk::talk(&threads.bot.main, cx));
        let main = main.map(|talk| self.row(&talk, on(&talk.id), cx));
        let mut rows = Vec::new();
        if let Some(starting) = current.as_ref().filter(|talk| talk.starts) {
            rows.push(self.row(starting, pane.is_none(), cx));
        }
        for id in &ids {
            if let Some(talk) = talk::talk(id, cx) {
                rows.push(self.row(&talk, on(id), cx));
            }
        }
        let teams = teams(cx);
        let mut team_rows = Vec::new();
        for team in teams.iter().flat_map(|teams| teams.iter()) {
            if let Some(talk) = talk::talk(&team.chat.id, cx) {
                team_rows.push(self.row(&talk, on(&team.chat.id), cx));
            }
        }
        let round = |button: Button| button.size(px(30.)).rounded(px(15.));
        let page = |id: &'static str, mark: IconName, label: &'static str, to: Pane| {
            round(icon_button(id, mark, label))
                .selected(pane == Some(to))
                .on_click(move |_, _, cx| open_pane(to, cx))
        };
        let step = |back: bool| {
            let (id, mark, label, none) = if back {
                (
                    "back",
                    IconName::ChevronLeft,
                    "Back",
                    "Nothing to go back to",
                )
            } else {
                (
                    "forward",
                    IconName::ChevronRight,
                    "Forward",
                    "Nothing to go forward to",
                )
            };
            round(icon_button(id, mark, label))
                .occlude()
                .on_click(move |_, window, cx| {
                    let action: Box<dyn Action> = if back {
                        Box::new(shortcuts::Back)
                    } else {
                        Box::new(shortcuts::Forward)
                    };
                    window.dispatch_action(action, cx);
                })
                .held((!nav::revisits(back, cx)).then_some(none))
        };
        v_flex()
            .size_full()
            .bg(colors.background_2)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(STRIP)
                    // Past the button that closes it, which the window has.
                    .pl(px(toggle_at(window) + 32.))
                    .gap(px(2.))
                    .child(
                        round(icon_button(
                            "search",
                            IconName::Search,
                            format!("Search  {}", shortcuts::label("secondary-k", cx)),
                        ))
                        .occlude()
                        .on_click(|_, window, cx| search::toggle(window, cx)),
                    )
                    .child(step(true))
                    .child(step(false)),
            )
            .child(
                v_flex()
                    .id("threads")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(12.))
                    .gap(px(1.))
                    .children(failed.map(|why| {
                        failure(
                            "threads-retry",
                            why,
                            |_, cx| store::refresh(&Key::Threads, cx),
                            cx,
                        )
                        .p(px(8.))
                    }))
                    .children(main)
                    .child(heading(
                        "Threads",
                        icon_button("new-thread", IconName::Plus, "New thread")
                            .on_click(|_, _, cx| nav::new_thread(cx)),
                        cx,
                    ))
                    .children(rows)
                    .child(heading("Team bots", Self::add_team(cx), cx))
                    .children(team_rows),
            )
            .children(newer(cx).map(|update| div().flex_shrink_0().px(px(8.)).child(update)))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .py(px(8.))
                    .pl(px(8.))
                    .pr(EDGE)
                    // Its menu's own box takes no width of the button's.
                    .child(div().flex_1().min_w_0().child(self.user(cx)))
                    .child(page(
                        "library",
                        IconName::LibraryBig,
                        "Library",
                        Pane::Library,
                    ))
                    .child(page(
                        "plugins",
                        IconName::Grid2x2Plus,
                        "Plugins",
                        Pane::Plugins,
                    ))
                    .child(page(
                        "settings",
                        IconName::Settings,
                        "Settings",
                        Pane::Settings,
                    )),
            )
    }
}
