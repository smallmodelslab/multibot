//! What gives text, paragraphs and cells their look. Each says some of it and
//! leaves the rest to what it is laid over.

use std::sync::Arc;

use crate::{
    drawing::color::{Skin, from_hsl, to_hsl},
    page::{Color, Item, Outline, Pen, Rect, Spot},
    text::{Align, Stop, Tab, Underline},
    xml::{Look as _, Node, is_true, number},
};

/// A twentieth of a point.
pub const TWIP: f32 = 1. / 15.;
/// Half a point, which sizes of letters are counted in.
const HALF: f32 = 2. / 3.;

/// Something that says only part of what there is to say.
trait Layer {
    fn over(&self, under: &Self) -> Self;
}

impl<T: Clone> Layer for Option<T> {
    fn over(&self, under: &Self) -> Self {
        self.clone().or_else(|| under.clone())
    }
}

macro_rules! layers {
    ($(#[$meta:meta])* $name:ident { $($field:ident: $kind:ty,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default)]
        pub struct $name { $(pub $field: $kind,)* }

        impl $name {
            pub fn over(&self, under: &Self) -> Self {
                Self { $($field: Layer::over(&self.$field, &under.$field),)* }
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raise {
    None,
    Above,
    Below,
}

layers! {
    Letters {
        family: Option<Arc<str>>,
        wide_family: Option<Arc<str>>,
        complex_family: Option<Arc<str>>,
        size: Option<f32>,
        complex_size: Option<f32>,
        bold: Option<bool>,
        complex_bold: Option<bool>,
        italic: Option<bool>,
        complex_italic: Option<bool>,
        caps: Option<bool>,
        small_caps: Option<bool>,
        strike: Option<bool>,
        double_strike: Option<bool>,
        hidden: Option<bool>,
        // None inside is whatever shows on what is behind it.
        color: Option<Option<Color>>,
        underline: Option<Underline>,
        underline_color: Option<Option<Color>>,
        highlight: Option<Option<Color>>,
        shade: Option<Option<Color>>,
        raise: Option<Raise>,
        shift: Option<f32>,
        spacing: Option<f32>,
        kerning: Option<f32>,
        rtl: Option<bool>,
        complex: Option<bool>,
    }
}

/// How far a paragraph's lines are from one another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pitch {
    Times(f32),
    AtLeast(f32),
    Exactly(f32),
}

/// Tab stops, which add to those of what they are laid over, or take from them.
#[derive(Clone, Debug, Default)]
pub struct Tabs(pub Vec<(f32, Option<Tab>)>);

impl Layer for Tabs {
    fn over(&self, under: &Self) -> Self {
        let mut all = under.0.clone();
        for (at, tab) in &self.0 {
            all.retain(|(other, _)| (other - at).abs() > 0.5);
            all.push((*at, tab.clone()));
        }
        Self(all)
    }
}

layers! {
    Manner {
        align: Option<Align>,
        left: Option<f32>,
        right: Option<f32>,
        first: Option<f32>,
        before: Option<f32>,
        after: Option<f32>,
        auto_before: Option<bool>,
        auto_after: Option<bool>,
        pitch: Option<Pitch>,
        keep_next: Option<bool>,
        keep_lines: Option<bool>,
        widow: Option<bool>,
        break_before: Option<bool>,
        contextual: Option<bool>,
        rtl: Option<bool>,
        snaps: Option<bool>,
        top: Option<Option<Border>>,
        bottom: Option<Option<Border>>,
        side_left: Option<Option<Border>>,
        side_right: Option<Option<Border>>,
        between: Option<Option<Border>>,
        shade: Option<Option<Color>>,
        tabs: Tabs,
        list: Option<Arc<str>>,
        level: Option<usize>,
    }
}

layers! {
    /// A cell's, or the whole table's.
    Dress {
        top: Option<Option<Border>>,
        left: Option<Option<Border>>,
        bottom: Option<Option<Border>>,
        right: Option<Option<Border>>,
        inside_across: Option<Option<Border>>,
        inside_down: Option<Option<Border>>,
        shade: Option<Option<Color>>,
        stand: Option<Stand>,
        pad_left: Option<f32>,
        pad_top: Option<f32>,
        pad_right: Option<f32>,
        pad_bottom: Option<f32>,
    }
}

/// Where in the height it is given something stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stand {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl Stand {
    /// How much of the room left over goes above it.
    pub fn along(self) -> f32 {
        match self {
            Self::Top => 0.,
            Self::Middle => 0.5,
            Self::Bottom => 1.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    /// How wide its lines and the gaps between them are, from the top or the
    /// left.
    stripes: [f32; 5],
    /// How long its dashes are, as times of its width.
    dash: Option<f32>,
    /// How far it stays from the text.
    pub space: f32,
    color: Option<Color>,
}

impl Border {
    /// None where there is to be no border.
    pub fn read(node: Node, skin: &Skin) -> Option<Self> {
        let line = (node.number("sz").unwrap_or(4.) / 6.).clamp(0.33, 128.);
        let stripes = match node.val()? {
            "nil" | "none" => return None,
            "double" | "doubleWave" => [line, line, line, 0., 0.],
            "triple" => [line; 5],
            "thinThickSmallGap" => [1., 1., line, 0., 0.],
            "thickThinSmallGap" => [line, 1., 1., 0., 0.],
            "thinThickThinSmallGap" => [1., 1., line, 1., 1.],
            "thinThickMediumGap" => [line / 2., line / 2., line, 0., 0.],
            "thickThinMediumGap" => [line, line / 2., line / 2., 0., 0.],
            "thinThickThinMediumGap" => [line / 2., line / 2., line, line / 2., line / 2.],
            "thinThickLargeGap" => [1., line, 2., 0., 0.],
            "thickThinLargeGap" => [2., line, 1., 0., 0.],
            "thinThickThinLargeGap" => [1., line, 2., line, 1.],
            _ => [line, 0., 0., 0., 0.],
        };
        Some(Self {
            stripes,
            dash: match node.val()? {
                "dotted" => Some(1.),
                "dashed" | "dashSmallGap" | "dotDash" | "dotDotDash" | "dashDotStroked" => Some(4.),
                _ => None,
            },
            space: node.number("space").unwrap_or(0.).clamp(0., 100.) / 0.75,
            color: color(node, "color", skin).or(match node.val()? {
                "inset" | "outset" => Some(Color::rgb(160, 160, 160)),
                _ => None,
            }),
        })
    }

    /// How wide all of it is.
    pub fn width(&self) -> f32 {
        self.stripes.iter().sum()
    }

    /// The one of two that shows where they share an edge.
    pub fn stronger(one: Option<Self>, other: Option<Self>) -> Option<Self> {
        match (one, other) {
            (Some(one), Some(other)) if other.width() > one.width() => Some(other),
            (Some(one), _) => Some(one),
            (None, other) => other,
        }
    }

    /// Draws it with its middle between two spots, straight across or down.
    pub fn draw(&self, from: Spot, to: Spot, items: &mut Vec<Item>) {
        let color = self.color.unwrap_or(Color::BLACK);
        let width = self.width();
        if let Some(dash) = self.dash {
            let unit = width.max(1.);
            items.push(Item::Stroke(
                Arc::new(Outline::line(&[from, to])),
                Arc::new(Pen {
                    color,
                    width,
                    dash: vec![dash * unit, dash.min(2.) * unit],
                    round: false,
                }),
            ));
            return;
        }
        let is_across = (from.1 - to.1).abs() < (from.0 - to.0).abs();
        let (left, right) = (from.0.min(to.0), from.0.max(to.0));
        let (top, bottom) = (from.1.min(to.1), from.1.max(to.1));
        let mut aside = width / -2.;
        for (at, stripe) in self.stripes.into_iter().enumerate() {
            if at % 2 == 0 && stripe > 0. {
                items.push(Item::Fill(
                    if is_across {
                        Rect::new(left, top + aside, right - left, stripe)
                    } else {
                        Rect::new(left + aside, top, stripe, bottom - top)
                    },
                    color,
                ));
            }
            aside += stripe;
        }
    }
}

/// The colour an attribute names, and the theme's where it leans on that.
/// None for whatever shows best.
pub fn color(node: Node, name: &str, skin: &Skin) -> Option<Color> {
    let given = node.attr(name);
    if let Some(color) = given.filter(|text| *text != "auto").and_then(Color::hex) {
        return Some(color);
    }
    let (theme, tint, shade) = match name {
        "fill" => ("themeFill", "themeFillTint", "themeFillShade"),
        _ => ("themeColor", "themeTint", "themeShade"),
    };
    let base = skin.named(match node.attr(theme)? {
        "dark1" | "text1" => "tx1",
        "light1" | "background1" => "bg1",
        "dark2" | "text2" => "tx2",
        "light2" | "background2" => "bg2",
        "hyperlink" => "hlink",
        "followedHyperlink" => "folHlink",
        name => name,
    })?;
    let part = |name| {
        let part = u8::from_str_radix(node.attr(name)?, 16).ok()?;
        Some(f32::from(part) / 255.)
    };
    let (hue, saturation, light) = to_hsl(base);
    let light = match (part(tint), part(shade)) {
        (Some(tint), _) => light * tint + 1. - tint,
        (_, Some(shade)) => light * shade,
        _ => return Some(base),
    };
    Some(from_hsl(hue, saturation, light))
}

/// What a `shd` puts behind something. None where there is nothing.
pub fn shade(node: Node, skin: &Skin) -> Option<Color> {
    let fill = color(node, "fill", skin);
    let front = || color(node, "color", skin).unwrap_or(Color::BLACK);
    match node.val() {
        Some("nil") => None,
        Some("solid") => Some(front()),
        Some(name) if name.starts_with("pct") => {
            let part = number(&name[3..])? / 100.;
            Some(
                fill.unwrap_or(Color::WHITE)
                    .mix(front(), part.clamp(0., 1.)),
            )
        }
        Some(name) if name.contains("Stripe") || name.contains("Cross") => {
            Some(fill.unwrap_or(Color::WHITE).mix(front(), 0.25))
        }
        _ => fill,
    }
}

fn marked(name: &str) -> Option<Color> {
    let (r, g, b) = match name {
        "black" => (0, 0, 0),
        "blue" => (0, 0, 255),
        "cyan" => (0, 255, 255),
        "green" => (0, 255, 0),
        "magenta" => (255, 0, 255),
        "red" => (255, 0, 0),
        "yellow" => (255, 255, 0),
        "white" => (255, 255, 255),
        "darkBlue" => (0, 0, 128),
        "darkCyan" => (0, 128, 128),
        "darkGreen" => (0, 128, 0),
        "darkMagenta" => (128, 0, 128),
        "darkRed" => (128, 0, 0),
        "darkYellow" => (128, 128, 0),
        "darkGray" => (128, 128, 128),
        "lightGray" => (192, 192, 192),
        _ => return None,
    };
    Some(Color::rgb(r, g, b))
}

impl Letters {
    /// What an `rPr` says itself.
    pub fn read(node: Option<Node>, skin: &Skin) -> Self {
        let mut look = Self::default();
        let theme = &skin.theme;
        for node in node.into_iter().flat_map(|node| node.kids()) {
            match node.name() {
                "rFonts" => {
                    // The theme's go before those named beside them.
                    let named = |name| {
                        node.attr(name)
                            .filter(|name| !name.is_empty())
                            .map(Arc::from)
                    };
                    let themed = |name| {
                        let fonts = if node.attr(name)?.starts_with("major") {
                            &theme.major
                        } else {
                            &theme.minor
                        };
                        match node.attr(name)? {
                            name if name.ends_with("EastAsia") => fonts.wide.clone(),
                            name if name.ends_with("Bidi") => fonts.complex.clone(),
                            _ => fonts.latin.clone(),
                        }
                    };
                    look.family = themed("asciiTheme")
                        .or_else(|| named("ascii"))
                        .or_else(|| themed("hAnsiTheme"))
                        .or_else(|| named("hAnsi"));
                    look.wide_family = themed("eastAsiaTheme").or_else(|| named("eastAsia"));
                    look.complex_family = themed("cstheme").or_else(|| named("cs"));
                }
                "sz" => look.size = node.number("val").map(|size| size * HALF),
                "szCs" => look.complex_size = node.number("val").map(|size| size * HALF),
                "b" => look.bold = Some(node.on()),
                "bCs" => look.complex_bold = Some(node.on()),
                "i" => look.italic = Some(node.on()),
                "iCs" => look.complex_italic = Some(node.on()),
                "caps" => look.caps = Some(node.on()),
                "smallCaps" => look.small_caps = Some(node.on()),
                "strike" => look.strike = Some(node.on()),
                "dstrike" => look.double_strike = Some(node.on()),
                "vanish" => look.hidden = Some(node.on()),
                "color" => look.color = Some(color(node, "val", skin)),
                // Comes after the one for versions that knew no better.
                "textFill" => {
                    let fill = node.kids().next();
                    let fill = fill.and_then(|fill| match fill.name() {
                        "gradFill" => {
                            let stops: Vec<_> = fill.child("gsLst")?.all("gs").collect();
                            stops.get(stops.len() / 2).copied()
                        }
                        _ => Some(fill),
                    });
                    if let Some(mut color) = fill.and_then(|fill| skin.color(fill)) {
                        // Here it says how clear it is, not how solid.
                        if fill.and_then(|fill| fill.deep("alpha")).is_some() {
                            color.a = 255 - color.a;
                        }
                        look.color = Some(Some(color));
                    }
                }
                "u" => {
                    look.underline = Some(match node.val() {
                        None | Some("none") => Underline::None,
                        Some("double" | "wavyDouble") => Underline::Double,
                        Some("thick") => Underline::Thick,
                        Some("dotted" | "dottedHeavy") => Underline::Dotted,
                        Some("wave" | "wavyHeavy") => Underline::Wavy,
                        Some(name) if name.contains("ash") => Underline::Dashed,
                        _ => Underline::Single,
                    });
                    look.underline_color = Some(color(node, "color", skin));
                }
                "highlight" => look.highlight = Some(node.val().and_then(marked)),
                "shd" => look.shade = Some(shade(node, skin)),
                "vertAlign" => {
                    look.raise = Some(match node.val() {
                        Some("superscript") => Raise::Above,
                        Some("subscript") => Raise::Below,
                        _ => Raise::None,
                    });
                }
                "position" => look.shift = node.number("val").map(|shift| shift * HALF),
                "spacing" => look.spacing = node.number("val").map(|space| space * TWIP),
                "kern" => look.kerning = node.number("val").map(|size| size * HALF),
                "rtl" => look.rtl = Some(node.on()),
                "cs" => look.complex = Some(node.on()),
                _ => {}
            }
        }
        look
    }

    /// A character style laid over a paragraph's: what both turn on is off.
    pub fn over_style(&self, under: &Self) -> Self {
        let mut look = self.over(under);
        let both =
            |one: Option<bool>, other: Option<bool>| one == Some(true) && other == Some(true);
        for (slot, is_both) in [
            (&mut look.bold, both(self.bold, under.bold)),
            (&mut look.italic, both(self.italic, under.italic)),
            (&mut look.caps, both(self.caps, under.caps)),
            (
                &mut look.small_caps,
                both(self.small_caps, under.small_caps),
            ),
            (&mut look.hidden, both(self.hidden, under.hidden)),
        ] {
            if is_both {
                *slot = Some(false);
            }
        }
        look
    }
}

impl Manner {
    /// What a `pPr` says itself.
    pub fn read(node: Option<Node>, skin: &Skin) -> Self {
        let mut look = Self::default();
        for node in node.into_iter().flat_map(|node| node.kids()) {
            let twips = |name| node.number(name).map(|length| length * TWIP);
            match node.name() {
                "jc" => look.align = node.val().map(align),
                "ind" => {
                    look.left = twips("start").or(twips("left"));
                    look.right = twips("end").or(twips("right"));
                    look.first = twips("hanging").map(|by| -by).or(twips("firstLine"));
                }
                "spacing" => {
                    look.before = twips("before");
                    look.after = twips("after");
                    look.auto_before = node.attr("beforeAutospacing").map(is_true);
                    look.auto_after = node.attr("afterAutospacing").map(is_true);
                    look.pitch = node.number("line").map(|line| match node.attr("lineRule") {
                        Some("exact") => Pitch::Exactly(line.abs() * TWIP),
                        Some("atLeast") => Pitch::AtLeast(line * TWIP),
                        _ if line < 0. => Pitch::Exactly(-line * TWIP),
                        _ => Pitch::Times((line / 240.).max(0.05)),
                    });
                }
                "keepNext" => look.keep_next = Some(node.on()),
                "keepLines" => look.keep_lines = Some(node.on()),
                "widowControl" => look.widow = Some(node.on()),
                "pageBreakBefore" => look.break_before = Some(node.on()),
                "contextualSpacing" => look.contextual = Some(node.on()),
                "bidi" => look.rtl = Some(node.on()),
                "snapToGrid" => look.snaps = Some(node.on()),
                "pBdr" => {
                    for side in node.kids() {
                        let border = Some(Border::read(side, skin));
                        match side.name() {
                            "top" => look.top = border,
                            "bottom" => look.bottom = border,
                            "left" | "start" => look.side_left = border,
                            "right" | "end" => look.side_right = border,
                            "between" => look.between = border,
                            _ => {}
                        }
                    }
                }
                "shd" => look.shade = Some(shade(node, skin)),
                "tabs" => {
                    look.tabs = Tabs(
                        node.all("tab")
                            .filter_map(|tab| Some((tab.number("pos")? * TWIP, stop(tab))))
                            .take(200)
                            .collect(),
                    );
                }
                "numPr" => {
                    look.list = node
                        .child("numId")
                        .and_then(|node| node.val())
                        .map(Arc::from);
                    look.level = node
                        .child("ilvl")
                        .and_then(|node| node.number("val"))
                        .map(|level| level.clamp(0., 8.) as usize);
                }
                _ => {}
            }
        }
        look
    }

    pub fn borders(&self) -> [Option<Border>; 5] {
        [
            self.side_left,
            self.top,
            self.side_right,
            self.bottom,
            self.between,
        ]
        .map(Option::flatten)
    }
}

pub fn align(name: &str) -> Align {
    match name {
        "center" => Align::Center,
        "right" | "end" => Align::Right,
        "both" | "lowKashida" | "mediumKashida" | "highKashida" => Align::Justify,
        "distribute" | "thaiDistribute" => Align::Spread,
        _ => Align::Left,
    }
}

fn stop(node: Node) -> Option<Tab> {
    let kind = match node.val()? {
        "clear" | "bar" => return None,
        "center" => Stop::Center,
        "right" | "end" => Stop::Right,
        "decimal" => Stop::Decimal,
        _ => Stop::Left,
    };
    Some(Tab {
        at: node.number("pos")? * TWIP,
        kind,
        leader: match node.attr("leader") {
            Some("dot") => Some('.'),
            Some("hyphen") => Some('-'),
            Some("underscore" | "heavy") => Some('_'),
            Some("middleDot") => Some('·'),
            _ => None,
        },
    })
}

/// A width or a space: twips, unless it says otherwise.
pub fn length(node: Node) -> Option<f32> {
    match node.attr("type") {
        Some("dxa") | None => Some(node.number("w")? * TWIP),
        Some("nil") => Some(0.),
        _ => None,
    }
}

impl Dress {
    /// What a `tblPr` or `tcPr` says itself.
    pub fn read(node: Option<Node>, skin: &Skin) -> Self {
        let mut look = Self::default();
        for node in node.into_iter().flat_map(|node| node.kids()) {
            match node.name() {
                "tblBorders" | "tcBorders" => {
                    for side in node.kids() {
                        let border = Some(Border::read(side, skin));
                        match side.name() {
                            "top" => look.top = border,
                            "bottom" => look.bottom = border,
                            "left" | "start" => look.left = border,
                            "right" | "end" => look.right = border,
                            "insideH" => look.inside_across = border,
                            "insideV" => look.inside_down = border,
                            _ => {}
                        }
                    }
                }
                "shd" => look.shade = Some(shade(node, skin)),
                "vAlign" => {
                    look.stand = Some(match node.val() {
                        Some("center") => Stand::Middle,
                        Some("bottom") => Stand::Bottom,
                        _ => Stand::Top,
                    });
                }
                "tblCellMar" | "tcMar" => {
                    for side in node.kids() {
                        let space = length(side).map(|space| space.max(0.));
                        match side.name() {
                            "top" => look.pad_top = space,
                            "bottom" => look.pad_bottom = space,
                            "left" | "start" => look.pad_left = space,
                            "right" | "end" => look.pad_right = space,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        look
    }
}
