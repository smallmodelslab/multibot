//! Lines, and the arrows at their ends.

use std::sync::Arc;

use super::{Desk, EMU, color::Skin};
use crate::{
    page::{Color, Item, Outline, Pen, Rect, Spot, Step},
    xml::{Look as _, Node},
};

#[derive(Clone, Default)]
pub struct Stroke {
    pub pen: Pen,
    head: Option<Tip>,
    tail: Option<Tip>,
}

#[derive(Clone)]
struct Tip {
    kind: String,
    width: f32,
    length: f32,
}

impl Tip {
    fn read(node: Node) -> Option<Self> {
        let kind = node.attr("type").filter(|kind| *kind != "none")?;
        let side = |name| match node.attr(name) {
            Some("sm") => 2.,
            Some("lg") => 5.,
            _ => 3.,
        };
        Some(Self {
            kind: kind.to_owned(),
            width: side("w"),
            length: side("len"),
        })
    }
}

/// Lengths drawn and left out, in widths of the line.
pub fn dash(name: &str) -> &'static [f32] {
    match name {
        "dot" => &[1., 3.],
        "dash" => &[4., 3.],
        "lgDash" => &[8., 3.],
        "dashDot" => &[4., 3., 1., 3.],
        "lgDashDot" => &[8., 3., 1., 3.],
        "lgDashDotDot" => &[8., 3., 1., 3., 1., 3.],
        "sysDash" => &[3., 1.],
        "sysDot" => &[1., 1.],
        "sysDashDot" => &[3., 1., 1., 1.],
        "sysDashDotDot" => &[3., 1., 1., 1., 1., 1.],
        _ => &[],
    }
}

impl<'a> Desk<'a> {
    /// A line as the most specific of `sources` has it, each being an `ln`
    /// and how its colours are read. None where it isn't drawn.
    pub fn line(&self, sources: &[(Node<'a>, Skin<'a>)]) -> Option<Stroke> {
        let fill = sources
            .iter()
            .find_map(|(node, skin)| self.fill(*node, skin, ""))?;
        if fill.is_none() {
            return None;
        }
        let find = |name| sources.iter().find_map(|(node, _)| node.child(name));
        let width = sources
            .iter()
            .find_map(|(node, _)| node.number("w"))
            .map_or(1., |width| width / EMU);
        let dash = sources
            .iter()
            .flat_map(|(node, _)| node.kids())
            .find_map(|node| match node.name() {
                "prstDash" => Some(dash(node.val()?).to_vec()),
                "custDash" => Some(
                    node.all("ds")
                        .flat_map(|dash| ["d", "sp"].map(|name| dash.number(name)))
                        .flatten()
                        .map(|part| part / 100_000.)
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        Some(Stroke {
            pen: Pen {
                color: fill.color()?,
                width,
                dash: dash.iter().map(|length| length * width.max(1.)).collect(),
                round: sources
                    .iter()
                    .find_map(|(node, _)| node.attr("cap"))
                    .is_some_and(|cap| cap == "rnd")
                    || find("round").is_some() && dash.is_empty(),
            },
            head: find("headEnd").and_then(Tip::read),
            tail: find("tailEnd").and_then(Tip::read),
        })
    }
}

impl Stroke {
    pub fn plain(color: Color, width: f32) -> Self {
        Self {
            pen: Pen {
                color,
                width,
                ..Pen::default()
            },
            ..Self::default()
        }
    }

    /// With arrows by the names older drawings have for them.
    pub fn pointed(mut self, head: Option<&str>, tail: Option<&str>) -> Self {
        let tip = |name: &str| {
            let kind = match name {
                "none" => return None,
                "classic" => "stealth",
                "open" => "arrow",
                "diamond" | "oval" => name,
                _ => "triangle",
            };
            Some(Tip {
                kind: kind.to_owned(),
                width: 3.,
                length: 3.,
            })
        };
        self.head = head.and_then(tip);
        self.tail = tail.and_then(tip);
        self
    }

    pub fn along(&self, mut outline: Outline, items: &mut Vec<Item>) {
        let is_open = !outline.0.contains(&Step::Close);
        let mut tips = Vec::new();
        if is_open && outline.0.len() > 1 {
            if let Some(tip) = &self.tail {
                tips.extend(self.tip(tip, &mut outline, false));
            }
            if let Some(tip) = &self.head {
                tips.extend(self.tip(tip, &mut outline, true));
            }
        }
        items.push(Item::Stroke(Arc::new(outline), Arc::new(self.pen.clone())));
        items.append(&mut tips);
    }

    /// An arrow's point, cutting the line back so that it ends inside.
    fn tip(&self, tip: &Tip, outline: &mut Outline, at_start: bool) -> Option<Item> {
        let spots: Vec<Spot> = outline
            .0
            .iter()
            .flat_map(|step| match *step {
                Step::Move(spot) | Step::Line(spot) => vec![spot],
                Step::Cubic(one, two, spot) => vec![one, two, spot],
                Step::Close => vec![],
            })
            .collect();
        let away = |end: Spot, spot: &&Spot| (spot.0 - end.0).hypot(spot.1 - end.1) > 0.01;
        let (end, before) = if at_start {
            let end = *spots.first()?;
            (end, *spots.iter().find(|spot| away(end, spot))?)
        } else {
            let end = *spots.last()?;
            (end, *spots.iter().rev().find(|spot| away(end, spot))?)
        };
        let run = (end.0 - before.0).hypot(end.1 - before.1);
        let along = ((end.0 - before.0) / run, (end.1 - before.1) / run);
        let unit = self.pen.width.max(2.);
        let (length, half) = (tip.length * unit, tip.width * unit / 2.);
        // From the end, so far back along the line and so far to its side.
        let spot = |back: f32, side: f32| {
            (
                end.0 - along.0 * back - along.1 * side,
                end.1 - along.1 * back + along.0 * side,
            )
        };
        let (shape, cut) = match tip.kind.as_str() {
            "arrow" => {
                let pen = Pen {
                    dash: Vec::new(),
                    round: true,
                    ..self.pen.clone()
                };
                return Some(Item::Stroke(
                    Arc::new(Outline::line(&[
                        spot(length, half),
                        spot(0., 0.),
                        spot(length, -half),
                    ])),
                    Arc::new(pen),
                ));
            }
            "stealth" => (
                Outline::polygon(&[
                    spot(0., 0.),
                    spot(length, half),
                    spot(length * 0.7, 0.),
                    spot(length, -half),
                ]),
                length * 0.6,
            ),
            "diamond" => (
                Outline::polygon(&[
                    spot(-length / 2., 0.),
                    spot(0., half),
                    spot(length / 2., 0.),
                    spot(0., -half),
                ]),
                0.,
            ),
            "oval" => (
                Outline::ellipse(Rect::new(end.0 - half, end.1 - half, half * 2., half * 2.)),
                0.,
            ),
            _ => (
                Outline::polygon(&[spot(0., 0.), spot(length, half), spot(length, -half)]),
                length * 0.8,
            ),
        };
        let cut = spot(cut.min(run * 0.95), 0.);
        let step = if at_start {
            outline.0.first_mut()
        } else {
            outline.0.last_mut()
        };
        match step? {
            Step::Move(spot) | Step::Line(spot) | Step::Cubic(_, _, spot) => *spot = cut,
            Step::Close => {}
        }
        Some(Item::Shape(Arc::new(shape), self.pen.color))
    }
}
