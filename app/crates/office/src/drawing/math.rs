//! Equations, set the way Office's own font for them would.

use std::{rc::Rc, sync::Arc};

use super::Desk;
use crate::{
    page::{self, Affine, Color, Item, Outline, Pen, Rect},
    text::{Align, Object, Span, Stops, Style},
    xml::{Look as _, Node, is_true},
};

/// How deep an equation may nest.
const DEEPEST: usize = 40;

#[derive(Clone, Copy)]
struct Setting {
    size: f32,
    color: Color,
    /// Whether it has a line to itself, with room for full-size fractions.
    is_display: bool,
    left: usize,
}

impl Setting {
    /// For what stands above or below the line.
    fn script(self) -> Self {
        Self {
            size: (self.size * 0.7).max(4.),
            is_display: false,
            ..self
        }
    }

    /// Where fractions have their bar.
    fn axis(self) -> f32 {
        self.size * 0.25
    }

    fn bar(self) -> f32 {
        (self.size * 0.05).max(0.6)
    }
}

/// One after another on a line.
fn row(objects: impl IntoIterator<Item = Object>) -> Object {
    let mut whole = Object::default();
    for object in objects {
        whole
            .items
            .extend(page::shift(object.items, whole.width, 0.));
        whole.width += object.width;
        whole.ascent = whole.ascent.max(object.ascent);
        whole.descent = whole.descent.max(object.descent);
    }
    whole
}

/// The same with its baseline so much lower.
fn lowered(object: Object, by: f32) -> Object {
    Object {
        width: object.width,
        ascent: object.ascent - by,
        descent: object.descent + by,
        items: page::shift(object.items, 0., by),
    }
}

/// Over one another, each in the middle or at `side`.
fn over(objects: Vec<Object>, side: f32) -> Object {
    let mut whole = Object {
        ascent: f32::MIN,
        descent: f32::MIN,
        ..Object::default()
    };
    whole.width = objects.iter().map(|it| it.width).fold(0., f32::max);
    for object in objects {
        let x = (whole.width - object.width) * side;
        whole.items.extend(page::shift(object.items, x, 0.));
        whole.ascent = whole.ascent.max(object.ascent);
        whole.descent = whole.descent.max(object.descent);
    }
    whole
}

fn space(width: f32) -> Object {
    Object {
        width,
        ..Object::default()
    }
}

impl<'a> Desk<'a> {
    /// The equations in an element, in pieces a line may be broken between.
    pub fn equations(&self, node: Node<'a>, style: &Style) -> Vec<Object> {
        let is_display = node.name() == "oMathPara" || node.child("oMathPara").is_some();
        let setting = Setting {
            size: style.size,
            color: style.color,
            is_display,
            left: DEEPEST,
        };
        let mut objects = Vec::new();
        self.gather(node, setting, &mut objects);
        objects
    }

    fn gather(&self, node: Node<'a>, setting: Setting, objects: &mut Vec<Object>) {
        for piece in node.kids() {
            match piece.name() {
                "oMathPara" | "oMath" => self.gather(piece, setting, objects),
                _ => objects.extend(self.piece(piece, setting)),
            }
        }
    }

    fn inside(&self, node: Option<Node<'a>>, setting: Setting) -> Object {
        let Some(left) = setting.left.checked_sub(1) else {
            return Object::default();
        };
        let setting = Setting { left, ..setting };
        let object = row(node
            .into_iter()
            .flat_map(|node| node.kids())
            .filter_map(|piece| self.piece(piece, setting)));
        if object.items.is_empty() {
            // Room for what isn't there keeps the rest in its place.
            return Object {
                ascent: setting.size * 0.7,
                descent: setting.size * 0.2,
                ..object
            };
        }
        object
    }

    fn letters(&self, words: &str, setting: Setting, italic: bool, bold: bool) -> Object {
        let style = Rc::new(Style {
            // The one for equations has no slanted letters of its own.
            family: if italic { "Cambria" } else { "Cambria Math" }.into(),
            size: setting.size,
            color: setting.color,
            italic,
            bold,
            ..Style::default()
        });
        let text = self.shaper.shape(
            vec![Span::Text(words.to_owned(), style.clone())],
            &style,
            false,
        );
        let line = text.line(0, 0., f32::MAX, &Stops::default());
        let width = text.widths().1.max(line.width);
        let mut items = Vec::new();
        text.draw(&line, (0., width), 0., (0., 0.), Align::Left, &mut items);
        Object {
            width,
            ascent: setting.size * 0.74,
            descent: setting.size * 0.22,
            items,
        }
    }

    fn piece(&self, node: Node<'a>, setting: Setting) -> Option<Object> {
        let properties = |name| node.child(name);
        let sign = |parent: Option<Node<'a>>, name, usual: &str| {
            parent
                .and_then(|parent| parent.child(name))
                .map_or(usual.to_owned(), |node| node.val().unwrap_or("").to_owned())
        };
        Some(match node.name() {
            "r" => self.run(node, setting),
            "f" => {
                let kind = sign(properties("fPr"), "type", "bar");
                self.fraction(node, &kind, setting)
            }
            "sSup" | "sSub" | "sSubSup" | "sPre" => {
                let base = self.inside(node.child("e"), setting);
                let script = |name| {
                    node.child(name)
                        .map(|node| self.inside(Some(node), setting.script()))
                };
                let scripts = self.scripts(&base, script("sub"), script("sup"), setting);
                if node.name() == "sPre" {
                    row([scripts, base])
                } else {
                    row([base, scripts])
                }
            }
            "rad" => {
                let base = self.inside(node.child("e"), setting);
                let is_hidden = properties("radPr")
                    .and_then(|node| node.switch("degHide"))
                    .unwrap_or(false);
                let degree = node
                    .child("deg")
                    .filter(|node| !is_hidden && node.has_children())
                    .map(|node| self.inside(Some(node), setting.script()));
                root(base, degree, setting)
            }
            "nary" => {
                let properties = properties("naryPr");
                let sign = sign(properties, "chr", "∫");
                let is_integral = matches!(sign.as_str(), "∫" | "∬" | "∭" | "∮" | "∯" | "∰");
                let is_beside = properties
                    .and_then(|node| node.child("limLoc"))
                    .map_or(is_integral, |node| node.val() == Some("subSup"));
                let grown = Setting {
                    size: setting.size * if setting.is_display { 1.6 } else { 1.2 },
                    ..setting
                };
                let mut operator = self.letters(&sign, grown, false, false);
                operator.ascent = grown.size * 0.78;
                operator.descent = grown.size * 0.25;
                let drop = (operator.descent - operator.ascent) / 2. + setting.axis();
                let operator = lowered(operator, -drop);
                let hides = |name| {
                    properties
                        .and_then(|node| node.switch(name))
                        .unwrap_or(false)
                };
                let limit = |name, hidden| {
                    node.child(name)
                        .filter(|node| !hides(hidden) && node.has_children())
                        .map(|node| self.inside(Some(node), setting.script()))
                };
                let (low, high) = (limit("sub", "subHide"), limit("sup", "supHide"));
                let operator = if is_beside {
                    let scripts = self.scripts(&operator, low, high, setting);
                    row([operator, scripts])
                } else {
                    limits(operator, low, high, setting)
                };
                row([
                    operator,
                    space(setting.size * 0.12),
                    self.inside(node.child("e"), setting),
                ])
            }
            "d" => {
                let properties = properties("dPr");
                let between = sign(properties, "sepChr", "|");
                let mut inner = Vec::new();
                for (index, part) in node.all("e").enumerate() {
                    if index > 0 {
                        inner.push(self.letters(&between, setting, false, false));
                    }
                    inner.push(self.inside(Some(part), setting));
                }
                let inner = row(inner);
                let left = self.fence(&sign(properties, "begChr", "("), &inner, setting);
                let right = self.fence(&sign(properties, "endChr", ")"), &inner, setting);
                row([left, inner, right])
            }
            "m" => {
                let rows: Vec<Vec<Object>> = node
                    .all("mr")
                    .map(|row| {
                        row.all("e")
                            .map(|cell| self.inside(Some(cell), setting))
                            .collect()
                    })
                    .collect();
                matrix(rows, setting, 0.5)
            }
            "eqArr" => {
                let rows = node
                    .all("e")
                    .map(|line| vec![self.inside(Some(line), setting)])
                    .collect();
                matrix(rows, setting, 0.)
            }
            "func" => row([
                self.inside(node.child("fName"), setting),
                space(setting.size * 0.16),
                self.inside(node.child("e"), setting),
            ]),
            "limLow" | "limUpp" => {
                let base = self.inside(node.child("e"), setting);
                let limit = Some(self.inside(node.child("lim"), setting.script()));
                if node.name() == "limLow" {
                    limits(base, limit, None, setting)
                } else {
                    limits(base, None, limit, setting)
                }
            }
            "acc" => {
                let base = self.inside(node.child("e"), setting);
                let sign = sign(properties("accPr"), "chr", "\u{302}");
                self.accent(base, &sign, setting)
            }
            "bar" => {
                let is_above = properties("barPr")
                    .and_then(|node| node.child("pos"))
                    .and_then(|node| node.val())
                    == Some("top");
                barred(self.inside(node.child("e"), setting), is_above, setting)
            }
            "groupChr" => {
                let base = self.inside(node.child("e"), setting);
                let is_above = properties("groupChrPr")
                    .and_then(|node| node.child("pos"))
                    .and_then(|node| node.val())
                    == Some("top");
                brace(base, is_above, setting)
            }
            "borderBox" => {
                let mut base = self.inside(node.child("e"), setting);
                let gap = setting.size * 0.15;
                base.items = page::shift(base.items, gap, 0.);
                base.width += gap * 2.;
                base.ascent += gap;
                base.descent += gap;
                let around = Rect::new(0., -base.ascent, base.width, base.ascent + base.descent);
                base.items.push(stroke(Outline::rect(around), setting));
                base
            }
            "phant" => {
                let mut base = self.inside(node.child("e"), setting);
                let is_shown = properties("phantPr")
                    .and_then(|node| node.child("show"))
                    .is_none_or(|node| node.val().is_none_or(is_true));
                if !is_shown {
                    base.items.clear();
                }
                base
            }
            "box" | "e" | "oMath" => self.inside(node.child("e").or(Some(node)), setting),
            _ => return None,
        })
    }

    fn run(&self, node: Node<'a>, setting: Setting) -> Object {
        let words = node
            .all("t")
            .filter_map(|text| text.text())
            .collect::<String>()
            .replace('-', "−");
        let properties = node.child("rPr");
        let look = properties
            .and_then(|node| node.child("sty"))
            .and_then(|node| node.val());
        let is_plain = properties
            .and_then(|node| node.switch("nor"))
            .unwrap_or(false);
        let is_bold = matches!(look, Some("b" | "bi"));
        if is_plain {
            return self.letters(&words, setting, false, is_bold);
        }
        let slants = |character: char| {
            !matches!(look, Some("p" | "b"))
                && character.is_alphabetic()
                && !('\u{1d400}'..='\u{1d7ff}').contains(&character)
        };
        // Letters lean, and signs between them stand off.
        let mut objects = Vec::new();
        let mut run = String::new();
        let mut leans = false;
        for character in words.chars() {
            let is_sign = matches!(
                character,
                '=' | '+'
                    | '−'
                    | '<'
                    | '>'
                    | '×'
                    | '÷'
                    | '±'
                    | '∓'
                    | '⋅'
                    | '∙'
                    | '≤'
                    | '≥'
                    | '≠'
                    | '≈'
                    | '≡'
                    | '∼'
                    | '≅'
                    | '→'
                    | '←'
                    | '↔'
                    | '⇒'
                    | '⇔'
                    | '∈'
                    | '∉'
                    | '⊂'
                    | '⊆'
                    | '∪'
                    | '∩'
                    | '∧'
                    | '∨'
            );
            if is_sign || slants(character) != leans {
                if !run.is_empty() {
                    objects.push(self.letters(&run, setting, leans, is_bold));
                    run.clear();
                }
                leans = slants(character);
            }
            if is_sign {
                let is_first = objects.is_empty() && node.prev_sibling_element().is_none();
                let gap = if is_first && matches!(character, '−' | '+' | '±') {
                    0.
                } else {
                    setting.size * 0.22
                };
                objects.push(space(gap));
                objects.push(self.letters(
                    character.encode_utf8(&mut [0; 4]),
                    setting,
                    false,
                    is_bold,
                ));
                objects.push(space(gap));
            } else {
                run.push(character);
            }
        }
        if !run.is_empty() {
            objects.push(self.letters(&run, setting, leans, is_bold));
        }
        row(objects)
    }

    fn fraction(&self, node: Node<'a>, kind: &str, setting: Setting) -> Object {
        let part = if setting.is_display {
            Setting {
                is_display: false,
                ..setting
            }
        } else {
            setting.script()
        };
        let above = self.inside(node.child("num"), part);
        let below = self.inside(node.child("den"), part);
        if matches!(kind, "lin" | "skw") {
            return row([above, self.letters("/", setting, false, false), below]);
        }
        let gap = setting.size * 0.12;
        let side = setting.size * 0.08;
        let axis = setting.axis();
        let (up, down) = (-(axis + gap + above.descent), below.ascent + gap - axis);
        let mut whole = over(vec![lowered(above, up), lowered(below, down)], 0.5);
        whole.items = page::shift(whole.items, side, 0.);
        whole.width += side * 2.;
        if kind != "noBar" {
            let bar = setting.bar();
            whole.items.push(Item::Fill(
                Rect::new(side / 2., -axis - bar / 2., whole.width - side, bar),
                setting.color,
            ));
        }
        whole
    }

    fn scripts(
        &self,
        base: &Object,
        low: Option<Object>,
        high: Option<Object>,
        setting: Setting,
    ) -> Object {
        let size = setting.size;
        let mut parts = Vec::new();
        if let Some(high) = high {
            let up = (base.ascent - size * 0.36).max(size * 0.38);
            parts.push(lowered(high, -up));
        }
        if let Some(low) = low {
            let down = (base.descent - size * 0.02).max(size * 0.2);
            parts.push(lowered(low, down));
        }
        if parts.is_empty() {
            return Object::default();
        }
        row([over(parts, 0.), space(size * 0.05)])
    }

    /// A bracket as tall as what is in it.
    fn fence(&self, sign: &str, inner: &Object, setting: Setting) -> Object {
        if sign.is_empty() {
            return Object::default();
        }
        let mut fence = self.letters(sign, setting, false, false);
        let (ascent, descent) = (setting.size * 0.72, setting.size * 0.2);
        let reach = (inner.ascent - setting.axis())
            .max(inner.descent + setting.axis())
            .max((ascent + descent) / 2.);
        let growth = reach * 2. / (ascent + descent);
        if growth > 1.15 {
            let by = Affine::scale(1., growth)
                .then(Affine::shift(0., reach - setting.axis() - descent * growth));
            fence.items = page::place(fence.items, &by, &self.shaper.fonts);
            fence.ascent = reach + setting.axis();
            fence.descent = reach - setting.axis();
        }
        fence
    }

    fn accent(&self, base: Object, sign: &str, setting: Setting) -> Object {
        let size = setting.size;
        let top = -base.ascent - size * 0.02;
        let (middle, half) = (
            base.width / 2. + size * 0.05,
            (base.width * 0.4).min(size * 0.6),
        );
        let mark = match sign.chars().next() {
            Some('\u{305}' | '\u{304}' | '¯') => return barred(base, true, setting),
            Some('\u{20d7}' | '\u{20d1}' | '→') => {
                let (from, to) = (middle - half.max(size * 0.2), middle + half.max(size * 0.2));
                let head = size * 0.1;
                vec![
                    stroke(Outline::line(&[(from, top), (to, top)]), setting),
                    stroke(
                        Outline::line(&[
                            (to - head, top - head),
                            (to, top),
                            (to - head, top + head),
                        ]),
                        setting,
                    ),
                ]
            }
            Some('\u{303}' | '~') => {
                let half = half.max(size * 0.15);
                let mut wave = Outline::line(&[(middle - half, top)]);
                wave.0.push(page::Step::Cubic(
                    (middle - half / 3., top - size * 0.16),
                    (middle + half / 3., top + size * 0.12),
                    (middle + half, top - size * 0.04),
                ));
                vec![stroke(wave, setting)]
            }
            Some(dots @ ('\u{307}' | '\u{308}')) => {
                let radius = size * 0.045;
                let sides: &[f32] = if dots == '\u{307}' {
                    &[0.]
                } else {
                    &[-0.12, 0.12]
                };
                sides
                    .iter()
                    .map(|side| {
                        let x = middle + side * size;
                        let dot = Rect::new(x - radius, top - radius, radius * 2., radius * 2.);
                        Item::Shape(Arc::new(Outline::ellipse(dot)), setting.color)
                    })
                    .collect()
            }
            _ => {
                let (half, rise) = (half.clamp(size * 0.14, size * 0.4), size * 0.1);
                vec![stroke(
                    Outline::line(&[
                        (middle - half, top + rise / 2.),
                        (middle, top - rise / 2.),
                        (middle + half, top + rise / 2.),
                    ]),
                    setting,
                )]
            }
        };
        let mut whole = base;
        whole.items.extend(mark);
        whole.ascent += size * 0.15;
        whole
    }
}

fn stroke(outline: Outline, setting: Setting) -> Item {
    Item::Stroke(
        Arc::new(outline),
        Arc::new(Pen {
            color: setting.color,
            width: setting.bar(),
            ..Pen::default()
        }),
    )
}

fn root(base: Object, degree: Option<Object>, setting: Setting) -> Object {
    let size = setting.size;
    let gap = size * 0.12;
    let top = -(base.ascent + gap);
    let bottom = base.descent;
    let mut lead = 0.;
    let mut whole = Object::default();
    if let Some(degree) = degree {
        lead = (degree.width - size * 0.2).max(0.);
        let raised = lowered(degree, -(bottom - top) * 0.5 + bottom);
        whole.ascent = raised.ascent;
        whole.items = raised.items;
    }
    let hook = size * 0.5;
    let height = bottom - top;
    let sign = Outline::line(&[
        (lead, bottom - height * 0.42),
        (lead + hook * 0.25, bottom - height * 0.5),
        (lead + hook * 0.55, bottom),
        (lead + hook * 0.95, top),
        (lead + hook + base.width + size * 0.06, top),
    ]);
    whole.items.push(stroke(sign, setting));
    whole.width = lead + hook + base.width + size * 0.1;
    whole.ascent = whole.ascent.max(-top + size * 0.06);
    whole.descent = bottom;
    whole.items.extend(page::shift(base.items, lead + hook, 0.));
    whole
}

fn limits(base: Object, low: Option<Object>, high: Option<Object>, setting: Setting) -> Object {
    let gap = setting.size * 0.06;
    let (ascent, descent) = (base.ascent, base.descent);
    let mut parts = vec![base];
    if let Some(high) = high {
        let up = ascent + gap + high.descent;
        parts.push(lowered(high, -up));
    }
    if let Some(low) = low {
        let down = descent + gap + low.ascent;
        parts.push(lowered(low, down));
    }
    over(parts, 0.5)
}

fn matrix(rows: Vec<Vec<Object>>, setting: Setting, side: f32) -> Object {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<f32> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.width)
                .fold(0., f32::max)
        })
        .collect();
    let (across, down) = (setting.size * 0.9, setting.size * 0.3);
    let mut whole = Object::default();
    let mut y = 0.;
    for (index, cells) in rows.into_iter().enumerate() {
        let ascent = cells.iter().map(|cell| cell.ascent).fold(0., f32::max);
        let descent = cells.iter().map(|cell| cell.descent).fold(0., f32::max);
        y += ascent + if index > 0 { down } else { 0. };
        let mut x = 0.;
        for (cell, width) in cells.into_iter().zip(&widths) {
            let aside = (width - cell.width) * side;
            whole.items.extend(page::shift(cell.items, x + aside, y));
            x += width + across;
        }
        y += descent;
    }
    whole.width = widths.iter().sum::<f32>() + across * columns.saturating_sub(1) as f32;
    let up = y / 2. + setting.axis();
    whole.items = page::shift(whole.items, 0., -up);
    whole.ascent = up;
    whole.descent = y - up;
    whole
}

fn barred(mut base: Object, is_above: bool, setting: Setting) -> Object {
    let (bar, gap) = (setting.bar(), setting.size * 0.08);
    let y = if is_above {
        base.ascent += gap + bar;
        -base.ascent
    } else {
        base.descent += gap + bar;
        base.descent - bar
    };
    base.items
        .push(Item::Fill(Rect::new(0., y, base.width, bar), setting.color));
    base
}

fn brace(mut base: Object, is_above: bool, setting: Setting) -> Object {
    let depth = setting.size * 0.2;
    let (from, side) = if is_above {
        (-base.ascent - depth * 0.3, -1.)
    } else {
        (base.descent + depth * 0.3, 1.)
    };
    let (width, middle) = (base.width, base.width / 2.);
    let half = from + side * depth / 2.;
    let mut line = Outline::line(&[(0., from)]);
    for (one, two, to) in [
        ((0., half), (0., half), (depth.min(middle), half)),
        (
            (middle, half),
            (middle, half),
            (middle, from + side * depth),
        ),
        (
            (middle, half),
            (middle, half),
            ((width - depth).max(middle), half),
        ),
        ((width, half), (width, half), (width, from)),
    ] {
        line.0.push(page::Step::Cubic(one, two, to));
    }
    base.items.push(stroke(line, setting));
    if is_above {
        base.ascent += depth * 1.4;
    } else {
        base.descent += depth * 1.4;
    }
    base
}
