//! What a message shows for the user to decide or look at, in a bubble of the
//! bot's.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};
use multibot_client::protocol::{Card, Message};

use crate::{
    talk::Talk,
    theme::{ActivePalette as _, SEMIBOLD},
};

/// How every kind of card is laid out: what it is about, over what it says,
/// then why it failed, and its answers until the user gives one.
#[derive(IntoElement)]
pub struct Frame {
    head: Option<AnyElement>,
    children: Vec<AnyElement>,
    error: Option<SharedString>,
    actions: Vec<AnyElement>,
    /// It came to nothing.
    muted: bool,
}

pub fn frame() -> Frame {
    Frame {
        head: None,
        children: Vec::new(),
        error: None,
        actions: Vec::new(),
        muted: false,
    }
}

impl Frame {
    pub fn head(mut self, head: impl IntoElement) -> Self {
        self.head = Some(head.into_any_element());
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
            .min_w(px(220.))
            .gap(px(4.))
            .children(self.head.map(|head| {
                div()
                    .text_size(px(12.))
                    .font_weight(SEMIBOLD)
                    .text_color(colors.text_secondary)
                    .child(head)
            }))
            .child(
                v_flex()
                    .gap_2()
                    .when(self.muted, |text| text.text_color(colors.text_muted))
                    .children(self.children),
            )
            .children(self.error.map(|error| {
                div()
                    .text_size(px(12.5))
                    .text_color(colors.red)
                    .child(error)
            }))
            .when(!self.actions.is_empty(), |frame| {
                frame.child(h_flex().justify_end().gap_2().pt_1().children(self.actions))
            })
    }
}

/// A card as its kind draws it; one of a kind this app doesn't know says it in
/// plain words.
pub fn card(
    _talk: &Talk,
    _message: &Message,
    card: &Card,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    frame().child(card.text.clone()).into_any_element()
}
