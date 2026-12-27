//! The pages the bot makes, such as a dashboard: listed with its files, and
//! opened beside its conversation.

use std::sync::Arc;

use gpui::{App, SharedString};
use multibot_client::protocol::Millis;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    nav::{Beside, go, open_thread},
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

/// Opens one beside its thread's conversation.
pub fn open(thread: &SharedString, page: &SharedString, cx: &mut App) {
    open_thread(thread.clone(), cx);
    let page = page.clone();
    go(cx, |nav| nav.beside = Some(Beside::Page(page)));
}
