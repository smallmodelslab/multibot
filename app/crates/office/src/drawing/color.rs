//! Colours, which are mostly named by a theme and then changed a little.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use crate::{
    page::Color,
    xml::{Look as _, Node},
};

/// A theme's colours, fonts and ready-made fills and lines.
#[derive(Default)]
pub struct Theme<'a> {
    pub node: Option<Node<'a>>,
    /// The part it is in, which its pictures are named from.
    pub part: String,
    pub colors: HashMap<&'a str, Color>,
    pub major: Fonts,
    pub minor: Fonts,
}

#[derive(Clone, Default)]
pub struct Fonts {
    pub latin: Option<Arc<str>>,
    pub wide: Option<Arc<str>>,
    pub complex: Option<Arc<str>>,
}

impl<'a> Theme<'a> {
    pub fn read(node: Node<'a>, part: String) -> Self {
        let colors = node
            .at(&["themeElements", "clrScheme"])
            .into_iter()
            .flat_map(|scheme| scheme.kids())
            .filter_map(|entry| {
                let value = entry.kids().next()?;
                let color = value.attr("lastClr").or(value.val())?;
                Some((entry.name(), Color::hex(color).or_else(|| system(color))?))
            })
            .collect();
        let fonts = |name| {
            let node = node.at(&["themeElements", "fontScheme", name]);
            let face = |script: &str| {
                node?
                    .child(script)?
                    .attr("typeface")
                    .filter(|name| !name.is_empty())
                    .map(Arc::from)
            };
            Fonts {
                latin: face("latin"),
                wide: face("ea"),
                complex: face("cs"),
            }
        };
        Self {
            node: Some(node),
            part,
            colors,
            major: fonts("majorFont"),
            minor: fonts("minorFont"),
        }
    }

    /// The family a name stands for, `+mn-lt` being the theme's.
    pub fn family(&self, name: &str) -> Option<Arc<str>> {
        let fonts = match name.get(..3) {
            Some("+mj") => &self.major,
            Some("+mn") => &self.minor,
            _ => return Some(name).filter(|name| !name.is_empty()).map(Arc::from),
        };
        match name.get(3..) {
            Some("-ea") => fonts.wide.clone(),
            Some("-cs") => fonts.complex.clone(),
            _ => fonts.latin.clone(),
        }
    }
}

/// How colours are to be read where a shape stands.
#[derive(Clone, Default)]
pub struct Skin<'a> {
    pub theme: Rc<Theme<'a>>,
    /// Which of the theme's colours is meant by "background" and the like.
    pub map: Rc<HashMap<String, String>>,
    /// The colour a ready-made style is to be used with.
    pub hold: Option<Color>,
}

impl<'a> Skin<'a> {
    pub fn with(&self, hold: Option<Color>) -> Self {
        Self {
            hold,
            ..self.clone()
        }
    }

    pub fn named(&self, name: &str) -> Option<Color> {
        if name == "phClr" {
            return self.hold;
        }
        let name = match self.map.get(name) {
            Some(name) => name.as_str(),
            None => match name {
                "bg1" => "lt1",
                "tx1" => "dk1",
                "bg2" => "lt2",
                "tx2" => "dk2",
                name => name,
            },
        };
        self.theme.colors.get(name).copied().or(match name {
            "dk1" => Some(Color::BLACK),
            "lt1" => Some(Color::WHITE),
            _ => None,
        })
    }

    /// The colour inside an element such as `solidFill`.
    pub fn color(&self, parent: Node<'a>) -> Option<Color> {
        parent.kids().find_map(|node| self.read(node))
    }

    pub fn read(&self, node: Node<'a>) -> Option<Color> {
        let percent = |name| node.number(name).map(|value| value / 100_000.);
        let color = match node.name() {
            "srgbClr" => Color::hex(node.val()?)?,
            "schemeClr" => self.named(node.val()?)?,
            "sysClr" => node
                .attr("lastClr")
                .and_then(Color::hex)
                .or_else(|| system(node.val()?))?,
            "prstClr" => named(node.val()?)?,
            "scrgbClr" => {
                let part = |name| Some((from_linear(percent(name)?) * 255.).round() as u8);
                Color::rgb(part("r")?, part("g")?, part("b")?)
            }
            "hslClr" => from_hsl(
                node.number("hue")? / 60_000.,
                percent("sat")?,
                percent("lum")?,
            ),
            _ => return None,
        };
        Some(node.kids().fold(color, change))
    }
}

fn change(color: Color, node: Node) -> Color {
    let by = node.val().and_then(crate::xml::number).unwrap_or(0.) / 100_000.;
    let hsl = |f: &dyn Fn(&mut (f32, f32, f32))| {
        let mut parts = to_hsl(color);
        f(&mut parts);
        Color {
            a: color.a,
            ..from_hsl(parts.0, parts.1.clamp(0., 1.), parts.2.clamp(0., 1.))
        }
    };
    let linear = |f: &dyn Fn(f32) -> f32| {
        let part = |value: u8| {
            (from_linear(f(to_linear(f32::from(value) / 255.)).clamp(0., 1.)) * 255.).round() as u8
        };
        Color {
            r: part(color.r),
            g: part(color.g),
            b: part(color.b),
            a: color.a,
        }
    };
    match node.name() {
        "lumMod" => hsl(&|it| it.2 *= by),
        "lumOff" => hsl(&|it| it.2 += by),
        "lum" => hsl(&|it| it.2 = by),
        "satMod" => hsl(&|it| it.1 *= by),
        "satOff" => hsl(&|it| it.1 += by),
        "sat" => hsl(&|it| it.1 = by),
        "hueMod" => hsl(&|it| it.0 = (it.0 * by).rem_euclid(360.)),
        "hueOff" => hsl(&|it| it.0 = (it.0 + by * 100_000. / 60_000.).rem_euclid(360.)),
        "hue" => hsl(&|it| it.0 = by * 100_000. / 60_000.),
        "comp" => hsl(&|it| it.0 = (it.0 + 180.).rem_euclid(360.)),
        "tint" => linear(&|part| part * by + 1. - by),
        "shade" => linear(&|part| part * by),
        "gray" => {
            let gray = (0.299 * f32::from(color.r)
                + 0.587 * f32::from(color.g)
                + 0.114 * f32::from(color.b)) as u8;
            Color {
                a: color.a,
                ..Color::rgb(gray, gray, gray)
            }
        }
        "inv" => linear(&|part| 1. - part),
        "alpha" => Color {
            a: (by.clamp(0., 1.) * 255.).round() as u8,
            ..color
        },
        "alphaMod" => color.faded(by),
        "alphaOff" => Color {
            a: (f32::from(color.a) + by * 255.).clamp(0., 255.) as u8,
            ..color
        },
        _ => color,
    }
}

fn to_linear(part: f32) -> f32 {
    if part <= 0.040_45 {
        part / 12.92
    } else {
        ((part + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(part: f32) -> f32 {
    if part <= 0.003_130_8 {
        part * 12.92
    } else {
        1.055 * part.powf(1. / 2.4) - 0.055
    }
}

pub fn to_hsl(color: Color) -> (f32, f32, f32) {
    let [r, g, b] = [color.r, color.g, color.b].map(|part| f32::from(part) / 255.);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let light = (high + low) / 2.;
    let spread = high - low;
    if spread < 1e-6 {
        return (0., 0., light);
    }
    let saturation = spread / (1. - (2. * light - 1.).abs());
    let hue = if high == r {
        ((g - b) / spread).rem_euclid(6.)
    } else if high == g {
        (b - r) / spread + 2.
    } else {
        (r - g) / spread + 4.
    };
    (hue * 60., saturation, light)
}

pub fn from_hsl(hue: f32, saturation: f32, light: f32) -> Color {
    let spread = (1. - (2. * light - 1.).abs()) * saturation;
    let side = hue.rem_euclid(360.) / 60.;
    let middle = spread * (1. - (side.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match side as u8 {
        0 => (spread, middle, 0.),
        1 => (middle, spread, 0.),
        2 => (0., spread, middle),
        3 => (0., middle, spread),
        4 => (middle, 0., spread),
        _ => (spread, 0., middle),
    };
    let low = light - spread / 2.;
    let part = |value: f32| ((value + low).clamp(0., 1.) * 255.).round() as u8;
    Color::rgb(part(r), part(g), part(b))
}

fn system(name: &str) -> Option<Color> {
    Some(match name {
        "windowText" | "menuText" | "btnText" | "captionText" | "infoText" => Color::BLACK,
        "window" | "menu" | "highlightText" => Color::WHITE,
        "btnFace" | "3dLight" => Color::rgb(240, 240, 240),
        "highlight" => Color::rgb(0, 120, 215),
        "grayText" => Color::rgb(109, 109, 109),
        _ => return None,
    })
}

/// Colours by the names the web and Office share, however they shorten them.
pub fn named(name: &str) -> Option<Color> {
    let name = name.to_lowercase();
    let name = if let Some(rest) = name.strip_prefix("dk") {
        format!("dark{rest}")
    } else if let Some(rest) = name.strip_prefix("lt") {
        format!("light{rest}")
    } else if let Some(rest) = name.strip_prefix("med") {
        format!("medium{}", rest.trim_start_matches("ium"))
    } else {
        name
    };
    let value = NAMED
        .iter()
        .find(|(known, _)| *known == name.replace("grey", "gray"))?
        .1;
    Some(Color::rgb(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    ))
}

const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("darkyellow", 0x808000),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];
