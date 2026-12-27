//! What the bot asks the user to fill in or keep for it without being shown
//! it. What they type goes to their server with their answer, and is kept
//! nowhere here: a card left half filled is empty when it is next shown.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    v_flex,
};
use multibot_client::protocol::Host;
use serde::Deserialize;
use serde_json::json;

use super::{CardView, Look, Place, frame, hosts};
use crate::{
    theme::ActivePalette as _,
    ui::{Held as _, IconName, icon},
};

#[derive(Deserialize)]
pub(super) struct Asked {
    why: String,
    /// The site, or the app and its computer, as the user knows them.
    #[serde(rename = "where")]
    at: String,
    place: In,
    /// The server whose Chrome or screen it is on.
    server: Server,
    fields: Vec<Field>,
    /// What of the vault goes in, once the user lets it.
    item: Option<Item>,
    /// What keeping their answers would save, if anything.
    saves: Option<String>,
    failure: Option<String>,
    #[serde(default)]
    saved: bool,
}

#[derive(Deserialize)]
struct In {
    kind: String,
}

#[derive(Deserialize)]
struct Server {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Item {
    name: String,
}

#[derive(Deserialize)]
struct Field {
    label: String,
    kind: String,
}

impl Field {
    /// Whether nothing may show it.
    fn secret(&self) -> bool {
        ["password", "code", "other"].contains(&self.kind.as_str())
    }
}

impl Asked {
    /// What the bot isn't shown of what goes in. An app's fields are on the
    /// screen it sees, but for those that hide what is typed.
    fn unseen(&self) -> Option<String> {
        if self.place.kind == "tab" {
            return Some(if self.item.is_some() {
                "it".into()
            } else {
                "what you type".into()
            });
        }
        let secret: Vec<_> = self
            .fields
            .iter()
            .filter(|field| field.secret())
            .map(|field| field.label.to_lowercase())
            .collect();
        (!secret.is_empty()).then(|| format!("the {}", secret.join(" and ")))
    }

    /// Why the page or the app can't be filled now.
    fn hold(&self, hosts: &[Host]) -> Option<SharedString> {
        let there = hosts
            .iter()
            .any(|host| host.id == self.server.id && host.online);
        (!there).then(|| format!("{} has it open, and isn't online.", self.server.name).into())
    }
}

/// What a card is about, with a lock whose hint says what becomes of what is
/// typed into it.
fn locked(title: String, kept: Option<String>) -> impl IntoElement {
    h_flex().gap(px(3.)).child(title).children(kept.map(|kept| {
        Button::new("lock")
            .ghost()
            .size(px(18.))
            .rounded(px(5.))
            .icon(icon(IconName::Lock).size(px(12.)))
            .accessibility_label(kept.clone())
            .tooltip(kept)
    }))
}

/// Fields in one box with a line between them, lit while one has the caret.
fn fields(lit: bool, rows: Vec<AnyElement>, cx: &gpui::App) -> impl IntoElement + use<> {
    let colors = cx.palette();
    v_flex()
        .rounded(px(10.))
        .bg(colors.field)
        .border_1()
        .border_color(if lit {
            colors.focus
        } else {
            colors.field_border
        })
        .text_size(px(13.))
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            h_flex()
                .min_h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .justify_between()
                .when(index > 0, |row| {
                    row.border_t_1().border_color(colors.border)
                })
                .child(row)
        }))
}

pub(super) struct Form {
    fields: Vec<Entity<InputState>>,
    save: bool,
    _entering: Vec<Subscription>,
}

impl CardView<Form> {
    /// Why it can't be filled in now, once nothing else holds it.
    fn missing(&self, cx: &gpui::App) -> Option<SharedString> {
        if let Some(hold) = self.hold(cx).or_else(|| self.data.hold(&hosts(cx))) {
            return Some(hold);
        }
        let fields = self.data.fields.iter().zip(&self.look.fields);
        let (field, _) = fields
            .filter(|_| self.data.item.is_none())
            .find(|(_, state)| state.read(cx).value().trim().is_empty())?;
        Some(format!("Enter the {} first.", field.label.to_lowercase()).into())
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        if self.missing(cx).is_some() {
            return;
        }
        let input = if self.data.item.is_some() {
            json!({})
        } else {
            let values: Vec<_> = self
                .look
                .fields
                .iter()
                .map(|field| field.read(cx).value().to_string())
                .collect();
            json!({ "save": self.look.save, "values": values })
        };
        self.decide("fill", Some(input), cx);
    }
}

impl Look for Form {
    const FEATURE: &'static str = "vault";
    type Data = Asked;

    fn new(
        data: &Asked,
        of: &Place,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> Self {
        let waits = of.card.choice.is_none() && data.item.is_none();
        let fields: Vec<_> = data
            .fields
            .iter()
            .filter(|_| waits)
            .map(|field| cx.new(|cx| InputState::new(window, cx).masked(field.secret())))
            .collect();
        let entering = fields
            .iter()
            .map(|field| {
                cx.subscribe(field, |this, _, event, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.fill(cx);
                    }
                    cx.notify();
                })
            })
            .collect();
        Self {
            fields,
            save: false,
            _entering: entering,
        }
    }

    fn changed(this: &mut CardView<Self>, _: &mut Window, _: &mut Context<CardView<Self>>) {
        if !this.waiting() {
            this.look.fields.clear();
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let data = &this.data;
        let bot = this.name();
        let unseen = data.unseen();
        if !this.waiting() {
            let filled = this.chose("fill");
            let mut says = match (filled, &data.failure) {
                (false, _) => "Not filled in.",
                (true, Some(_)) => "Could not be filled in.",
                (true, None) => "Filled in.",
            }
            .to_owned();
            if let Some(unseen) = unseen {
                says += &format!(" {bot} isn't shown {unseen}.");
            }
            if data.saved {
                says += " Saved to your vault.";
            }
            return frame()
                .head(data.at.clone())
                .error(data.failure.clone().filter(|_| filled))
                .muted(!filled || data.failure.is_some())
                .child(says)
                .into_any_element();
        }
        let deciding = this.deciding(cx).is_some();
        let kept = unseen.map(|unseen| {
            format!(
                "Goes straight into {}. {bot} isn't shown {unseen}.",
                data.at
            )
        });
        let shown = frame().head(locked(data.at.clone(), kept)).width(360.);
        let shown = if let Some(item) = &data.item {
            shown.child(format!(
                "{}, from your vault, goes in here. {bot} can't tell which website an app shows, so check that it is the right one.",
                item.name
            ))
        } else {
            let colors = cx.palette();
            let label = |label: &str| {
                div()
                    .flex_shrink_0()
                    .text_color(colors.text_secondary)
                    .child(label.to_owned())
            };
            let lit = this
                .look
                .fields
                .iter()
                .any(|field| field.focus_handle(cx).is_focused(window));
            let mut rows: Vec<_> = data
                .fields
                .iter()
                .zip(&this.look.fields)
                .map(|(field, state)| {
                    h_flex()
                        .flex_1()
                        .gap(px(10.))
                        .child(label(&field.label))
                        .child(
                            Input::new(state)
                                .appearance(false)
                                .small()
                                .flex_1()
                                .aria_label(field.label.clone())
                                .disabled(deciding),
                        )
                        .into_any_element()
                })
                .collect();
            if data.saves.is_some() {
                rows.push(
                    h_flex()
                        .flex_1()
                        .justify_between()
                        .child(label("Save to your vault"))
                        .child(
                            Switch::new("save")
                                .small()
                                .checked(this.look.save)
                                .disabled(deciding)
                                .accessibility_label("Save to your vault")
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    this.look.save = *on;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
            }
            shown.child(data.why.clone()).child(fields(lit, rows, cx))
        };
        shown
            .action(this.declines("dismiss", "Not now", cx))
            .action(
                this.main_button("fill", "Fill in", cx, |this, _, cx| this.fill(cx))
                    .held(this.missing(cx)),
            )
            .into_any_element()
    }
}

#[derive(Deserialize)]
pub(super) struct Kept {
    name: String,
    description: String,
    why: String,
}

/// Stands for the end of a line in a secret of several, as a key file is, in
/// the one line its field has.
const LINE: char = '\u{E000}';

pub(super) struct Secret {
    field: Option<Entity<InputState>>,
    _entering: Option<Subscription>,
}

impl CardView<Secret> {
    fn missing(&self, cx: &gpui::App) -> Option<SharedString> {
        self.hold(cx).or_else(|| {
            let field = self.look.field.as_ref()?;
            let empty = field.read(cx).value().trim().is_empty();
            empty.then(|| "Enter it first.".into())
        })
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.missing(cx).is_some() {
            return;
        }
        let Some(field) = &self.look.field else {
            return;
        };
        let value = field.read(cx).value().replace(LINE, "\n");
        self.decide("save", Some(json!({ "value": value })), cx);
    }
}

impl Look for Secret {
    const FEATURE: &'static str = "vault";
    type Data = Kept;

    fn new(data: &Kept, of: &Place, window: &mut Window, cx: &mut Context<CardView<Self>>) -> Self {
        if of.card.choice.is_some() {
            return Self {
                field: None,
                _entering: None,
            };
        }
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(data.description.clone())
        });
        let entering = cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save(cx);
            }
            cx.notify();
        });
        Self {
            field: Some(field),
            _entering: Some(entering),
        }
    }

    fn changed(this: &mut CardView<Self>, _: &mut Window, _: &mut Context<CardView<Self>>) {
        if !this.waiting() {
            this.look.field = None;
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let data = &this.data;
        let Some(field) = this.look.field.clone().filter(|_| this.waiting()) else {
            let saved = this.chose("save");
            return frame()
                .head(data.name.clone())
                .muted(!saved)
                .child(if saved {
                    "Saved securely and kept private."
                } else {
                    "Not saved."
                })
                .into_any_element();
        };
        let bot = this.name();
        let kept = format!("Kept in your vault for {bot}'s commands. {bot} isn't shown it.");
        let lit = field.focus_handle(cx).is_focused(window);
        let input = Input::new(&field)
            .appearance(false)
            .small()
            .flex_1()
            .mx(px(-8.))
            .aria_label(data.description.clone())
            .disabled(this.deciding(cx).is_some())
            .on_paste(move |item, window, cx| {
                let Some(text) = item.text().filter(|text| text.contains('\n')) else {
                    return false;
                };
                let line = text.replace("\r\n", "\n").replace('\n', &LINE.to_string());
                field.update(cx, |field, cx| field.replace(line, window, cx));
                true
            });
        frame()
            .head(locked(data.name.clone(), Some(kept)))
            .width(360.)
            .child(data.why.clone())
            .child(fields(lit, vec![input.into_any_element()], cx))
            .action(this.declines("dismiss", "Not now", cx))
            .action(
                this.main_button("save", "Save securely", cx, |this, _, cx| this.save(cx))
                    .held(this.missing(cx)),
            )
            .into_any_element()
    }
}
