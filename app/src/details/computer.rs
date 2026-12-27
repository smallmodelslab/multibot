//! The computer a thread runs on: its screen, its folder for the thread, and
//! what the bot last ran there.

use std::path::PathBuf;

use anyhow::Context as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, tooltip::Tooltip, v_flex};
use multibot_client::protocol::{Host, ThreadDetail};
use serde_json::json;

use super::mono;
use crate::{
    screens, store,
    talk::Talk,
    theme::ActivePalette as _,
    toast,
    ui::{IconName, boxed, icon, quiet_button, row, section, strong},
};

pub fn computer(talk: &Talk, cx: &App) -> Option<AnyElement> {
    let state = store::state(cx)?;
    let host = talk.host(&state);
    let green = cx.palette().green;
    let runs = host.map(|host| {
        let name = if host.this {
            format!("{} (this computer)", host.name)
        } else {
            host.name.clone()
        };
        let model = match &host.model {
            Some(model) => format!("{}, on {model}", host.os),
            None => format!("{}, no model set up", host.os),
        };
        row(strong(name)).note(model).icon(
            h_flex()
                .size(px(16.))
                .justify_center()
                .child(div().size(px(7.)).rounded_full().bg(green)),
        )
    });
    // A server opens its own copy of the thread's folder.
    let folder = state.hosts.first().is_some_and(|host| host.server);
    let folder = folder.then(|| {
        let thread = talk.id.clone();
        row(strong("Folder")).icon(icon(IconName::Folder)).child(
            quiet_button("folder", "Open").on_click(move |_, _, cx| open_folder(&thread, cx)),
        )
    });
    let screen = host.and_then(|host| screen(talk, host));
    if runs.is_none() && folder.is_none() {
        return None;
    }
    Some(
        boxed()
            .children(runs)
            .children(screen)
            .children(folder)
            .into_any_element(),
    )
}

/// The screen the bot sees and uses: live from another computer; on this one,
/// the user's own, so only what it takes to let it be used.
fn screen(talk: &Talk, host: &Host) -> Option<AnyElement> {
    let row = row(strong("Screen")).icon(icon(IconName::Monitor));
    match host.screen.as_deref() {
        Some("ready") if !host.this => {
            let live = screens::live(talk.id.clone(), host.clone());
            Some(div().p(px(12.)).child(live).into_any_element())
        }
        Some("blocked") if host.this => Some(
            row.note(if cfg!(target_os = "linux") {
                "Multibot can use it once you share it."
            } else {
                "Multibot can use it once Multidesktop Bridge is allowed to record and control it."
            })
            .child(
                quiet_button("allow-screen", "Allow")
                    .on_click(|_, _, cx| store::tell("allowScreen", json!([]), cx)),
            )
            .into_any_element(),
        ),
        Some("blocked") => {
            let note = format!("Multibot can use it once it is allowed on {}.", host.name);
            Some(row.note(note).into_any_element())
        }
        _ => None,
    }
}

fn open_folder(thread: &SharedString, cx: &mut App) {
    let args = json!([&**thread, null]);
    let folder = store::ask::<Option<PathBuf>>("localPath", args, cx);
    cx.spawn(async move |cx| {
        let folder = folder
            .await
            .and_then(|folder| folder.context("This thread has no folder on this computer yet."));
        cx.update(|cx| match folder {
            Ok(folder) => cx.open_with_system(&folder),
            Err(error) => toast::error(&error, cx),
        });
    })
    .detach();
}

/// What it last ran in its shell, newest first.
pub fn commands(detail: &ThreadDetail, cx: &App) -> Option<AnyElement> {
    if detail.commands.is_empty() {
        return None;
    }
    let lines = detail
        .commands
        .iter()
        .rev()
        .enumerate()
        .map(|(at, command)| {
            let whole = SharedString::from(command.clone());
            mono(command.lines().collect::<Vec<_>>().join(" "), cx)
                .id(("command", at))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        });
    Some(
        section("Commands")
            .child(v_flex().gap(px(6.)).children(lines))
            .into_any_element(),
    )
}
