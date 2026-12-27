//! The app's own release, and the channel it follows.

use gpui::App;
use serde::{Deserialize, Serialize};

use crate::kept::kept;

/// This build's version, 0.0.0 from source.
pub const VERSION: &str = match option_env!("MULTIBOT_VERSION") {
    Some(version) => version,
    None => "0.0.0",
};

/// Whether this is a signed release.
pub const RELEASED: bool = option_env!("MULTIBOT_RELEASE").is_some();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Nightly,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
        }
    }
}

/// The channel picked in the app, else its version's.
pub fn channel(cx: &App) -> Channel {
    kept(cx).channel.unwrap_or(if VERSION.contains("nightly") {
        Channel::Nightly
    } else {
        Channel::Stable
    })
}
