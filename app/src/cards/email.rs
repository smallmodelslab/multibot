//! Asks whether to claim an email address for the bot, then says what came of
//! it.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div};
use gpui_base::SelectableText;
use serde::Deserialize;

use super::{CardView, Look, Place, frame};
use crate::{
    theme::MEDIUM,
    ui::{Held as _, muted},
};

#[derive(Deserialize)]
pub(super) struct Address {
    address: String,
}

pub(super) struct Claim;

impl Look for Claim {
    const FEATURE: &'static str = "email";
    type Data = Address;

    fn new(_: &Address, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self
    }

    fn draw(
        this: &mut CardView<Self>,
        _: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let claimed = this.chose("claim");
        let address = div()
            .font_weight(MEDIUM)
            .child(SelectableText::new("address", this.data.address.clone()));
        if !this.waiting() {
            return frame()
                .head(if claimed {
                    "Email address · Claimed"
                } else {
                    "Email address · Not claimed"
                })
                .muted(!claimed)
                .child(address)
                .into_any_element();
        }
        frame()
            .head("Email address")
            .child(address)
            .child(muted("It's yours for good: it can't be changed later.", cx))
            .action(this.declines("dismiss", "Dismiss", cx))
            .action(
                this.main_button("claim", "Claim", cx, |this, _, cx| {
                    this.decide("claim", None, cx);
                })
                .held(this.hold(cx)),
            )
            .into_any_element()
    }
}
