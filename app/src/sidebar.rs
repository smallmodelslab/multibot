//! The threads down the window's left: the bot itself, whose main thread is
//! always there, then the others, then the team bots, and the user with their
//! menu, the library, plugins and settings.

use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, WindowControlArea, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::command;
use serde_json::{Value, json};

use crate::{
    attention::{mark_unread, unread, waits},
    details::{join, new_team},
    nav::{self, Pane, nav, open_details, open_pane, open_thread},
    search,
    settings::parts::feature_hold,
    shortcuts,
    store::{self, Key},
    talk::{self, Talk, UNNAMED, arranged},
    team::{self, Team, TeamRole, teams},
    theme::{ActivePalette as _, DISPLAY, MEDIUM, SEMIBOLD, bot_color},
    time::{list_time, now},
    ui::{Held as _, IconName, confirm, failure, icon, icon_button},
    updates::{self, State},
    words::thread_preview,
};

pub struct Sidebar {
    /// The thread being renamed, with the name as it is written.
    renaming: Option<(SharedString, Entity<InputState>, Subscription)>,
    _subscriptions: Vec<Subscription>,
    /// Keeps the times in it right.
    _ticking: Task<()>,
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
pub fn removal(talk: &Talk) -> (&'static str, String, Option<SharedString>) {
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

pub fn remove(talk: &Talk, window: &mut Window, cx: &mut App) {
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

impl Sidebar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            renaming: None,
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&nav(cx), |_, _, cx| cx.notify()),
                cx.observe(&updates::updates(cx), |_, _, cx| cx.notify()),
            ],
            _ticking: cx.spawn(async |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }),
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
        field.update(cx, |field, cx| field.focus(window, cx));
        self.renaming = Some((talk.id.clone(), field, done));
        cx.notify();
    }

    fn menu(this: &Entity<Self>, talk: &Talk, menu: PopupMenu) -> PopupMenu {
        let pinned = talk.thread.pinned_at.is_some();
        let own = talk.team.is_none();
        let with = |run: fn(&Entity<Self>, &Talk, &mut Window, &mut App)| {
            let (this, talk) = (this.clone(), talk.clone());
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                run(&this, &talk, window, cx);
            }
        };
        let menu = menu.min_w(px(170.));
        let menu = if talk.main {
            menu
        } else {
            menu.item(
                PopupMenuItem::new(if pinned { "Unpin" } else { "Pin" })
                    .icon(icon(if pinned {
                        IconName::PinOff
                    } else {
                        IconName::Pin
                    }))
                    .on_click(with(|_, talk, _, cx| {
                        let pinned = talk.thread.pinned_at.is_none();
                        update(talk, json!({ "pinned": pinned }), cx);
                    })),
            )
            .when(own, |menu| {
                menu.item(
                    PopupMenuItem::new("Rename")
                        .icon(icon(IconName::Pencil))
                        .on_click(with(|this, talk, window, cx| {
                            this.update(cx, |this, cx| this.rename(talk, window, cx));
                        })),
                )
            })
        };
        let menu = menu.item(
            PopupMenuItem::new("Mark as unread")
                .icon(icon(IconName::MailOpen))
                .disabled(talk.thread.last.is_none())
                .on_click(with(|_, talk, _, cx| {
                    mark_unread(&talk.thread, cx);
                    store::store(cx).update(cx, |_, cx| cx.notify());
                })),
        );
        if talk.main {
            menu.item(
                PopupMenuItem::new("Details")
                    .icon(icon(IconName::PanelRight))
                    .on_click(with(|_, talk, _, cx| {
                        open_thread(talk.id.clone(), cx);
                        open_details(None, cx);
                    })),
            )
        } else {
            menu.separator().item(
                PopupMenuItem::new(removal(talk).0)
                    .icon(icon(IconName::Trash))
                    .danger()
                    .on_click(with(|_, talk, window, cx| remove(talk, window, cx))),
            )
        }
    }

    /// What it asks of the user, then what it is doing, in place of what it
    /// last said.
    fn line(talk: &Talk, cx: &App) -> (String, gpui::Hsla) {
        let colors = cx.palette();
        let reviews = talk.team.as_ref().map_or(0, Team::to_review);
        if let Some(asks) = waits(&talk.thread).into_iter().next() {
            (asks, colors.amber)
        } else if reviews > 0 {
            let things = if reviews == 1 {
                "suggestion"
            } else {
                "suggestions"
            };
            (format!("{reviews} {things} to review"), colors.amber)
        } else if let Some(working) = &talk.thread.working {
            (working.clone(), colors.text_secondary)
        } else {
            (thread_preview(&talk.thread), colors.text_muted)
        }
    }

    /// One thread: its name and when it last spoke, over its last words. Those
    /// that are someone, the bot itself and the team bots, show their face.
    fn row(
        &self,
        talk: &Talk,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.palette();
        // What the conversation on screen says is seen as it comes; marked
        // unread by the user, it stays so until they come back to it.
        let marked = crate::kept::kept(cx)
            .seen
            .get(&*talk.id)
            .is_some_and(|seen| seen.id.is_none());
        let news = unread(&talk.thread, cx) && (!on || marked);
        let (line, color) = Self::line(talk, cx);
        let faced = talk.main || talk.team.is_some();
        let renaming = self
            .renaming
            .as_ref()
            .filter(|(id, ..)| *id == talk.id)
            .map(|(_, field, _)| field.clone());
        let time = talk
            .thread
            .last
            .as_ref()
            .map(|last| list_time(last.at, now()));
        let this = cx.entity();
        let row = h_flex()
            .id(SharedString::from(format!("row-{}", talk.id)))
            .w_full()
            .gap(px(10.))
            .px(px(10.))
            .py(px(if faced { 8. } else { 6. }))
            .rounded(px(10.))
            .when(on, |row| row.bg(colors.tint(0.09)))
            .when(!on, |row| row.hover(|row| row.bg(colors.tint(0.05))))
            .when(faced, |row| {
                let size = if talk.main { 40. } else { 32. };
                row.child(talk.avatar("face", size).into_any_element())
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(match renaming {
                        Some(field) => Input::new(&field)
                            .appearance(false)
                            .p_0()
                            .h(px(20.))
                            .text_size(px(13.))
                            .into_any_element(),
                        None => h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(talk.main, |name| {
                                        name.font_family(DISPLAY).text_size(px(15.))
                                    })
                                    .font_weight(if news { SEMIBOLD } else { MEDIUM })
                                    .child(talk.title.clone()),
                            )
                            .children(time.map(|time| {
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(colors.text_muted)
                                    .child(time)
                            }))
                            .into_any_element(),
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .h(px(18.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(color)
                                    .child(line),
                            )
                            .when(news, |line| {
                                line.child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(8.))
                                        .rounded_full()
                                        .bg(bot_color(talk.hue)),
                                )
                            }),
                    ),
            )
            .on_click({
                let id = talk.id.clone();
                move |_, _, cx| open_thread(id.clone(), cx)
            });
        let _ = window;
        div()
            .id(SharedString::from(format!("slot-{}", talk.id)))
            .child(row)
            .context_menu({
                let talk = talk.clone();
                move |menu, _, _| Self::menu(&this, &talk, menu)
            })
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
                    .icon(icon(IconName::Users))
                    .on_click(|_, window, cx| new_team::open(window, cx)),
            )
            .item(
                PopupMenuItem::new("Join a team bot")
                    .icon(icon(IconName::Link))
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
        let server = state.hosts.first().is_some_and(|host| host.server);
        let model = state.hosts.first().is_some_and(|host| host.model.is_some());
        let (chatgpt, grok) = (state.chatgpt.signed_in, state.grok.signed_in);
        Button::new("user")
            .ghost()
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .px(px(6.))
            .rounded(px(10.))
            .accessibility_label(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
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
                            .child(div().w_full().truncate().text_left().child(name))
                            .when(server && !model, |text| {
                                text.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(colors.amber)
                                        .child("Connect a model"),
                                )
                            }),
                    ),
            )
            .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                let item = |label: &str, name: IconName| {
                    PopupMenuItem::new(label.to_owned()).icon(icon(name))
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

/// An update on its way or waiting for the user, if any.
fn newer(cx: &App) -> Option<AnyElement> {
    let colors = cx.palette();
    let row = |name: IconName| {
        h_flex()
            .w_full()
            .gap_2()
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
        let main = main.map(|talk| self.row(&talk, on(&talk.id), window, cx));
        let mut rows = Vec::new();
        if let Some(starting) = current.as_ref().filter(|talk| talk.starts) {
            rows.push(self.row(starting, pane.is_none(), window, cx));
        }
        for id in &ids {
            if let Some(talk) = talk::talk(id, cx) {
                rows.push(self.row(&talk, on(id), window, cx));
            }
        }
        let teams = teams(cx);
        let mut team_rows = Vec::new();
        for team in teams.iter().flat_map(|teams| teams.iter()) {
            if let Some(talk) = talk::talk(&team.chat.id, cx) {
                team_rows.push(self.row(&talk, on(&team.chat.id), window, cx));
            }
        }
        let round = |button: Button| button.size(px(30.)).rounded(px(15.));
        let at = |button: Button, to: Pane| {
            round(button)
                .selected(pane == Some(to))
                .on_click(move |_, _, cx| open_pane(to, cx))
        };
        v_flex()
            .size_full()
            .bg(colors.background_2)
            .child(
                h_flex()
                    .window_control_area(WindowControlArea::Drag)
                    .flex_shrink_0()
                    .h(px(48.))
                    .px_2()
                    .gap(px(6.))
                    .justify_end()
                    .child(
                        round(icon_button(
                            "search",
                            IconName::Search,
                            format!("Search  {}", shortcuts::label("secondary-k", cx)),
                        ))
                        .on_click(|_, window, cx| search::toggle(window, cx)),
                    )
                    .child(
                        round(icon_button("new-thread", IconName::SquarePen, "New thread"))
                            .on_click(|_, _, cx| nav::new_thread(cx)),
                    ),
            )
            .child(
                v_flex()
                    .id("threads")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_3()
                    .gap(px(1.))
                    .children(failed.map(|why| {
                        failure(
                            "threads-retry",
                            why,
                            |_, cx| store::refresh(&Key::Threads, cx),
                            cx,
                        )
                        .p_2()
                    }))
                    .children(main)
                    .when(!rows.is_empty(), |list| list.child(div().h(px(8.))))
                    .children(rows)
                    .child(
                        h_flex()
                            .justify_between()
                            .pl(px(10.))
                            .pr(px(4.))
                            .pt(px(14.))
                            .pb(px(2.))
                            .text_size(px(12.))
                            .font_weight(SEMIBOLD)
                            .text_color(colors.text_secondary)
                            .child("Team bots")
                            .child(Self::add_team(cx)),
                    )
                    .children(team_rows),
            )
            .children(newer(cx).map(|update| div().flex_shrink_0().px_2().child(update)))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(2.))
                    .p_2()
                    .child(self.user(cx))
                    .child(at(
                        icon_button("library", IconName::LibraryBig, "Library"),
                        Pane::Library,
                    ))
                    .child(at(
                        icon_button("plugins", IconName::Grid2x2Plus, "Plugins"),
                        Pane::Plugins,
                    ))
                    .child(at(
                        icon_button("settings", IconName::Settings, "Settings"),
                        Pane::Settings,
                    )),
            )
    }
}
