//! How new elements look, and changing how others do.

use crate::editor::Tool;
use crate::scene::{
    Arrowhead, Element, FillStyle, Kind, Roundness, StrokeStyle, TextAlign, VerticalAlign,
};
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowType {
    Sharp,
    Round,
    Elbow,
}

impl ArrowType {
    /// How an element goes, if it is an arrow.
    pub fn of(element: &Element) -> Option<Self> {
        Some(match element.arrow()? {
            line if line.elbowed => Self::Elbow,
            _ if element.roundness.is_some() => Self::Round,
            _ => Self::Sharp,
        })
    }
}

/// What is used for new elements.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub stroke: String,
    pub background: String,
    pub fill: FillStyle,
    pub width: f64,
    pub dash: StrokeStyle,
    pub roughness: f64,
    pub opacity: f64,
    pub round: bool,
    pub arrow: ArrowType,
    pub start_head: Option<Arrowhead>,
    pub end_head: Option<Arrowhead>,
    pub font: i64,
    pub font_size: f64,
    pub align: TextAlign,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: "#1e1e1e".into(),
            background: "transparent".into(),
            fill: FillStyle::Solid,
            width: 2.,
            dash: StrokeStyle::Solid,
            roughness: 1.,
            opacity: 100.,
            round: true,
            arrow: ArrowType::Round,
            start_head: None,
            end_head: Some(Arrowhead::Arrow),
            font: text::EXCALIFONT,
            font_size: 20.,
            align: TextAlign::Left,
        }
    }
}

/// One thing changed about how something looks.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Stroke(String),
    Background(String),
    Fill(FillStyle),
    Width(f64),
    Dash(StrokeStyle),
    Roughness(f64),
    Opacity(f64),
    Round(bool),
    Arrow(ArrowType),
    StartHead(Option<Arrowhead>),
    EndHead(Option<Arrowhead>),
    Font(i64),
    FontSize(f64),
    Align(TextAlign),
    Vertical(VerticalAlign),
}

impl Style {
    pub fn set(&mut self, change: &Change) {
        match change.clone() {
            Change::Stroke(to) => self.stroke = to,
            Change::Background(to) => self.background = to,
            Change::Fill(to) => self.fill = to,
            Change::Width(to) => self.width = to,
            Change::Dash(to) => self.dash = to,
            Change::Roughness(to) => self.roughness = to,
            Change::Opacity(to) => self.opacity = to,
            Change::Round(to) => self.round = to,
            Change::Arrow(to) => self.arrow = to,
            Change::StartHead(to) => self.start_head = to,
            Change::EndHead(to) => self.end_head = to,
            Change::Font(to) => self.font = to,
            Change::FontSize(to) => self.font_size = to,
            Change::Align(to) => self.align = to,
            Change::Vertical(_) => {}
        }
    }
}

pub fn roundness(kind: &Kind, round: bool) -> Option<Roundness> {
    round.then_some(match kind {
        Kind::Rectangle | Kind::Image(_) => Roundness::ADAPTIVE,
        _ => Roundness::PROPORTIONAL,
    })
}

/// The tool that makes an element, by which it is known what of it can be
/// changed.
pub fn maker(element: &Element) -> Option<Tool> {
    Some(match &element.kind {
        Kind::Rectangle => Tool::Rectangle,
        Kind::Diamond => Tool::Diamond,
        Kind::Ellipse => Tool::Ellipse,
        Kind::Text(_) => Tool::Text,
        Kind::Linear(line) if line.arrow => Tool::Arrow,
        Kind::Linear(_) => Tool::Line,
        Kind::Freedraw(_) => Tool::Draw,
        Kind::Image(_) => Tool::Image,
        Kind::Frame { .. } | Kind::Other(_) => return None,
    })
}

pub fn has_background(tool: Tool) -> bool {
    use Tool::*;
    matches!(tool, Rectangle | Diamond | Ellipse | Line | Draw)
}

pub fn has_stroke(tool: Tool) -> bool {
    has_width(tool) || tool == Tool::Text
}

pub fn has_width(tool: Tool) -> bool {
    has_background(tool) || tool == Tool::Arrow
}

pub fn has_dash(tool: Tool) -> bool {
    has_width(tool) && tool != Tool::Draw
}

pub fn can_round(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Rectangle | Tool::Diamond | Tool::Line | Tool::Image
    )
}

/// Changes an element's own look. Text to be measured again is left to the
/// caller, as are elbow arrows' ways.
pub fn apply(element: &mut Element, change: &Change) {
    let maker = maker(element);
    let can = |has: fn(Tool) -> bool| maker.is_some_and(has);
    match change.clone() {
        Change::Stroke(to) if can(has_stroke) => element.stroke_color = to,
        Change::Background(to) if can(has_background) => element.background_color = to,
        Change::Fill(to) if can(has_background) => element.fill_style = to,
        Change::Width(to) if can(has_width) => element.stroke_width = to,
        Change::Dash(to) if can(has_dash) => element.stroke_style = to,
        Change::Roughness(to) if can(has_dash) => element.roughness = to,
        Change::Opacity(to) => element.opacity = to,
        Change::Round(to) if can(can_round) => {
            element.roundness = roundness(&element.kind, to);
        }
        Change::Arrow(to) if element.is_arrow() => {
            element.roundness = roundness(&element.kind, to == ArrowType::Round);
            if let Some(line) = element.linear_mut() {
                line.elbowed = to == ArrowType::Elbow;
                line.fixed_segments = None;
                if !line.elbowed {
                    for held in [&mut line.start_binding, &mut line.end_binding]
                        .into_iter()
                        .flatten()
                    {
                        held.fixed_point = None;
                    }
                }
            }
        }
        Change::StartHead(to) if element.is_arrow() => {
            if let Some(line) = element.linear_mut() {
                line.start_arrowhead = to;
            }
        }
        Change::EndHead(to) if element.is_arrow() => {
            if let Some(line) = element.linear_mut() {
                line.end_arrowhead = to;
            }
        }
        Change::Font(to) => {
            if let Some(text) = element.text_mut() {
                (text.font_family, text.line_height) = (to, text::line_height(to));
            }
        }
        Change::FontSize(to) => {
            if let Some(text) = element.text_mut() {
                text.font_size = to;
            }
        }
        Change::Align(to) => {
            if let Some(text) = element.text_mut() {
                text.text_align = to;
            }
        }
        Change::Vertical(to) => {
            if let Some(text) = element.text_mut() {
                text.vertical_align = to;
            }
        }
        _ => {}
    }
}

/// How an element looks, for others to take on.
pub fn of(element: &Element, label: Option<&Element>) -> Vec<Change> {
    let mut changes = vec![
        Change::Stroke(element.stroke_color.clone()),
        Change::Background(element.background_color.clone()),
        Change::Fill(element.fill_style),
        Change::Width(element.stroke_width),
        Change::Dash(element.stroke_style),
        Change::Roughness(element.roughness),
        Change::Opacity(element.opacity),
        Change::Round(element.roundness.is_some()),
    ];
    if let Some(line) = element.arrow() {
        changes.push(Change::StartHead(line.start_arrowhead));
        changes.push(Change::EndHead(line.end_arrowhead));
    }
    if let Some(text) = element.text().or_else(|| label?.text()) {
        changes.push(Change::Font(text.font_family));
        changes.push(Change::FontSize(text.font_size));
        changes.push(Change::Align(text.text_align));
    }
    changes
}
