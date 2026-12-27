//! The app's own settings: the releases it follows, the features in progress,
//! and what it tells us.

use gpui::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, px,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    v_flex,
};
use serde_json::{Value, json};

use super::parts::{Doing, follow, pick, stands, switch};
use crate::{
    flags::{self, FLAGS},
    store,
    ui::{IconName, boxed, icon, row, section},
    updates::{self, Channel},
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

impl Render for AppSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let channel = updates::channel(cx);
        let releases = match channel {
            Channel::Stable => "Releases that ran on nightly first",
            Channel::Nightly => "A new build most days, with features still in progress",
        };
        let followed = pick(
            Button::new("channel").ghost(),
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
            .child(
                section("Updates").child(
                    boxed().child(
                        row(stands("Channel", releases, None, cx))
                            .icon(icon(IconName::Download))
                            .child(followed),
                    ),
                ),
            )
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
