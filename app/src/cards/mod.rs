//! What a message shows for the user to decide or look at, in a bubble of the
//! bot's: each kind in a file of its feature's.

mod approvals;
mod checkins;
mod connect;
mod drafts;
mod email;
mod imessage;
mod pages;
mod results;
mod takeover;
mod vault;
mod voice;

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement, Render, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{button::Button, h_flex, text::TextView, tooltip::Tooltip, v_flex};
use multibot_client::protocol::{Card, CardState, Host, Message, command};
use serde::{Deserialize as _, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    store::{self, Key},
    talk::Talk,
    theme::{ActivePalette as _, SEMIBOLD},
    toast,
    ui::{Held as _, main_button, prose, quiet_button},
};

/// How every kind of card is laid out: what it is about, over what it says,
/// then why it failed, and its answers until the user gives one.
#[derive(IntoElement)]
pub struct Frame {
    head: Option<AnyElement>,
    /// What hovering its head shows.
    hint: Option<SharedString>,
    children: Vec<AnyElement>,
    error: Option<SharedString>,
    /// An answer apart from the others, at their other end.
    aside: Option<AnyElement>,
    actions: Vec<AnyElement>,
    width: Option<f32>,
    /// It came to nothing.
    muted: bool,
}

pub fn frame() -> Frame {
    Frame {
        head: None,
        hint: None,
        children: Vec::new(),
        error: None,
        aside: None,
        actions: Vec::new(),
        width: None,
        muted: false,
    }
}

impl Frame {
    pub fn head(mut self, head: impl IntoElement) -> Self {
        self.head = Some(head.into_any_element());
        self
    }

    pub fn hint(mut self, hint: Option<impl Into<SharedString>>) -> Self {
        self.hint = hint.map(Into::into);
        self
    }

    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// One of its answers, the one that does something last.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn aside(mut self, action: impl IntoElement) -> Self {
        self.aside = Some(action.into_any_element());
        self
    }

    /// As wide as this where there is room, however little it says.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

impl ParentElement for Frame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Frame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.palette();
        v_flex()
            .max_w_full()
            .gap(px(4.))
            // As wide as it is at least, where there is room.
            .child(
                div()
                    .w(px(self.width.unwrap_or(220.)))
                    .max_w_full()
                    .mb(px(-4.)),
            )
            .children(self.head.map(|head| {
                div()
                    .id("card-head")
                    .text_size(px(12.))
                    .font_weight(SEMIBOLD)
                    .text_color(colors.text_secondary)
                    .child(head)
                    .when_some(self.hint, |head, hint| {
                        head.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    })
            }))
            .child(
                v_flex()
                    .gap(px(8.))
                    .when(self.muted, |text| text.text_color(colors.text_muted))
                    .children(self.children),
            )
            .children(self.error.map(|error| {
                div()
                    .text_size(px(12.5))
                    .text_color(colors.red)
                    .child(error)
            }))
            .when(!self.actions.is_empty() || self.aside.is_some(), |frame| {
                frame.child(
                    h_flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(4.))
                        .children(self.aside.map(|aside| div().mr_auto().child(aside)))
                        .children(self.actions),
                )
            })
    }
}

/// How one kind of card looks, with what the window keeps of it meanwhile.
trait Look: Sized + 'static {
    /// The feature that takes its answers.
    const FEATURE: &'static str;
    type Data: DeserializeOwned;

    fn new(
        data: &Self::Data,
        of: &Place,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> Self;

    /// The card became another, as once the user answered it.
    fn changed(
        _this: &mut CardView<Self>,
        _window: &mut Window,
        _cx: &mut Context<CardView<Self>>,
    ) {
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement;
}

/// A card in its conversation.
struct Place {
    talk: Talk,
    message: SharedString,
    card: Card,
}

struct CardView<L: Look> {
    of: Place,
    data: L::Data,
    look: L,
}

/// The answers on their way to their cards' servers, by thread, message and
/// card, as a card is made anew when its conversation is opened again.
#[derive(Default)]
struct Deciding(HashMap<Answered, &'static str>);
impl Global for Deciding {}

type Answered = (SharedString, SharedString, String);

const ANSWERED: &str = "Your answer is on its way";

/// One of them came to its server, or failed to.
fn decided(card: &Answered, cx: &mut App) {
    cx.default_global::<Deciding>().0.remove(card);
    cx.refresh_windows();
}

impl<L: Look> CardView<L> {
    fn waiting(&self) -> bool {
        self.of.card.state == CardState::Waiting
    }

    fn chose(&self, choice: &str) -> bool {
        self.of.card.choice.as_deref() == Some(choice)
    }

    fn name(&self) -> &SharedString {
        &self.of.talk.name
    }

    fn thread(&self) -> &SharedString {
        &self.of.talk.id
    }

    /// The answer on its way.
    fn deciding(&self, cx: &App) -> Option<&'static str> {
        let deciding = cx.try_global::<Deciding>()?;
        deciding.0.get(&self.answered()).copied()
    }

    fn answered(&self) -> Answered {
        let Place { message, card, .. } = &self.of;
        (self.thread().clone(), message.clone(), card.id.clone())
    }

    /// Says that an answer is on its way, until it is `decided`.
    fn decides(&self, choice: &'static str, cx: &mut Context<Self>) -> Answered {
        let answered = self.answered();
        let deciding = cx.default_global::<Deciding>();
        deciding.0.insert(answered.clone(), choice);
        cx.notify();
        answered
    }

    /// Why it can't be answered here now.
    fn hold(&self, cx: &App) -> Option<SharedString> {
        hold(L::FEATURE, &self.of.talk, &hosts(cx))
    }

    /// Gives its server the user's answer. The card says what they chose only
    /// once that server has it.
    fn decide(&mut self, choice: &'static str, input: Option<Value>, cx: &mut Context<Self>) {
        self.decide_with(choice, Task::ready(Ok(input)), cx);
    }

    /// The same with what takes a moment to gather, whether or not the user
    /// stays in the conversation meanwhile.
    fn decide_with(
        &mut self,
        choice: &'static str,
        input: Task<anyhow::Result<Option<Value>>>,
        cx: &mut Context<Self>,
    ) {
        if self.deciding(cx).is_some() {
            return;
        }
        let answered = self.decides(choice, cx);
        let mut args = json!({
            "threadId": &**self.thread(),
            "messageId": &*self.of.message,
            "cardId": self.of.card.id,
            "choice": choice,
        });
        let key = Key::Thread(self.thread().clone());
        cx.spawn(async move |_, cx| {
            let done = async {
                if let Some(input) = input.await? {
                    args["input"] = input;
                }
                let decide = command("card.decide", args);
                cx.update(|cx| store::call::<Value>(decide, cx)).await
            }
            .await;
            match done {
                Ok(_) => {
                    cx.update(|cx| store::reload(&key, cx)).await.ok();
                }
                Err(error) => cx.update(|cx| {
                    toast::error(&error, cx);
                    store::refresh(&key, cx);
                }),
            }
            cx.update(|cx| decided(&answered, cx));
        })
        .detach();
    }

    /// One of its buttons, which waits while an answer is on its way.
    fn button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        quiet_button(id, label)
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
            .held(self.deciding(cx).map(|_| ANSWERED))
    }

    /// The one that does what the card is for.
    fn main_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        main_button(id, label)
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
            .held(self.deciding(cx).map(|_| ANSWERED))
    }

    /// An answer that leaves things as they are, held only by its server.
    fn declines(
        &self,
        choice: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Button {
        self.button(choice, label, cx, move |this, _, cx| {
            this.decide(choice, None, cx);
        })
        .held(self.hold(cx))
    }
}

impl<L: Look> Render for CardView<L> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        L::draw(self, window, cx)
    }
}

pub fn hosts(cx: &App) -> Vec<Host> {
    store::state(cx).map_or_else(Vec::new, |state| state.hosts.clone())
}

/// Why what a feature of a thread's shows can't be used: its server can't be
/// reached, or its release is from before the feature.
pub fn hold(feature: &str, talk: &Talk, hosts: &[Host]) -> Option<SharedString> {
    let Some(writer) = hosts.iter().find(|host| host.id == talk.thread.server) else {
        return Some("The computer running this thread can't be reached.".into());
    };
    (!writer.can(feature)).then(|| format!("Update Multibot on {} first.", writer.name).into())
}

/// A card that is there, to draw and to keep up with what its server says.
trait Shown {
    /// Takes it on as it is now; false where it can no longer be read.
    fn set(&self, talk: &Talk, card: &Card, window: &mut Window, cx: &mut App) -> bool;
    fn draw(&self) -> AnyElement;
}

impl<L: Look> Shown for Entity<CardView<L>> {
    fn set(&self, talk: &Talk, card: &Card, window: &mut Window, cx: &mut App) -> bool {
        self.update(cx, |this, cx| {
            if this.of.talk != *talk {
                this.of.talk = talk.clone();
            }
            if this.of.card == *card {
                return true;
            }
            let Ok(data) = L::Data::deserialize(&card.data) else {
                return false;
            };
            this.data = data;
            this.of.card = card.clone();
            L::changed(this, window, cx);
            true
        })
    }

    fn draw(&self) -> AnyElement {
        self.clone().into_any_element()
    }
}

/// The cards of a conversation, which keep what the user does with them while
/// it is open.
#[derive(Default)]
pub struct Cards(HashMap<String, Box<dyn Shown>>);

impl Cards {
    pub fn card(
        &mut self,
        talk: &Talk,
        message: &Message,
        card: &Card,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if let Some(shown) = self.0.get(&card.id)
            && shown.set(talk, card, window, cx)
        {
            return shown.draw();
        }
        let of = Place {
            talk: talk.clone(),
            message: message.id.clone().into(),
            card: card.clone(),
        };
        let shown = open(of, window, cx);
        let drawn = shown.draw();
        self.0.insert(card.id.clone(), shown);
        drawn
    }

    pub fn draft(
        &mut self,
        talk: &Talk,
        message: &Message,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        // As a card of its own, it goes by its message.
        let card = Card {
            id: message.id.clone(),
            kind: "imessage".into(),
            at: message.draft.as_ref()?.at,
            data: serde_json::to_value(message.draft.as_ref()?).ok()?,
            ..Card::default()
        };
        Some(self.card(talk, message, &card, window, cx))
    }
}

fn open(of: Place, window: &mut Window, cx: &mut App) -> Box<dyn Shown> {
    match of.card.kind.as_str() {
        "approval" => show::<approvals::Approving>(of, window, cx),
        "suggested-routine" => show::<checkins::Suggested>(of, window, cx),
        "signed-out" => show::<checkins::SignedOut>(of, window, cx),
        "connect" => show::<connect::Connect>(of, window, cx),
        "copyDraft" => show::<drafts::Copying>(of, window, cx),
        "outgoing" => show::<drafts::Outgoing>(of, window, cx),
        "emailClaim" => show::<email::Claim>(of, window, cx),
        "imessage" => show::<imessage::Texting>(of, window, cx),
        "takeover" => show::<takeover::Taking>(of, window, cx),
        "form" => show::<vault::Form>(of, window, cx),
        "secret" => show::<vault::Secret>(of, window, cx),
        "memo" => show::<voice::Memo>(of, window, cx),
        "voiceChat" => show::<voice::VoiceChat>(of, window, cx),
        "page" => show::<pages::Page>(of, window, cx),
        "result" => show::<results::Found>(of, window, cx),
        _ => show::<Plain>(of, window, cx),
    }
}

fn show<L: Look>(of: Place, window: &mut Window, cx: &mut App) -> Box<dyn Shown> {
    let Ok(data) = L::Data::deserialize(&of.card.data) else {
        return show::<Plain>(of, window, cx);
    };
    Box::new(cx.new(|cx| CardView {
        look: L::new(&data, &of, window, cx),
        of,
        data,
    }))
}

/// A card of a kind this app doesn't know, in plain words.
struct Plain;

impl Look for Plain {
    const FEATURE: &'static str = "";
    type Data = Value;

    fn new(_: &Value, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let text = this.of.card.text.clone();
        if !this.waiting() {
            return prose(TextView::markdown("text", text), cx)
                .selectable(true)
                .into_any_element();
        }
        frame()
            .child(text)
            .action(
                main_button("answer", "Answer")
                    .held(Some("Update Multibot on this computer to answer this.")),
            )
            .into_any_element()
    }
}
