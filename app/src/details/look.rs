//! How a team bot looks: its colour, and what it wears.

use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
    transparent_black,
};
use gpui_component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use multibot_client::protocol::Accessories;

use crate::{
    avatar::Avatar,
    theme::{BOT_COLORS, bot_color, bot_focus},
};

pub const HATS: [(&str, &str); 5] = [
    ("none", "None"),
    ("beanie", "Beanie"),
    ("cap", "Cap"),
    ("top-hat", "Top hat"),
    ("party", "Party hat"),
];
pub const GLASSES: [(&str, &str); 4] = [
    ("none", "None"),
    ("round", "Round"),
    ("square", "Square"),
    ("sunglasses", "Sunglasses"),
];

/// Every colour a bot comes in, the one it has ringed.
pub fn colors(
    chosen: f32,
    picked: impl Fn(f32, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .justify_between()
        .children(BOT_COLORS.map(|(name, hue, _)| {
            let ring = if hue == chosen {
                bot_focus(hue, cx)
            } else {
                transparent_black()
            };
            let picked = picked.clone();
            Button::new(SharedString::from(format!("color-{name}")))
                .ghost()
                .size(px(24.))
                .px_0()
                .rounded_full()
                .tooltip(name)
                .accessibility_label(name)
                .selected(hue == chosen)
                .child(
                    div()
                        .size(px(22.))
                        .p(px(2.))
                        .rounded_full()
                        .border_2()
                        .border_color(ring)
                        .child(div().size_full().rounded_full().bg(bot_color(hue))),
                )
                .on_click(move |_, _, cx| picked(hue, cx))
        }))
        .into_any_element()
}

/// Things to wear, each shown on the bot itself.
pub fn wearing(
    all: &[(&'static str, &'static str)],
    hue: f32,
    on: impl Fn(&str) -> Accessories,
    chosen: &str,
    picked: impl Fn(&'static str, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let cards = all.iter().map(|(id, name)| {
        let ring = if *id == chosen {
            bot_focus(hue, cx)
        } else {
            transparent_black()
        };
        let (id, picked) = (*id, picked.clone());
        Button::new(SharedString::from(format!("wear-{name}-{}", all.len())))
            .ghost()
            .size(px(60.))
            .px_0()
            .rounded(px(12.))
            .border_2()
            .border_color(ring)
            .tooltip(*name)
            .accessibility_label(*name)
            .child(Avatar::of(
                SharedString::from(format!("worn-{name}-{}", all.len())),
                hue,
                on(id),
                px(44.),
            ))
            .on_click(move |_, _, cx| picked(id, cx))
    });
    h_flex()
        .justify_center()
        .gap(px(4.))
        .children(cards)
        .into_any_element()
}
