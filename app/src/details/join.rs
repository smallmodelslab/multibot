//! Joining a team bot someone shares, by the link they sent.

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    WindowExt as _, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use multibot_client::protocol::feature_command;
use serde_json::json;

use crate::{
    nav::open_thread,
    settings::parts::{Doing, follow, input, written},
    store, team,
    theme::ActivePalette as _,
    ui::{Held as _, heading, main_button},
};

/// The chat of a team bot just made or joined, once the list has it.
pub fn chat(id: &str) -> String {
    format!("team-{id}")
}

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Join::new(window, cx));
    let field = view.read(cx).link.read(cx).focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let foot = view.update(cx, |view, cx| view.foot(cx));
        let empty = view.read(cx).link.read(cx).value().trim().is_empty();
        dialog
            .w(px(400.))
            .overlay_closable(empty)
            .title(heading("Join a team bot"))
            .on_ok(|_, _, _| false)
            .child(view.clone())
            .footer(foot)
    });
    field.focus(window, cx);
}

struct Join {
    link: Entity<InputState>,
    doing: Doing,
    _writing: Subscription,
}

impl Join {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let link = written("", "Paste the link you were sent", window, cx);
        let writing =
            cx.subscribe_in(
                &link,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.join(window, cx),
                    InputEvent::Change => {
                        this.doing.problem = None;
                        cx.notify();
                    }
                    _ => {}
                },
            );
        Self {
            link,
            doing: Doing::default(),
            _writing: writing,
        }
    }

    fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.read(cx).value().trim().to_owned();
        if link.is_empty() || self.doing.busy {
            return;
        }
        let join = feature_command("team", "join", None, json!({ "link": link }));
        let joined = store::call::<String>(join, cx);
        let listed = cx.spawn(async move |_, cx| {
            let id = joined.await?;
            cx.update(|cx| store::reload(&team::key(), cx)).await.ok();
            anyhow::Ok(id)
        });
        follow(
            self,
            |this| &mut this.doing,
            listed,
            window,
            cx,
            |_, id, window, cx| {
                window.close_dialog(cx);
                open_thread(chat(&id), cx);
            },
        );
    }

    fn foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let empty = self.link.read(cx).value().trim().is_empty();
        h_flex().w_full().justify_end().child(
            main_button("join", "Join")
                .loading(self.doing.busy)
                .on_click(cx.listener(|this, _, window, cx| this.join(window, cx)))
                .held(empty.then_some("Paste the link first")),
        )
    }
}

impl Render for Join {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(8.))
            .child(input(&self.link, "Invitation link", self.doing.busy))
            .children(
                self.doing
                    .problem
                    .clone()
                    .map(|problem| div().text_color(cx.palette().red).child(problem)),
            )
    }
}
