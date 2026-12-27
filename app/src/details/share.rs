//! Who has access to a team bot, each invited by name with a link of their
//! own, good once.

use std::time::Duration;

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    WindowExt as _, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use serde_json::json;

use crate::{
    settings::parts::{Doing, follow, input, written},
    store, talk,
    team::{Member, Team, TeamRole, ask},
    theme::{ActivePalette as _, MEDIUM},
    ui::{
        Held as _, IconName, boxed, confirm, heading, icon_button, main_button, muted, quiet_button,
    },
};

/// As long as a name in a team may be.
const LONGEST: usize = 40;

/// Why the user can't share one now.
pub fn hold(team: &Team) -> Option<SharedString> {
    if team.role == TeamRole::Member {
        Some(format!("Only {} shares {}", team.owner, team.name).into())
    } else if team.gone {
        Some(format!("{} was deleted", team.name).into())
    } else {
        team.away_hold()
    }
}

/// Opens it for the team bot whose chat is `id`.
pub fn open(id: SharedString, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Access::new(id, window, cx));
    let field = view.read(cx).name.read(cx).focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let empty = view.read(cx).name.read(cx).value().trim().is_empty();
        dialog
            .w(px(400.))
            .overlay_closable(empty)
            .title(heading("Who has access"))
            .on_ok(|_, _, _| false)
            .child(view.clone())
    });
    field.focus(window, cx);
}

struct Access {
    id: SharedString,
    name: Entity<InputState>,
    doing: Doing,
    /// Whose link was just copied.
    copied: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Access {
    fn new(id: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = written("", "Name", window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &name,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.invite(window, cx),
                    InputEvent::Change => {
                        this.doing.problem = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        ];
        Self {
            id,
            name,
            doing: Doing::default(),
            copied: None,
            _subscriptions: subscriptions,
        }
    }

    fn team(&self, cx: &mut App) -> Option<Team> {
        talk::talk(&self.id, cx)?.team
    }

    fn invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value();
        let short: String = name.trim().chars().take(LONGEST).collect();
        let Some(team) = self.team(cx).filter(|team| hold(team).is_none()) else {
            return;
        };
        if short.is_empty() || self.doing.busy {
            return;
        }
        let asked = ask(&team.id, "/owner/invite", json!({ "name": short }), cx);
        follow(
            self,
            |this| &mut this.doing,
            asked,
            window,
            cx,
            move |this, (), window, cx| {
                // The next one may be being written by then.
                this.name.update(cx, |field, cx| {
                    if field.value() == name {
                        field.set_value("", window, cx);
                    }
                });
            },
        );
    }

    fn remove(&self, team: &Team, member: &Member, window: &mut Window, cx: &mut Context<Self>) {
        let detail = if member.link.is_some() {
            "Their invitation stops working."
        } else {
            "Their chat with it is deleted."
        };
        let title = format!("Remove {}?", member.name);
        let answered = confirm(title, Some(detail.into()), "Remove", true, window, cx);
        let (team, id) = (team.id.clone(), member.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            if answered.await != Ok(true) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let asked = ask(&team, "/owner/remove", json!({ "id": id }), cx);
                follow(
                    this,
                    |this| &mut this.doing,
                    asked,
                    window,
                    cx,
                    |_, (), _, _| {},
                );
            })
            .ok();
        })
        .detach();
    }

    fn copy(&mut self, member: &Member, link: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        self.copied = Some(member.id.clone());
        cx.notify();
        let id = member.id.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            this.update(cx, |this, cx| {
                this.copied.take_if(|copied| *copied == id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn person(name: &str, cx: &App) -> Div {
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        h_flex()
            .h(px(46.))
            .gap(px(10.))
            .pl(px(12.))
            .pr(px(8.))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .size(px(24.))
                    .justify_center()
                    .rounded_full()
                    .bg(cx.palette().tint(0.12))
                    .text_size(px(12.))
                    .font_weight(MEDIUM)
                    .child(initial),
            )
            .child(div().flex_1().min_w_0().truncate().child(name.to_owned()))
    }

    fn member(&self, team: &Team, member: &Member, cx: &mut Context<Self>) -> Div {
        let id = |does: &str| SharedString::from(format!("{}-{does}", member.id));
        let copied = self.copied.as_ref() == Some(&member.id);
        Self::person(&member.name, cx)
            .children(member.link.clone().map(|link| {
                let member = member.clone();
                quiet_button(id("copy"), if copied { "Copied" } else { "Copy link" }).on_click(
                    cx.listener(move |this, _, _, cx| this.copy(&member, link.clone(), cx)),
                )
            }))
            .child(
                icon_button(id("remove"), IconName::X, format!("Remove {}", member.name)).on_click(
                    {
                        let (team, member) = (team.clone(), member.clone());
                        cx.listener(move |this, _, window, cx| {
                            this.remove(&team, &member, window, cx);
                        })
                    },
                ),
            )
    }
}

impl Render for Access {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(team) = self.team(cx) else {
            return div();
        };
        let hold = hold(&team);
        let members: Vec<_> = team
            .members
            .iter()
            .flatten()
            .map(|member| self.member(&team, member, cx))
            .collect();
        let why = if self.name.read(cx).value().trim().is_empty() {
            Some("Write their name first".into())
        } else {
            hold.clone()
        };
        // Said here, as a toast would be behind the dialog.
        let wrong = hold.or_else(|| self.doing.problem.clone());
        v_flex()
            .gap(px(14.))
            .child(
                boxed()
                    .child(Self::person(&team.you, cx).child(muted("Owner", cx).pr(px(4.))))
                    .children(members),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input(&self.name, "Name", false)),
                    )
                    .child(
                        main_button("invite", "Invite")
                            .h(px(26.))
                            .loading(self.doing.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.invite(window, cx)))
                            .held(why),
                    ),
            )
            .children(wrong.map(|wrong| div().text_color(cx.palette().red).child(wrong)))
    }
}
