//! An action the bot asks leave for: what it is and is done with, why it is
//! asked, and the user's answers; then, in short, what came of it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_base::SelectableText;
use gpui_component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use multibot_client::protocol::{Millis, feature_command};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CardView, Look, Place, frame};
use crate::{
    nav::{Pane, go},
    store::{self, Key},
    theme::{ActivePalette as _, SEMIBOLD},
    time::time_of,
    toast,
    ui::{Held as _, IconName, icon, quiet_button},
};

#[derive(Deserialize)]
pub(super) struct Approval {
    action: String,
    #[serde(default)]
    inputs: Vec<Input>,
    /// The computer whose every command the user is asked about, when that is
    /// why this one is.
    computer: Option<Computer>,
    why: Option<String>,
    warning: Option<String>,
    /// The rule of the user's that asks first, when that is why.
    rule: Option<Rule>,
    /// The rule "Always allow" saves.
    allow: Option<String>,
    #[serde(default)]
    saved: bool,
    until: Option<Millis>,
}

#[derive(Deserialize)]
struct Input {
    label: String,
    value: String,
}

#[derive(Deserialize)]
struct Computer {
    name: String,
}

#[derive(Deserialize)]
struct Rule {
    id: String,
    text: String,
}

#[derive(Default)]
pub(super) struct Approving {
    /// Its rule is on its way to be saved, after it expired.
    saving: bool,
}

impl Approval {
    fn outcome(&self, choice: Option<&str>, name: &str) -> String {
        match (choice, &self.computer) {
            (Some("expired"), _) => {
                let saved = if self.saved {
                    ". Saved to your rules"
                } else {
                    ""
                };
                format!("Expired, {name} didn't do it{saved}")
            }
            (Some("never"), Some(computer)) => {
                format!("Denied. {name} never runs commands on {}", computer.name)
            }
            (Some("never" | "deny"), _) => "Denied".into(),
            (Some("always"), Some(computer)) => {
                format!(
                    "Allowed. {name} may always run commands on {}",
                    computer.name
                )
            }
            _ if self.saved => "Allowed. Saved to your rules".into(),
            _ => "Allowed".into(),
        }
    }
}

impl CardView<Approving> {
    /// What the action is done with, all of it there to read before allowing
    /// it: a command as it is written, and what is long scrolling in its place.
    fn inputs(&self, cx: &Context<Self>) -> impl gpui::IntoElement + use<> {
        let colors = cx.palette();
        let mono = cx.theme().mono_font_family.clone();
        let inputs = &self.data.inputs;
        let alone = inputs.len() == 1;
        let label = |label: &str| {
            div()
                .flex_shrink_0()
                .text_color(colors.text_secondary)
                .child(label.to_owned())
        };
        let rows: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let value = div()
                    .id(("input", index))
                    .min_w_0()
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(SelectableText::new(("value", index), input.value.clone()));
                // Those the runtime names so are written to run, not to read.
                if ["Command", "Code"].contains(&input.label.as_str()) {
                    v_flex()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(colors.background_0)
                        .when(!alone, |code| code.child(label(&input.label)))
                        .child(
                            value
                                .font_family(mono.clone())
                                .text_size(px(12.))
                                .line_height(relative(1.5)),
                        )
                } else {
                    h_flex()
                        .items_start()
                        .gap(px(10.))
                        .child(label(&input.label).min_w(px(48.)))
                        .child(value.flex_1())
                }
            })
            .collect();
        v_flex().gap(px(4.)).children(rows)
    }

    fn allow_next(&mut self, cx: &mut Context<Self>) {
        self.look.saving = true;
        let input = json!({ "cardId": self.of.card.id });
        let asks = feature_command("approvals", "allowNext", Some(self.thread()), input);
        let saved = store::call::<Value>(asks, cx);
        let key = Key::Thread(self.thread().clone());
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let loaded = cx.update(|cx| {
                if let Err(error) = &saved {
                    toast::error(error, cx);
                }
                store::reload(&key, cx)
            });
            loaded.await.ok();
            this.update(cx, |this, cx| {
                this.look.saving = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Look for Approving {
    const FEATURE: &'static str = "approvals";
    type Data = Approval;

    fn new(_: &Approval, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self::default()
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let hold = this.hold(cx);
        let data = &this.data;
        let rule_hint = data
            .allow
            .as_ref()
            .map(|allow| SharedString::from(format!("Saves the rule “{allow}”")));
        let note = |text: String| {
            div()
                .text_size(px(12.))
                .text_color(colors.text_muted)
                .child(text)
        };
        let why = |text: String| div().text_color(colors.text_secondary).child(text);
        if !this.waiting() {
            let choice = this.of.card.choice.as_deref();
            let offers = choice == Some("expired")
                && data.allow.is_some()
                && data.rule.is_none()
                && !data.saved;
            return frame()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(data.action.clone())
                        .child(note(data.outcome(choice, this.name()))),
                )
                .when(offers, |frame| {
                    let button = quiet_button("allow-next", "Always allow next time")
                        .disabled(this.look.saving)
                        .when_some(rule_hint, |button, hint| button.tooltip(hint))
                        .on_click(cx.listener(|this, _, _, cx| this.allow_next(cx)))
                        .held(hold);
                    frame.action(button)
                })
                .into_any_element();
        }
        let deciding = this.deciding(cx).is_some();
        let answer = |choice: &'static str,
                      label: &'static str,
                      hint: Option<SharedString>,
                      cx: &mut Context<CardView<Self>>| {
            this.button(choice, label, cx, move |this, _, cx| {
                this.decide(choice, None, cx);
            })
            .when_some(hint.filter(|_| !deciding), |button, hint| {
                button.tooltip(hint)
            })
            .held(hold.clone())
        };
        let allow = |label: &'static str, cx: &mut Context<CardView<Self>>| {
            this.main_button("once", label, cx, |this, _, cx| {
                this.decide("once", None, cx);
            })
            .held(hold.clone())
        };
        let warning = match data.warning.as_deref() {
            Some("undo") => Some("This can't be undone"),
            Some("security") => Some("This changes sign-in or security settings"),
            Some("shares") => Some("This shares your data outside this chat"),
            _ => None,
        };
        let frame = frame()
            .child(div().font_weight(SEMIBOLD).child(data.action.clone()))
            .when(!data.inputs.is_empty(), |frame| {
                frame.child(this.inputs(cx))
            })
            .children(data.why.clone().map(why))
            .children(data.computer.as_ref().map(|computer| {
                why(format!(
                    "You're asked before every command on {}.",
                    computer.name
                ))
            }))
            .children(data.rule.as_ref().map(|rule| {
                let place = SharedString::from(format!("approvals-rule-{}", rule.id));
                h_flex()
                    .gap(px(10.))
                    .justify_between()
                    .child(why(format!("Your rule asks first: “{}”", rule.text)).min_w_0())
                    .child(
                        quiet_button("edit-rule", "Edit rule")
                            .flex_shrink_0()
                            .on_click(move |_, _, cx| {
                                go(cx, |nav| {
                                    nav.pane = Some(Pane::Settings);
                                    nav.reveal = Some(place.clone());
                                });
                            }),
                    )
            }))
            .children(warning.map(|warning| {
                h_flex()
                    .gap(px(6.))
                    .text_color(colors.amber)
                    .child(icon(IconName::TriangleAlert).size(px(14.)))
                    .child(warning)
            }))
            .children(
                data.until
                    .map(|until| note(format!("Closes at {}", time_of(until)))),
            );
        if let Some(Computer { name }) = &data.computer {
            frame
                .action(answer(
                    "never",
                    "Never",
                    Some(format!("Stops all commands on {name}").into()),
                    cx,
                ))
                .action(answer("deny", "Deny once", None, cx))
                .action(answer(
                    "always",
                    "Always allow",
                    Some(format!("Stops asking before every command on {name}").into()),
                    cx,
                ))
                .action(allow("Allow once", cx))
        } else if data.rule.is_some() {
            frame
                .action(answer("deny", "Not now", None, cx))
                .action(allow("Allow", cx))
        } else {
            let saves = data.allow.is_some();
            frame
                .action(answer("deny", "Deny", None, cx))
                .when(saves, |frame| {
                    frame.action(answer("always", "Always allow", rule_hint, cx))
                })
                .action(allow(if saves { "Allow once" } else { "Allow" }, cx))
        }
        .into_any_element()
    }
}
