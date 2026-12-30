//! The skills the bot has saved, each on or off for all its threads.

use gpui::{
    App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, px, relative,
};
use gpui_component::{
    WindowExt as _, h_flex,
    skeleton::Skeleton,
    text::{TextView, TextViewState},
    v_flex,
};
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parts::{feature_hold, switch};
use crate::{
    store::{self, Key},
    ui::{boxed, confirm, failure, heading, muted, opening, prose, red_button, section},
};

/// `src/shared/features/skills.ts`.
#[derive(Clone, Debug, Deserialize)]
struct Skill {
    id: String,
    name: String,
    description: String,
    on: bool,
}

fn key() -> Key {
    Key::feature("skills", "library", None, Value::Null)
}

/// Shows a change at once, while the servers make it.
fn change(name: &str, input: Value, ahead: impl FnOnce(&mut Vec<Skill>), cx: &mut App) {
    store::patch::<Vec<Skill>>(&key(), cx, ahead);
    store::send(
        feature_command("skills", name, None, input),
        Some(key()),
        cx,
    );
}

pub fn skills(cx: &mut App) -> Option<Div> {
    let skills = store::read::<Vec<Skill>>(&key(), cx)?;
    if skills.is_empty() {
        return None;
    }
    let hold = feature_hold("skills", &*store::state(cx)?);
    let rows: Vec<_> = skills
        .iter()
        .map(|skill| {
            let (id, on) = (skill.id.clone(), skill.on);
            let end = switch(
                SharedString::from(format!("{id}-on")),
                format!("{}: {}", skill.name, if on { "on" } else { "off" }),
                on,
                hold.clone(),
                move |on, _, cx| {
                    let input = json!({ "id": id, "on": on });
                    change(
                        "turn",
                        input,
                        |skills| {
                            for skill in skills.iter_mut().filter(|skill| skill.id == id) {
                                skill.on = on;
                            }
                        },
                        cx,
                    );
                },
            );
            let note = div().w_full().truncate().child(skill.description.clone());
            opening(
                skill.id.clone(),
                skill.name.clone(),
                Some(note.into_any_element()),
                Some(end.into_any_element()),
                {
                    let skill = skill.clone();
                    move |window, cx| open(&skill, window, cx)
                },
                cx,
            )
        })
        .collect();
    Some(section("Skills").child(boxed().children(rows)))
}

fn open(skill: &Skill, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SkillView::new(&skill.id, cx));
    let skill = skill.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let foot = h_flex().w_full().child(
            red_button("delete-skill", "Delete", cx)
                .ml(px(-8.))
                .on_click({
                    let skill = skill.clone();
                    move |_, window, cx| remove(&skill, window, cx)
                }),
        );
        dialog
            .w(px(520.))
            .title(
                v_flex()
                    .child(heading(skill.name.clone()))
                    .child(muted(skill.description.clone(), cx).font_weight(FontWeight::NORMAL)),
            )
            .child(view.clone())
            .footer(foot)
    });
}

fn remove(skill: &Skill, window: &mut Window, cx: &mut App) {
    let title = format!("Delete {}?", skill.name);
    let answered = confirm(title, None, "Delete", true, window, cx);
    let id = skill.id.clone();
    window
        .spawn(cx, async move |cx| {
            if answered.await == Ok(true) {
                cx.update(|window, cx| {
                    window.close_dialog(cx);
                    let gone = id.clone();
                    change(
                        "delete",
                        json!({ "id": id }),
                        move |skills| skills.retain(|skill| skill.id != gone),
                        cx,
                    );
                })
                .ok();
            }
        })
        .detach();
}

/// What a skill says, once it is opened.
struct SkillView {
    key: Key,
    says: Option<Entity<TextViewState>>,
    _following: Subscription,
}

impl SkillView {
    fn new(id: &str, cx: &mut Context<Self>) -> Self {
        Self {
            key: Key::feature("skills", "read", None, json!({ "id": id })),
            says: None,
            _following: cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        }
    }
}

impl Render for SkillView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.says.is_none()
            && let Some(says) = store::read::<Option<String>>(&self.key, cx)
        {
            let says = says.as_deref().unwrap_or_default().to_owned();
            self.says = Some(cx.new(|cx| TextViewState::markdown(&says, cx)));
        }
        if let Some(says) = &self.says {
            return prose(TextView::new(says), cx)
                .selectable(true)
                .into_any_element();
        }
        if let Some(why) = store::failure(&self.key, cx) {
            let key = self.key.clone();
            return failure("read-again", why, move |_, cx| store::refresh(&key, cx), cx)
                .into_any_element();
        }
        v_flex()
            .gap(px(10.))
            .children(
                [1., 0.86, 0.94, 0.6].map(|width| Skeleton::new().h(px(12.)).w(relative(width))),
            )
            .into_any_element()
    }
}
