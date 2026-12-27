//! The board's colours, and how they look in the dark.

use std::str::FromStr as _;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub const WHITE: Self = Self {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 1.,
    };

    pub fn hex(hex: u32) -> Self {
        let part = |shift: u32| f64::from((hex >> shift) & 0xff) / 255.;
        Self {
            r: part(16),
            g: part(8),
            b: part(0),
            a: 1.,
        }
    }

    pub fn faded(self, by: f64) -> Self {
        Self {
            a: self.a * by,
            ..self
        }
    }

    /// As Excalidraw shows it in its dark theme, whose canvas is filtered by
    /// `invert(93%) hue-rotate(180deg)`.
    pub fn in_dark(self) -> Self {
        let invert = |part: f64| part * (0.07 - 0.93) + 0.93;
        let (r, g, b) = (invert(self.r), invert(self.g), invert(self.b));
        // The hue rotated by half a turn, in the CSS filter's matrix.
        let turn = |own: f64, r_share: f64, g_share: f64, b_share: f64| {
            (r_share * r * 2. + g_share * g * 2. + b_share * b * 2. - own).clamp(0., 1.)
        };
        Self {
            r: turn(r, 0.213, 0.715, 0.072),
            g: turn(g, 0.213, 0.715, 0.072),
            b: turn(b, 0.213, 0.715, 0.072),
            a: self.a,
        }
    }
}

pub fn is_transparent(color: &str) -> bool {
    let rgb = color.strip_prefix('#');
    color == "transparent"
        || rgb.is_some_and(|rgb| rgb.len() == 4 && rgb.ends_with('0'))
        || rgb.is_some_and(|rgb| rgb.len() == 8 && rgb.ends_with("00"))
}

/// A CSS colour; one that cannot be read is black, as on a canvas.
pub fn parse(color: &str) -> Color {
    if is_transparent(color) {
        return Color {
            a: 0.,
            ..Color::WHITE
        };
    }
    let color = svgtypes::Color::from_str(color).unwrap_or(svgtypes::Color::black());
    let part = |part: u8| f64::from(part) / 255.;
    Color {
        r: part(color.red),
        g: part(color.green),
        b: part(color.blue),
        a: part(color.alpha),
    }
}

/// What is typed as a colour, if it is one, written as CSS has it.
pub fn typed(typed: &str) -> Option<String> {
    let hex = typed.trim_start_matches('#');
    if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return Some(format!("#{hex}"));
    }
    let typed = typed.to_lowercase();
    (typed == "transparent" || svgtypes::Color::from_str(&typed).is_ok()).then_some(typed)
}

/// The colours offered first for lines.
pub const STROKES: [&str; 5] = ["#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00"];
/// The colours offered first for areas.
pub const BACKGROUNDS: [&str; 5] = ["transparent", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];

/// Every colour offered, each in five shades, with the key that picks it.
pub const PALETTE: [(&str, &str, [&str; 5]); 15] = [
    ("Transparent", "q", ["transparent"; 5]),
    ("White", "w", ["#ffffff"; 5]),
    (
        "Gray",
        "e",
        ["#f8f9fa", "#e9ecef", "#ced4da", "#868e96", "#343a40"],
    ),
    ("Black", "r", ["#1e1e1e"; 5]),
    (
        "Bronze",
        "t",
        ["#f8f1ee", "#eaddd7", "#d2bab0", "#a18072", "#846358"],
    ),
    (
        "Cyan",
        "a",
        ["#e3fafc", "#99e9f2", "#3bc9db", "#15aabf", "#0c8599"],
    ),
    (
        "Blue",
        "s",
        ["#e7f5ff", "#a5d8ff", "#4dabf7", "#228be6", "#1971c2"],
    ),
    (
        "Violet",
        "d",
        ["#f3f0ff", "#d0bfff", "#9775fa", "#7950f2", "#6741d9"],
    ),
    (
        "Grape",
        "f",
        ["#f8f0fc", "#eebefa", "#da77f2", "#be4bdb", "#9c36b5"],
    ),
    (
        "Pink",
        "g",
        ["#fff0f6", "#fcc2d7", "#f783ac", "#e64980", "#c2255c"],
    ),
    (
        "Green",
        "z",
        ["#ebfbee", "#b2f2bb", "#69db7c", "#40c057", "#2f9e44"],
    ),
    (
        "Teal",
        "x",
        ["#e6fcf5", "#96f2d7", "#38d9a9", "#12b886", "#099268"],
    ),
    (
        "Yellow",
        "c",
        ["#fff9db", "#ffec99", "#ffd43b", "#fab005", "#f08c00"],
    ),
    (
        "Orange",
        "v",
        ["#fff4e6", "#ffd8a8", "#ffa94d", "#fd7e14", "#e8590c"],
    ),
    (
        "Red",
        "b",
        ["#fff5f5", "#ffc9c9", "#ff8787", "#fa5252", "#e03131"],
    ),
];

/// Where a colour is among those offered, and in which shade.
pub fn place(color: &str) -> Option<(usize, usize)> {
    PALETTE
        .iter()
        .enumerate()
        .find_map(|(index, (_, _, shades))| {
            Some((index, shades.iter().position(|shade| *shade == color)?))
        })
}
