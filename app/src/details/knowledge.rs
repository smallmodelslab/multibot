//! What a team bot was taught for everyone in it, and what its members taught
//! it, for its owner to let everyone's chats have or not.

use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

use crate::{
    team::{Lesson, Team, ask_ahead},
    ui::{IconName, boxed, confirm, icon_button, main_button, muted, quiet_button, section},
};

/// Has everyone's chats know a lesson, or no longer.
fn review(team: &Team, lesson: &Lesson, keep: bool, cx: &mut App) {
    let input = json!({ "id": lesson.id, "keep": keep });
    let ahead = |team: &mut Team| {
        let lessons = team.lessons.get_or_insert_default();
        if keep {
            lessons.retain(|each| Some(&each.id) != lesson.replaces.as_ref());
            for each in lessons.iter_mut().filter(|each| each.id == lesson.id) {
                each.waiting = false;
            }
        } else {
            lessons.retain(|each| each.id != lesson.id);
        }
    };
    ask_ahead(team, "/owner/review", input, ahead, cx);
}

fn forget(team: &Team, lesson: &Lesson, window: &mut Window, cx: &mut App) {
    let title = format!("Should {} forget this?", team.name);
    let detail = Some(lesson.text.clone().into());
    let answered = confirm(title, detail, "Forget", true, window, cx);
    let (team, lesson) = (team.clone(), lesson.clone());
    cx.spawn(async move |cx| {
        if answered.await == Ok(true) {
            cx.update(|cx| review(&team, &lesson, false, cx));
        }
    })
    .detach();
}

fn suggestion(team: &Team, lesson: &Lesson, cx: &App) -> impl IntoElement + use<> {
    let replaced = lesson.replaces.as_ref().and_then(|id| {
        let mut lessons = team.lessons.iter().flatten();
        lessons.find(|each| each.id == *id)
    });
    let decide = |keep: bool| {
        let (team, lesson) = (team.clone(), lesson.clone());
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| review(&team, &lesson, keep, cx)
    };
    let id = |does: &str| SharedString::from(format!("{}-{does}", lesson.id));
    v_flex()
        .px(px(12.))
        .py(px(10.))
        .gap(px(6.))
        .child(lesson.text.clone())
        .children(replaced.map(|each| muted(format!("In place of: {}", each.text), cx)))
        .child(
            h_flex()
                .gap(px(6.))
                .child(muted(lesson.by.clone(), cx).flex_1().min_w_0().truncate())
                .child(quiet_button(id("reject"), "Reject").on_click(decide(false)))
                .child(main_button(id("approve"), "Approve").on_click(decide(true))),
        )
}

fn learned(team: &Team, lesson: &Lesson) -> impl IntoElement + use<> {
    let (whose, what) = (team.clone(), lesson.clone());
    h_flex()
        .items_start()
        .gap(px(8.))
        .pl(px(12.))
        .pr(px(6.))
        .py(px(6.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(px(3.))
                .line_height(px(20.))
                .child(lesson.text.clone()),
        )
        .child(
            icon_button(
                SharedString::from(format!("{}-forget", lesson.id)),
                IconName::X,
                "Forget",
            )
            .on_click(move |_, window, cx| forget(&whose, &what, window, cx)),
        )
}

pub fn knowledge(team: &Team, cx: &App) -> Vec<AnyElement> {
    if let Some(hold) = team.away_hold() {
        return vec![muted(hold, cx).into_any_element()];
    }
    let (waiting, known): (Vec<_>, Vec<_>) = team
        .lessons
        .iter()
        .flatten()
        .partition(|lesson| lesson.waiting);
    let mut parts = Vec::new();
    if !waiting.is_empty() {
        let rows = waiting.iter().map(|lesson| suggestion(team, lesson, cx));
        parts.push(
            section("To review")
                .child(boxed().children(rows))
                .into_any_element(),
        );
    }
    if !known.is_empty() {
        let rows = known.iter().rev().map(|lesson| learned(team, lesson));
        parts.push(
            section("Recently learned")
                .child(boxed().children(rows))
                .into_any_element(),
        );
    }
    if parts.is_empty() {
        let says = "Nothing learned yet. Tell it what everyone should know.";
        parts.push(muted(says, cx).into_any_element());
    }
    parts
}
