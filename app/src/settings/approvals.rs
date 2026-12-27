//! When Multibot asks before it acts: whether what it does is reviewed, the
//! user's rules for that, and how it uses each screen and shell.

use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, DismissEvent,
    Entity, EventEmitter, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    Styled as _, Subscription, Window, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use multibot_client::protocol::{RuntimeState, feature_command};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::parts::{
    Doing, Forms, feature_hold, follow, form, input, labeled, on_escape, pick, pick_from, stands,
    start_in, switch, unfold,
};
use crate::{
    nav::{go, nav},
    store::{self, Key},
    theme::ActivePalette as _,
    ui::{
        Held as _, IconName, boxed, headed, icon, icon_button, main_button, quiet_button, row,
        section,
    },
};

const LONGEST_RULE: usize = 1000;
/// How many rules there may be of each kind.
const MOST_RULES: usize = 20;
const NEW: &str = "new-rule";
/// How long a rule just gone to is lit.
const LIT: Duration = Duration::from_millis(1600);

/// Whether something may be used on a computer, the strictest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum May {
    Never,
    Ask,
    Always,
}

const MAYS: [(May, &str); 3] = [
    (May::Ask, "Ask every time"),
    (May::Always, "Always allow"),
    (May::Never, "Never allow"),
];

#[derive(Clone, Debug, Deserialize)]
struct Rule {
    id: String,
    /// It asks first, and otherwise needn't.
    ask: bool,
    text: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Chosen {
    name: String,
    may: May,
}

/// `src/shared/features/approvals.ts`.
#[derive(Clone, Debug, Deserialize)]
struct Settings {
    review: bool,
    rules: Vec<Rule>,
    /// By the computer's id.
    computers: HashMap<String, Chosen>,
    screens: HashMap<String, Chosen>,
}

#[derive(Clone)]
struct Computer {
    id: String,
    name: String,
}

fn key() -> Key {
    Key::feature("approvals", "settings", None, Value::Null)
}

/// Shows a change at once, while the servers keep it.
fn change(name: &str, input: Value, ahead: impl FnOnce(&mut Settings), cx: &mut App) {
    store::patch(&key(), cx, ahead);
    let command = feature_command("approvals", name, None, input);
    store::send(command, Some(key()), cx);
}

fn does(ask: bool) -> &'static str {
    if ask {
        "Ask first"
    } else {
        "Allow automatically"
    }
}

/// The servers, or those with a screen, and what Multidesktop reaches besides.
fn computers_of(state: &RuntimeState, screens: bool) -> Vec<Computer> {
    let mut all: Vec<Computer> = state
        .hosts
        .iter()
        .filter(|host| host.serves && (!screens || (!host.cloud && host.screen.is_some())))
        .map(|host| Computer {
            id: host.id.clone(),
            name: host.name.clone(),
        })
        .collect();
    let there = &state.multidesktop;
    let others: Vec<Computer> = there
        .computers
        .iter()
        .flatten()
        .filter(|name| {
            let name = name.to_lowercase();
            !all.iter().any(|each| each.name.to_lowercase() == name)
        })
        .map(|name| Computer {
            id: match there.desktop_ids.get(name) {
                Some(id) => format!("desktop:{id}"),
                None => format!("name:{name}"),
            },
            name: name.clone(),
        })
        .collect();
    all.extend(others);
    all
}

/// Whether what was chosen for one id holds for a computer: it is the same
/// one, or a server and its name in Multidesktop. Two desktops or two servers
/// never change one another's.
fn same(id: &str, chosen: &Chosen, computer: &Computer) -> bool {
    let named = |id: &str| id.starts_with("name:");
    let desktop = |id: &str| id.starts_with("desktop:");
    id == computer.id
        || (chosen.name.to_lowercase() == computer.name.to_lowercase()
            && (named(id) || named(&computer.id) || desktop(id) != desktop(&computer.id)))
}

/// The strictest of what was chosen for a computer.
fn may_on(chosen: &HashMap<String, Chosen>, computer: &Computer) -> May {
    // Before ids, "Mac" was both desktops of that name. That still holds once
    // they are "Mac (id)", until the user chooses for the one.
    let before = computer
        .id
        .strip_prefix("desktop:")
        .filter(|_| !chosen.contains_key(&computer.id))
        .and_then(|id| computer.name.strip_suffix(&format!(" ({id})")))
        .map(str::to_lowercase);
    chosen
        .iter()
        .filter(|(id, each)| {
            same(id, each, computer)
                || (!id.starts_with("desktop:")
                    && before.as_deref() == Some(each.name.to_lowercase().as_str()))
        })
        .map(|(_, each)| each.may)
        .min()
        .unwrap_or(May::Always)
}

fn choose(chosen: &mut HashMap<String, Chosen>, computer: &Computer, may: May) {
    for (id, each) in chosen.iter_mut() {
        if same(id, each, computer) {
            each.may = may;
        }
    }
    let name = computer.name.clone();
    chosen.insert(computer.id.clone(), Chosen { name, may });
}

/// A rule's words and what it has Multibot do, in place of its row, or a new
/// one's.
struct RuleForm {
    /// The one changed; none for a new one.
    id: Option<String>,
    ask: bool,
    text: Entity<InputState>,
    saving: Doing,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for RuleForm {}

impl RuleForm {
    fn new(rule: Option<&Rule>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let before = rule.map_or_else(String::new, |rule| rule.text.clone());
        let text = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("send an email outside my company")
                .validate(|text, _| text.chars().count() <= LONGEST_RULE)
                .default_value(before)
        });
        start_in(&text, window, cx);
        Self {
            id: rule.map(|rule| rule.id.clone()),
            ask: rule.is_none_or(|rule| rule.ask),
            saving: Doing::default(),
            _subscription: cx.subscribe_in(
                &text,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::Change => {
                        this.saving.problem = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                },
            ),
            text,
        }
    }

    fn hold(&self, cx: &mut App) -> Option<SharedString> {
        if self.text.read(cx).value().trim().is_empty() {
            return Some("Say what it wants to do".into());
        }
        let settings = store::read::<Settings>(&key(), cx)?;
        let others = settings
            .rules
            .iter()
            .filter(|rule| rule.ask == self.ask && Some(&rule.id) != self.id.as_ref())
            .count();
        (others >= MOST_RULES).then(|| {
            let does = does(self.ask);
            format!("You have {MOST_RULES} “{does}” rules. Delete one to make room.").into()
        })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.busy || self.hold(cx).is_some() {
            return;
        }
        let mut rule = json!({ "ask": self.ask, "text": self.text.read(cx).value().trim() });
        if let Some(id) = &self.id {
            rule["id"] = id.as_str().into();
        }
        let saved = store::call::<Value>(feature_command("approvals", "saveRule", None, rule), cx);
        // It closes over the row of what was saved.
        let shown = cx.spawn(async move |_, cx| {
            saved.await?;
            cx.update(|cx| store::reload(&key(), cx)).await.ok();
            Ok(())
        });
        follow(
            self,
            |this| &mut this.saving,
            shown,
            window,
            cx,
            |_, (), _, cx| cx.emit(DismissEvent),
        );
    }
}

impl Render for RuleForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.saving.busy;
        let this = cx.entity();
        let asks = [true, false].map(|ask| (ask, does(ask).into())).into();
        let does = pick_from(
            Anchor::TopLeft,
            Button::new("rule-does").outline(),
            "It should",
            asks,
            &self.ask,
            busy.then(|| "Saving…".into()),
            move |ask, _, cx| {
                this.update(cx, |this, cx| {
                    this.ask = ask;
                    cx.notify();
                });
            },
        );
        let text = input(&self.text, "When it wants to", busy);
        let fields = [
            labeled("When it wants to", text, cx).into_any_element(),
            labeled("It should", h_flex().child(does), cx).into_any_element(),
        ];
        let hold = self.hold(cx);
        let buttons = h_flex()
            .gap(px(6.))
            .child(
                quiet_button("cancel-rule", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            )
            .child(
                main_button(
                    "save-rule",
                    if self.id.is_some() {
                        "Save rule"
                    } else {
                        "Add rule"
                    },
                )
                .loading(busy)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                .held(hold),
            );
        let close = cx.listener(|_, (), _, cx| cx.emit(DismissEvent));
        on_escape(
            form(fields, self.saving.problem.as_ref(), buttons, cx),
            move |window, cx| close(&(), window, cx),
        )
    }
}

pub struct Approvals {
    forms: Forms,
    /// The page's, to go to a rule with.
    scroll: ScrollHandle,
    /// The rule just gone to, and whether it is yet to be scrolled to.
    lit: Option<(String, Instant)>,
    seeks: Rc<Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

impl Approvals {
    pub fn new(scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        Self {
            forms: Forms::default(),
            scroll,
            lit: None,
            seeks: Rc::default(),
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&nav(cx), |_, _, cx| cx.notify()),
            ],
        }
    }

    /// Goes to the rule a card names, once this shows it.
    fn reveal(&mut self, rules: &[Rule], cx: &mut Context<Self>) {
        let asked = nav(cx).read(cx).reveal.clone();
        let asked = asked
            .as_deref()
            .and_then(|asked| asked.strip_prefix("approvals-rule-"));
        let Some(rule) = rules.iter().find(|rule| Some(rule.id.as_str()) == asked) else {
            return;
        };
        self.lit = Some((rule.id.clone(), Instant::now()));
        self.seeks.set(true);
        cx.defer(|cx| go(cx, |nav| nav.reveal = None));
    }

    /// The light over the rule just gone to, as it goes out, which first has
    /// the page scroll to it.
    fn light(&self, rule: &str, cx: &App) -> Option<AnyElement> {
        let (_, at) = self
            .lit
            .as_ref()
            .filter(|(lit, at)| lit == rule && at.elapsed() < LIT)?;
        let light = cx.palette().focus;
        let (scroll, seeks) = (self.scroll.clone(), self.seeks.clone());
        let seek = canvas(
            move |row, window, cx| {
                if !seeks.replace(false) {
                    return;
                }
                window.defer(cx, move |window, _| {
                    let page = scroll.bounds();
                    let mut offset = scroll.offset();
                    offset.y -= row.top() - page.top() - page.size.height / 3.;
                    offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(offset);
                    window.refresh();
                });
            },
            |_, (), _, _| {},
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(seek.size_full())
                .with_animation(
                    SharedString::from(format!("{rule}-lit-{at:?}")),
                    Animation::new(LIT),
                    move |mark, at| mark.bg(light.opacity(0.2 * (1. - at))),
                )
                .into_any_element(),
        )
    }

    fn open(&mut self, rule: Option<&Rule>, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| RuleForm::new(rule, window, cx));
        cx.subscribe(&form, |this, _, _: &DismissEvent, cx| {
            this.forms.close();
            cx.notify();
        })
        .detach();
        let of = rule.map_or_else(|| NEW.to_owned(), |rule| rule.id.clone());
        self.forms.open(of, form);
        cx.notify();
    }

    fn rule(
        &mut self,
        rule: &Rule,
        hold: Option<&SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (open, form) = self.forms.of(&rule.id, window, cx);
        let act = |name: &str, glyph: IconName| {
            icon_button(
                SharedString::from(format!("{name}-{}", rule.id)),
                glyph,
                name.to_owned(),
            )
            .accessibility_label(format!("{name} the rule: {}", rule.text))
        };
        let line = row(stands(rule.text.clone(), does(rule.ask), None, cx))
            .icon(icon(if rule.ask {
                IconName::Hand
            } else {
                IconName::Check
            }))
            .child(
                h_flex()
                    .gap(px(2.))
                    .child(
                        act("Edit", IconName::Pencil)
                            .on_click(cx.listener({
                                let rule = rule.clone();
                                move |this, _, window, cx| this.open(Some(&rule), window, cx)
                            }))
                            .held(hold.cloned()),
                    )
                    .child(
                        act("Delete", IconName::Trash)
                            .on_click({
                                let id = rule.id.clone();
                                move |_, _, cx| {
                                    change(
                                        "deleteRule",
                                        json!({ "id": id }),
                                        |settings| settings.rules.retain(|rule| rule.id != id),
                                        cx,
                                    );
                                }
                            })
                            .held(hold.cloned()),
                    ),
            );
        let line = div()
            .relative()
            .when(hold.is_some(), |line| line.opacity(0.6))
            .child(line)
            .children(self.light(&rule.id, cx));
        // The row folds away as its form opens in its place.
        v_flex()
            .child(if open > 0. {
                unfold(format!("rule-{}", rule.id), 1. - open, line)
            } else {
                line.into_any_element()
            })
            .children(form)
            .into_any_element()
    }

    /// How one kind of thing may be used on each computer.
    fn each(
        kind: Kind,
        settings: Option<&Settings>,
        state: &RuntimeState,
        hold: Option<&SharedString>,
        missing: Option<&SharedString>,
        cx: &App,
    ) -> Option<AnyElement> {
        let computers = computers_of(state, kind == Kind::Screens);
        if computers.is_empty() {
            return None;
        }
        let rows = computers.into_iter().map(|computer| {
            let chosen = settings.map(|settings| match kind {
                Kind::Screens => &settings.screens,
                Kind::Computers => &settings.computers,
            });
            let may = chosen.map(|chosen| may_on(chosen, &computer));
            let reviewed = settings.is_some_and(|settings| settings.review);
            let note = if reviewed && may == Some(May::Always) {
                "Auto-review still checks each one."
            } else {
                ""
            };
            let id = SharedString::from(format!("{}-{}", kind.title(), computer.id));
            let button = Button::new(id);
            let end = may.map(|may| {
                let computer = computer.clone();
                pick(
                    button,
                    &format!("{} on {}", kind.title(), computer.name),
                    MAYS.map(|(may, name)| (may, name.into())).into(),
                    &may,
                    hold.cloned(),
                    move |may, _, cx| {
                        change(
                            match kind {
                                Kind::Screens => "setScreen",
                                Kind::Computers => "setComputer",
                            },
                            json!({ "id": computer.id, "name": computer.name, "may": may }),
                            |settings| {
                                let chosen = match kind {
                                    Kind::Screens => &mut settings.screens,
                                    Kind::Computers => &mut settings.computers,
                                };
                                choose(chosen, &computer, may);
                            },
                            cx,
                        );
                    },
                )
            });
            row(stands(computer.name.clone(), note, None, cx))
                .icon(icon(match kind {
                    Kind::Screens => IconName::Monitor,
                    Kind::Computers => IconName::Terminal,
                }))
                .children(end.or_else(|| unavailable(&computer.id, missing)))
        });
        Some(
            section(kind.title())
                .child(boxed().children(rows))
                .into_any_element(),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Screens,
    Computers,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Screens => "Computer use",
            Self::Computers => "Commands",
        }
    }
}

/// In a control's place when what it is set to can't be had, with why.
fn unavailable(id: &str, missing: Option<&SharedString>) -> Option<AnyElement> {
    missing.map(|why| {
        quiet_button(
            SharedString::from(format!("unavailable-{id}")),
            "Unavailable",
        )
        .ghost()
        .held(Some(why.clone()))
        .into_any_element()
    })
}

impl Render for Approvals {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = store::read::<Settings>(&key(), cx);
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let settings = settings.as_deref();
        let hold = feature_hold("approvals", &state);
        // Why they can't be had, once that is known.
        let missing = if settings.is_some() {
            None
        } else {
            hold.clone().or_else(|| store::failure(&key(), cx))
        };
        let review = settings.is_some_and(|settings| settings.review);
        let on = settings
            .map(|_| {
                switch(
                    "auto-review",
                    "Auto-review",
                    review,
                    hold.clone(),
                    |on, _, cx| {
                        change(
                            "setReview",
                            json!({ "on": on }),
                            |settings| settings.review = on,
                            cx,
                        );
                    },
                )
                .into_any_element()
            })
            .or_else(|| unavailable("review", missing.as_ref()));
        // Rules are kept, and do nothing, while it is off.
        let rules_hold = hold.clone().or_else(|| missing.clone()).or_else(|| {
            (settings.is_some() && !review).then(|| "Turn on Auto-review to use rules".into())
        });
        if let Some(settings) = settings {
            self.reveal(&settings.rules, cx);
        }
        let rules: Vec<AnyElement> = settings
            .iter()
            .flat_map(|settings| &settings.rules)
            .map(|rule| self.rule(rule, rules_hold.as_ref(), window, cx))
            .collect();
        let adding = self.forms.is_open(NEW);
        let (_, form) = self.forms.of(NEW, window, cx);
        let add = icon_button("add-rule", IconName::Plus, "Add rule")
            .on_click(cx.listener(move |this, _, window, cx| {
                if !adding {
                    this.open(None, window, cx);
                }
            }))
            .held(rules_hold);
        let of = |kind| Self::each(kind, settings, &state, hold.as_ref(), missing.as_ref(), cx);
        let (screens, commands) = (of(Kind::Screens), of(Kind::Computers));
        v_flex()
            .gap(px(28.))
            .child(
                headed("Approvals", add).child(
                    boxed()
                        .child(
                            row(stands(
                                "Auto-review",
                                "Checks each action, and has Multibot ask you when it should.",
                                None,
                                cx,
                            ))
                            .icon(icon(IconName::ShieldCheck))
                            .children(on),
                        )
                        .children(rules)
                        .children(form),
                ),
            )
            .children(screens)
            .children(commands)
            .into_any_element()
    }
}
