//! The outlines of shapes, worked out from the formulas that define them.

use std::{collections::HashMap, sync::OnceLock};

use roxmltree::Document;

use crate::{
    page::{Affine, Color, Outline, Rect, Step},
    xml::{self, Look as _, Node, number},
};

pub struct Geometry {
    pub paths: Vec<Path>,
    /// Where text goes.
    pub text: Rect,
}

pub struct Path {
    pub outline: Outline,
    pub is_filled: bool,
    pub is_stroked: bool,
    /// How much lighter than the shape's fill, or darker below nothing.
    pub light: f32,
}

impl Path {
    pub fn shade(&self, color: Color) -> Color {
        let to = if self.light < 0. {
            Color::BLACK
        } else {
            Color::WHITE
        };
        Color {
            a: color.a,
            ..color.mix(to, self.light.abs())
        }
    }
}

fn preset(name: &str) -> Option<Node<'static>> {
    static SHAPES: OnceLock<Option<Document<'static>>> = OnceLock::new();
    SHAPES
        .get_or_init(|| xml::parse(include_str!("shapes.xml")).ok())
        .as_ref()?
        .root_element()
        .child(name)
}

/// The most steps a shape's paths may have between them.
const MOST_STEPS: usize = 200_000;

/// The shape an element's `prstGeom` or `custGeom` describes, `size` large.
/// A box where there is none.
pub fn geometry(parent: Option<Node>, size: (f32, f32)) -> Geometry {
    let given = parent.and_then(|parent| {
        if let Some(node) = parent.child("custGeom") {
            return Some(work_out(node, None, size));
        }
        let node = parent.child("prstGeom")?;
        Some(work_out(
            preset(node.attr("prst")?)?,
            node.child("avLst"),
            size,
        ))
    });
    given.unwrap_or_else(|| by_name("rect", size))
}

pub fn by_name(name: &str, size: (f32, f32)) -> Geometry {
    let bounds = Rect::new(0., 0., size.0, size.1);
    preset(name).map_or_else(
        || Geometry {
            paths: vec![Path {
                outline: Outline::rect(bounds),
                is_filled: true,
                is_stroked: true,
                light: 0.,
            }],
            text: bounds,
        },
        |node| work_out(node, None, size),
    )
}

struct Guides<'a>(HashMap<&'a str, f64>);

impl<'a> Guides<'a> {
    fn new((w, h): (f64, f64)) -> Self {
        let short = w.min(h);
        let mut values = HashMap::from([
            ("l", 0.),
            ("t", 0.),
            ("r", w),
            ("b", h),
            ("w", w),
            ("h", h),
            ("hc", w / 2.),
            ("vc", h / 2.),
            ("ss", short),
            ("ls", w.max(h)),
            ("cd2", 10_800_000.),
            ("cd4", 5_400_000.),
            ("cd8", 2_700_000.),
            ("3cd4", 16_200_000.),
            ("3cd8", 8_100_000.),
            ("5cd8", 13_500_000.),
            ("7cd8", 18_900_000.),
        ]);
        let parts: [(&str, &str, &str, f64); 11] = [
            ("wd2", "hd2", "ssd2", 2.),
            ("wd3", "hd3", "ssd3", 3.),
            ("wd4", "hd4", "ssd4", 4.),
            ("wd5", "hd5", "ssd5", 5.),
            ("wd6", "hd6", "ssd6", 6.),
            ("wd8", "hd8", "ssd8", 8.),
            ("wd9", "hd9", "ssd9", 9.),
            ("wd10", "hd10", "ssd10", 10.),
            ("wd12", "hd12", "ssd12", 12.),
            ("wd16", "hd16", "ssd16", 16.),
            ("wd32", "hd32", "ssd32", 32.),
        ];
        for (across, down, least, by) in parts {
            values.insert(across, w / by);
            values.insert(down, h / by);
            values.insert(least, short / by);
        }
        Self(values)
    }

    fn get(&self, text: &str) -> f64 {
        self.0
            .get(text)
            .copied()
            .or_else(|| text.parse().ok())
            .filter(|value| value.is_finite())
            .unwrap_or(0.)
    }

    fn learn(&mut self, list: Option<Node<'a>>) {
        for guide in list.into_iter().flat_map(|list| list.all("gd")) {
            if let (Some(name), Some(formula)) = (guide.attr("name"), guide.attr("fmla")) {
                let value = self.work_out(formula);
                self.0.insert(name, value);
            }
        }
    }

    fn work_out(&self, formula: &str) -> f64 {
        let mut words = formula.split_whitespace();
        let operator = words.next().unwrap_or_default();
        let mut next = || words.next().map_or(0., |word| self.get(word));
        let (x, y, z) = (next(), next(), next());
        // Angles count sixty thousand to a degree.
        let angle = |value: f64| (value / 60_000.).to_radians();
        let value = match operator {
            "*/" => {
                if z == 0. {
                    0.
                } else {
                    x * y / z
                }
            }
            "+-" => x + y - z,
            "+/" => {
                if z == 0. {
                    0.
                } else {
                    (x + y) / z
                }
            }
            "?:" => {
                if x > 0. {
                    y
                } else {
                    z
                }
            }
            "abs" => x.abs(),
            "at2" => y.atan2(x).to_degrees() * 60_000.,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * angle(y).cos(),
            "sin" => x * angle(y).sin(),
            "tan" => x * angle(y).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" => {
                if y < x {
                    x
                } else if y > z {
                    z
                } else {
                    y
                }
            }
            "sqrt" => x.max(0.).sqrt(),
            _ => x,
        };
        if value.is_finite() { value } else { 0. }
    }
}

/// Formulas count in EMU, as some have lengths of their own.
const EMU: f64 = super::EMU as f64;

fn work_out(node: Node, adjusted: Option<Node>, size: (f32, f32)) -> Geometry {
    let (w, h) = (f64::from(size.0) * EMU, f64::from(size.1) * EMU);
    let mut guides = Guides::new((w, h));
    guides.learn(node.child("avLst"));
    guides.learn(adjusted);
    guides.learn(node.child("gdLst"));

    let mut left = MOST_STEPS;
    let paths = node
        .child("pathLst")
        .into_iter()
        .flat_map(|list| list.all("path"))
        .map(|path| {
            let side = |name, all: f64| {
                path.number(name)
                    .filter(|side| *side > 0.)
                    .map_or(1., |side| all / f64::from(side))
            };
            let scale = Affine::scale((side("w", w) / EMU) as f32, (side("h", h) / EMU) as f32);
            Path {
                outline: trace(path, &guides, &mut left).moved(&scale),
                is_filled: path.attr("fill") != Some("none"),
                is_stroked: path.attr("stroke").is_none_or(xml::is_true),
                light: match path.attr("fill") {
                    Some("lighten") => 0.4,
                    Some("lightenLess") => 0.2,
                    Some("darken") => -0.4,
                    Some("darkenLess") => -0.2,
                    _ => 0.,
                },
            }
        })
        .collect();
    let text = node.child("rect").map(|rect| {
        let side = |name| (guides.get(rect.attr(name).unwrap_or_default()) / EMU) as f32;
        let (left, top) = (side("l"), side("t"));
        Rect::new(left, top, side("r") - left, side("b") - top)
    });
    Geometry {
        paths,
        text: text
            .filter(|rect| rect.w > 0. && rect.h > 0.)
            .unwrap_or(Rect::new(0., 0., size.0, size.1)),
    }
}

fn trace(path: Node, guides: &Guides, left: &mut usize) -> Outline {
    let mut outline = Outline::default();
    for step in path.kids() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        let spots: Vec<(f32, f32)> = step
            .all("pt")
            .map(|spot| {
                let side = |name| guides.get(spot.attr(name).unwrap_or_default()) as f32;
                (side("x"), side("y"))
            })
            .collect();
        match (step.name(), spots.as_slice()) {
            ("moveTo", [spot, ..]) => outline.0.push(Step::Move(*spot)),
            ("lnTo", [spot, ..]) => outline.0.push(Step::Line(*spot)),
            ("cubicBezTo", [one, two, spot, ..]) => {
                outline.0.push(Step::Cubic(*one, *two, *spot));
            }
            ("quadBezTo", [one, spot, ..]) => {
                let from = outline.here();
                let lean = |end: (f32, f32)| {
                    (
                        end.0 + (one.0 - end.0) * 2. / 3.,
                        end.1 + (one.1 - end.1) * 2. / 3.,
                    )
                };
                outline.0.push(Step::Cubic(lean(from), lean(*spot), *spot));
            }
            ("arcTo", _) => {
                let get = |name| guides.get(step.attr(name).unwrap_or_default());
                let radii = (get("wR"), get("hR"));
                let start = get("stAng") / 60_000.;
                let end = start + get("swAng") / 60_000.;
                let (from, to) = (along(radii, start), along(radii, end));
                outline.arc(
                    (radii.0 as f32, radii.1 as f32),
                    from as f32,
                    (to - from) as f32,
                );
            }
            ("close", _) => outline.0.push(Step::Close),
            _ => {}
        }
    }
    outline
}

/// How far along an ellipse the direction `degrees` meets it, which on a
/// circle is the same.
fn along((across, down): (f64, f64), degrees: f64) -> f64 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let angle = (across * sin).atan2(down * cos).to_degrees();
    angle + 360. * ((degrees - angle) / 360.).round()
}

/// An outline as VML writes it: `m0,0l10,10xe`.
pub fn from_vml(path: &str) -> Outline {
    let mut outline = Outline::default();
    let mut command = 'm';
    let mut numbers: Vec<f32> = Vec::new();
    let mut word = String::new();
    let finish_word = |word: &mut String, numbers: &mut Vec<f32>| {
        if !word.is_empty() {
            numbers.push(number(word).unwrap_or(0.));
            word.clear();
        }
    };
    let mut run = |command: char, numbers: &mut Vec<f32>| {
        let is_from_here = command.is_ascii_lowercase() && matches!(command, 't' | 'r' | 'v');
        let here = outline.here();
        let spot = |pair: &[f32]| {
            if is_from_here {
                (here.0 + pair[0], here.1 + pair[1])
            } else {
                (pair[0], pair[1])
            }
        };
        match command {
            'm' | 't' => outline.0.extend(
                numbers
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| Step::Move(spot(pair))),
            ),
            'l' | 'r' => outline.0.extend(
                numbers
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| Step::Line(spot(pair))),
            ),
            'c' | 'v' => outline.0.extend(
                numbers
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|six| Step::Cubic(spot(&six[..2]), spot(&six[2..4]), spot(&six[4..]))),
            ),
            'x' => outline.0.push(Step::Close),
            _ => {}
        }
        numbers.clear();
    };
    let mut last_was_comma = true;
    for character in path.chars().take(MOST_STEPS) {
        match character {
            '0'..='9' | '.' => word.push(character),
            '-' => {
                finish_word(&mut word, &mut numbers);
                word.push('-');
            }
            ',' | ' ' => {
                if word.is_empty() && character == ',' && last_was_comma {
                    // Left out means nothing.
                    numbers.push(0.);
                }
                finish_word(&mut word, &mut numbers);
            }
            letter if letter.is_ascii_alphabetic() => {
                finish_word(&mut word, &mut numbers);
                if last_was_comma && !numbers.is_empty() {
                    numbers.push(0.);
                }
                run(command, &mut numbers);
                command = letter;
            }
            _ => {}
        }
        last_was_comma = character == ',' || character.is_ascii_alphabetic();
    }
    finish_word(&mut word, &mut numbers);
    run(command, &mut numbers);
    outline
}
