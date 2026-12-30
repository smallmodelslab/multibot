//! What Multibot draws with. Colours follow the system's appearance.

use std::borrow::Cow;

use gpui::{App, FontWeight, Global, Hsla, Pixels, SharedString, WindowAppearance, hsla, px, rgb};
use gpui_component::{Theme, ThemeMode};
use serde_json::json;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// The three backgrounds, from the page out: 0 under a view's content, 1
    /// under a view's own side column, 2 under the sidebar.
    pub background_0: Hsla,
    pub background_1: Hsla,
    pub background_2: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub bubble: Hsla,
    pub field: Hsla,
    pub field_border: Hsla,
    /// Under what floats over the page.
    pub float: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub amber: Hsla,
    pub red: Hsla,
    pub green: Hsla,
    pub focus: Hsla,
    pub link: Hsla,
}

impl Global for Palette {}

pub trait ActivePalette {
    fn palette(&self) -> Palette;
}
impl ActivePalette for App {
    fn palette(&self) -> Palette {
        *self.global::<Palette>()
    }
}

pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
pub const SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;

/// The face names and headings are set in.
pub const DISPLAY: SharedString = SharedString::new_static("Meteon Variable");

fn palette(dark: bool) -> Palette {
    let of = |light: u32, night: u32| rgb(if dark { night } else { light }).into();
    Palette {
        dark,
        background_0: of(0xffffff, 0x18181b),
        background_1: of(0xf6f6f7, 0x202024),
        background_2: of(0xededee, 0x28282c),
        border: of(0xe7e7ea, 0x333338),
        border_strong: of(0xd5d5da, 0x505059),
        text: of(0x1d1d1f, 0xf4f4f5),
        text_secondary: of(0x5e5e66, 0xc4c4cd),
        text_muted: of(0x8a8a92, 0xa1a1ad),
        hover: of(0xebebee, 0x2c2c32),
        active: of(0xe2e2e6, 0x3a3a42),
        bubble: of(0xf1f1f4, 0x27272d),
        field: of(0xffffff, 0x2e2e35),
        field_border: of(0xdcdce1, 0x3f3f48),
        float: of(0xffffff, 0x101012),
        accent: of(0x1d1d1f, 0xf4f4f5),
        accent_text: of(0xffffff, 0x18181b),
        amber: of(0xc2700a, 0xf5b85a),
        red: of(0xd32f2f, 0xff9292),
        green: of(0x1f9d55, 0x68d99a),
        focus: of(0x497bd6, 0x8ab4f8),
        link: of(0x2563eb, 0x91baff),
    }
}

impl Palette {
    /// The text's colour, as light as a tint over any background.
    pub fn tint(&self, amount: f32) -> Hsla {
        self.text.opacity(amount)
    }
}

/// The colours a bot comes in: its hue, and how light a bubble of it is for
/// white text to stay above 5:1 contrast in either appearance.
pub const BOT_COLORS: [(&str, f32, f32); 10] = [
    ("Green", 145., 0.29),
    ("Blue", 215., 0.48),
    ("Purple", 265., 0.55),
    ("Orange", 20., 0.41),
    ("Pink", 330., 0.47),
    ("Yellow", 55., 0.27),
    ("Teal", 185., 0.30),
    ("Magenta", 300., 0.43),
    ("Lime", 100., 0.29),
    ("Indigo", 240., 0.55),
];

/// How big the window's words are.
pub const TEXT: Pixels = px(13.);

pub fn bot_color(hue: f32) -> Hsla {
    let (_, hue, lightness) = BOT_COLORS
        .into_iter()
        .find(|(_, each, _)| *each == hue)
        .unwrap_or(BOT_COLORS[1]);
    hsla(hue / 360., 0.7, lightness, 1.)
}

/// A bot's colour as an outline or mark on the page.
pub fn bot_focus(hue: f32, cx: &App) -> Hsla {
    if cx.palette().dark {
        hsla(hue / 360., 0.8, 0.76, 1.)
    } else {
        bot_color(hue)
    }
}

/// Takes on the system's appearance.
pub fn set(appearance: WindowAppearance, cx: &mut App) {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let colors = palette(dark);
    Theme::update(cx, |theme| {
        theme.font_family = FONT.into();
        // The components write at 0.875 of it: at `TEXT`. What the window is laid
        // out by is in pixels.
        theme.font_size = TEXT / 0.875;
        theme.mono_font_size = px(12.);
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        theme.focus_ring = true;
        theme.background = colors.background_0;
        theme.foreground = colors.text;
        theme.border = colors.border;
        theme.input = colors.field_border;
        theme.ring = colors.focus;
        theme.caret = colors.text;
        theme.muted = colors.bubble;
        theme.muted_foreground = colors.text_muted;
        // A tint, as what lights up under the pointer is on cards too. A button
        // takes half of it in the dark.
        theme.accent = colors.tint(if dark { 0.12 } else { 0.09 });
        theme.accent_foreground = colors.text;
        theme.popover = colors.float;
        theme.popover_foreground = colors.text;
        theme.primary = colors.accent;
        theme.primary_hover = colors.accent.opacity(0.85);
        theme.primary_active = colors.accent.opacity(0.75);
        theme.primary_foreground = colors.accent_text;
        theme.button_primary = colors.accent;
        theme.button_primary_hover = colors.accent.opacity(0.85);
        theme.button_primary_active = colors.accent.opacity(0.75);
        theme.button_primary_foreground = colors.accent_text;
        theme.secondary = colors.bubble;
        theme.secondary_hover = colors.hover;
        theme.secondary_active = colors.active;
        theme.secondary_foreground = colors.text;
        theme.button_secondary = colors.bubble;
        theme.button_secondary_hover = colors.hover;
        theme.button_secondary_active = colors.active;
        theme.button_secondary_foreground = colors.text;
        theme.danger = colors.red;
        theme.link = colors.link;
        theme.link_hover = colors.link;
        theme.link_active = colors.link;
        theme.sidebar = colors.background_2;
        theme.sidebar_foreground = colors.text;
        theme.sidebar_border = colors.border;
        theme.title_bar = colors.background_0.opacity(0.);
        theme.title_bar_border = colors.background_0.opacity(0.);
        theme.switch = colors.border_strong;
        theme.tab_bar_segmented = colors.background_2;
        theme.table = colors.background_0;
        theme.table_head = colors.background_1;
        theme.table_head_foreground = colors.text_muted;
        theme.selection = colors.focus.opacity(0.28);
    });
    cx.set_global(colors);
    cx.refresh_windows();
}

/// The system's own text face, as every other app of the user's has. Linux has
/// none, so the app brings Inter there.
const FONT: &str = if cfg!(target_os = "linux") {
    "Inter"
} else {
    ".SystemUIFont"
};

const METEON: &[u8] = include_bytes!("../assets/fonts/MeteonVariable.ttf");
#[cfg(target_os = "linux")]
const INTER: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/inter/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Bold.ttf"),
];
#[cfg(not(target_os = "linux"))]
const INTER: [&[u8]; 0] = [];

/// Loads the faces the app brings.
pub fn load(cx: &App) {
    let faces = std::iter::once(METEON).chain(INTER).map(Cow::Borrowed);
    if let Err(error) = cx.text_system().add_fonts(faces.collect()) {
        client_log::error(
            "window",
            "The app's fonts couldn't be loaded.",
            json!({ "error": error.to_string() }),
        );
    }
}
