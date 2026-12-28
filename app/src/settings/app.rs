//! The app's own settings: the releases it follows, the features in progress,
//! and what it tells us.

use gpui::{
    App, Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, px,
};
use gpui_component::{button::Button, v_flex};
use serde_json::{Value, json};

use super::parts::{Doing, follow, pick, stands, switch};
use crate::{
    flags::{self, FLAGS},
    store,
    ui::{Held as _, IconName, boxed, icon, main_button, quiet_button, row, section},
    updates::{self, Channel, State},
};

pub struct AppSettings {
    telling: Doing,
    _subscriptions: Vec<Subscription>,
}

impl AppSettings {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            telling: Doing::default(),
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&updates::updates(cx), |_, _, cx| cx.notify()),
            ],
        }
    }
}

/// The release this is, and the way to a newer one.
fn release(cx: &App) -> impl IntoElement + use<> {
    let state = updates::state(cx);
    let note = match &state {
        State::Newest => "Up to date".into(),
        State::Downloading(part) => format!("Downloading the update, {:.0}%", part * 100.),
        State::Ready(update) => format!("{} is ready", update.version),
        State::Never | State::Waiting | State::Checking | State::Failed(_) => String::new(),
    };
    let problem = match &state {
        State::Failed(why) => Some(why),
        _ => None,
    };
    let title = format!("Multibot {}", updates::VERSION);
    let button = if matches!(state, State::Ready(_)) {
        main_button("restart", "Restart to update").on_click(|_, _, cx| updates::install(cx))
    } else {
        let hold = (state == State::Never).then_some("A build from source doesn't update");
        quiet_button("check", "Check for updates")
            .loading(matches!(state, State::Checking | State::Downloading(_)))
            .on_click(|_, _, cx| updates::check(cx))
            .held(hold)
    };
    row(stands(title, note, problem, cx))
        .icon(icon(IconName::Download))
        .child(button)
}

/// Also available before Settings can open, when the runtime needs a newer app.
pub(crate) fn update_controls(cx: &App) -> impl IntoElement + use<> {
    let channel = updates::channel(cx);
    let releases = match channel {
        Channel::Stable => "Releases that ran on nightly first",
        Channel::Nightly => "A new build most days, with features still in progress",
    };
    let followed = pick(
        Button::new("channel"),
        "Update channel",
        vec![
            (Channel::Stable, "Stable".into()),
            (Channel::Nightly, "Nightly".into()),
        ],
        &channel,
        None,
        |channel, window, cx| {
            updates::follow(channel, cx);
            window.refresh();
        },
    );
    let runtime = store::runtime_update(cx).map(|status| {
        let title = "Multibot runtime";
        let runtime = match status {
            store::RuntimeUpdate::Progress(note) => row(stands(title, note, None, cx)),
            store::RuntimeUpdate::Failed(problem) => row(stands(title, "", Some(&problem), cx)),
            store::RuntimeUpdate::Interrupted { note, .. } => {
                row(stands(title, "", Some(&note), cx)).child(retry_runtime_button())
            }
            store::RuntimeUpdate::Switch(change) => {
                let (from, to) = (change.from, change.to);
                let note = format!("Switching from {from} also affects Multiwork.");
                row(stands(title, note, None, cx)).child(runtime_button(to))
            }
        };
        runtime.icon(icon(IconName::Server))
    });
    boxed()
        .child(release(cx))
        .child(
            row(stands("Channel", releases, None, cx))
                .icon(icon(IconName::GitBranch))
                .child(followed),
        )
        .children(runtime)
}

pub(crate) fn retry_runtime_button() -> Button {
    quiet_button("retry-runtime", "Try again").on_click(|_, _, cx| store::retry_runtime(cx))
}

pub(crate) fn runtime_button(channel: &str) -> Button {
    quiet_button("switch-runtime", format!("Use {channel} runtime"))
        .on_click(|_, _, cx| store::switch_runtime(cx))
}

impl Render for AppSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let flags = FLAGS.iter().map(|flag| {
            row(stands(flag.name, flag.description, None, cx))
                .icon(icon(IconName::Flag))
                .child(switch(
                    flag.id,
                    flag.name,
                    flags::enabled(flag.flag, cx),
                    None,
                    |on, window, cx| {
                        flags::turn(flag, on, cx);
                        window.refresh();
                    },
                ))
        });
        let analytics = store::state(cx).is_some_and(|state| state.analytics);
        let tell = cx.listener(|this, on: &bool, window, cx| {
            let told = store::ask::<Value>("setAnalytics", json!([on]), cx);
            follow(
                this,
                |this| &mut this.telling,
                told,
                window,
                cx,
                |_, _, _, _| {},
            );
        });
        v_flex()
            .gap(px(28.))
            .child(section("Updates").child(update_controls(cx)))
            .child(section("Flags").child(boxed().children(flags)))
            .child(
                section("Privacy").child(
                    boxed().child(
                        row(stands(
                            "Analytics",
                            if analytics {
                                "Tells us which features you use and what fails, never your messages, files or keys."
                            } else {
                                "Only critical errors are reported."
                            },
                            self.telling.problem.as_ref(),
                            cx,
                        ))
                        .icon(icon(IconName::ChartNoAxesColumn))
                        .child(switch(
                            "analytics",
                            "Analytics",
                            analytics,
                            None,
                            move |on, window, cx| tell(&on, window, cx),
                        )),
                    ),
                ),
            )
    }
}
