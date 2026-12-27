//! A new team bot: who it is, how it looks, what it's for, and what it runs
//! on, an invite to Multibot Cloud and the key everyone's chats are paid with.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use multibot_client::protocol::{Accessories, feature_command};
use serde_json::json;

use super::{
    LONGEST_INSTRUCTIONS, LONGEST_NAME,
    look::{GLASSES, HATS, colors, wearing},
};
use crate::{
    avatar::Avatar,
    nav::open_thread,
    settings::parts::{Doing, follow, hidden, input, written},
    store, team,
    theme::{ActivePalette as _, BOT_COLORS, DISPLAY},
    ui::{Held as _, IconName, icon_button, main_button, muted},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Name,
    Look,
    Purpose,
    Hosting,
    /// It is there to be greeted.
    Made,
}

const STEPS: [Step; 4] = [Step::Name, Step::Look, Step::Purpose, Step::Hosting];

struct NewTeam {
    step: Step,
    /// The user got past the name, so there is more to lose than that.
    named: bool,
    name: Entity<InputState>,
    purpose: Entity<TextareaState>,
    invite: Entity<InputState>,
    key: Entity<InputState>,
    hue: f32,
    worn: Accessories,
    doing: Doing,
    made: Option<String>,
    /// Keeps Enter in the dialog where there is nothing to write.
    body: FocusHandle,
    _writing: Vec<Subscription>,
}

/// The first colour no other bot wears yet, then round again.
fn next_hue(cx: &mut App) -> f32 {
    let own = store::threads(cx).map(|threads| threads.bot.hue);
    let teams = team::teams(cx).unwrap_or_default();
    let used: Vec<_> = own
        .into_iter()
        .chain(teams.iter().map(|team| team.hue))
        .collect();
    BOT_COLORS
        .iter()
        .find(|(_, hue, _)| !used.contains(hue))
        .unwrap_or(&BOT_COLORS[used.len() % BOT_COLORS.len()])
        .1
}

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| NewTeam::new(window, cx));
    let field = view.read(cx).name.read(cx).focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let foot = view.update(cx, |view, cx| view.foot(cx));
        let entered = view.clone();
        dialog
            .w(px(400.))
            .overlay_closable(!view.read(cx).begun(cx))
            .on_ok(move |_, window, cx| {
                entered.update(cx, |view, cx| view.next(window, cx));
                false
            })
            .child(view.clone())
            .footer(foot)
    });
    field.focus(window, cx);
}

impl NewTeam {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name")
                .validate(|name, _| name.encode_utf16().count() <= LONGEST_NAME)
        });
        let purpose = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 9)
                .submit_on_enter(true)
                .placeholder("What's it for?")
        });
        let invite = written("", "Multibot Cloud invite code", window, cx);
        let key = hidden("Anthropic API key", window, cx);
        fn changed(this: &mut NewTeam, event: &InputEvent, cx: &mut Context<NewTeam>) {
            if matches!(event, InputEvent::Change) {
                this.doing.problem = None;
                cx.notify();
            }
        }
        let mut writing: Vec<_> = [&name, &invite, &key]
            .into_iter()
            .map(|field| cx.subscribe(field, |this, _, event, cx| changed(this, event, cx)))
            .collect();
        writing.push(cx.subscribe(&purpose, |this, _, event, cx| changed(this, event, cx)));
        Self {
            step: Step::Name,
            named: false,
            name,
            purpose,
            invite,
            key,
            hue: next_hue(cx),
            worn: Accessories {
                hat: "none".into(),
                glasses: "none".into(),
            },
            doing: Doing::default(),
            made: None,
            body: cx.focus_handle(),
            _writing: writing,
        }
    }

    /// Whether there is something in it to lose.
    fn begun(&self, cx: &App) -> bool {
        match self.step {
            Step::Made => false,
            _ => self.named || !Self::says(&self.name, cx).is_empty(),
        }
    }

    fn says(field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().trim().to_owned()
    }

    /// Why the step can't be left yet.
    fn hold(&self, cx: &App) -> Option<&'static str> {
        let missing = |field| Self::says(field, cx).is_empty();
        match self.step {
            Step::Name if missing(&self.name) => Some("Give it a name first"),
            Step::Purpose
                if self.purpose.read(cx).value().trim().encode_utf16().count()
                    > LONGEST_INSTRUCTIONS =>
            {
                Some("Shorten the instructions to 20,000 characters or fewer")
            }
            Step::Hosting if missing(&self.invite) => Some("Paste your invite code first"),
            Step::Hosting if missing(&self.key) => Some("Paste a key first"),
            _ => None,
        }
    }

    fn to(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        self.named = true;
        self.doing.problem = None;
        let field = match step {
            Step::Name => self.name.read(cx).focus_handle(cx),
            Step::Purpose => self.purpose.read(cx).focus_handle(cx),
            Step::Hosting => self.invite.read(cx).focus_handle(cx),
            Step::Look | Step::Made => self.body.clone(),
        };
        field.focus(window, cx);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = STEPS.iter().position(|step| *step == self.step);
        if let Some(before) = at.and_then(|at| at.checked_sub(1)) {
            self.to(STEPS[before], window, cx);
        }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hold(cx).is_some() || self.doing.busy {
            return;
        }
        match self.step {
            Step::Name => self.to(Step::Look, window, cx),
            Step::Look => self.to(Step::Purpose, window, cx),
            Step::Purpose => self.to(Step::Hosting, window, cx),
            Step::Hosting => self.make(window, cx),
            Step::Made => {
                if let Some(id) = &self.made {
                    let id = team::chat(id);
                    window.close_dialog(cx);
                    open_thread(id, cx);
                }
            }
        }
    }

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let user = store::state(cx).map(|state| state.user.clone());
        let owner: String = user
            .unwrap_or_default()
            .trim()
            .chars()
            .take(LONGEST_NAME)
            .collect();
        let purpose = self.purpose.read(cx).value();
        let input = json!({
            "bot": {
                "accessories": self.worn,
                "hue": self.hue,
                "instructions": purpose.trim(),
                "name": Self::says(&self.name, cx),
            },
            "invite": Self::says(&self.invite, cx),
            "key": Self::says(&self.key, cx),
            "owner": if owner.is_empty() { "Owner".into() } else { owner },
            "timeZone": iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
        });
        let made = store::call::<String>(feature_command("team", "create", None, input), cx);
        let listed = cx.spawn(async move |_, cx| {
            let id = made.await?;
            cx.update(|cx| store::reload(&team::key(), cx)).await.ok();
            anyhow::Ok(id)
        });
        follow(
            self,
            |this| &mut this.doing,
            listed,
            window,
            cx,
            |this, id, window, cx| {
                this.made = Some(id);
                this.to(Step::Made, window, cx);
            },
        );
    }

    fn look(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        let set = move |change: Box<dyn FnOnce(&mut Self)>, cx: &mut App| {
            this.update(cx, |this, cx| {
                change(this);
                cx.notify();
            });
        };
        let hue = self.hue;
        let with = |hat: Option<&str>, glasses: Option<&str>| Accessories {
            hat: hat.unwrap_or(&self.worn.hat).to_owned(),
            glasses: glasses.unwrap_or(&self.worn.glasses).to_owned(),
        };
        let colors = colors(
            hue,
            {
                let set = set.clone();
                move |hue, cx| set(Box::new(move |this| this.hue = hue), cx)
            },
            cx,
        );
        let hats = wearing(
            &HATS,
            hue,
            |hat| with(Some(hat), None),
            &self.worn.hat,
            {
                let set = set.clone();
                move |hat, cx| set(Box::new(move |this| this.worn.hat = hat.into()), cx)
            },
            cx,
        );
        let glasses = wearing(
            &GLASSES,
            hue,
            |glasses| with(None, Some(glasses)),
            &self.worn.glasses,
            move |glasses, cx| {
                set(Box::new(move |this| this.worn.glasses = glasses.into()), cx);
            },
            cx,
        );
        v_flex()
            .gap(px(8.))
            .child(div().px(px(16.)).pb(px(8.)).child(colors))
            .child(hats)
            .child(glasses)
            .into_any_element()
    }

    fn name(&self, cx: &App) -> AnyElement {
        if self.step == Step::Name {
            return Input::new(&self.name)
                .aria_label("Name")
                .appearance(false)
                .h(px(40.))
                .text_center()
                .font_family(DISPLAY)
                .text_size(px(24.))
                .line_height(px(32.))
                .into_any_element();
        }
        // Where the field had it.
        h_flex()
            .h(px(40.))
            .items_start()
            .justify_center()
            .line_height(px(32.))
            .child(
                div()
                    .truncate()
                    .font_family(DISPLAY)
                    .text_size(px(24.))
                    .child(Self::says(&self.name, cx)),
            )
            .into_any_element()
    }

    fn foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.palette();
        let does = match self.step {
            Step::Hosting => "Create",
            Step::Made => "Say hello",
            _ => "Next",
        };
        let at = STEPS.iter().position(|step| *step == self.step);
        let back = at.is_some_and(|at| at > 0) && !self.doing.busy;
        h_flex()
            .relative()
            .w_full()
            .h(px(28.))
            .when(back, |foot| {
                foot.child(
                    icon_button("back", IconName::ChevronLeft, "Back")
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
            })
            .children(at.map(|at| {
                h_flex()
                    .absolute()
                    .inset_0()
                    .justify_center()
                    .gap(px(6.))
                    .children((0..STEPS.len()).map(|each| {
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(colors.tint(if each == at { 0.7 } else { 0.18 }))
                    }))
            }))
            .child(div().flex_1())
            .child(
                main_button("next", does)
                    .loading(self.doing.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.next(window, cx)))
                    .held(self.hold(cx)),
            )
    }
}

impl Render for NewTeam {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let busy = self.doing.busy;
        let body = match self.step {
            Step::Name | Step::Made => None,
            Step::Look => Some(self.look(cx)),
            Step::Purpose => Some(
                div()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(px(10.))
                    .child(
                        Textarea::new(&self.purpose)
                            .aria_label("What's it for?")
                            .appearance(false)
                            .px(px(2.))
                            .py(px(2.))
                            .text_size(px(13.))
                            .line_height(px(20.)),
                    )
                    .into_any_element(),
            ),
            Step::Hosting => Some(
                v_flex()
                    .gap(px(8.))
                    .child(input(&self.invite, "Multibot Cloud invite code", busy))
                    .child(input(&self.key, "Anthropic API key", busy))
                    .child(muted("Everyone's chats use your key.", cx))
                    .into_any_element(),
            ),
        };
        let face = Avatar::of("new-team-bot", self.hue, self.worn.clone(), px(104.));
        v_flex()
            .track_focus(&self.body)
            .pt(px(16.))
            .pb(px(8.))
            .gap(px(16.))
            .child(
                v_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(face)
                    .child(div().w_full().child(self.name(cx))),
            )
            .children(body.map(|body| {
                div().child(body).with_animation(
                    SharedString::from(format!("step-{:?}", self.step)),
                    Animation::new(Duration::from_millis(220)),
                    |body, at| body.opacity(at),
                )
            }))
            .children(
                self.doing
                    .problem
                    .clone()
                    .map(|problem| div().text_color(colors.red).child(problem)),
            )
    }
}
