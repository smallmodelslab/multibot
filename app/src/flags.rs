//! Features in progress, under Flags at the bottom of Settings. Delete a flag,
//! and the code path it hides, once its feature is on in stable.

use gpui::App;
use serde_json::json;

use crate::{
    kept::{keep, kept},
    store,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Cloud,
}

pub struct Definition {
    pub flag: Flag,
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}

pub const FLAGS: [Definition; 1] = [Definition {
    flag: Flag::Cloud,
    id: "cloud",
    name: "Multibot Cloud",
    description: "Multibot runs in the cloud on your Anthropic API key. Needs an invite code.",
}];

pub fn enabled(flag: Flag, cx: &App) -> bool {
    FLAGS
        .iter()
        .find(|each| each.flag == flag)
        .is_some_and(|each| kept(cx).flags.get(each.id).copied().unwrap_or(false))
}

/// Those on, by id, which analytics and log records name.
pub fn on(cx: &App) -> Vec<&'static str> {
    FLAGS
        .iter()
        .filter(|each| enabled(each.flag, cx))
        .map(|each| each.id)
        .collect()
}

pub fn turn(definition: &'static Definition, on_now: bool, cx: &mut App) {
    keep(cx, |kept| {
        kept.flags.insert(definition.id.into(), on_now);
    });
    let flags = on(cx);
    store::tell("setFlags", json!([flags]), cx);
}
