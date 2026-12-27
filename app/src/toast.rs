//! What went wrong or was done, said over the window for a while.

use gpui::{App, Global, SharedString, WindowHandle};
use gpui_component::{Root, WindowExt as _, notification::Notification};

/// The app's one window, or none while it opens.
pub struct MainWindow(pub Option<WindowHandle<Root>>);
impl Global for MainWindow {}

pub fn main_window(cx: &App) -> Option<WindowHandle<Root>> {
    cx.try_global::<MainWindow>()?.0
}

pub fn show(note: Notification, cx: &mut App) {
    let Some(window) = main_window(cx) else {
        return;
    };
    // Whoever says it may be in the middle of changing the window.
    cx.defer(move |cx| {
        window
            .update(cx, |_, window, cx| window.push_notification(note, cx))
            .ok();
    });
}

pub fn error(error: &anyhow::Error, cx: &mut App) {
    failed(error.to_string(), cx);
}

pub fn failed(message: impl Into<SharedString>, cx: &mut App) {
    let message = message.into();
    show(Notification::error(message), cx);
}
