//! Text in shapes and tables: paragraphs with bullets, in a box.

use std::{rc::Rc, sync::Arc};

use super::{Desk, EMU, color::Skin};
use crate::{
    numerals,
    page::{self, Affine, Color, Item, Rect, Target},
    text::{self, Align, Caps, End, Span, Stop, Stops, Style, Tab, Text, Underline},
    xml::{Look as _, Node, is_true},
};

/// A body of text and all that decides how it looks.
pub struct Body<'a, 's> {
    pub node: Node<'a>,
    /// What gives each level its look, the most specific first, after the
    /// body's own.
    pub styles: &'s [Node<'a>],
    /// The same for the box around it.
    pub frames: &'s [Node<'a>],
    pub skin: &'s Skin<'a>,
    pub part: &'s str,
    /// What the shape's style or the table's makes of the text.
    pub color: Option<Color>,
    pub bold: Option<bool>,
    pub family: Option<Arc<str>>,
    /// The number of the slide it is on.
    pub number: usize,
}

pub struct Flow {
    pub items: Vec<Item>,
    pub height: f32,
    /// From where its lines start to where they end.
    across: (f32, f32),
}

/// How the box around the text is set.
struct Frame {
    inset: [f32; 4],
    anchor: Anchor,
    is_centered: bool,
    is_wrapped: bool,
    degrees: f32,
    columns: usize,
    between: f32,
    /// What letters and the space between lines are shrunk by to fit.
    scale: f32,
    tighter: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy)]
enum Space {
    Times(f32),
    Exactly(f32),
}

/// A line's height as times of its letters', whatever their font.
pub const PITCH: f32 = 1.2;

/// A hundredth of a point.
const CENTIPOINT: f32 = 1. / 75.;

struct Paragraph {
    text: Text,
    bullet: Option<Text>,
    left: f32,
    indent: f32,
    right: f32,
    align: Align,
    before: f32,
    after: f32,
    pitch: Space,
    stops: Stops,
    is_rtl: bool,
}

impl Frame {
    fn read(nodes: &[Node]) -> Self {
        let get = |name| nodes.iter().find_map(|node| node.attr(name));
        let length = |name, usual| {
            nodes
                .iter()
                .find_map(|node| node.number(name))
                .map_or(usual, |length| length / EMU)
        };
        let fit = nodes.iter().find_map(|node| {
            node.kids()
                .find(|node| matches!(node.name(), "normAutofit" | "noAutofit" | "spAutoFit"))
        });
        let part = |name| {
            fit.and_then(|fit| fit.attr(name))
                .and_then(|text| crate::xml::number(text.trim_end_matches('%')))
                .map(|value| {
                    if value > 1000. {
                        value / 100_000.
                    } else {
                        value / 100.
                    }
                })
        };
        Self {
            inset: [
                length("lIns", 9.6),
                length("tIns", 4.8),
                length("rIns", 9.6),
                length("bIns", 4.8),
            ],
            anchor: match get("anchor") {
                Some("ctr") => Anchor::Middle,
                Some("b") => Anchor::Bottom,
                _ => Anchor::Top,
            },
            is_centered: get("anchorCtr").is_some_and(is_true),
            is_wrapped: get("wrap") != Some("none"),
            degrees: match get("vert") {
                Some("vert" | "eaVert" | "wordArtVert" | "mongolianVert") => 90.,
                Some("vert270") => 270.,
                _ => 0.,
            } + get("rot")
                .and_then(crate::xml::number)
                .map_or(0., |angle| angle / 60_000.),
            columns: get("numCol")
                .and_then(crate::xml::number)
                .map_or(1, |count| count.clamp(1., 16.) as usize),
            between: length("spcCol", 0.),
            scale: part("fontScale").unwrap_or(1.),
            tighter: part("lnSpcReduction").unwrap_or(0.),
        }
    }
}

impl<'a> Desk<'a> {
    /// Sets a body in the box of its shape, then turned by `by`.
    pub fn body(&self, body: &Body<'a, '_>, rect: Rect, by: &Affine, items: &mut Vec<Item>) {
        let frames: Vec<Node> = body
            .node
            .child("bodyPr")
            .into_iter()
            .chain(body.frames.iter().copied())
            .collect();
        let frame = Frame::read(&frames);
        let mut turn = *by;
        let mut rect = rect;
        if frame.degrees != 0. {
            let (x, y) = rect.center();
            // The box lies along the text.
            if (frame.degrees.rem_euclid(180.) - 90.).abs() < 45. {
                rect = Rect::new(x - rect.h / 2., y - rect.w / 2., rect.h, rect.w);
            }
            turn = Affine::around(rect, frame.degrees, false, false).then(turn);
        }
        // The space around text keeps to the shape's own sides.
        let [left, top, right, bottom] = frame.inset;
        let inset = match frame.degrees.rem_euclid(360.) as i32 {
            90 => [top, right, bottom, left],
            270 => [bottom, left, top, right],
            _ => frame.inset,
        };
        let inner = rect.inset(inset);
        let paragraphs = self.paragraphs(body, frame.scale);
        let flow = self.flow(&paragraphs, &frame, inner.w, inner.h);
        let mut x = inner.x;
        if frame.is_centered && frame.is_wrapped {
            x += (inner.w - flow.across.0 - flow.across.1) / 2.;
        }
        let y = match frame.anchor {
            Anchor::Top => inner.y,
            Anchor::Middle => inner.y + (inner.h - flow.height) / 2.,
            Anchor::Bottom => inner.bottom() - flow.height,
        };
        items.extend(page::place(
            page::shift(flow.items, x, y),
            &turn,
            &self.shaper.fonts,
        ));
    }

    /// Sets a body in a column so wide, as tall as it gets.
    pub fn column(&self, body: &Body<'a, '_>, width: f32) -> Flow {
        let frame = Frame::read(&[]);
        self.flow(&self.paragraphs(body, 1.), &frame, width, f32::MAX)
    }

    fn flow(&self, paragraphs: &[Paragraph], frame: &Frame, width: f32, height: f32) -> Flow {
        let mut flow = Flow {
            items: Vec::new(),
            height: 0.,
            across: (f32::MAX, 0.),
        };
        let count = frame.columns as f32;
        let column = ((width - (count - 1.) * frame.between) / count).max(1.);
        let mut room = column;
        let mut aside = 0.;
        if !frame.is_wrapped {
            // As wide as it needs, standing to where it is aligned.
            room = paragraphs
                .iter()
                .map(|it| it.text.widths().1 + it.left + it.indent.max(0.) + 1.)
                .fold(1., f32::max);
            aside = match paragraphs.first().map(|it| (it.align, it.is_rtl)) {
                Some((Align::Center, _)) => (column - room) / 2.,
                Some((Align::Right, false) | (Align::Left, true)) => column - room,
                _ => 0.,
            };
        }
        let mut place = 0;
        let mut y = 0.;
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if index > 0 {
                y += paragraph.before;
            }
            let mut at = 0;
            let mut is_first = true;
            loop {
                let mut left = paragraph.left;
                if is_first {
                    left += paragraph.indent;
                    if let Some(bullet) = &paragraph.bullet {
                        left = (left + bullet.widths().1 + 2.).max(paragraph.left);
                    }
                }
                let left = left.clamp(0., (room - 8.).max(0.));
                let right = (room - paragraph.right).max(left + 1.);
                let line = paragraph.text.line(at, left, right, &paragraph.stops);
                let natural = line.ascent + line.descent;
                let (pitch, baseline) = match paragraph.pitch {
                    Space::Times(times) => {
                        let times = (times - frame.tighter).max(0.1);
                        let pitch = natural * times;
                        // Less room is taken from above.
                        let baseline = if times > 1.05 {
                            pitch * 0.75
                        } else {
                            pitch - line.descent
                        };
                        (pitch, baseline)
                    }
                    Space::Exactly(pitch) => (pitch, pitch * 0.8),
                };
                if y + pitch > height + 1. && place + 1 < frame.columns && y > 0. {
                    flow.height = flow.height.max(y);
                    place += 1;
                    y = 0.;
                }
                let x = aside + place as f32 * (column + frame.between);
                let mut drawn = Vec::new();
                if is_first && let Some(bullet) = &paragraph.bullet {
                    let from = (paragraph.left + paragraph.indent).max(0.);
                    let end = bullet.widths().1 + 1.;
                    let from = if paragraph.is_rtl {
                        room - from - end
                    } else {
                        from
                    };
                    let sign = bullet.line(0, from, from + end, &paragraph.stops);
                    bullet.draw(
                        &sign,
                        (from, from + end),
                        y + baseline,
                        (y, y + pitch),
                        Align::Left,
                        &mut drawn,
                    );
                }
                let (from, to) = if paragraph.is_rtl {
                    (room - right, room - left)
                } else {
                    (left, right)
                };
                paragraph.text.draw(
                    &line,
                    (from, to),
                    y + baseline,
                    (y, y + pitch),
                    paragraph.align,
                    &mut drawn,
                );
                flow.items.extend(page::shift(drawn, x, 0.));
                let slack = to - from - line.width;
                let start = x
                    + from
                    + match (paragraph.align, paragraph.is_rtl) {
                        (Align::Center, _) => slack / 2.,
                        (Align::Right, false) | (Align::Left, true) => slack,
                        _ => 0.,
                    };
                flow.across.0 = flow.across.0.min(start);
                flow.across.1 = flow.across.1.max(start + line.width);
                y += pitch;
                at = line.to;
                is_first = false;
                if line.end == End::Last {
                    break;
                }
            }
            if index + 1 < paragraphs.len() {
                y += paragraph.after;
            }
        }
        flow.height = flow.height.max(y);
        flow
    }

    fn paragraphs(&self, body: &Body<'a, '_>, scale: f32) -> Vec<Paragraph> {
        let own = body.node.child("lstStyle");
        // How far each level has counted, and in what.
        let mut counts: [Option<(&str, usize)>; 9] = [None; 9];
        body.node
            .all("p")
            .map(|node| self.paragraph(body, node, own, scale, &mut counts))
            .collect()
    }

    fn paragraph(
        &self,
        body: &Body<'a, '_>,
        node: Node<'a>,
        own: Option<Node<'a>>,
        scale: f32,
        counts: &mut [Option<(&'a str, usize)>; 9],
    ) -> Paragraph {
        let properties = node.child("pPr");
        let level = properties
            .and_then(|node| node.number("lvl"))
            .map_or(0, |level| level.clamp(0., 8.) as usize);
        let name = [
            "lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr", "lvl8pPr",
            "lvl9pPr",
        ][level];
        let own = own.and_then(|own| own.child(name));
        let above: Vec<Node> = body
            .styles
            .iter()
            .filter_map(|style| style.child(name))
            .collect();
        let chain: Vec<Node> = properties
            .into_iter()
            .chain(own)
            .chain(above.iter().copied())
            .collect();
        let letters = Letters {
            own: own.and_then(|node| node.child("defRPr")),
            above: above
                .iter()
                .filter_map(|node| node.child("defRPr"))
                .collect(),
            body,
            scale,
        };

        let mut spans = Vec::new();
        let mut first: Option<Rc<Style>> = None;
        for piece in node.kids() {
            let run = piece.child("rPr");
            match piece.name() {
                "r" | "fld" => {
                    let mut words = piece.child("t").map(Node::words).unwrap_or_default();
                    if piece.name() == "fld" && piece.attr("type") == Some("slidenum") {
                        words = body.number.to_string();
                    }
                    let style = self.style(&letters, run, &words);
                    first.get_or_insert_with(|| style.clone());
                    // A tab or a break may be in the text itself.
                    for (index, words) in words.split('\t').enumerate() {
                        if index > 0 {
                            spans.push(Span::Tab(style.clone()));
                        }
                        for (index, words) in words.split(['\u{b}', '\n']).enumerate() {
                            if index > 0 {
                                spans.push(Span::Break(text::Break::Line, style.clone()));
                            }
                            if !words.is_empty() {
                                spans.push(Span::Text(words.to_owned(), style.clone()));
                            }
                        }
                    }
                }
                "br" => {
                    let style = self.style(&letters, run, "");
                    spans.push(Span::Break(text::Break::Line, style));
                }
                "m" => {
                    let style = self.style(&letters, None, "");
                    first.get_or_insert_with(|| style.clone());
                    for object in self.equations(piece, &style) {
                        spans.push(Span::Object(object, style.clone()));
                    }
                }
                _ => {}
            }
        }
        let end = self.style(&letters, node.child("endParaRPr"), "");
        let first = first.unwrap_or_else(|| end.clone());

        let length = |name| {
            chain
                .iter()
                .find_map(|node| node.number(name))
                .map_or(0., |length| length / EMU)
        };
        let find = |name| chain.iter().find_map(|node| node.child(name));
        let space = |name| {
            let node = find(name)?;
            if let Some(times) = node.child("spcPct").and_then(|node| node.attr("val")) {
                let value = crate::xml::number(times.trim_end_matches('%'))?;
                return Some(Space::Times(if times.ends_with('%') {
                    value / 100.
                } else {
                    value / 100_000.
                }));
            }
            Some(Space::Exactly(
                node.child("spcPts")?.number("val")? * CENTIPOINT,
            ))
        };
        let around = |name| match space(name) {
            Some(Space::Times(times)) => times * first.size * PITCH,
            Some(Space::Exactly(length)) => length,
            None => 0.,
        };
        let get = |name| chain.iter().find_map(|node| node.attr(name));

        let (left, indent) = (length("marL"), length("indent"));
        let is_rtl = get("rtl").is_some_and(is_true);
        // Words of a script that runs the other way keep to it.
        let runs_rtl = is_rtl && node.words().chars().any(text::is_rtl);
        let mut stops = Stops {
            tabs: find("tabLst")
                .into_iter()
                .flat_map(|list| list.all("tab"))
                .filter_map(|tab| {
                    Some(Tab {
                        at: tab.number("pos")? / EMU,
                        kind: match tab.attr("algn") {
                            Some("ctr") => Stop::Center,
                            Some("r") => Stop::Right,
                            Some("dec") => Stop::Decimal,
                            _ => Stop::Left,
                        },
                        leader: None,
                    })
                })
                .collect(),
            every: get("defTabSz")
                .and_then(crate::xml::number)
                .map_or(96., |every| every / EMU),
        };
        if indent < 0. {
            stops.tabs.push(Tab {
                at: left,
                ..Tab::default()
            });
        }
        stops.tabs.sort_by(|one, other| one.at.total_cmp(&other.at));

        let is_empty = spans.is_empty();
        let bullet = self.bullet(&chain, &first, body, level, is_empty, counts);
        Paragraph {
            text: self.shaper.shape(spans, &end, runs_rtl),
            bullet,
            left,
            indent,
            right: length("marR"),
            // These name the sides themselves, whichever way the text runs.
            align: match get("algn") {
                Some("ctr") => Align::Center,
                Some("r") if !runs_rtl => Align::Right,
                None | Some("l") if runs_rtl => Align::Right,
                Some("just" | "justLow") => Align::Justify,
                Some("dist" | "thaiDist") => Align::Spread,
                _ => Align::Left,
            },
            before: around("spcBef"),
            after: around("spcAft"),
            pitch: space("lnSpc").unwrap_or(Space::Times(1.)),
            stops,
            is_rtl,
        }
    }

    fn bullet(
        &self,
        chain: &[Node<'a>],
        first: &Rc<Style>,
        body: &Body<'a, '_>,
        level: usize,
        is_empty: bool,
        counts: &mut [Option<(&'a str, usize)>; 9],
    ) -> Option<Text> {
        for deeper in counts.iter_mut().skip(level + 1) {
            *deeper = None;
        }
        if is_empty {
            return None;
        }
        let pick = |names: &[&str]| {
            chain
                .iter()
                .find_map(|node| node.kids().find(|kid| names.contains(&kid.name())))
        };
        let sign = pick(&["buNone", "buChar", "buAutoNum", "buBlip"])?;
        if sign.name() != "buAutoNum" {
            counts[level] = None;
        }
        let words = match sign.name() {
            "buChar" => sign.attr("char")?.to_owned(),
            "buAutoNum" => {
                let kind = sign.attr("type").unwrap_or("arabicPeriod");
                let start = sign
                    .number("startAt")
                    .map_or(1, |start| start.max(1.) as usize);
                let number = match counts[level] {
                    Some((last, count)) if last == kind => count + 1,
                    _ => start,
                };
                counts[level] = Some((kind, number));
                numbered(kind, number)
            }
            // A picture for a bullet, of which only the place is shown.
            "buBlip" => "•".to_owned(),
            _ => return None,
        };
        let mut style = Style {
            underline: Underline::None,
            strikes: 0,
            mark: None,
            link: None,
            raise: 0.,
            caps: Caps::None,
            ..Style::clone(first)
        };
        if sign.name() == "buChar" {
            style.bold = false;
            style.italic = false;
        }
        if let Some(font) = pick(&["buFont", "buFontTx"])
            && let Some(family) = font.attr("typeface")
            && let Some(family) = body.skin.theme.family(family)
        {
            style.family = family;
        }
        if let Some(color) = pick(&["buClr", "buClrTx"])
            && let Some(color) = body.skin.color(color)
        {
            style.color = color;
        }
        if let Some(size) = pick(&["buSzPct", "buSzPts", "buSzTx"])
            && let Some(value) = size.attr("val")
            && let Some(number) = crate::xml::number(value.trim_end_matches('%'))
        {
            match size.name() {
                "buSzPts" => style.size = number * CENTIPOINT,
                _ if value.ends_with('%') => style.size *= number / 100.,
                _ => style.size *= number / 100_000.,
            }
        }
        let style = Rc::new(style);
        Some(
            self.shaper
                .shape(vec![Span::Text(words, style.clone())], &style, false),
        )
    }

    fn style(&self, letters: &Letters<'a, '_>, run: Option<Node<'a>>, words: &str) -> Rc<Style> {
        let body = letters.body;
        let skin = body.skin;
        let own = || run.into_iter().chain(letters.own);
        let all = || own().chain(letters.above.iter().copied());
        let get = |name| all().find_map(|node| node.attr(name));
        let switch = |name| get(name).map(is_true);

        let family = |script: &str| {
            let find = |node: Node<'a>| skin.theme.family(node.child(script)?.attr("typeface")?);
            own()
                .find_map(find)
                .or_else(|| (script == "latin").then(|| body.family.clone()).flatten())
                .or_else(|| letters.above.iter().copied().find_map(find))
        };
        let is_symbol = words
            .chars()
            .any(|character| ('\u{f000}'..='\u{f0ff}').contains(&character));
        let latin = is_symbol
            .then(|| family("sym"))
            .flatten()
            .or_else(|| family("latin"))
            .or_else(|| skin.theme.minor.latin.clone())
            .unwrap_or_else(|| "Calibri".into());

        let click = run.and_then(|run| run.child("hlinkClick"));
        let link = click.and_then(|node| {
            let relations = self.parts.relations(body.part);
            let relation = relations.get(node.relation("id")?)?;
            Some(Arc::new(if relation.is_outside {
                Target::web(&relation.target)?
            } else {
                Target::Place(relation.target.clone())
            }))
        });
        let color = click
            .and_then(|_| skin.named("hlink"))
            .or_else(|| own().find_map(|node| self.fill(node, skin, "")?.color()))
            .or(body.color)
            .or_else(|| {
                letters
                    .above
                    .iter()
                    .find_map(|node| self.fill(*node, skin, "")?.color())
            })
            .or_else(|| skin.named("tx1"))
            .unwrap_or(Color::BLACK);

        let mut size = get("sz").and_then(crate::xml::number).unwrap_or(1800.);
        if letters.scale != 1. {
            // Whole points, once shrunk.
            size = (size * letters.scale / 100.).round().max(1.) * 100.;
        }
        // Kerned from some size up, in the same unit.
        let kerning = get("kern")
            .and_then(crate::xml::number)
            .is_none_or(|from| from > 0. && size >= from);
        size *= CENTIPOINT;
        let shift = get("baseline")
            .and_then(|text| crate::xml::number(text.trim_end_matches('%')))
            .unwrap_or(0.)
            / 100_000.;
        let raise = size * shift;
        if shift != 0. {
            size *= 2. / 3.;
        }
        Rc::new(Style {
            family: latin,
            wide_family: family("ea"),
            size: size.clamp(0.5, 5_000.),
            bold: switch("b").or(body.bold).unwrap_or(false),
            italic: switch("i").unwrap_or(false),
            color,
            underline: match get("u") {
                None | Some("none") if click.is_some() => Underline::Single,
                None | Some("none") => Underline::None,
                Some("dbl" | "wavyDbl") => Underline::Double,
                Some("heavy") => Underline::Thick,
                Some("dotted" | "dottedHeavy") => Underline::Dotted,
                Some("wavy" | "wavyHeavy") => Underline::Wavy,
                Some(name) if name.contains("ash") => Underline::Dashed,
                _ => Underline::Single,
            },
            underline_color: None,
            strikes: match get("strike") {
                Some("sngStrike") => 1,
                Some("dblStrike") => 2,
                _ => 0,
            },
            mark: run
                .and_then(|run| run.child("highlight"))
                .and_then(|node| skin.color(node)),
            raise,
            spacing: get("spc")
                .and_then(crate::xml::number)
                .map_or(0., |space| space * CENTIPOINT * letters.scale),
            caps: match get("cap") {
                Some("all") => Caps::All,
                Some("small") => Caps::Small,
                _ => Caps::None,
            },
            link,
            kerning,
        })
    }
}

/// Where a run's look is written besides itself.
struct Letters<'a, 's> {
    own: Option<Node<'a>>,
    above: Vec<Node<'a>>,
    body: &'s Body<'a, 's>,
    scale: f32,
}

/// `1.`, `(a)`, `iv)`, as the format names them.
fn numbered(kind: &str, number: usize) -> String {
    let digits = if kind.starts_with("alphaLc") {
        numerals::letters(number)
    } else if kind.starts_with("alphaUc") {
        numerals::letters(number).to_uppercase()
    } else if kind.starts_with("romanLc") {
        numerals::roman(number)
    } else if kind.starts_with("romanUc") {
        numerals::roman(number).to_uppercase()
    } else if kind.starts_with("circleNum") && (1..=20).contains(&number) {
        char::from_u32(0x2460 + number as u32 - 1)
            .unwrap_or('•')
            .to_string()
    } else if kind.starts_with("ea1") {
        numerals::han(number)
    } else {
        number.to_string()
    };
    if kind.ends_with("ParenBoth") {
        format!("({digits})")
    } else if kind.ends_with("ParenR") {
        format!("{digits})")
    } else if kind.ends_with("Period") {
        format!("{digits}.")
    } else if kind.ends_with("Minus") {
        format!("{digits}-")
    } else {
        digits
    }
}
