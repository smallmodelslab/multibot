//! A whiteboard is Excalidraw's elements, kept as Excalidraw writes them, so
//! what a person draws comes back exactly. People and agents change it element
//! by element; whoever changed an element last wins it, as in Excalidraw's own
//! collaboration.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

pub type Point = [f64; 2];

/// An image's file, kept apart from the image elements showing it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardFile {
    /// The hash of the image's content.
    pub id: String,
    pub mime_type: String,
    /// The image itself, as a `data:` URL.
    #[serde(rename = "dataURL")]
    pub data_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillStyle {
    Hachure,
    CrossHatch,
    Solid,
    Zigzag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeStyle {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalAlign {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrowhead {
    Arrow,
    Bar,
    Dot,
    Circle,
    CircleOutline,
    Triangle,
    TriangleOutline,
    Diamond,
    DiamondOutline,
    CrowfootOne,
    CrowfootMany,
    CrowfootOneOrMany,
}

/// The names Excalidraw writes for an enum's values.
macro_rules! named {
    ($name:ident { $($value:ident = $text:literal),* $(,)? }) => {
        impl $name {
            pub(crate) fn name(self) -> &'static str {
                match self { $(Self::$value => $text),* }
            }
            fn named(text: &str) -> Option<Self> {
                match text { $($text => Some(Self::$value),)* _ => None }
            }
        }
    };
}

named!(FillStyle { Hachure = "hachure", CrossHatch = "cross-hatch", Solid = "solid", Zigzag = "zigzag" });
named!(StrokeStyle { Solid = "solid", Dashed = "dashed", Dotted = "dotted" });
named!(TextAlign { Left = "left", Center = "center", Right = "right" });
named!(VerticalAlign { Top = "top", Middle = "middle", Bottom = "bottom" });
named!(Arrowhead {
    Arrow = "arrow",
    Bar = "bar",
    Dot = "dot",
    Circle = "circle",
    CircleOutline = "circle_outline",
    Triangle = "triangle",
    TriangleOutline = "triangle_outline",
    Diamond = "diamond",
    DiamondOutline = "diamond_outline",
    CrowfootOne = "crowfoot_one",
    CrowfootMany = "crowfoot_many",
    CrowfootOneOrMany = "crowfoot_one_or_many",
});

/// How an element's corners are rounded: 1 legacy, 2 in proportion to the
/// side, 3 adaptive.
#[derive(Clone, Debug, PartialEq)]
pub struct Roundness {
    pub kind: u8,
    pub value: Option<f64>,
}

impl Roundness {
    pub const PROPORTIONAL: Self = Self {
        kind: 2,
        value: None,
    };
    pub const ADAPTIVE: Self = Self {
        kind: 3,
        value: None,
    };
}

/// What an element carries with it: its label, or an arrow bound to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub id: String,
    pub kind: String,
}

/// What an arrow's end holds on to.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub element_id: String,
    pub focus: f64,
    pub gap: f64,
    pub fixed_point: Option<Point>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    /// As shown, wrapped.
    pub text: String,
    /// As typed.
    pub original_text: String,
    pub font_size: f64,
    pub font_family: i64,
    pub text_align: TextAlign,
    pub vertical_align: VerticalAlign,
    pub container_id: Option<String>,
    pub auto_resize: bool,
    pub line_height: f64,
}

/// A stretch of an elbow arrow a person has moved, which keeps its place.
#[derive(Clone, Debug, PartialEq)]
pub struct FixedSegment {
    pub index: usize,
    pub start: Point,
    pub end: Point,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Linear {
    pub arrow: bool,
    /// Relative to the element's x and y, the first one at its origin.
    pub points: Vec<Point>,
    pub start_binding: Option<Binding>,
    pub end_binding: Option<Binding>,
    pub start_arrowhead: Option<Arrowhead>,
    pub end_arrowhead: Option<Arrowhead>,
    pub elbowed: bool,
    pub fixed_segments: Option<Vec<FixedSegment>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Freedraw {
    pub points: Vec<Point>,
    pub pressures: Vec<f64>,
    pub simulate_pressure: bool,
    /// Set once the pen is lifted.
    pub last_committed: Option<Point>,
}

/// The part of an image shown, in the image's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub natural_width: f64,
    pub natural_height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub file_id: Option<String>,
    /// -1 where the image is flipped.
    pub scale: Point,
    pub crop: Option<Crop>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Rectangle,
    Diamond,
    Ellipse,
    Text(Text),
    Linear(Linear),
    Freedraw(Freedraw),
    Image(Image),
    Frame {
        name: Option<String>,
    },
    /// One this board does not know, which it keeps and does not draw.
    Other(String),
}

/// By which the later of two versions of an element is found, as Excalidraw
/// does.
pub(crate) type Stamp = (i64, Reverse<i64>);

/// One thing on the board, as Excalidraw writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub id: String,
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// In radians, about the element's middle.
    pub angle: f64,
    pub stroke_color: String,
    pub background_color: String,
    pub fill_style: FillStyle,
    pub stroke_width: f64,
    pub stroke_style: StrokeStyle,
    pub roughness: f64,
    pub opacity: f64,
    pub group_ids: Vec<String>,
    pub frame_id: Option<String>,
    /// Its place back to front, a fractional index.
    pub index: Option<String>,
    pub roundness: Option<Roundness>,
    pub seed: i32,
    pub version: i64,
    pub version_nonce: i64,
    pub is_deleted: bool,
    pub bound_elements: Vec<Bound>,
    /// When it last changed, in milliseconds since 1970.
    pub updated: i64,
    pub link: Option<String>,
    pub locked: bool,
    /// The fields this board does not use.
    pub other: Map<String, Value>,
}

/// Takes a field out of an element's JSON, as nothing when it is null.
fn take(map: &mut Map<String, Value>, key: &str) -> Option<Value> {
    map.remove(key).filter(|value| !value.is_null())
}

fn text(map: &mut Map<String, Value>, key: &str) -> Option<String> {
    match take(map, key)? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn number(map: &mut Map<String, Value>, key: &str) -> Option<f64> {
    take(map, key)?.as_f64()
}

fn whole(map: &mut Map<String, Value>, key: &str) -> Option<i64> {
    number(map, key).map(|value| value as i64)
}

fn flag(map: &mut Map<String, Value>, key: &str) -> Option<bool> {
    take(map, key)?.as_bool()
}

fn point(value: &Value) -> Option<Point> {
    let pair = value.as_array()?;
    Some([pair.first()?.as_f64()?, pair.get(1)?.as_f64()?])
}

fn points(map: &mut Map<String, Value>) -> Vec<Point> {
    match take(map, "points") {
        Some(Value::Array(points)) => points.iter().filter_map(point).collect(),
        _ => Vec::new(),
    }
}

fn binding(map: &mut Map<String, Value>, key: &str) -> Option<Binding> {
    let Value::Object(mut map) = take(map, key)? else {
        return None;
    };
    Some(Binding {
        element_id: text(&mut map, "elementId")?,
        focus: number(&mut map, "focus").unwrap_or(0.),
        gap: number(&mut map, "gap").unwrap_or(1.),
        fixed_point: map.get("fixedPoint").and_then(point),
    })
}

/// A number as JavaScript writes it, whole when it is.
fn js(value: f64) -> Value {
    if !value.is_finite() {
        json!(0)
    } else if value.fract() == 0. && value.abs() < 9e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn js_point([x, y]: Point) -> Value {
    Value::Array(vec![js(x), js(y)])
}

fn js_points(points: &[Point]) -> Value {
    points.iter().copied().map(js_point).collect()
}

fn js_binding(binding: &Option<Binding>) -> Value {
    let Some(binding) = binding else {
        return Value::Null;
    };
    let mut map = Map::new();
    map.insert("elementId".into(), json!(binding.element_id));
    map.insert("focus".into(), js(binding.focus));
    map.insert("gap".into(), js(binding.gap));
    if let Some(at) = binding.fixed_point {
        map.insert("fixedPoint".into(), js_point(at));
    }
    map.into()
}

impl Element {
    /// Reads an element as Excalidraw writes it, filling in what older ones
    /// lack.
    pub fn from_json(value: Value) -> Option<Self> {
        let Value::Object(mut map) = value else {
            return None;
        };
        let map = &mut map;
        let id = text(map, "id")?;
        let kind = text(map, "type")?;
        let (mut x, mut y) = (
            number(map, "x").unwrap_or(0.),
            number(map, "y").unwrap_or(0.),
        );
        let (width, height) = (
            number(map, "width").unwrap_or(0.),
            number(map, "height").unwrap_or(0.),
        );
        let kind = match kind.as_str() {
            "rectangle" => Kind::Rectangle,
            "diamond" => Kind::Diamond,
            "ellipse" => Kind::Ellipse,
            "text" => {
                let shown = text(map, "text").unwrap_or_default();
                let font_size = number(map, "fontSize").unwrap_or(20.);
                let font_family = whole(map, "fontFamily").unwrap_or(crate::text::EXCALIFONT);
                let lines = shown.split('\n').count() as f64;
                Kind::Text(Text {
                    original_text: text(map, "originalText")
                        .filter(|text| !text.is_empty())
                        .unwrap_or_else(|| shown.clone()),
                    text: shown,
                    font_size,
                    font_family,
                    text_align: text(map, "textAlign")
                        .and_then(|align| TextAlign::named(&align))
                        .unwrap_or(TextAlign::Left),
                    vertical_align: text(map, "verticalAlign")
                        .and_then(|align| VerticalAlign::named(&align))
                        .unwrap_or(VerticalAlign::Top),
                    container_id: text(map, "containerId"),
                    auto_resize: flag(map, "autoResize").unwrap_or(true),
                    line_height: number(map, "lineHeight")
                        .filter(|line| *line > 0.)
                        .unwrap_or(if height > 0. {
                            height / lines / font_size
                        } else {
                            crate::text::line_height(font_family)
                        }),
                })
            }
            "line" | "arrow" | "draw" => {
                let arrow = kind == "arrow";
                let mut points = points(map);
                if points.len() < 2 {
                    points = vec![[0., 0.], [width, height]];
                }
                let [left, top] = points[0];
                if left != 0. || top != 0. {
                    for point in &mut points {
                        *point = [point[0] - left, point[1] - top];
                    }
                    (x, y) = (x + left, y + top);
                }
                let end_arrowhead = match map.contains_key("endArrowhead") {
                    true => text(map, "endArrowhead").and_then(|head| Arrowhead::named(&head)),
                    false => arrow.then_some(Arrowhead::Arrow),
                };
                Kind::Linear(Linear {
                    arrow,
                    points,
                    start_binding: binding(map, "startBinding"),
                    end_binding: binding(map, "endBinding"),
                    start_arrowhead: text(map, "startArrowhead")
                        .and_then(|head| Arrowhead::named(&head)),
                    end_arrowhead,
                    elbowed: arrow && flag(map, "elbowed").unwrap_or(false),
                    fixed_segments: match take(map, "fixedSegments") {
                        Some(Value::Array(segments)) => Some(
                            segments
                                .iter()
                                .filter_map(|segment| {
                                    Some(FixedSegment {
                                        index: segment.get("index")?.as_u64()? as usize,
                                        start: point(segment.get("start")?)?,
                                        end: point(segment.get("end")?)?,
                                    })
                                })
                                .collect(),
                        ),
                        _ => None,
                    },
                })
            }
            "freedraw" => Kind::Freedraw(Freedraw {
                points: points(map),
                pressures: match take(map, "pressures") {
                    Some(Value::Array(all)) => all.iter().filter_map(Value::as_f64).collect(),
                    _ => Vec::new(),
                },
                simulate_pressure: flag(map, "simulatePressure").unwrap_or(true),
                last_committed: take(map, "lastCommittedPoint").as_ref().and_then(point),
            }),
            "image" => Kind::Image(Image {
                file_id: text(map, "fileId"),
                scale: take(map, "scale")
                    .as_ref()
                    .and_then(point)
                    .unwrap_or([1., 1.]),
                crop: match take(map, "crop") {
                    Some(Value::Object(mut crop)) => Some(Crop {
                        x: number(&mut crop, "x")?,
                        y: number(&mut crop, "y")?,
                        width: number(&mut crop, "width")?,
                        height: number(&mut crop, "height")?,
                        natural_width: number(&mut crop, "naturalWidth")?,
                        natural_height: number(&mut crop, "naturalHeight")?,
                    }),
                    _ => None,
                },
            }),
            "frame" => Kind::Frame {
                name: text(map, "name"),
            },
            _ => Kind::Other(kind),
        };
        let roundness = match take(map, "roundness") {
            Some(Value::Object(mut roundness)) => Some(Roundness {
                kind: whole(&mut roundness, "type").unwrap_or(1) as u8,
                value: number(&mut roundness, "value"),
            }),
            _ => None,
        };
        Some(Self {
            id,
            x,
            y,
            width,
            height,
            angle: number(map, "angle").unwrap_or(0.),
            stroke_color: text(map, "strokeColor").unwrap_or_else(|| "#1e1e1e".into()),
            background_color: text(map, "backgroundColor").unwrap_or_else(|| "transparent".into()),
            fill_style: text(map, "fillStyle")
                .and_then(|style| FillStyle::named(&style))
                .unwrap_or(FillStyle::Solid),
            stroke_width: number(map, "strokeWidth")
                .filter(|width| *width > 0.)
                .unwrap_or(2.),
            stroke_style: text(map, "strokeStyle")
                .and_then(|style| StrokeStyle::named(&style))
                .unwrap_or(StrokeStyle::Solid),
            roughness: number(map, "roughness").unwrap_or(1.),
            opacity: number(map, "opacity").unwrap_or(100.),
            group_ids: match take(map, "groupIds") {
                Some(Value::Array(ids)) => ids
                    .iter()
                    .filter_map(|id| Some(id.as_str()?.to_owned()))
                    .collect(),
                _ => Vec::new(),
            },
            frame_id: text(map, "frameId"),
            index: text(map, "index"),
            roundness,
            seed: whole(map, "seed").unwrap_or(1) as i32,
            version: whole(map, "version").unwrap_or(1).max(1),
            version_nonce: whole(map, "versionNonce").unwrap_or(0),
            is_deleted: flag(map, "isDeleted").unwrap_or(false),
            bound_elements: match take(map, "boundElements") {
                Some(Value::Array(bound)) => bound
                    .iter()
                    .filter_map(|bound| {
                        Some(Bound {
                            id: bound.get("id")?.as_str()?.to_owned(),
                            kind: bound.get("type")?.as_str()?.to_owned(),
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            },
            updated: whole(map, "updated").unwrap_or_else(now),
            link: text(map, "link"),
            locked: flag(map, "locked").unwrap_or(false),
            kind,
            other: std::mem::take(map),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut map = self.other.clone();
        let mut set = |key: &str, value: Value| {
            map.insert(key.to_owned(), value);
        };
        set("id", json!(self.id));
        set("type", json!(self.type_name()));
        set("x", js(self.x));
        set("y", js(self.y));
        set("width", js(self.width));
        set("height", js(self.height));
        set("angle", js(self.angle));
        set("strokeColor", json!(self.stroke_color));
        set("backgroundColor", json!(self.background_color));
        set("fillStyle", json!(self.fill_style.name()));
        set("strokeWidth", js(self.stroke_width));
        set("strokeStyle", json!(self.stroke_style.name()));
        set("roughness", js(self.roughness));
        set("opacity", js(self.opacity));
        set("groupIds", json!(self.group_ids));
        set("frameId", json!(self.frame_id));
        set("index", json!(self.index));
        set(
            "roundness",
            match &self.roundness {
                Some(Roundness {
                    kind,
                    value: Some(value),
                }) => {
                    json!({ "type": kind, "value": js(*value) })
                }
                Some(Roundness { kind, value: None }) => json!({ "type": kind }),
                None => Value::Null,
            },
        );
        set("seed", json!(self.seed));
        set("version", json!(self.version));
        set("versionNonce", json!(self.version_nonce));
        set("isDeleted", json!(self.is_deleted));
        set(
            "boundElements",
            self.bound_elements
                .iter()
                .map(|bound| json!({ "id": bound.id, "type": bound.kind }))
                .collect(),
        );
        set("updated", json!(self.updated));
        set("link", json!(self.link));
        set("locked", json!(self.locked));
        match &self.kind {
            Kind::Text(text) => {
                set("text", json!(text.text));
                set("originalText", json!(text.original_text));
                set("fontSize", js(text.font_size));
                set("fontFamily", json!(text.font_family));
                set("textAlign", json!(text.text_align.name()));
                set("verticalAlign", json!(text.vertical_align.name()));
                set("containerId", json!(text.container_id));
                set("autoResize", json!(text.auto_resize));
                set("lineHeight", js(text.line_height));
            }
            Kind::Linear(line) => {
                set("points", js_points(&line.points));
                set("lastCommittedPoint", Value::Null);
                set("startBinding", js_binding(&line.start_binding));
                set("endBinding", js_binding(&line.end_binding));
                set(
                    "startArrowhead",
                    json!(line.start_arrowhead.map(Arrowhead::name)),
                );
                set(
                    "endArrowhead",
                    json!(line.end_arrowhead.map(Arrowhead::name)),
                );
                if line.arrow {
                    set("elbowed", json!(line.elbowed));
                }
                if line.elbowed {
                    set(
                        "fixedSegments",
                        match &line.fixed_segments {
                            Some(segments) => segments
                                .iter()
                                .map(|segment| {
                                    json!({
                                        "index": segment.index,
                                        "start": js_point(segment.start),
                                        "end": js_point(segment.end),
                                    })
                                })
                                .collect(),
                            None => Value::Null,
                        },
                    );
                    for key in ["startIsSpecial", "endIsSpecial"] {
                        if !self.other.contains_key(key) {
                            set(key, Value::Null);
                        }
                    }
                }
            }
            Kind::Freedraw(stroke) => {
                set("points", js_points(&stroke.points));
                set(
                    "pressures",
                    stroke.pressures.iter().copied().map(js).collect(),
                );
                set("simulatePressure", json!(stroke.simulate_pressure));
                set(
                    "lastCommittedPoint",
                    stroke.last_committed.map_or(Value::Null, js_point),
                );
            }
            Kind::Image(image) => {
                set("fileId", json!(image.file_id));
                set("scale", js_point(image.scale));
                set(
                    "crop",
                    match &image.crop {
                        Some(crop) => json!({
                            "x": js(crop.x),
                            "y": js(crop.y),
                            "width": js(crop.width),
                            "height": js(crop.height),
                            "naturalWidth": js(crop.natural_width),
                            "naturalHeight": js(crop.natural_height),
                        }),
                        None => Value::Null,
                    },
                );
                if !self.other.contains_key("status") {
                    set("status", json!("saved"));
                }
            }
            Kind::Frame { name } => set("name", json!(name)),
            Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::Other(_) => {}
        }
        map.into()
    }

    pub fn type_name(&self) -> &str {
        match &self.kind {
            Kind::Rectangle => "rectangle",
            Kind::Diamond => "diamond",
            Kind::Ellipse => "ellipse",
            Kind::Text(_) => "text",
            Kind::Linear(line) if line.arrow => "arrow",
            Kind::Linear(_) => "line",
            Kind::Freedraw(_) => "freedraw",
            Kind::Image(_) => "image",
            Kind::Frame { .. } => "frame",
            Kind::Other(kind) => kind,
        }
    }

    pub(crate) fn text(&self) -> Option<&Text> {
        match &self.kind {
            Kind::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn text_mut(&mut self) -> Option<&mut Text> {
        match &mut self.kind {
            Kind::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn linear(&self) -> Option<&Linear> {
        match &self.kind {
            Kind::Linear(line) => Some(line),
            _ => None,
        }
    }

    pub(crate) fn linear_mut(&mut self) -> Option<&mut Linear> {
        match &mut self.kind {
            Kind::Linear(line) => Some(line),
            _ => None,
        }
    }

    pub(crate) fn arrow(&self) -> Option<&Linear> {
        self.linear().filter(|line| line.arrow)
    }

    pub(crate) fn is_arrow(&self) -> bool {
        self.arrow().is_some()
    }

    pub(crate) fn is_elbow(&self) -> bool {
        self.linear().is_some_and(|line| line.elbowed)
    }

    pub(crate) fn is_image(&self) -> bool {
        matches!(self.kind, Kind::Image(_))
    }

    pub(crate) fn typst(&self) -> Option<&str> {
        if !self.is_image() {
            return None;
        }
        self.other.get("customData")?.get("typst")?.as_str()
    }

    /// The points of a line or a stroke.
    pub(crate) fn points(&self) -> Option<&[Point]> {
        match &self.kind {
            Kind::Linear(line) => Some(&line.points),
            Kind::Freedraw(stroke) => Some(&stroke.points),
            _ => None,
        }
    }

    pub(crate) fn container_id(&self) -> Option<&str> {
        self.text()?.container_id.as_deref()
    }

    /// The text written in or on the element.
    pub(crate) fn label_id(&self) -> Option<&str> {
        self.bound_elements
            .iter()
            .find(|bound| bound.kind == "text")
            .map(|bound| bound.id.as_str())
    }

    /// Whether arrows can hold on to it.
    pub(crate) fn is_bindable(&self) -> bool {
        match &self.kind {
            Kind::Rectangle
            | Kind::Diamond
            | Kind::Ellipse
            | Kind::Image(_)
            | Kind::Frame { .. } => true,
            Kind::Text(text) => text.container_id.is_none(),
            _ => false,
        }
    }

    /// Whether text can be written in or on it.
    pub(crate) fn takes_label(&self) -> bool {
        matches!(self.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse) || self.is_arrow()
    }

    pub(crate) fn stamp(&self) -> Stamp {
        (self.version, Reverse(self.version_nonce))
    }

    /// Whether this version of an element replaces the other.
    pub(crate) fn newer_than(&self, other: &Self) -> bool {
        self.stamp() > other.stamp()
    }

    /// A removed element is kept only as what Excalidraw needs to know it is
    /// gone, so removing frees the board's room at once.
    fn slim(mut self) -> Self {
        if self.is_deleted {
            self.other.remove("customData");
            match &mut self.kind {
                Kind::Text(text) => {
                    text.text.clear();
                    text.original_text.clear();
                }
                // Excalidraw drops a line with fewer than two points, removal
                // and all.
                Kind::Linear(Linear { points, .. }) => {
                    points.drain(1..points.len().saturating_sub(1).max(1));
                }
                Kind::Freedraw(stroke) => {
                    let points = &mut stroke.points;
                    points.drain(
                        1.min(points.len())
                            ..points.len().saturating_sub(1).max(1).min(points.len()),
                    );
                    stroke.pressures.clear();
                }
                _ => {}
            }
        }
        self
    }
}

impl Serialize for Element {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Element {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json(Value::deserialize(deserializer)?)
            .ok_or_else(|| D::Error::custom("not a whiteboard element"))
    }
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// Back to front, as Excalidraw orders them by their fractional index.
pub(crate) fn in_order(elements: &mut [Element]) {
    elements.sort_by(|a, b| match (&a.index, &b.index) {
        (Some(a), Some(b)) => a.cmp(b),
        (None, None) => std::cmp::Ordering::Equal,
        (a, b) => a.is_none().cmp(&b.is_none()),
    });
}

/// The board with others' changes in it: the newer of each element.
pub fn merge_elements(
    stored: &[Element],
    incoming: impl IntoIterator<Item = Element>,
) -> Vec<Element> {
    let mut merged = stored.to_vec();
    let mut at: HashMap<String, usize> = merged
        .iter()
        .enumerate()
        .map(|(at, element)| (element.id.clone(), at))
        .collect();
    for element in incoming {
        match at.get(&element.id) {
            Some(&at) => {
                if element.newer_than(&merged[at]) {
                    merged[at] = element.slim();
                }
            }
            None => {
                at.insert(element.id.clone(), merged.len());
                merged.push(element.slim());
            }
        }
    }
    // Match the runtime's window for merging offline edits.
    let cutoff = now() - 90 * 24 * 60 * 60 * 1000_i64;
    merged.retain(|element| !element.is_deleted || element.updated > cutoff);
    in_order(&mut merged);
    merged
}

/// The files a board's images use, removed ones included while they can be
/// brought back.
pub fn files_used(elements: &[Element]) -> HashSet<String> {
    elements
        .iter()
        .filter_map(|element| match &element.kind {
            Kind::Image(image) => image.file_id.clone(),
            _ => None,
        })
        .collect()
}
