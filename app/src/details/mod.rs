//! A thread's details, beside its conversation: the computer it runs on, its
//! library, and what the user sets of it; or a team bot's, with who shares it
//! and what it learned.

mod computer;
mod field;
pub mod join;
mod knowledge;
pub mod look;
pub mod new_team;
mod routines;
mod share;
mod shared_copy;
mod team;
mod webhook;
pub mod whiteboard;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, Div, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::input::{InputMode, TextareaMode};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::{RunsOn, Thread, ThreadDetail, Threads};
use serde_json::{Value, json};

use self::{field::Field, team::KeyField, whiteboard::Preview};
use crate::{
    flags::{self, Flag},
    library::Library,
    nav::{Tab, go, nav},
    notifications,
    settings::parts::{feature_hold, switch},
    sidebar,
    store::{self, Key},
    talk::{self, Talk, UNNAMED},
    theme::{ActivePalette as _, DISPLAY, MEDIUM, bot_focus},
    ui::{Held as _, boxed, fade, failure, muted, pill, quiet_button, row, section, strong},
    window::STRIP,
};

pub const WIDTH: f32 = 340.;

/// What stands at its sides.
pub const SIDE: f32 = 20.;

/// How long what was just gone to is lit.
const LIT_MS: u64 = 1600;

/// A team bot's name and instructions are as long as its server takes.
const LONGEST_NAME: usize = 40;
const LONGEST_INSTRUCTIONS: usize = 20_000;

fn instructions_hold(words: &str) -> Option<&'static str> {
    (words.trim().encode_utf16().count() > LONGEST_INSTRUCTIONS)
        .then_some("Shorten the instructions to 20,000 characters or fewer")
}

/// A team bot's owner can leave the panel while shortening the instructions.
#[derive(Default)]
struct Unsent(HashMap<String, String>);
impl gpui::Global for Unsent {}

pub struct Details {
    talk: Talk,
    title: Field<InputMode>,
    instructions: Field<TextareaMode>,
    /// For a team bot's owner.
    key: Option<Entity<KeyField>>,
    /// Made once their tab is shown.
    whiteboard: Option<Entity<Preview>>,
    library: Option<Entity<Library>>,
    scroll: ScrollHandle,
    /// What was just gone to, and whether it is yet to be scrolled to.
    lit: Option<(SharedString, Instant)>,
    seeks: bool,
    /// How often its face was poked.
    pokes: usize,
    _subscriptions: Vec<Subscription>,
}

/// Changes what the user sets of a thread at once, while the servers keep it.
fn change(talk: &Talk, change: Value, ahead: impl FnOnce(&mut Thread), cx: &mut App) {
    store::patch::<Threads>(&Key::Threads, cx, |threads| {
        if let Some(thread) = threads.threads.iter_mut().find(|each| *each.id == *talk.id) {
            ahead(thread);
        }
    });
    sidebar::update(talk, change, cx);
}

/// Something of a computer's, such as an address or a command.
fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .truncate()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(12.))
        .child(text.into())
}

/// Around what the user writes of a thread.
pub(super) fn writable(cx: &App) -> Div {
    let colors = cx.palette();
    div()
        .border_1()
        .border_color(colors.border)
        .rounded(px(10.))
        .hover(|field| field.border_color(colors.border_strong))
}

fn tabs(talk: &Talk) -> Vec<(Tab, &'static str)> {
    match &talk.team {
        None if talk.starts => Vec::new(),
        None => vec![
            (Tab::Computer, "Computer"),
            (Tab::Library, "Library"),
            (Tab::Settings, "Settings"),
        ],
        Some(team) if team.gone => Vec::new(),
        Some(team) => {
            let mut tabs = vec![(Tab::Settings, "Settings"), (Tab::Library, "Library")];
            if team.owned() {
                tabs.push((Tab::Knowledge, "Knowledge"));
            }
            tabs
        }
    }
}

fn name(talk: &Talk) -> String {
    match &talk.team {
        Some(team) => team.name.clone(),
        None => talk.thread.title.clone().unwrap_or_default(),
    }
}

fn instructions(talk: &Talk) -> String {
    match &talk.team {
        Some(team) => team.instructions.clone().unwrap_or_default(),
        None => talk.thread.instructions.clone(),
    }
}

impl Details {
    pub fn new(talk: Talk, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shared = talk.team.is_some();
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(UNNAMED)
                .validate(move |name, _| !shared || name.encode_utf16().count() <= LONGEST_NAME)
                .default_value(name(&talk))
        });
        let draft = talk
            .team
            .as_ref()
            .filter(|team| team.owned())
            .and_then(|team| cx.default_global::<Unsent>().0.remove(&team.id));
        let instructions_field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder("What's it for?")
                .default_value(draft.unwrap_or_else(|| instructions(&talk)))
        });
        let subscriptions = vec![
            cx.observe_in(&store::store(cx), window, |this, _, window, cx| {
                this.take(window, cx);
                this.reveal(cx);
                cx.notify();
            }),
            cx.observe(&nav(cx), |this, _, cx| {
                this.reveal(cx);
                cx.notify();
            }),
            cx.subscribe_in(&title, window, |this, _, event, window, cx| match event {
                // Leaving it saves it.
                InputEvent::PressEnter { .. } => window.blur(cx),
                InputEvent::Blur => {
                    this.keep(cx);
                    this.title.settle(window, cx);
                }
                _ => {}
            }),
            cx.subscribe(&instructions_field, |this, _, event, cx| match event {
                InputEvent::Blur => this.keep(cx),
                InputEvent::Change if this.talk.team.is_some() => cx.notify(),
                _ => {}
            }),
            // The panel may close while one is still being written.
            cx.on_release(|this, cx| {
                this.keep(cx);
                if let Some(team) = this.talk.team.as_ref().filter(|team| team.owned())
                    && this.instructions_hold(cx).is_some()
                {
                    let draft = this.instructions.state.read(cx).value().to_string();
                    cx.default_global::<Unsent>()
                        .0
                        .insert(team.id.clone(), draft);
                }
            }),
        ];
        let key = talk
            .team
            .as_ref()
            .filter(|team| team.owned())
            .map(|team| cx.new(|cx| KeyField::new(team.id.clone(), window, cx)));
        let mut this = Self {
            title: Field::new(title, &name(&talk)),
            instructions: Field::new(instructions_field, &instructions(&talk)),
            talk,
            key,
            whiteboard: None,
            library: None,
            scroll: ScrollHandle::new(),
            lit: None,
            seeks: false,
            pokes: 0,
            _subscriptions: subscriptions,
        };
        this.reveal(cx);
        this
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(talk) = talk::talk(&self.talk.id, cx) else {
            return;
        };
        self.title.take(&name(&talk), window, cx);
        // Those of a team bot that can't be reached now aren't known.
        if talk.team.as_ref().is_none_or(|team| !team.away) {
            self.instructions.take(&instructions(&talk), window, cx);
        }
        self.talk = talk;
    }

    fn instructions_hold(&self, cx: &App) -> Option<&'static str> {
        self.talk.team.as_ref()?;
        instructions_hold(&self.instructions.state.read(cx).value())
    }

    fn keep(&mut self, cx: &mut App) {
        let talk = self.talk.clone();
        if !talk.main
            && !talk.starts
            && !self.title.is_empty(cx)
            && let Some(title) = self.title.written(cx)
        {
            match &talk.team {
                Some(team) if team.owned() => {
                    let set = json!({ "name": title });
                    crate::team::change(team, set, |team| team.name = title, cx);
                }
                Some(_) => {}
                None => {
                    let set = json!({ "title": title });
                    change(&talk, set, |thread| thread.title = Some(title), cx);
                }
            }
        }
        if !talk.main
            && !talk.starts
            && self.instructions_hold(cx).is_none()
            && talk
                .team
                .as_ref()
                .is_none_or(|team| team.owned() && !team.away)
            && let Some(words) = self.instructions.written(cx)
        {
            let set = json!({ "instructions": words });
            match &talk.team {
                Some(team) => {
                    crate::team::change(team, set, |team| team.instructions = Some(words), cx);
                }
                None => change(&talk, set, |thread| thread.instructions = words, cx),
            }
        }
    }

    /// Goes to something of the thread opened from elsewhere, such as a
    /// routine that was searched for, once this shows it.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        let place = nav(cx);
        let Some(asked) = place.read(cx).reveal.clone() else {
            return;
        };
        let Some(detail) = store::thread(&self.talk.id, cx) else {
            return;
        };
        let known = match asked.split_once(':') {
            Some(("routine", id)) => detail.routines.iter().any(|each| each.id == id),
            _ => false,
        };
        if known {
            self.lit = Some((asked, Instant::now()));
            self.seeks = true;
            cx.defer(|cx| go(cx, |nav| nav.reveal = None));
        }
    }

    /// The light over what was just gone to, as it goes out.
    fn lit(&self, place: &str, cx: &App) -> Option<AnyElement> {
        let (_, at) = self
            .lit
            .as_ref()
            .filter(|(lit, at)| **lit == *place && at.elapsed() < Duration::from_millis(LIT_MS))?;
        let light = cx.palette().focus;
        Some(
            div()
                .absolute()
                .inset_0()
                .rounded(px(9.))
                .with_animation(
                    SharedString::from(format!("{place}-lit-{at:?}")),
                    Animation::new(Duration::from_millis(LIT_MS)),
                    move |mark, at| mark.bg(light.opacity(0.2 * (1. - at))),
                )
                .into_any_element(),
        )
    }

    /// Who answers, for one that is someone: the bot itself or a team bot.
    fn who(&self, cx: &mut Context<Self>) -> Div {
        let talk = &self.talk;
        let note = match &talk.team {
            Some(team) => Some(team.shared_with()),
            None => store::state(cx).and_then(|state| {
                let host = talk.host(&state)?;
                Some(if host.this {
                    "On this computer".into()
                } else {
                    format!("On {}", host.name)
                })
            }),
        };
        let pokes = self.pokes;
        let face = div().relative().child(talk.avatar("details-avatar", 72.));
        let face = if pokes == 0 {
            face.into_any_element()
        } else {
            face.with_animation(
                ("poke", pokes),
                Animation::new(Duration::from_millis(500)),
                |face, at| {
                    let hop = (at * std::f32::consts::TAU).sin() * (1. - at);
                    face.top(px(-7. * hop))
                },
            )
            .into_any_element()
        };
        let poke = format!("Poke {}", talk.name);
        v_flex()
            .items_center()
            .child(
                Button::new("poke")
                    .ghost()
                    .size(px(80.))
                    .rounded_full()
                    .tooltip(poke.clone())
                    .accessibility_label(poke)
                    .child(face)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pokes += 1;
                        cx.notify();
                    })),
            )
            .children(note.map(|note| muted(note, cx).mt(px(8.)).max_w_full().truncate()))
            .children(talk.team.as_ref().map(|team| {
                quiet_button("share", "Share")
                    .mt(px(12.))
                    .on_click({
                        let id = talk.id.clone();
                        move |_, window, cx| share::open(id.clone(), window, cx)
                    })
                    .held(share::hold(team))
            }))
    }

    /// What it is called, where the user can say.
    fn called(&self, cx: &App) -> Div {
        section("Name").child(
            writable(cx).child(
                Input::new(&self.title.state)
                    .aria_label("Name")
                    .appearance(false)
                    .px(px(12.))
                    .h(px(36.)),
            ),
        )
    }

    /// Where the thread runs: any of the user's servers, or the one they pick,
    /// where it waits while that is offline.
    fn runs_on(&self, cx: &App) -> Option<AnyElement> {
        let state = store::state(cx)?;
        let picked = self.talk.thread.runs_on.clone();
        if !flags::enabled(Flag::Cloud, cx) && state.cloud == "off" && picked.is_none() {
            return None;
        }
        let mut options = vec![(None, SharedString::from("Automatic"))];
        options.extend(state.hosts.iter().filter(|host| host.serves).map(|host| {
            let on = RunsOn {
                id: host.id.clone(),
                name: host.name.clone(),
            };
            let name = if host.this {
                format!("{} (this computer)", host.name)
            } else {
                host.name.clone()
            };
            (Some(on), name.into())
        }));
        let is = |on: &Option<RunsOn>| {
            on.as_ref().map(|on| &on.id) == picked.as_ref().map(|picked| &picked.id)
        };
        if let Some(away) = picked
            .clone()
            .filter(|_| !options.iter().any(|(on, _)| is(on)))
        {
            let name = format!("{} (offline)", away.name).into();
            options.push((Some(away), name));
        }
        // Not there to pick, though the user has it.
        let offline = state.cloud == "offline" && picked.is_none();
        let shown = options.iter().position(|(on, _)| is(on)).unwrap_or(0);
        let label = options[shown].1.clone();
        let talk = self.talk.clone();
        let button = Button::new("runs-on")
            .ghost()
            .small()
            .mr(px(-9.))
            .max_w(px(180.))
            .accessibility_label(format!("Runs on: {label}"))
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let menu = menu.min_w(px(170.));
                let menu = options
                    .iter()
                    .enumerate()
                    .fold(menu, |menu, (at, (on, name))| {
                        let (talk, on) = (talk.clone(), on.clone());
                        menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(at == shown)
                                .on_click(move |_, _, cx| {
                                    let set = json!({ "runsOn": on });
                                    let on = on.clone();
                                    change(&talk, set, |thread| thread.runs_on = on, cx);
                                }),
                        )
                    });
                menu.when(offline, |menu| {
                    menu.item(PopupMenuItem::new("Multibot Cloud (offline)").disabled(true))
                })
            });
        Some(
            boxed()
                .child(row(strong("Runs on")).child(button))
                .into_any_element(),
        )
    }

    /// What it is for, as the user writes it.
    fn purpose(&self, cx: &App) -> Div {
        if let Some(why) = self.talk.team.as_ref().and_then(|team| team.away_hold()) {
            return section("Instructions").child(muted(why, cx));
        }
        section("Instructions")
            .child(
                writable(cx).child(
                    Textarea::new(&self.instructions.state)
                        .aria_label("Instructions")
                        .appearance(false)
                        .px(px(2.))
                        .py(px(2.))
                        .text_size(px(13.))
                        .line_height(px(20.)),
                ),
            )
            .when_some(self.instructions_hold(cx), |section, why| {
                section.child(muted(why, cx).text_color(cx.palette().red))
            })
    }

    fn notifications(&self, cx: &mut App) -> Option<AnyElement> {
        let hold = feature_hold("notifications", &*store::state(cx)?);
        let id = self.talk.id.clone();
        let on = notifications::on(&id, cx);
        Some(
            section("Notifications")
                .child(
                    boxed().child(row(strong("When it answers or needs you")).child(switch(
                        "notifications",
                        "When it answers or needs you",
                        on,
                        hold,
                        move |on, _, cx| notifications::turn(&id, on, cx),
                    ))),
                )
                .into_any_element(),
        )
    }

    fn whiteboard(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.talk.id.clone();
        self.whiteboard
            .get_or_insert_with(|| cx.new(|cx| Preview::new(id, cx)))
            .clone()
            .into_any_element()
    }

    fn library(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = self.talk.id.clone();
        self.library
            .get_or_insert_with(|| cx.new(|cx| Library::of_thread(id, window, cx)))
            .clone()
            .into_any_element()
    }

    /// Everything of a tab, one part below the other, and which of them holds
    /// the routines.
    fn parts(
        &mut self,
        tab: Tab,
        detail: &ThreadDetail,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<usize>) {
        let talk = self.talk.clone();
        let mut parts = Vec::new();
        let mut routines_at = None;
        match tab {
            // It fills the panel, scrolling by itself.
            Tab::Library => {}
            Tab::Knowledge => {
                if let Some(team) = &talk.team {
                    parts.extend(knowledge::knowledge(team, cx));
                }
            }
            Tab::Computer => {
                parts.push(self.whiteboard(cx));
                parts.extend(computer::computer(&talk, cx));
                parts.extend(computer::commands(detail, cx));
            }
            Tab::Settings => {
                if talk.team.is_some() || talk.main {
                    parts.push(self.who(cx).into_any_element());
                }
                if talk.team.is_some() {
                    parts.push(self.whiteboard(cx));
                }
                let owned = talk.team.as_ref().filter(|team| team.owned());
                if owned.is_some() || talk.team.is_none() && !talk.main {
                    parts.push(self.called(cx).into_any_element());
                    parts.push(self.purpose(cx).into_any_element());
                }
                if let Some(team) = owned {
                    parts.push(team::look(team, cx));
                    parts.extend(self.key.clone().map(IntoElement::into_any_element));
                }
                if talk.team.is_none() {
                    parts.extend(self.runs_on(cx));
                }
                let lit = |place: &str| self.lit(place, cx);
                if let Some(routines) = routines::routines(&talk, detail, lit, cx) {
                    routines_at = Some(parts.len());
                    parts.push(routines.into_any_element());
                }
                if talk.team.is_none() {
                    parts.extend(self.notifications(cx));
                    parts.extend(
                        shared_copy::shared_copy(&talk.id, cx).map(IntoElement::into_any_element),
                    );
                } else {
                    parts.extend(computer::commands(detail, cx));
                }
            }
        }
        (parts, routines_at)
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let talk = self.talk.clone();
        let tabs = tabs(&talk);
        let asked = nav(cx).read(cx).tab;
        let at = tabs.iter().position(|(tab, _)| *tab == asked);
        // A tab the other kind of bot has shows its settings.
        let at = at.or_else(|| tabs.iter().position(|(tab, _)| *tab == Tab::Settings));
        let detail = at.and_then(|_| store::thread(&talk.id, cx));
        let key = Key::Thread(talk.id.clone());
        let library = at
            .filter(|at| tabs[*at].0 == Tab::Library)
            .map(|_| self.library(window, cx));
        let mut parts = Vec::new();
        if let (Some(at), Some(detail)) = (at.filter(|_| library.is_none()), &detail) {
            let (shown, routines_at) = self.parts(tabs[at].0, detail, cx);
            parts = shown;
            if std::mem::take(&mut self.seeks)
                && let Some(at) = routines_at
            {
                self.scroll.scroll_to_item(at);
            }
        } else if let Some(why) = store::failure(&key, cx).filter(|_| at.is_some()) {
            let again = move |_: &mut Window, cx: &mut App| store::refresh(&key, cx);
            parts.push(failure("details-again", why, again, cx).into_any_element());
        }
        if at.is_none() {
            parts.push(self.who(cx).into_any_element());
        }
        let reviews = talk.team.as_ref().is_some_and(|team| team.to_review() > 0);
        let bar = at.map(|at| {
            let shown = tabs[at].0;
            h_flex()
                .flex_shrink_0()
                .gap(px(4.))
                .px(px(SIDE))
                .pb(px(12.))
                .children(tabs.iter().map(|(tab, label)| {
                    let tab = *tab;
                    pill(label, tab == shown, cx)
                        .when(tab == Tab::Knowledge && reviews, |button| {
                            let news = bot_focus(talk.hue, cx);
                            button.child(div().size(px(6.)).rounded_full().bg(news))
                        })
                        .on_click(move |_, _, cx| go(cx, |nav| nav.tab = tab))
                }))
        });
        v_flex()
            .size_full()
            .bg(colors.background_1)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(STRIP)
                    .px(px(SIDE))
                    .font_family(DISPLAY)
                    .font_weight(MEDIUM)
                    .text_size(px(14.))
                    .child("Details"),
            )
            .children(bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(match library {
                        Some(library) => library,
                        None => v_flex()
                            .id("details-scroll")
                            .track_scroll(&self.scroll)
                            .size_full()
                            .overflow_y_scroll()
                            .px(px(SIDE))
                            .pt(px(8.))
                            .pb(px(24.))
                            .gap(px(24.))
                            .children(parts)
                            .into_any_element(),
                    })
                    // What scrolls goes under the tabs.
                    .child(fade(false, colors.background_1, 10., 0.)),
            )
    }
}
