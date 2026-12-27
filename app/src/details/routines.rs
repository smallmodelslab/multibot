//! What the bot set itself to do in a thread, each with what wakes it. The bot
//! writes them; the user switches each off and on here, and opens one to
//! manage it.

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogId,
    h_flex,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
    v_flex,
};
use multibot_client::protocol::{
    Narrowed, Routine, RoutineRun, Schedule, ThreadDetail, Trigger, Webhook, command,
    feature_command,
};
use serde_json::{Value, json};

use super::webhook::{WebhookFields, sender};
use crate::{
    cards,
    nav::{Words, go},
    routines::{narrowed, schedule},
    settings::parts::switch,
    store::{self, Key},
    talk::{self, Talk},
    theme::ActivePalette as _,
    time::{moment, now},
    toast,
    ui::{
        Held as _, IconName, boxed, confirm, heading, icon, main_button, menu_icon, muted, opening,
        quiet_button, red_button, section,
    },
};

/// How many of a routine's runs show before the user asks for the rest.
const NEWEST: usize = 5;

fn triggers_of(routine: &Routine) -> Vec<Trigger> {
    if !routine.triggers.is_empty() {
        return routine.triggers.clone();
    }
    vec![match &routine.schedule {
        Schedule::Webhook => Trigger::Webhook {
            narrowed: Narrowed::default(),
        },
        schedule => Trigger::Schedule {
            schedule: schedule.clone(),
        },
    }]
}

/// When a trigger runs; for a webhook who calls it, as "Webhook · GitHub"; or
/// what it waits for, as its feature says it.
fn describe(trigger: &Trigger, routine: &Routine, webhook: Option<&Webhook>) -> String {
    match (trigger, webhook) {
        (Trigger::Schedule { schedule: when }, _) => schedule(when, routine.next_run_at),
        (Trigger::Event { words, .. }, _) => words.clone(),
        (Trigger::Webhook { .. }, Some(webhook)) => {
            format!("Webhook · {}", sender(&webhook.sender).label)
        }
        (Trigger::Webhook { .. }, None) => "Webhook".into(),
    }
}

/// What a routine's webhook waits for before it takes its sender's requests.
fn waits(triggers: &[Trigger], webhook: Option<&Webhook>) -> Option<&'static str> {
    let hooked = triggers
        .iter()
        .any(|trigger| matches!(trigger, Trigger::Webhook { .. }));
    let webhook = webhook.filter(|_| hooked)?;
    if webhook.secret.is_none() {
        Some("needs its secret")
    } else {
        (!webhook.registered).then_some("not registered yet")
    }
}

/// Why its server can neither test nor delete one, nor waits for what features
/// say happens.
fn hold(talk: &Talk, cx: &App) -> Option<SharedString> {
    match &talk.team {
        Some(team) => team.away_hold(),
        None => {
            let state = store::state(cx)?;
            cards::hold("triggers", talk, &state.hosts)
        }
    }
}

fn enable(thread: &SharedString, routine: &str, enabled: bool, cx: &mut App) {
    store::patch_thread(thread, cx, |detail| {
        for each in &mut detail.routines {
            if each.id == routine {
                each.enabled = enabled;
            }
        }
    });
    let set = json!({ "enabled": enabled, "routineId": routine, "threadId": &**thread });
    let key = Key::Thread(thread.clone());
    store::send(command("routine.enable", set), Some(key), cx);
}

/// The change is written to the bot, which makes it.
fn edit(routine: &Routine, cx: &mut App) {
    let words = format!("Edit your routine: {}. ", routine.title);
    go(cx, |nav| nav.words = Some(Words::Start(words.into())));
}

/// Runs one now. It shows as running until its server has begun it, and says
/// so itself.
fn test(thread: &SharedString, routine: &str, cx: &mut App) {
    store::patch_thread(thread, cx, |detail| {
        let asked = RoutineRun {
            id: "asked".into(),
            at: now(),
            by: "test".into(),
            ended_at: None,
            error: None,
        };
        let runs = detail.runs.entry(routine.to_owned()).or_default();
        runs.insert(0, asked);
    });
    let input = json!({ "routineId": routine });
    let asked = store::call::<Value>(feature_command("triggers", "test", Some(thread), input), cx);
    let key = Key::Thread(thread.clone());
    cx.spawn(async move |cx| {
        let asked = asked.await;
        cx.update(|cx| {
            if let Err(error) = asked {
                toast::failed(format!("Couldn't start a test run. {error}"), cx);
            }
            store::refresh(&key, cx);
        });
    })
    .detach();
}

fn testing(runs: &[RoutineRun]) -> bool {
    runs.iter()
        .any(|run| run.by == "test" && run.ended_at.is_none())
}

/// The thread's routines, `lit` being the one just gone to.
pub fn routines(
    talk: &Talk,
    detail: &ThreadDetail,
    lit: impl Fn(&str) -> Option<AnyElement>,
    cx: &App,
) -> Option<Div> {
    if detail.routines.is_empty() {
        return None;
    }
    let hold = hold(talk, cx);
    let rows: Vec<_> = detail
        .routines
        .iter()
        .map(|routine| {
            let runs = detail.runs.get(&routine.id).map_or(&[][..], Vec::as_slice);
            let webhook = detail.webhooks.get(&routine.id);
            let lit = lit(&format!("routine:{}", routine.id));
            div()
                .relative()
                .child(row(talk, routine, runs, webhook, hold.as_ref(), cx))
                .children(lit)
        })
        .collect();
    Some(section("Routines").child(boxed().children(rows)))
}

fn row(
    talk: &Talk,
    routine: &Routine,
    runs: &[RoutineRun],
    webhook: Option<&Webhook>,
    hold: Option<&SharedString>,
    cx: &App,
) -> AnyElement {
    let triggers = triggers_of(routine);
    let event = triggers
        .iter()
        .any(|trigger| matches!(trigger, Trigger::Event { .. }));
    let says = match hold.filter(|_| event) {
        _ if !routine.enabled => "Paused".into(),
        Some(hold) => hold.to_string(),
        None => {
            let first = describe(&triggers[0], routine, webhook);
            match triggers.len() - 1 {
                0 => first,
                more => format!("{first}, and {more} more"),
            }
        }
    };
    let wait = waits(&triggers, webhook).filter(|_| routine.enabled);
    // What it waits for stays whole; a long trigger is cut short.
    let note = h_flex()
        .w_full()
        .child(div().min_w_0().truncate().child(says))
        .children(wait.map(|wait| div().flex_shrink_0().child(format!(" · {wait}"))));
    let on = routine.enabled;
    let end = switch(
        SharedString::from(format!("{}-on", routine.id)),
        format!("{}: {}", routine.title, if on { "on" } else { "off" }),
        on,
        None,
        {
            let (thread, id) = (talk.id.clone(), routine.id.clone());
            move |on, _, cx| enable(&thread, &id, on, cx)
        },
    );
    let opens = opening(
        routine.id.clone(),
        routine.title.clone(),
        Some(note.into_any_element()),
        Some(end.into_any_element()),
        {
            let (talk, routine) = (talk.clone(), routine.clone());
            move |window, cx| open(&talk, &routine, window, cx)
        },
        cx,
    );
    let test_held = hold.is_some() || testing(runs);
    div()
        .id(SharedString::from(format!("{}-row", routine.id)))
        .child(opens)
        .context_menu({
            let (thread, routine) = (talk.id.clone(), routine.clone());
            move |menu, _, _| actions(menu, &thread, &routine, test_held)
        })
        .into_any_element()
}

fn actions(
    menu: PopupMenu,
    thread: &SharedString,
    routine: &Routine,
    test_held: bool,
) -> PopupMenu {
    let on = routine.enabled;
    let (name, does) = if on {
        (IconName::Pause, "Pause")
    } else {
        (IconName::Play, "Resume")
    };
    menu.min_w(px(150.))
        .item(PopupMenuItem::new(does).icon(menu_icon(name)).on_click({
            let (thread, id) = (thread.clone(), routine.id.clone());
            move |_, _, cx| enable(&thread, &id, !on, cx)
        }))
        .item(
            PopupMenuItem::new("Test")
                .icon(menu_icon(IconName::Zap))
                .disabled(test_held)
                .on_click({
                    let (thread, id) = (thread.clone(), routine.id.clone());
                    move |_, _, cx| test(&thread, &id, cx)
                }),
        )
        .item(
            PopupMenuItem::new("Edit")
                .icon(menu_icon(IconName::Pencil))
                .on_click({
                    let routine = routine.clone();
                    move |_, _, cx| edit(&routine, cx)
                }),
        )
}

fn open(talk: &Talk, routine: &Routine, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| RoutineView::new(talk.clone(), routine.clone(), window, cx));
    let shown = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, _, cx| {
        let title = shown.read(cx).routine.title.clone();
        let foot = shown.update(cx, |view, cx| view.foot(cx));
        let fields = shown.read(cx).fields.as_ref();
        let unsaved = fields.is_some_and(|fields| fields.read(cx).unsaved(cx));
        dialog
            .w(px(440.))
            .overlay_closable(!unsaved)
            .title(heading(title))
            // Enter in the secret's field saves that.
            .on_ok(|_, _, _| false)
            .child(shown.clone())
            .footer(foot)
    });
    view.update(cx, |view, _| view.dialog = Some(dialog));
}

/// What a routine does, what starts it, for one a webhook starts, who calls
/// it, where, and with what secret, and how its latest runs went.
struct RoutineView {
    talk: Talk,
    routine: Routine,
    runs: Vec<RoutineRun>,
    webhook: Option<Webhook>,
    fields: Option<Entity<WebhookFields>>,
    /// All its runs show.
    whole: bool,
    dialog: Option<DialogId>,
    _following: Subscription,
}

impl RoutineView {
    fn new(talk: Talk, routine: Routine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let following = cx.observe_in(
            &store::store(cx),
            window,
            |this: &mut Self, _, window, cx| {
                this.take(window, cx);
            },
        );
        let mut this = Self {
            talk,
            routine,
            runs: Vec::new(),
            webhook: None,
            fields: None,
            whole: false,
            dialog: None,
            _following: following,
        };
        this.take(window, cx);
        this
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(talk) = talk::talk(&self.talk.id, cx) {
            self.talk = talk;
        }
        let Some(detail) = store::thread(&self.talk.id, cx) else {
            return;
        };
        let id = &self.routine.id;
        let Some(routine) = detail.routines.iter().find(|each| each.id == *id) else {
            // It ran for the last time, or was deleted.
            if let Some(dialog) = self.dialog.take() {
                window.close_dialog_by_id(dialog, cx);
            }
            return;
        };
        self.runs = detail.runs.get(id).cloned().unwrap_or_default();
        self.webhook = detail.webhooks.get(id).cloned();
        match (&self.webhook, &self.fields) {
            (Some(webhook), Some(fields)) => {
                fields.update(cx, |fields, cx| fields.take(webhook, window, cx));
            }
            (Some(webhook), None) => {
                let (thread, id) = (self.talk.id.clone(), id.clone());
                let webhook = webhook.clone();
                self.fields =
                    Some(cx.new(|cx| WebhookFields::new(thread, id, webhook, window, cx)));
            }
            (None, _) => self.fields = None,
        }
        self.routine = routine.clone();
        cx.notify();
    }

    fn remove(&self, window: &mut Window, cx: &mut App) {
        let title = format!("Delete “{}”?", self.routine.title);
        let detail = Some("It won't run again.".into());
        let answered = confirm(title, detail, "Delete", true, window, cx);
        let (thread, id) = (self.talk.id.clone(), self.routine.id.clone());
        cx.spawn(async move |cx| {
            if answered.await == Ok(true) {
                cx.update(|cx| {
                    let input = json!({ "routineId": id });
                    let delete = feature_command("triggers", "delete", Some(&thread), input);
                    store::send(delete, Some(Key::Thread(thread)), cx);
                });
            }
        })
        .detach();
    }

    fn foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let hold = hold(&self.talk, cx);
        let running = testing(&self.runs);
        let on = self.routine.enabled;
        let fields = self.fields.as_ref();
        let unsaved = fields.is_some_and(|fields| fields.read(cx).unsaved(cx));
        let why = hold
            .clone()
            .or_else(|| running.then(|| "It is running".into()));
        h_flex()
            .w_full()
            .gap(px(6.))
            .child(
                red_button("delete", "Delete", cx)
                    .ml(px(-8.))
                    .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))
                    .held(hold),
            )
            .child(div().flex_1())
            .child(
                quiet_button("pause", if on { "Pause" } else { "Resume" }).on_click(cx.listener(
                    move |this, _, _, cx| enable(&this.talk.id, &this.routine.id, !on, cx),
                )),
            )
            .child(
                quiet_button("edit", "Edit")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(dialog) = this.dialog.take() {
                            window.close_dialog_by_id(dialog, cx);
                        }
                        edit(&this.routine, cx);
                    }))
                    .held(unsaved.then_some("Save the secret first")),
            )
            .child(
                main_button("test", "Test")
                    .tooltip("Runs it now, for real")
                    .on_click(
                        cx.listener(|this, _, _, cx| test(&this.talk.id, &this.routine.id, cx)),
                    )
                    .held(why),
            )
    }

    fn starts(&self, cx: &App) -> Div {
        let colors = cx.palette();
        let triggers = triggers_of(&self.routine);
        let wait = waits(&triggers, self.webhook.as_ref());
        let hold = hold(&self.talk, cx);
        let lines = triggers.iter().map(|trigger| {
            let (name, narrows) = match trigger {
                Trigger::Schedule { .. } => (IconName::Clock, Vec::new()),
                Trigger::Webhook { narrowed: by } => (IconName::Webhook, narrowed(by)),
                Trigger::Event {
                    on, narrowed: by, ..
                } => {
                    let name = if on == "watch" {
                        IconName::ScanEye
                    } else {
                        IconName::Zap
                    };
                    let held = hold.iter().map(ToString::to_string);
                    (name, narrowed(by).into_iter().chain(held).collect())
                }
            };
            let mut says = describe(trigger, &self.routine, self.webhook.as_ref());
            if let Some(wait) = wait.filter(|_| matches!(trigger, Trigger::Webhook { .. })) {
                says = format!("{says} · {wait}");
            }
            line(icon(name).text_color(colors.text_secondary)).child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(says)
                    .children(narrows.into_iter().map(|line| muted(line, cx))),
            )
        });
        section("When to run").child(boxed().children(lines))
    }

    fn history(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.palette();
        let shown = if self.whole { self.runs.len() } else { NEWEST };
        let lines: Vec<_> = self
            .runs
            .iter()
            .take(shown)
            .map(|run| {
                let (mark, says) = match (&run.ended_at, &run.error) {
                    (None, _) => (Spinner::new().small().into_any_element(), "Running"),
                    (_, None) => (
                        icon(IconName::CircleCheck)
                            .text_color(colors.green)
                            .into_any_element(),
                        "Succeeded",
                    ),
                    _ => (
                        icon(IconName::CircleX)
                            .text_color(colors.red)
                            .into_any_element(),
                        "Failed",
                    ),
                };
                let by = if run.by == "test" { "Test · " } else { "" };
                line(mark).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .justify_between()
                                .gap(px(12.))
                                .child(says)
                                .child(muted(format!("{by}{}", moment(run.at)), cx)),
                        )
                        .children(run.error.clone().map(|error| muted(error, cx))),
                )
            })
            .collect();
        section("Run history").child(boxed().children(lines).when(
            self.runs.len() > shown,
            |rows| {
                rows.child(
                    Button::new("whole")
                        .ghost()
                        .w_full()
                        .h(px(34.))
                        .rounded_none()
                        .label("Show all")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.whole = true;
                            cx.notify();
                        })),
                )
            },
        ))
    }
}

/// A line of a box that starts with a mark.
fn line(mark: impl IntoElement) -> Div {
    h_flex()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .line_height(px(20.))
        .child(h_flex().h(px(20.)).flex_shrink_0().child(mark))
}

impl Render for RoutineView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(20.))
            .child(section("Instruction").child(self.routine.instructions.clone()))
            .child(self.starts(cx))
            .children(self.fields.clone())
            .when(!self.runs.is_empty(), |view| view.child(self.history(cx)))
    }
}
