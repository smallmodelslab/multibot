//! What shapes are filled with.

use std::sync::Arc;

use super::{Desk, EMU, color::Skin};
use crate::{
    page::{Affine, Color, Item, Outline, Rect, Spot},
    pictures::{Cover, Image, Picture, Tint},
    xml::{Look as _, Node, number},
};

#[derive(Clone)]
pub enum Fill {
    None,
    Solid(Color),
    Linear {
        degrees: f32,
        /// Whether the angle leans with the shape's proportions.
        is_scaled: bool,
        stops: Vec<(f32, Color)>,
    },
    Around {
        is_square: bool,
        middle: Spot,
        stops: Vec<(f32, Color)>,
    },
    Pattern {
        name: String,
        front: Color,
        back: Color,
    },
    Picture {
        image: Image,
        /// How far inside each side it stays, as parts of the shape.
        inside: [f32; 4],
        tile: Option<Tile>,
    },
}

#[derive(Clone, Copy)]
pub struct Tile {
    scale: (f32, f32),
    offset: Spot,
}

impl Fill {
    /// The colour that stands for it where only one can be used.
    pub fn color(&self) -> Option<Color> {
        match self {
            Self::None => Some(Color::default()),
            Self::Solid(color) => Some(*color),
            Self::Linear { stops, .. } | Self::Around { stops, .. } => {
                stops.get(stops.len() / 2).map(|stop| stop.1)
            }
            Self::Pattern { front, .. } => Some(*front),
            Self::Picture { .. } => None,
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Changes every colour in it.
    pub fn map(mut self, change: impl Fn(Color) -> Color) -> Self {
        match &mut self {
            Self::None | Self::Picture { .. } => {}
            Self::Solid(color) => *color = change(*color),
            Self::Linear { stops, .. } | Self::Around { stops, .. } => {
                for stop in stops {
                    stop.1 = change(stop.1);
                }
            }
            Self::Pattern { front, back, .. } => {
                *front = change(*front);
                *back = change(*back);
            }
        }
        self
    }

    /// Fills an outline that is in `bounds`, which gradients run across.
    pub fn over(&self, outline: Outline, bounds: Rect) -> Option<Item> {
        if bounds.w <= 0. || bounds.h <= 0. {
            return None;
        }
        let size = (bounds.w, bounds.h);
        let cover = match self {
            Self::None => return None,
            Self::Solid(color) => {
                return Some(if outline == Outline::rect(bounds) {
                    Item::Fill(bounds, *color)
                } else {
                    Item::Shape(Arc::new(outline), *color)
                });
            }
            Self::Linear {
                degrees,
                is_scaled,
                stops,
            } => {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let (x, y) = if *is_scaled {
                    let (x, y) = (cos * size.1, sin * size.0);
                    let length = x.hypot(y).max(1e-6);
                    (x / length, y / length)
                } else {
                    (cos, sin)
                };
                let half = ((x * size.0).abs() + (y * size.1).abs()) / 2.;
                let middle = (size.0 / 2., size.1 / 2.);
                Cover::Linear {
                    from: (middle.0 - x * half, middle.1 - y * half),
                    to: (middle.0 + x * half, middle.1 + y * half),
                    stops: stops.clone(),
                }
            }
            Self::Around {
                is_square,
                middle,
                stops,
            } => Cover::Around {
                by: Affine::scale(size.0, size.1),
                is_square: *is_square,
                middle: *middle,
                stops: stops.clone(),
            },
            Self::Pattern { name, front, back } => Cover::Pattern {
                name: name.clone(),
                front: *front,
                back: *back,
            },
            Self::Picture {
                image,
                inside,
                tile: None,
            } => {
                let [left, top, right, bottom] = *inside;
                Cover::Image(Image {
                    by: Affine::scale(
                        size.0 * (1. - left - right).max(0.001),
                        size.1 * (1. - top - bottom).max(0.001),
                    )
                    .then(Affine::shift(size.0 * left, size.1 * top)),
                    ..image.clone()
                })
            }
            Self::Picture {
                image,
                tile: Some(tile),
                ..
            } => {
                let (w, h) = image.natural_size()?;
                let size = (
                    (w as f32 * tile.scale.0).max(1.),
                    (h as f32 * tile.scale.1).max(1.),
                );
                Cover::Image(Image {
                    by: Affine::scale(size.0, size.1)
                        .then(Affine::shift(tile.offset.0, tile.offset.1)),
                    tile: Some(size),
                    ..image.clone()
                })
            }
        };
        let shape = (outline != Outline::rect(bounds))
            .then(|| outline.moved(&Affine::shift(-bounds.x, -bounds.y)));
        Some(Item::Picture(
            bounds,
            Arc::new(Picture::new(cover, size, shape)),
        ))
    }
}

fn percent(text: &str) -> Option<f32> {
    match text.strip_suffix('%') {
        Some(text) => number(text).map(|value| value / 100.),
        None => number(text).map(|value| value / 100_000.),
    }
}

/// Parts of a box taken from its sides.
fn sides(node: Option<Node>) -> [f32; 4] {
    ["l", "t", "r", "b"].map(|side| {
        node.and_then(|node| percent(node.attr(side)?))
            .unwrap_or(0.)
    })
}

impl<'a> Desk<'a> {
    /// The fill among an element's children, where it says there is one.
    pub fn fill(&self, parent: Node<'a>, skin: &Skin<'a>, part: &str) -> Option<Fill> {
        parent
            .kids()
            .find_map(|node| self.read_fill(node, skin, part))
    }

    pub fn read_fill(&self, node: Node<'a>, skin: &Skin<'a>, part: &str) -> Option<Fill> {
        Some(match node.name() {
            "noFill" => Fill::None,
            "solidFill" => Fill::Solid(skin.color(node)?),
            "gradFill" => {
                let mut stops: Vec<(f32, Color)> = node
                    .child("gsLst")?
                    .all("gs")
                    .filter_map(|stop| Some((percent(stop.attr("pos")?)?, skin.color(stop)?)))
                    .collect();
                stops.sort_by(|one, other| one.0.total_cmp(&other.0));
                match stops.as_slice() {
                    [] => return None,
                    [only] => return Some(Fill::Solid(only.1)),
                    _ => {}
                }
                if let Some(path) = node.child("path") {
                    let [left, top, right, bottom] = sides(path.child("fillToRect"));
                    Fill::Around {
                        is_square: path.attr("path") != Some("circle"),
                        middle: ((left + 1. - right) / 2., (top + 1. - bottom) / 2.),
                        stops,
                    }
                } else {
                    let line = node.child("lin");
                    Fill::Linear {
                        degrees: line.and_then(|line| line.number("ang")).unwrap_or(0.) / 60_000.,
                        is_scaled: line
                            .and_then(|line| line.attr("scaled"))
                            .is_some_and(crate::xml::is_true),
                        stops,
                    }
                }
            }
            "pattFill" => Fill::Pattern {
                name: node.attr("prst").unwrap_or("pct50").to_owned(),
                front: node
                    .child("fgClr")
                    .and_then(|node| skin.color(node))
                    .unwrap_or(Color::BLACK),
                back: node
                    .child("bgClr")
                    .and_then(|node| skin.color(node))
                    .unwrap_or(Color::WHITE),
            },
            "blipFill" => {
                let image = self.image(node, skin, part)?;
                let tile = node.child("tile").map(|tile| {
                    let scale = |name| tile.attr(name).and_then(percent).unwrap_or(1.);
                    let offset = |name| tile.number(name).unwrap_or(0.) / EMU;
                    Tile {
                        scale: (scale("sx"), scale("sy")),
                        offset: (offset("tx"), offset("ty")),
                    }
                });
                Fill::Picture {
                    image,
                    inside: sides(node.at(&["stretch", "fillRect"])),
                    tile,
                }
            }
            _ => return None,
        })
    }

    /// The photo a `blipFill` shows, before it is placed.
    pub fn image(&self, node: Node<'a>, skin: &Skin<'a>, part: &str) -> Option<Image> {
        let blip = node.child("blip")?;
        let target = self.parts.target(part, blip.relation("embed")?)?;
        if !self.parts.package.has(&target) {
            return None;
        }
        let mut tint = Tint::default();
        for effect in blip.kids() {
            let part = |name| effect.attr(name).and_then(percent);
            match effect.name() {
                "alphaModFix" => tint.fade = part("amt"),
                "grayscl" => tint.is_gray = true,
                "biLevel" => tint.is_gray = true,
                "lum" => {
                    tint.brighter = part("bright").unwrap_or(0.);
                    tint.contrast = part("contrast").unwrap_or(0.);
                }
                "duotone" => {
                    let colors: Vec<Color> =
                        effect.kids().filter_map(|node| skin.read(node)).collect();
                    if let [dark, light] = colors[..] {
                        tint.duotone = Some((dark, light));
                    }
                }
                "clrChange" => {
                    let to = effect.child("clrTo").and_then(|node| skin.color(node));
                    if to.is_some_and(|to| to.a == 0) {
                        tint.without = effect.child("clrFrom").and_then(|node| skin.color(node));
                    }
                }
                _ => {}
            }
        }
        Some(Image {
            crop: sides(node.child("srcRect")),
            tint,
            ..Image::filling(&self.parts.package, &target, (1., 1.))
        })
    }

    /// One of the theme's fills or lines, by its place in its list.
    pub fn themed<'s>(&self, skin: &'s Skin<'a>, index: usize) -> Option<(Node<'a>, &'s str)> {
        let formats = skin.theme.node?.at(&["themeElements", "fmtScheme"])?;
        let (list, index) = if index >= 1001 {
            ("bgFillStyleLst", index - 1001)
        } else {
            ("fillStyleLst", index.checked_sub(1)?)
        };
        let node = formats.child(list)?.kids().nth(index)?;
        Some((node, skin.theme.part.as_str()))
    }
}
