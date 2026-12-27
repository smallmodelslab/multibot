//! The pages the bot makes, such as a dashboard: listed with its files, and
//! opened beside its conversation.

mod browser;
mod frame;
mod panel;
mod serve;
#[cfg(any(windows, target_os = "macos"))]
mod web;

use std::sync::Arc;

use gpui::{App, SharedString};
use multibot_client::protocol::{Millis, feature_command};
use serde::Deserialize;
use serde_json::{Value, json};

pub use panel::Panel;
#[cfg(all(windows, feature = "capture"))]
pub use web::take_pictures;

use crate::{
    comments,
    nav::{Beside, go, nav, open_thread},
    store::{self, Key},
};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub id: String,
    pub title: String,
    pub at: Millis,
    /// When its layout changed, not the data it shows alone.
    pub layout_at: Millis,
    pub shared: Option<Shared>,
}

/// The link anyone can open it by, and whether that shows it as it is now.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Shared {
    pub url: String,
    pub current: bool,
}

pub fn key(thread: &SharedString) -> Key {
    Key::feature("pages", "list", Some(thread.clone()), Value::Null)
}

/// A thread's pages.
pub fn all(thread: &SharedString, cx: &mut App) -> Option<Arc<Vec<PageInfo>>> {
    store::read(&key(thread), cx)
}

/// How wide one is beside its conversation, of what the sidebar leaves them:
/// most of it, with room left to read and write in.
pub fn width(room: f32) -> f32 {
    (room * 0.62).min(room - 320.)
}

/// Opens one beside its thread's conversation.
pub fn open(thread: &SharedString, page: &SharedString, cx: &mut App) {
    open_thread(thread.clone(), cx);
    let page = page.clone();
    go(cx, |nav| nav.beside = Some(Beside::Page(page)));
}

/// Closes the one beside the conversation.
pub fn close(cx: &mut App) {
    go(cx, |nav| nav.beside = None);
}

/// Deletes one, with what the user was about to say of it.
pub fn delete(thread: &SharedString, page: &SharedString, cx: &mut App) {
    let command = feature_command("pages", "delete", Some(thread), json!(&**page));
    store::send(command, Some(key(thread)), cx);
    comments::change(thread, cx, |all| {
        all.retain(|comment| !panel::is_on(page, comment));
    });
    if nav(cx).read(cx).beside == Some(Beside::Page(page.clone())) {
        close(cx);
    }
}

/// Saves all of a page as a PDF where the user picks, as it opens.
#[cfg(any(windows, target_os = "macos"))]
fn save_pdf(thread: &SharedString, page: &PageInfo, window: &gpui::Window, cx: &mut App) {
    use std::time::Duration;

    use anyhow::{anyhow, bail};
    use futures::{
        StreamExt as _,
        channel::mpsc,
        future::{Either, select},
    };
    use gpui::AsyncApp;

    use crate::toast;

    async fn draw(
        thread: SharedString,
        page: SharedString,
        parent: web::Parent,
        shared: web::Shared,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<Vec<u8>> {
        let (tell, mut heard) = mpsc::unbounded();
        let view = web::open(web::Content::Printed, parent, false, shared, tell)
            .await
            .map_err(|error| anyhow!(error))?;
        while let Some(heard) = heard.next().await {
            match heard {
                frame::Heard::Document(reply) => {
                    cx.update(|cx| frame::document(&thread, &page, reply, cx));
                }
                frame::Heard::Loaded => break,
                _ => {}
            }
        }
        view.print().await.map_err(|error| anyhow!(error))
    }

    let name: String = page
        .title
        .chars()
        .map(|letter| {
            if r#"/\:*?"<>|"#.contains(letter) {
                ' '
            } else {
                letter
            }
        })
        .collect();
    let name = match name.trim() {
        "" => "Page.pdf".into(),
        name => format!("{name}.pdf"),
    };
    let folder = dirs::download_dir().unwrap_or_default();
    let picked = cx.prompt_for_new_path(&folder, Some(&name));
    let (parent, shared) = (web::Parent::of(window), web::shared(cx));
    let (thread, page) = (thread.clone(), page.id.clone().into());
    cx.spawn(async move |cx| {
        let saved = async {
            let (Some(to), Some(parent)) = (picked.await??, parent) else {
                return Ok(());
            };
            // One whose script never ends never draws.
            let late = cx.background_executor().timer(Duration::from_secs(30));
            let mut cx = cx.clone();
            let drawn = draw(thread, page, parent, shared, &mut cx);
            let pdf = match select(Box::pin(drawn), late).await {
                Either::Left((pdf, _)) => pdf?,
                Either::Right(_) => bail!("This can't be saved as a PDF: it never loads."),
            };
            anyhow::Ok(std::fs::write(to, pdf)?)
        }
        .await;
        if let Err(error) = saved {
            cx.update(|cx| toast::error(&error, cx));
        }
    })
    .detach();
}

/// The browser that has it saves it.
#[cfg(not(any(windows, target_os = "macos")))]
fn save_pdf(_: &SharedString, _: &PageInfo, _: &gpui::Window, _: &mut App) {}
