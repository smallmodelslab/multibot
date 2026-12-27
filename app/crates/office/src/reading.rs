//! Reading a file off the main thread.

use std::panic::{AssertUnwindSafe, catch_unwind};

use gpui::{AnyElement, App, Div, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::{ActiveTheme as _, spinner::Spinner};

use crate::bytes::{DAMAGED, Unreadable};

pub enum Reading<T> {
    Under,
    Done(T),
    Failed(Unreadable),
}

impl<T> Reading<T> {
    pub fn done(&self) -> Option<&T> {
        match self {
            Self::Done(value) => Some(value),
            _ => None,
        }
    }
}

/// Runs `read` on a thread of its own, with room for files that nest deeply.
/// One that brings it down is damaged, and takes nothing with it.
pub fn apart<T: Send + 'static>(
    read: impl FnOnce() -> Result<T, Unreadable> + Send + 'static,
) -> impl Future<Output = Result<T, Unreadable>> {
    let (sender, receiver) = futures::channel::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("office".into())
        .stack_size(32 << 20)
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(read)).unwrap_or(Err(DAMAGED));
            let _ = sender.send(result);
        });
    async move {
        if started.is_err() {
            return Err(DAMAGED);
        }
        receiver.await.unwrap_or(Err(DAMAGED))
    }
}

/// What there is to see before the file is read, or when it can't be.
pub fn stand_in<T>(reading: &Reading<T>, cx: &App) -> AnyElement {
    match reading {
        Reading::Failed(error) => notice(error.0, cx),
        _ => middle().child(Spinner::new()).into_any_element(),
    }
}

/// A sentence in the middle of an empty view.
pub fn notice(words: &'static str, cx: &App) -> AnyElement {
    middle()
        .text_size(px(13.))
        .text_color(cx.theme().muted_foreground)
        .child(div().max_w(px(320.)).p(px(24.)).text_center().child(words))
        .into_any_element()
}

fn middle() -> Div {
    div().size_full().flex().items_center().justify_center()
}
