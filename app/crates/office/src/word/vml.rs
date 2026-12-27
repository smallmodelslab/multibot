//! Drawings as older versions of Word wrote them.

use std::collections::HashMap;

use super::{
    anchor::{At, Base, BoxOfText, Drawn, Float, Place, Rule, Wrap},
    build::Builder,
};
use crate::{
    drawing::{
        color,
        fill::Fill,
        geometry::{by_name, from_vml},
        line::{Stroke, dash},
        shape::upright,
    },
    page::{self, Affine, Color, Item, Outline, Rect},
    pictures::Image,
    text::{Align, Object, Span, Style},
    xml::{Look as _, Node, number},
};

type Looks<'a> = HashMap<&'a str, &'a str>;

/// The parts of a `style` attribute.
fn looks<'a>(node: Node<'a>) -> Looks<'a> {
    node.attr("style")
        .unwrap_or_default()
        .split(';')
        .filter_map(|part| part.split_once(':'))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect()
}

/// A length in pixels, which is what a bare number is in unless `unit` says
/// otherwise.
fn length(text: &str, unit: f32) -> Option<f32> {
    let text = text.trim();
    let at = text
        .find(|character: char| character.is_ascii_alphabetic() || character == '%')
        .unwrap_or(text.len());
    let (value, name) = text.split_at(at);
    let times = match name {
        "" => unit,
        "pt" => 1. / 0.75,
        "in" => 96.,
        "cm" => 96. / 2.54,
        "mm" => 96. / 25.4,
        "pc" | "pi" => 16.,
        "px" => 1.,
        "emu" => 1. / 9525.,
        _ => return None,
    };
    Some((number(value)? * times).clamp(-20_000., 20_000.))
}

/// A part of one, which may be written in 65536ths.
fn part(text: &str) -> Option<f32> {
    match text.strip_suffix('f') {
        Some(text) => Some(number(text)? / 65_536.),
        None => match text.strip_suffix('%') {
            Some(text) => Some(number(text)? / 100.),
            None => number(text),
        },
    }
}

fn is_off(text: &str) -> bool {
    matches!(text, "f" | "false" | "0")
}

fn pair(text: &str) -> Option<(f32, f32)> {
    let (x, y) = text.split_once(',')?;
    Some((number(x).unwrap_or(0.), number(y).unwrap_or(0.)))
}

fn named(text: &str) -> Option<Color> {
    let name = text.split_whitespace().next()?;
    Color::hex(name)
        .filter(|_| name.starts_with('#'))
        .or_else(|| color::named(name))
        .or_else(|| Color::hex(name))
}

/// The shapes that have a number instead of a name.
fn by_number(number: f32) -> &'static str {
    match number as i32 {
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        8 => "trapezoid",
        9 => "hexagon",
        10 => "octagon",
        11 => "plus",
        12 => "star5",
        13 => "rightArrow",
        15 => "homePlate",
        16 => "cube",
        20 | 32 => "line",
        22 => "can",
        33 => "bentConnector2",
        34 => "bentConnector3",
        53 => "ribbon",
        54 => "ribbon2",
        55 => "chevron",
        61 => "wedgeRectCallout",
        62 => "wedgeRoundRectCallout",
        63 => "wedgeEllipseCallout",
        65 => "foldedCorner",
        66 => "leftArrow",
        67 => "downArrow",
        68 => "upArrow",
        69 => "leftRightArrow",
        70 => "upDownArrow",
        85 => "leftBracket",
        86 => "rightBracket",
        87 => "leftBrace",
        88 => "rightBrace",
        _ => "rect",
    }
}

/// How a group counts, and where that puts what is in it.
#[derive(Clone, Copy)]
struct Scale {
    origin: (f32, f32),
    by: (f32, f32),
    offset: (f32, f32),
    turn: Affine,
}

impl<'a> Builder<'_, 'a, '_> {
    pub fn vml(&mut self, parent: Node<'a>) -> Vec<Drawn> {
        parent
            .kids()
            .filter_map(|node| match node.name() {
                "shape" | "rect" | "oval" | "line" | "roundrect" | "group" | "polyline"
                | "image" | "arc" | "curve" => self.vml_drawn(node, parent),
                "drawing" => self.drawing(node).into_iter().next(),
                _ => None,
            })
            .collect()
    }

    fn vml_drawn(&mut self, node: Node<'a>, parent: Node<'a>) -> Option<Drawn> {
        let looks = looks(node);
        if looks.get("visibility") == Some(&"hidden") {
            return None;
        }
        let get = |name: &str| looks.get(name).and_then(|text| length(text, 1.));
        if node.attr("hr").is_some_and(|value| !is_off(value)) {
            return Some(Drawn::Rule(Rule {
                height: get("height").unwrap_or(2.).clamp(0.5, 200.),
                part: node
                    .number("hrpct")
                    .filter(|part| *part > 0.)
                    .map_or(1., |part| (part / 1_000.).min(1.)),
                align: match node.attr("hralign") {
                    Some("center") => Align::Center,
                    Some("right") => Align::Right,
                    _ => Align::Left,
                },
                color: node
                    .attr("fillcolor")
                    .and_then(named)
                    .unwrap_or(Color::rgb(160, 160, 160)),
            }));
        }
        let ends = |name| {
            let (x, y) = node.attr(name)?.split_once(',')?;
            Some((length(x, 1.)?, length(y, 1.)?))
        };
        let mut place = (
            get("margin-left").or(get("left")).unwrap_or(0.),
            get("margin-top").or(get("top")).unwrap_or(0.),
        );
        let mut size = (get("width").unwrap_or(0.), get("height").unwrap_or(0.));
        if node.name() == "line" {
            let (from, to) = (ends("from")?, ends("to")?);
            place = (from.0.min(to.0), from.1.min(to.1));
            size = ((from.0 - to.0).abs(), (from.1 - to.1).abs());
        }
        let size = (size.0.max(0.), size.1.max(0.));
        let rect = Rect::new(0., 0., size.0, size.1);
        let mut items = Vec::new();
        self.vml_shape(node, &looks, rect, Affine::SAME, &mut items);

        if looks.get("position") != Some(&"absolute") {
            return Some(Drawn::Inline(Object {
                width: size.0,
                ascent: size.1,
                descent: 0.,
                items: page::shift(items, 0., -size.1),
            }));
        }
        let along = |name: &str, relative: &str, offset: f32| Place {
            base: match looks.get(relative) {
                Some(&"page") => Base::Page,
                Some(&"margin") => Base::Margin,
                Some(&("left-margin-area" | "top-margin-area")) => Base::Before,
                Some(&("right-margin-area" | "bottom-margin-area")) => Base::After,
                _ => Base::Text,
            },
            at: match looks.get(name) {
                Some(&"center") => At::Middle,
                Some(&("right" | "bottom" | "outside")) => At::End,
                Some(&("left" | "top" | "inside")) => At::Start,
                _ => At::Offset(offset),
            },
        };
        let z = looks
            .get("z-index")
            .and_then(|text| number(text))
            .unwrap_or(0.) as i64;
        // The way text goes around it is said in a part of its own.
        let wrap = node
            .child("wrap")
            .or_else(|| parent.child("wrap"))
            .and_then(|node| node.attr("type"));
        let gap = |name, usual| get(name).unwrap_or(usual);
        Some(Drawn::Float(Float {
            size,
            across: along(
                "mso-position-horizontal",
                "mso-position-horizontal-relative",
                place.0,
            ),
            down: along(
                "mso-position-vertical",
                "mso-position-vertical-relative",
                place.1,
            ),
            wrap: match wrap {
                Some("square" | "tight" | "through") => Wrap::Around,
                Some("topAndBottom") => Wrap::Below,
                _ => Wrap::None,
            },
            gaps: [
                gap("mso-wrap-distance-left", 12.),
                gap("mso-wrap-distance-top", 0.),
                gap("mso-wrap-distance-right", 12.),
                gap("mso-wrap-distance-bottom", 0.),
            ],
            is_behind: z < 0,
            z,
            items,
        }))
    }

    fn vml_shape(
        &mut self,
        node: Node<'a>,
        looks: &Looks<'a>,
        rect: Rect,
        turn: Affine,
        items: &mut Vec<Item>,
    ) {
        let degrees = looks
            .get("rotation")
            .map_or(0., |text| match text.strip_suffix("fd") {
                Some(text) => number(text).unwrap_or(0.) / 65_536.,
                None => number(text).unwrap_or(0.),
            });
        let flip = looks.get("flip").copied().unwrap_or_default();
        let mut by = turn;
        if degrees != 0. || !flip.is_empty() {
            by = Affine::around(rect, degrees, flip.contains('x'), flip.contains('y')).then(turn);
        }
        if node.name() == "group" {
            let (x, y) = node.attr("coordorigin").and_then(pair).unwrap_or_default();
            let size = node
                .attr("coordsize")
                .and_then(pair)
                .unwrap_or((1000., 1000.));
            let scale = Scale {
                origin: (x, y),
                by: (rect.w / size.0.max(1.), rect.h / size.1.max(1.)),
                offset: (rect.x, rect.y),
                turn: by,
            };
            for node in node.kids() {
                self.in_group(node, scale, items);
            }
            return;
        }

        let desk = self.word.desk;
        let kind = node
            .attr("type")
            .and_then(|name| self.shape_type(node, name.trim_start_matches('#')));
        let get = |name| {
            node.attr(name)
                .or_else(|| kind.and_then(|kind| kind.attr(name)))
        };
        let child = |name| {
            node.child(name)
                .or_else(|| kind.and_then(|kind| kind.child(name)))
        };
        let spot = |text: &str| {
            let (x, y) = text.split_once(',')?;
            Some((length(x, 1.)?, length(y, 1.)?))
        };

        let mut outlines: Vec<(Outline, bool)> = Vec::new();
        let path = get("path").filter(|path| !path.contains('@') && !path.is_empty());
        let preset = match node.name() {
            "rect" | "image" => Some("rect"),
            "oval" => Some("ellipse"),
            "roundrect" => Some("roundRect"),
            _ => None,
        };
        if node.name() == "line" {
            let from = node.attr("from").and_then(spot).unwrap_or_default();
            let to = node.attr("to").and_then(spot).unwrap_or_default();
            let corner = (from.0.min(to.0), from.1.min(to.1));
            let (width, height) = ((from.0 - to.0).abs(), (from.1 - to.1).abs());
            let put = |(x, y): (f32, f32)| {
                let along = |by: f32, of: f32, room: f32| {
                    if of > 0. { by / of * room } else { 0. }
                };
                (
                    rect.x + along(x - corner.0, width, rect.w),
                    rect.y + along(y - corner.1, height, rect.h),
                )
            };
            outlines.push((Outline::line(&[put(from), put(to)]), false));
        } else if let (Some(path), None) = (path, preset) {
            let size = get("coordsize").and_then(pair).unwrap_or((1000., 1000.));
            let origin = get("coordorigin").and_then(pair).unwrap_or_default();
            let onto = Affine::shift(-origin.0, -origin.1)
                .then(Affine::scale(
                    rect.w / size.0.max(1.),
                    rect.h / size.1.max(1.),
                ))
                .then(Affine::shift(rect.x, rect.y));
            outlines.push((from_vml(path).moved(&onto), true));
        } else {
            let name = preset.unwrap_or_else(|| {
                by_number(kind.and_then(|kind| kind.number("spt")).unwrap_or(1.))
            });
            for path in by_name(name, (rect.w, rect.h)).paths {
                let outline = path.outline.moved(&Affine::shift(rect.x, rect.y));
                outlines.push((outline, path.is_filled));
            }
        }

        let fades = |node: Option<Node>, color: Color| {
            let by = node
                .and_then(|node| part(node.attr("opacity")?))
                .unwrap_or(1.);
            color.faded(by)
        };
        let fill = (!get("filled").is_some_and(is_off)).then(|| {
            let about = child("fill");
            let color = get("fillcolor").and_then(named).unwrap_or(Color::WHITE);
            let color = fades(about, color);
            let kind = about.and_then(|about| about.attr("type"));
            if kind.is_some_and(|kind| kind.starts_with("gradient")) {
                let about = about?;
                let other = about.attr("color2").and_then(named).unwrap_or(Color::WHITE);
                let degrees = 90. - about.number("angle").unwrap_or(0.);
                let is_centered = about
                    .attr("focus")
                    .is_some_and(|focus| focus.contains("50"));
                let given: Option<Vec<(f32, Color)>> = about.attr("colors").map(|colors| {
                    colors
                        .split(';')
                        .filter_map(|stop| {
                            let (at, color) = stop.trim().split_once(' ')?;
                            Some((1. - part(at)?, named(color)?))
                        })
                        .rev()
                        .collect()
                });
                let stops = if let Some(given) = given.filter(|given| given.len() > 1) {
                    given
                } else if is_centered {
                    vec![(0., other), (0.5, color), (1., other)]
                } else {
                    vec![(0., other), (1., color)]
                };
                return Some(Fill::Linear {
                    degrees: degrees + 180.,
                    is_scaled: false,
                    stops,
                });
            }
            Some(Fill::Solid(color))
        });
        let stroke = (!get("stroked").is_some_and(is_off)).then(|| {
            let about = child("stroke");
            let color = get("strokecolor").and_then(named).unwrap_or(Color::BLACK);
            let width = get("strokeweight")
                .and_then(|text| length(text, 1.))
                .unwrap_or(1.);
            let tip = |name| about.and_then(|about| about.attr(name));
            let mut stroke = Stroke::plain(fades(about, color), width)
                .pointed(tip("startarrow"), tip("endarrow"));
            if let Some(name) = tip("dashstyle") {
                stroke.pen.dash = match name.to_ascii_lowercase().as_str() {
                    "1 1" => &[1., 1.][..],
                    "shortdash" => dash("sysDash"),
                    "longdash" => dash("lgDash"),
                    "shortdot" => dash("sysDot"),
                    "longdashdot" => dash("lgDashDot"),
                    "dashdot" => dash("dashDot"),
                    name => dash(name),
                }
                .iter()
                .map(|part| part * width)
                .collect();
            }
            stroke
        });

        if let Some(text) = child("textpath").filter(|text| text.attr("string").is_some()) {
            let mut drawn = Vec::new();
            if let Some(outline) = self.text_path(text, rect) {
                if let Some(Some(fill)) = &fill {
                    drawn.extend(fill.over(outline.clone(), rect));
                }
                if let Some(stroke) = &stroke {
                    stroke.along(outline, &mut drawn);
                }
            }
            items.extend(page::place(drawn, &by, &desk.shaper.fonts));
            return;
        }

        let mut drawn = Vec::new();
        for (outline, is_filled) in &outlines {
            if *is_filled && let Some(Some(fill)) = &fill {
                drawn.extend(fill.over(outline.clone(), rect));
            }
        }
        if let Some(about) = node.child("imagedata") {
            let target = about
                .relation("id")
                .or(about.relation("pict"))
                .and_then(|id| desk.parts.target(self.part, id))
                .filter(|target| desk.parts.package.has(target));
            if let Some(target) = target {
                let crop = ["cropleft", "croptop", "cropright", "cropbottom"]
                    .map(|name| about.attr(name).and_then(part).unwrap_or(0.));
                let mut image = Image::filling(&desk.parts.package, &target, (1., 1.));
                image.crop = crop;
                image.tint.is_gray = about.attr("grayscale").is_some_and(|value| !is_off(value));
                // Blacker and lighter by a gain and a level, as a watermark is.
                image.tint.brighter = about.attr("blacklevel").and_then(part).unwrap_or(0.) * 2.;
                image.tint.contrast = about.attr("gain").and_then(part).unwrap_or(1.) - 1.;
                let fill = Fill::Picture {
                    image,
                    inside: [0.; 4],
                    tile: None,
                };
                drawn.extend(fill.over(Outline::rect(rect), rect));
            }
        }
        if let Some(stroke) = &stroke {
            for (outline, _) in outlines {
                stroke.along(outline, &mut drawn);
            }
        }
        items.extend(page::place(drawn, &by, &desk.shaper.fonts));

        if let Some(text) = node.child("textbox")
            && let Some(content) = text.child("txbxContent")
        {
            let mut inset = [9.6, 4.8, 9.6, 4.8];
            for (side, text) in inset
                .iter_mut()
                .zip(text.attr("inset").unwrap_or_default().split(','))
            {
                *side = length(text, 1.).unwrap_or(*side);
            }
            let inner = super::vml::looks(text);
            let is_down = inner
                .get("layout-flow")
                .is_some_and(|flow| flow.contains("vertical"));
            let is_up = inner.get("mso-layout-flow-alt") == Some(&"bottom-to-top");
            let settings = BoxOfText {
                inset,
                along: match looks.get("v-text-anchor") {
                    Some(&("middle" | "middle-center")) => 0.5,
                    Some(&("bottom" | "bottom-center")) => 1.,
                    _ => 0.,
                },
                degrees: match (is_down, is_up) {
                    (true, true) => -90.,
                    (true, false) => 90.,
                    _ => 0.,
                },
            };
            self.text_box(content, &settings, None, rect, &upright(&by, rect), items);
        }
    }

    fn in_group(&mut self, node: Node<'a>, scale: Scale, items: &mut Vec<Item>) {
        if !matches!(
            node.name(),
            "shape" | "rect" | "oval" | "line" | "roundrect" | "group" | "polyline" | "image"
        ) {
            return;
        }
        let looks = looks(node);
        let bare = |name: &str| looks.get(name).and_then(|text| number(text));
        let (mut x, mut y) = (bare("left").unwrap_or(0.), bare("top").unwrap_or(0.));
        let (mut width, mut height) = (bare("width").unwrap_or(0.), bare("height").unwrap_or(0.));
        if node.name() == "line" {
            let from = node.attr("from").and_then(pair).unwrap_or_default();
            let to = node.attr("to").and_then(pair).unwrap_or_default();
            (x, y) = (from.0.min(to.0), from.1.min(to.1));
            (width, height) = ((from.0 - to.0).abs(), (from.1 - to.1).abs());
        }
        let rect = Rect::new(
            (x - scale.origin.0) * scale.by.0 + scale.offset.0,
            (y - scale.origin.1) * scale.by.1 + scale.offset.1,
            width * scale.by.0,
            height * scale.by.1,
        );
        self.vml_shape(node, &looks, rect, scale.turn, items);
    }

    /// What a shape is one of, which may be written anywhere before it.
    fn shape_type(&self, node: Node<'a>, id: &str) -> Option<Node<'a>> {
        node.document()
            .descendants()
            .find(|node| node.name() == "shapetype" && node.attr("id") == Some(id))
    }

    /// Letters stretched over a shape, as watermarks are.
    fn text_path(&self, node: Node<'a>, rect: Rect) -> Option<Outline> {
        let words = node.attr("string")?;
        let looks = &looks(node);
        let is_trimmed = node.attr("trim").is_some_and(|value| !is_off(value));
        let shaper = &self.word.desk.shaper;
        let family = looks
            .get("font-family")
            .map(|name| name.trim_matches(['"', '\'']))
            .filter(|name| !name.is_empty())
            .unwrap_or("Arial");
        let style = std::rc::Rc::new(Style {
            family: family.into(),
            size: 96.,
            bold: looks.get("font-weight") == Some(&"bold"),
            italic: looks.get("font-style") == Some(&"italic"),
            ..Style::default()
        });
        let text = shaper.shape(
            vec![Span::Text(words.to_owned(), style.clone())],
            &style,
            false,
        );
        let object = super::build::still(&text);
        let mut outline = Outline::default();
        for item in object.items {
            if let Item::Glyphs(run) = item {
                outline.0.append(&mut shaper.fonts.outline(&run).0);
            }
        }
        let bounds = outline.bounds();
        if bounds.w <= 0. || bounds.h <= 0. {
            return None;
        }
        // Room is kept over and under the letters, as tall as the font has it,
        // unless they are to fill all of it.
        let height = object.ascent + object.descent;
        let mut from = Rect::new(0., -object.ascent, object.width, height);
        if is_trimmed {
            from = bounds;
        }
        let onto = Affine::shift(-from.x, -from.y)
            .then(Affine::scale(
                rect.w / from.w.max(1.),
                rect.h / from.h.max(1.),
            ))
            .then(Affine::shift(rect.x, rect.y));
        Some(outline.moved(&onto))
    }
}
