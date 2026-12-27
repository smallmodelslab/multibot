//! The link to a copy of the bot this thread was, which the user shared while
//! they had several: it works until they stop sharing it here.

use gpui::{App, Div, ParentElement as _, SharedString, Styled as _, div, px};
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    settings::parts::{copy, feature_hold},
    store::{self, Key},
    ui::{Held as _, boxed, confirm, red_button, row, section},
};

/// `src/shared/features/templates.ts`.
#[derive(Clone, Deserialize)]
struct Shared {
    link: SharedString,
}

pub fn shared_copy(thread: &SharedString, cx: &mut App) -> Option<Div> {
    let key = Key::feature("templates", "shared", Some(thread.clone()), Value::Null);
    let Shared { link } = store::read::<Option<Shared>>(&key, cx)?.as_ref().clone()?;
    let hold = feature_hold("templates", &*store::state(cx)?);
    let thread = thread.clone();
    let stop = red_button("stop-sharing", "Stop sharing", cx)
        .on_click(move |_, window, cx| {
            let answered = confirm(
                "Stop sharing this copy?",
                Some("Its link stops working for everyone.".into()),
                "Stop sharing",
                true,
                window,
                cx,
            );
            let (thread, key) = (thread.clone(), key.clone());
            cx.spawn(async move |cx| {
                if answered.await == Ok(true) {
                    let command =
                        feature_command("templates", "remove", Some(&*thread), Value::Null);
                    cx.update(|cx| store::send(command, Some(key), cx));
                }
            })
            .detach();
        })
        .held(hold);
    let address = div().truncate().text_size(px(13.)).child(link.clone());
    Some(
        section("Shared copy").child(
            boxed().child(
                row(address)
                    .child(copy("copy-shared-link", "Copy link", link))
                    .child(stop),
            ),
        ),
    )
}
