//! What a team bot's owner sets of it for everyone.

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
};
use multibot_client::protocol::Accessories;
use serde_json::json;

use super::{
    look::{GLASSES, HATS, colors},
    writable,
};
use crate::{
    settings::parts::{Doing, follow, hidden, pick},
    team::{Team, ask, change},
    theme::ActivePalette as _,
    ui::{Held as _, boxed, quiet_button, row, section, strong},
};

pub fn look(team: &Team, cx: &App) -> AnyElement {
    let hold = team.away_hold();
    let worn = &team.accessories;
    let wear = |hat: Option<&'static str>, glasses: Option<&'static str>| Accessories {
        hat: hat.map_or_else(|| worn.hat.clone(), Into::into),
        glasses: glasses.map_or_else(|| worn.glasses.clone(), Into::into),
    };
    let kinds = |all: &[(&'static str, &'static str)], of: &dyn Fn(&'static str) -> Accessories| {
        all.iter()
            .map(|(id, name)| (of(id), SharedString::from(*name)))
            .collect::<Vec<_>>()
    };
    let choice = |name: &'static str, options| {
        let team = team.clone();
        let label = name;
        pick(
            Button::new(name),
            label,
            options,
            worn,
            hold.clone(),
            move |worn: Accessories, _, cx| {
                let set = json!({ "accessories": worn });
                change(&team, set, |team| team.accessories = worn, cx);
            },
        )
    };
    let hats = choice("Hat", kinds(&HATS, &|hat| wear(Some(hat), None)));
    let glasses = choice(
        "Glasses",
        kinds(&GLASSES, &|glasses| wear(None, Some(glasses))),
    );
    let colors = {
        let team = team.clone();
        colors(
            team.hue,
            move |hue, cx| {
                if team.away_hold().is_none() {
                    change(&team, json!({ "hue": hue }), |team| team.hue = hue, cx);
                }
            },
            cx,
        )
    };
    section("Look")
        .child(
            boxed()
                .child(div().px(px(10.)).py(px(9.)).child(colors))
                .child(row(strong("Hat")).child(hats))
                .child(row(strong("Glasses")).child(glasses)),
        )
        .into_any_element()
}

/// Another key for everyone's chats to run on.
pub struct KeyField {
    team: String,
    key: Entity<InputState>,
    doing: Doing,
    _writing: Subscription,
}

impl KeyField {
    pub fn new(team: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = hidden("Paste another to change it", window, cx);
        let writing =
            cx.subscribe_in(
                &key,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        Self {
            team,
            key,
            doing: Doing::default(),
            _writing: writing,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.read(cx).value().trim().to_owned();
        if key.is_empty() || self.doing.busy {
            return;
        }
        let asked = ask(&self.team, "/owner/key", json!({ "key": key }), cx);
        follow(
            self,
            |this| &mut this.doing,
            asked,
            window,
            cx,
            |this, (), window, cx| {
                this.key
                    .update(cx, |field, cx| field.set_value("", window, cx));
            },
        );
    }
}

impl Render for KeyField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.key.read(cx).value().trim().is_empty();
        section("Anthropic API key")
            .child(
                writable(cx).child(
                    h_flex()
                        .pr(px(6.))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.key)
                                    .aria_label("Anthropic API key")
                                    .disabled(self.doing.busy)
                                    .appearance(false)
                                    .px(px(12.))
                                    .h(px(36.)),
                            ),
                        )
                        .child(
                            quiet_button("save-key", "Save")
                                .loading(self.doing.busy)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                                .held(empty.then_some("Paste a key to save it")),
                        ),
                ),
            )
            .children(
                self.doing
                    .problem
                    .clone()
                    .map(|problem| div().text_color(cx.palette().red).child(problem)),
            )
    }
}
