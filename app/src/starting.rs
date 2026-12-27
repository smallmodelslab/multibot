//! What the window shows until the runtime first answers, and over what it
//! has shown while it connects again.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, spinner::Spinner, v_flex};
use multibot_client::install::Progress;

use crate::{
    store::{self, Status},
    theme::{ActivePalette as _, DISPLAY},
    ui::{Floating as _, failure, muted, strong},
};

const UPDATE_WIDTH: f32 = 512.;
const NOTICE_PAD: f32 = 12.;

fn doing(progress: &Progress, again: bool) -> &'static str {
    match progress {
        Progress::Downloading { .. } | Progress::Installing => "Installing Multibot…",
        Progress::WaitingForIdle if again => store::WAITING_FOR_IDLE,
        Progress::Updating | Progress::WaitingForIdle => "Updating Multibot…",
        _ if again => "Reconnecting to Multibot…",
        _ => "Starting Multibot…",
    }
}

/// What is under way, or what failed and how to try again. The first time,
/// Multibot installs the runtime that keeps the bot running with the window
/// closed.
pub fn screen(status: &Status, cx: &App) -> AnyElement {
    let title = |text: &'static str| div().font_family(DISPLAY).text_size(px(22.)).child(text);
    let screen = v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .px(px(24.))
        .bg(cx.palette().background_0);
    match status {
        Status::Failed { error, update_app } => {
            screen.child(title("Multibot couldn't start")).child(
                v_flex()
                    .id("startup-error")
                    .w_full()
                    .max_w(px(UPDATE_WIDTH))
                    .gap(px(20.))
                    .child(
                        failure("start-retry", error.clone(), |_, cx| store::retry(cx), cx)
                            .items_center()
                            .text_center(),
                    )
                    .when(*update_app, |view| {
                        view.child(crate::settings::update_controls(cx))
                    }),
            )
        }
        Status::Doing(progress) => {
            let part = match progress {
                Progress::Downloading { received, total } => {
                    Some(*received as f32 / (*total).max(1) as f32)
                }
                _ => None,
            };
            let colors = cx.palette();
            screen
                .child(title(doing(progress, false)))
                .map(|screen| match part {
                    Some(part) => screen.child(
                        div()
                            .w(px(220.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(colors.active)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(part.clamp(0., 1.)))
                                    .rounded_full()
                                    .bg(colors.accent),
                            ),
                    ),
                    None => screen.child(Spinner::new().color(colors.text_muted)),
                })
                .map(|screen| match progress {
                    Progress::WaitingForIdle => screen.child(muted(store::WAITING_FOR_IDLE, cx)),
                    Progress::Downloading { .. } | Progress::Installing => screen.child(muted(
                        "Your bot keeps running in the background, even with this window closed.",
                        cx,
                    )),
                    _ => screen,
                })
        }
        // It connected, and its state is on its way.
        Status::Connected => screen,
    }
    .into_any_element()
}

/// The connection's status, floating over what the window has already shown.
pub fn notice(status: &Status, cx: &App) -> Option<AnyElement> {
    let content = match status {
        Status::Connected => return None,
        Status::Doing(progress) => h_flex()
            .max_w(px(420.))
            .gap(px(8.))
            .child(Spinner::new().color(cx.palette().text_muted))
            .child(doing(progress, true)),
        Status::Failed { error, update_app } => v_flex()
            .max_w(px(if *update_app {
                UPDATE_WIDTH + 2. * NOTICE_PAD
            } else {
                420.
            }))
            .gap(px(4.))
            .child(strong("Multibot couldn't reconnect"))
            .child(failure(
                "connect-retry",
                error.clone(),
                |_, cx| store::retry(cx),
                cx,
            ))
            .when(*update_app, |view| {
                view.w_full().child(
                    div()
                        .id("reconnect-updates")
                        .w_full()
                        .mt(px(8.))
                        .child(crate::settings::update_controls(cx)),
                )
            }),
    };
    Some(
        h_flex()
            .absolute()
            .bottom(px(84.))
            .left_0()
            .right_0()
            .justify_center()
            .child(content.px(px(NOTICE_PAD)).py(px(8.)).floating(px(12.), cx))
            .into_any_element(),
    )
}
