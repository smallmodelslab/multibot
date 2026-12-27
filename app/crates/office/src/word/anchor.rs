//! Pictures, shapes and boxes of text, in the text or beside it.

use super::{build::Builder, look::Letters, set::Area};
use crate::{
    drawing::{
        EMU,
        fill::Fill,
        shape::{Look as Shape, upright},
        stand::{Frame, Stand},
    },
    page::{self, Affine, Color, Item, Rect},
    slides,
    text::{Align, Object},
    xml::{Look as _, Node, is_true, number},
};

pub enum Drawn {
    /// Stands in the text as a letter does.
    Inline(Object),
    Float(Float),
    /// Drawn from one side of the text to the other.
    Rule(Rule),
}

#[derive(Clone, Copy)]
pub struct Rule {
    pub height: f32,
    /// The part of the width it takes, and where it stands in it.
    pub part: f32,
    pub align: Align,
    pub color: Color,
}

/// Something that stands apart from the text it is written in.
pub struct Float {
    pub size: (f32, f32),
    pub across: Place,
    pub down: Place,
    pub wrap: Wrap,
    /// What text keeps away from it: left, top, right, bottom.
    pub gaps: [f32; 4],
    pub is_behind: bool,
    pub z: i64,
    /// What it shows, from its own corner.
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    /// Text runs over or under it.
    None,
    Around,
    /// Nothing stands beside it.
    Below,
}

#[derive(Clone, Copy)]
pub struct Place {
    pub base: Base,
    pub at: At,
}

/// What a place is reckoned from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Base {
    Page,
    Margin,
    /// The column, and down it the paragraph.
    Text,
    /// The space left of the text or above it.
    Before,
    After,
}

#[derive(Clone, Copy)]
pub enum At {
    Offset(f32),
    Start,
    Middle,
    End,
    /// A part of the way.
    Part(f32),
}

impl Place {
    fn from(&self, size: f32, page: (f32, f32), margin: (f32, f32), text: (f32, f32)) -> f32 {
        let (from, to) = match self.base {
            Base::Page => page,
            Base::Margin => margin,
            Base::Text => text,
            Base::Before => (page.0, margin.0),
            Base::After => (margin.1, page.1),
        };
        match self.at {
            At::Offset(by) => from + by,
            At::Start => from,
            At::Middle => (from + to - size) / 2.,
            At::End => to - size,
            At::Part(part) => from + (to - from) * part,
        }
    }
}

impl Float {
    /// Where it stands beside a paragraph that starts at `top`.
    pub fn stand(&self, area: &Area, top: f32) -> Rect {
        let (page, margins) = (area.page, area.margins);
        let x = self.across.from(
            self.size.0,
            (page.x, page.right()),
            (margins.x, margins.right()),
            (area.left, area.right),
        );
        let mut y = self.down.from(
            self.size.1,
            (page.y, page.bottom()),
            (margins.y, margins.bottom()),
            (top, top),
        );
        // What goes with the text is kept on the page.
        if self.down.base == Base::Text && self.wrap != Wrap::None {
            y = y.min(page.bottom() - self.size.1).max(page.y);
        }
        Rect::new(x, y, self.size.0, self.size.1)
    }

    /// Where no text goes, once it stands somewhere.
    pub fn blocks(&self, rect: Rect) -> Option<Rect> {
        let [left, top, right, bottom] = self.gaps;
        let rect = Rect::new(
            rect.x - left,
            rect.y - top,
            rect.w + left + right,
            rect.h + top + bottom,
        );
        match self.wrap {
            Wrap::None => None,
            Wrap::Around => Some(rect),
            Wrap::Below => Some(Rect::new(-1e6, rect.y, 2e6, rect.h)),
        }
    }
}

impl<'a> Builder<'_, 'a, '_> {
    /// What a `drawing`, `pict` or `object` shows.
    pub fn drawing(&mut self, node: Node<'a>) -> Vec<Drawn> {
        if self.left == 0 {
            return Vec::new();
        }
        if node.name() != "drawing" {
            return self.vml(node);
        }
        node.kids().filter_map(|node| self.placed(node)).collect()
    }

    fn placed(&mut self, node: Node<'a>) -> Option<Drawn> {
        let length = |name| node.number(name).map_or(0., |length| length / EMU);
        let extent = node.child("extent")?;
        let side = |name| Some((extent.number(name)? / EMU).clamp(0., 20_000.));
        let mut size = (side("cx")?, side("cy")?);
        // Newer versions may size it by the page instead.
        let [page, margins] = self.word.paper;
        for (name, slot, page, margins) in [
            ("sizeRelH", &mut size.0, page.w, margins.w),
            ("sizeRelV", &mut size.1, page.h, margins.h),
        ] {
            let Some(node) = node.child(name) else {
                continue;
            };
            let whole = match node.attr("relativeFrom") {
                Some("page") => page,
                Some("margin") => margins,
                _ => continue,
            };
            let part = node.kids().next().and_then(|node| number(node.text()?));
            if let Some(part) = part.filter(|part| *part > 0.) {
                *slot = part / 100_000. * whole;
            }
        }
        let about = node.child("docPr");
        if about
            .and_then(|node| node.attr("hidden"))
            .is_some_and(is_true)
        {
            return None;
        }
        let rect = Rect::new(0., 0., size.0, size.1);
        let mut items = Vec::new();
        if let Some(data) = node.at(&["graphic", "graphicData"]) {
            for node in data.kids() {
                self.graphic(node, rect, Frame::SAME, None, &mut items);
            }
        }
        let link = about
            .and_then(|node| node.child("hlinkClick"))
            .and_then(|node| {
                let relations = self.word.desk.parts.relations(self.part);
                page::Target::web(&relations.get(node.relation("id")?)?.target)
            });
        if let Some(target) = link {
            items.push(Item::Link(rect, target.into()));
        }
        if node.name() == "inline" {
            let around = node.child("effectExtent");
            let extra = |name| {
                around
                    .and_then(|node| node.number(name))
                    .map_or(0., |length| (length / EMU).clamp(0., 200.))
            };
            let (left, bottom) = (extra("l"), extra("b"));
            return Some(Drawn::Inline(Object {
                width: size.0 + left + extra("r"),
                ascent: size.1 + bottom + extra("t"),
                descent: 0.,
                items: page::shift(items, left, -size.1 - bottom),
            }));
        }
        let place = |name| {
            let node = node.child(name)?;
            let given = node.kids().next()?;
            let value = given.text().unwrap_or_default().trim();
            let at = match given.name() {
                "posOffset" => At::Offset(number(value)? / EMU),
                "pctPosHOffset" | "pctPosVOffset" => At::Part(number(value)? / 100_000.),
                _ => match value {
                    "center" => At::Middle,
                    "right" | "bottom" | "outside" => At::End,
                    _ => At::Start,
                },
            };
            let base = match node.attr("relativeFrom") {
                Some("page") => Base::Page,
                Some("margin") => Base::Margin,
                Some("leftMargin" | "topMargin" | "insideMargin") => Base::Before,
                Some("rightMargin" | "bottomMargin" | "outsideMargin") => Base::After,
                _ => Base::Text,
            };
            Some(Place { base, at })
        };
        let usual = Place {
            base: Base::Text,
            at: At::Offset(0.),
        };
        let wrap = node.kids().find(|node| node.name().starts_with("wrap"));
        Some(Drawn::Float(Float {
            size,
            across: place("positionH").unwrap_or(usual),
            down: place("positionV").unwrap_or(usual),
            wrap: match wrap.map(|node| node.name()) {
                None | Some("wrapNone") => Wrap::None,
                Some("wrapTopAndBottom") => Wrap::Below,
                _ => Wrap::Around,
            },
            gaps: [
                length("distL"),
                length("distT"),
                length("distR"),
                length("distB"),
            ],
            is_behind: node.attr("behindDoc").is_some_and(is_true),
            z: node.number("relativeHeight").map_or(0, |z| z as i64),
            items,
        }))
    }

    fn graphic(
        &mut self,
        node: Node<'a>,
        rect: Rect,
        frame: Frame,
        group: Option<&Fill>,
        items: &mut Vec<Item>,
    ) {
        let desk = self.word.desk;
        let skin = &self.word.skin;
        match node.name() {
            "pic" | "wsp" | "sp" | "cxnSp" => {
                let own = node.child("spPr");
                let stand = own.and_then(|own| Stand::read(own.child("xfrm")?));
                let by = stand
                    .map_or(Affine::SAME, |stand| stand.turn(rect))
                    .then(frame.turn);
                let style = node.child("style");
                let look = Shape {
                    own,
                    style,
                    above: &[],
                    photo: desk.fill(node, skin, self.part),
                    skin,
                    part: self.part,
                    group,
                };
                let area = desk.shape(&look, rect, &by, items);
                if let Some(content) = node.at(&["txbx", "txbxContent"]) {
                    let ink = desk.text_color(style, skin);
                    let settings = BoxOfText::read(node.child("bodyPr"));
                    self.text_box(content, &settings, ink, area, &upright(&by, rect), items);
                }
            }
            "wgp" | "grpSp" | "wpc" | "lockedCanvas" => {
                let own = node.child("grpSpPr");
                let place = own.and_then(|own| own.child("xfrm"));
                let mut inner = Frame {
                    offset: (rect.x, rect.y),
                    ..frame
                };
                if let Some(place) = place
                    && let Some(stand) = Stand::read(place)
                {
                    // The whole of it goes where the text has it.
                    inner = Stand { rect, ..stand }.inside(
                        place,
                        Frame {
                            turn: frame.turn,
                            ..Frame::SAME
                        },
                    );
                }
                let fill = own.and_then(|own| desk.fill(own, skin, self.part));
                for shape in node.kids() {
                    let place = shape
                        .at(&["spPr", "xfrm"])
                        .or(shape.at(&["grpSpPr", "xfrm"]))
                        .or(shape.child("xfrm"));
                    if let Some(stand) = place.and_then(Stand::read) {
                        let rect = inner.rect(stand.rect);
                        self.graphic(shape, rect, inner, fill.as_ref().or(group), items);
                    }
                }
            }
            "graphicFrame" => {
                for node in node
                    .at(&["graphic", "graphicData"])
                    .into_iter()
                    .flat_map(|node| node.kids())
                {
                    self.graphic(node, rect, frame, None, items);
                }
            }
            "chart" => {
                let part = node
                    .relation("id")
                    .and_then(|id| desk.parts.target(self.part, id));
                if let Some(part) = part {
                    desk.chart(&part, skin, rect, items);
                }
            }
            "relIds" => slides::diagram(desk, node, self.part, skin, rect, items),
            _ => {}
        }
    }

    /// Sets text in a box, then turned by `by`.
    pub fn text_box(
        &mut self,
        content: Node<'a>,
        settings: &BoxOfText,
        ink: Option<Color>,
        rect: Rect,
        by: &Affine,
        items: &mut Vec<Item>,
    ) {
        let mut turn = *by;
        let mut rect = rect;
        if settings.degrees != 0. {
            let (x, y) = rect.center();
            rect = Rect::new(x - rect.h / 2., y - rect.w / 2., rect.h, rect.w);
            turn = Affine::around(rect, settings.degrees, false, false).then(turn);
        }
        let [left, top, right, bottom] = settings.inset;
        let inner = rect.inset(match settings.degrees as i32 {
            90 => [top, right, bottom, left],
            -90 => [bottom, left, top, right],
            _ => settings.inset,
        });
        let mut builder = self.inner();
        if let Some(ink) = ink {
            let ink = Letters {
                color: Some(Some(ink)),
                ..Letters::default()
            };
            builder.under.1 = builder.under.1.over(&ink);
        }
        let blocks = builder.blocks(content);
        let strip = self.word.strip(&blocks, &Area::plain(inner.w.max(4.)), 0.);
        let y = inner.y + (inner.h - strip.height) * settings.along;
        let placed = page::shift(strip.into_items(), inner.x, y);
        items.extend(page::place(placed, &turn, &self.word.desk.shaper.fonts));
    }
}

/// How the text in a box stands.
pub struct BoxOfText {
    pub inset: [f32; 4],
    /// How far down the room left over it goes.
    pub along: f32,
    pub degrees: f32,
}

impl BoxOfText {
    fn read(node: Option<Node>) -> Self {
        let length = |name, usual| {
            node.and_then(|node| node.number(name))
                .map_or(usual, |length| length / EMU)
        };
        let get = |name| node.and_then(|node| node.attr(name));
        Self {
            inset: [
                length("lIns", 9.6),
                length("tIns", 4.8),
                length("rIns", 9.6),
                length("bIns", 4.8),
            ],
            along: match get("anchor") {
                Some("ctr") => 0.5,
                Some("b") => 1.,
                _ => 0.,
            },
            degrees: match get("vert") {
                Some("vert" | "eaVert") => 90.,
                Some("vert270") => -90.,
                _ => 0.,
            },
        }
    }
}
