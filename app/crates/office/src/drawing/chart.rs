//! Charts, drawn from the numbers kept with them.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use super::{Desk, EMU, color::Skin, fill::Fill, line::Stroke};
use crate::{
    numbers::Format,
    page::{self, Affine, Color, Item, Outline, Rect, Spot, Step},
    text::{Align, Span, Stops, Style, Text},
    xml::{Look as _, Node, is_true},
};

/// Lines nothing gives a look.
const LINE: Color = Color::rgb(0x86, 0x86, 0x86);

/// The most points drawn of all of a chart's series.
const MOST_POINTS: usize = 50_000;
/// Letters are ten points large where nothing says otherwise.
const SIZE: f32 = 1000. / 75.;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bars,
    Lines,
    Areas,
    Pie,
    Ring,
    Scatter,
    Bubbles,
    Radar,
    Stock,
}

#[derive(Clone, Copy, PartialEq)]
enum Stack {
    None,
    Sum,
    Share,
}

struct Group<'a> {
    kind: Kind,
    stack: Stack,
    is_sideways: bool,
    series: Vec<Series<'a>>,
    gap: f32,
    overlap: f32,
    hole: f32,
    start: f32,
    /// The axes it is measured on: the one along and the one up.
    along: Option<String>,
    up: Option<String>,
}

struct Series<'a> {
    name: String,
    names: Vec<String>,
    xs: Vec<Option<f64>>,
    values: Vec<Option<f64>>,
    sizes: Vec<Option<f64>>,
    code: String,
    fill: Option<Fill>,
    line: Option<Stroke>,
    /// Points with a look of their own.
    points: HashMap<usize, Fill>,
    marker: Option<Marker>,
    is_smooth: bool,
    labels: Option<Node<'a>>,
}

#[derive(Clone)]
struct Marker {
    kind: String,
    size: f32,
    color: Color,
}

struct Axis<'a> {
    node: Node<'a>,
    id: String,
    is_values: bool,
    is_hidden: bool,
    is_reversed: bool,
    /// Whether it stands on the far side.
    is_far: bool,
    low: f64,
    high: f64,
    step: f64,
    /// What it has to reach, before its ends are moved out to a step.
    span: (f64, f64),
    base: Option<f64>,
    format: Option<String>,
    has_labels: bool,
}

impl Axis<'_> {
    /// Where a value falls, from the axis's start to its end.
    fn at(&self, value: f64) -> f32 {
        let part = match self.base {
            Some(base) => {
                let log = |value: f64| value.max(1e-300).log(base);
                (log(value) - log(self.low)) / (log(self.high) - log(self.low)).max(1e-9)
            }
            None => (value - self.low) / (self.high - self.low).max(1e-300),
        } as f32;
        let part = part.clamp(-0.5, 1.5);
        if self.is_reversed { 1. - part } else { part }
    }

    fn count_by(&mut self, step: f64) {
        self.step = step;
        let given = |name| self.node.at(&["scaling", name]).is_some();
        self.low = self.span.0;
        self.high = self.span.1;
        if !given("min") {
            self.low = (self.low / step + 1e-9).floor() * step;
        }
        if !given("max") {
            self.high = (self.high / step - 1e-9).ceil() * step;
        }
        if self.high <= self.low {
            self.high = self.low + step;
        }
    }

    fn ticks(&self) -> Vec<f64> {
        if let Some(base) = self.base {
            let mut ticks = vec![self.low];
            while let Some(last) = ticks.last()
                && *last < self.high * 0.999
                && ticks.len() < 40
            {
                ticks.push(last * base);
            }
            return ticks;
        }
        let count = ((self.high - self.low) / self.step + 1e-6).floor();
        (0..=count.clamp(0., 200.) as usize)
            .map(|index| self.low + self.step * index as f64)
            .collect()
    }
}

/// Text on a chart, measured.
struct Label {
    words: String,
    text: Text,
    width: f32,
    height: f32,
    ascent: f32,
}

/// A line of the legend: a name, and what it is drawn with.
struct Entry {
    label: Label,
    fill: Option<Fill>,
    line: Option<Stroke>,
    marker: Option<Marker>,
}

struct Chart<'a, 's> {
    desk: &'s Desk<'a>,
    skin: &'s Skin<'a>,
    part: &'s str,
    /// The look all its text starts from.
    base: Vec<Node<'a>>,
    /// Which of the ready-made looks it has.
    style: usize,
    is_1904: bool,
    items: Vec<Item>,
}

fn cached<'a>(node: Option<Node<'a>>) -> Vec<Option<&'a str>> {
    let Some(node) = node else {
        return Vec::new();
    };
    let cache = node
        .descendants()
        .find(|node| {
            matches!(
                node.name(),
                "numCache" | "strCache" | "numLit" | "strLit" | "lvl"
            )
        })
        .map(|cache| {
            // Of categories on several levels, the first is the closest.
            if cache.name() == "lvl" {
                (cache, cache.parent().unwrap_or(cache))
            } else {
                (cache, cache)
            }
        });
    let Some((cache, counted)) = cache else {
        return Vec::new();
    };
    let count = counted
        .child("ptCount")
        .and_then(|node| node.number("val"))
        .map_or(0, |count| count.max(0.) as usize)
        .min(MOST_POINTS);
    let mut values = vec![None; count];
    for point in cache.all("pt") {
        if let Some(index) = point.number("idx")
            && let Some(slot) = values.get_mut(index as usize)
        {
            *slot = point.child("v").and_then(|node| node.text());
        }
    }
    values
}

fn numbers(node: Option<Node>) -> Vec<Option<f64>> {
    cached(node)
        .into_iter()
        .map(|text| {
            text?
                .trim()
                .parse()
                .ok()
                .filter(|value: &f64| value.is_finite())
        })
        .collect()
}

/// A step of one, two or five times a power of ten.
fn round_step(step: f64) -> f64 {
    if step <= 0. || !step.is_finite() {
        return 1.;
    }
    let power = 10f64.powf(step.log10().floor());
    let part = step / power;
    power
        * if part <= 1. {
            1.
        } else if part <= 2. {
            2.
        } else if part <= 5. {
            5.
        } else {
            10.
        }
}

impl<'a> Desk<'a> {
    /// Draws the chart in a part.
    pub fn chart(&self, part: &str, skin: &Skin<'a>, rect: Rect, items: &mut Vec<Item>) {
        let Ok(root) = self.parts.root(part) else {
            return;
        };
        let mut chart = Chart {
            desk: self,
            skin,
            part,
            base: text_look(root).into_iter().collect(),
            style: root
                .child("style")
                .and_then(|node| node.number("val"))
                // Newer files count on from 100.
                .map_or(2, |style| (style % 100.).clamp(1., 48.) as usize),
            is_1904: root.switch("date1904").unwrap_or(false),
            items: Vec::new(),
        };
        chart.draw(root, rect);
        items.push(Item::Clip(rect, chart.items));
    }
}

/// The letters' look in an element's `txPr`.
fn text_look(node: Node) -> Option<Node> {
    node.at(&["txPr", "p", "pPr", "defRPr"])
}

impl<'a> Chart<'a, '_> {
    fn draw(&mut self, root: Node<'a>, rect: Rect) {
        let Some(chart) = root.child("chart") else {
            return;
        };
        if let Some(properties) = root.child("spPr") {
            if let Some(fill) = self.fill(properties) {
                self.items.extend(fill.over(Outline::rect(rect), rect));
            }
            if let Some(line) = self.stroke(properties) {
                line.along(Outline::rect(rect), &mut self.items);
            }
        }
        let Some(plot) = chart.child("plotArea") else {
            return;
        };
        let groups = self.groups(plot);
        let mut room = rect.inset([10.; 4]);

        // The title stands on top, unless the plot runs under it.
        let is_removed = chart.switch("autoTitleDeleted").unwrap_or(false);
        let title = chart
            .child("title")
            .map(|node| {
                let mut words = self.words(node);
                if words.is_empty() {
                    // A chart of one series is called after it.
                    words = match groups.first().map(|group| group.series.as_slice()) {
                        Some([only]) if !only.name.is_empty() => only.name.clone(),
                        _ => "Chart Title".to_owned(),
                    };
                }
                (node, words)
            })
            .filter(|_| !is_removed);
        if let Some((node, words)) = title {
            let style = self.title_style(node, 1.2);
            let lines = self.wrapped(&words, &style, room.w * 0.9);
            let height: f32 = lines.iter().map(|line| line.height).sum();
            let (mut x, mut y) = (rect.x + rect.w / 2., room.y);
            if let Some([left, top, ..]) = manual(node) {
                let width = lines.iter().map(|line| line.width).fold(0., f32::max);
                x = rect.x + left * rect.w + width / 2.;
                y = rect.y + top * rect.h;
            }
            let mut top = y;
            for line in &lines {
                self.put(line, (x, top + line.height / 2.), 0.5);
                top += line.height;
            }
            if !node.switch("overlay").unwrap_or(false) {
                let used = (y + height + 6. - room.y).clamp(0., room.h * 0.6);
                room = room.inset([0., used, 0., 0.]);
            }
        }
        if let Some(legend) = chart.child("legend") {
            room = self.legend(legend, &groups, rect, room);
        }
        self.plot(plot, groups, rect, room);
    }

    fn fill(&self, properties: Node<'a>) -> Option<Fill> {
        self.desk.fill(properties, self.skin, self.part)
    }

    fn stroke(&self, properties: Node<'a>) -> Option<Stroke> {
        self.desk
            .line(&[(properties.child("ln")?, self.skin.clone())])
    }

    /// What a title says.
    fn words(&self, node: Node<'a>) -> String {
        if let Some(rich) = node.at(&["tx", "rich"]) {
            return rich
                .all("p")
                .map(|line| {
                    line.kids()
                        .filter_map(|run| Some(run.child("t")?.words()))
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        cached(node.child("tx"))
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn title_style(&self, node: Node<'a>, times: f32) -> Rc<Style> {
        let rich = node.at(&["tx", "rich", "p"]);
        let run = rich.and_then(|line| line.kids().find_map(|run| run.child("rPr")));
        let line = rich.and_then(|line| line.at(&["pPr", "defRPr"]));
        self.style(
            &[run, line, text_look(node)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            times,
            true,
        )
    }

    /// Letters as the first of `nodes` to say has them, and else as all the
    /// chart's.
    fn style(&self, nodes: &[Node<'a>], times: f32, is_bold: bool) -> Rc<Style> {
        let all = || nodes.iter().chain(&self.base).copied();
        let own = |name| nodes.iter().find_map(|node| node.attr(name));
        let get = |name| all().find_map(|node| node.attr(name));
        let size = match own("sz").and_then(crate::xml::number) {
            Some(size) => size / 75.,
            None => {
                self.base
                    .iter()
                    .find_map(|node| node.number("sz"))
                    .map_or(SIZE, |size| size / 75.)
                    * times
            }
        };
        Rc::new(Style {
            family: all()
                .find_map(|node| {
                    self.skin
                        .theme
                        .family(node.child("latin")?.attr("typeface")?)
                })
                .or_else(|| self.skin.theme.minor.latin.clone())
                .unwrap_or_else(|| "Calibri".into()),
            wide_family: self.skin.theme.minor.wide.clone(),
            size: size.clamp(1., 500.),
            bold: get("b").map_or(is_bold, is_true),
            italic: get("i").is_some_and(is_true),
            color: all()
                .find_map(|node| self.desk.fill(node, self.skin, "")?.color())
                .or_else(|| self.skin.named("tx1"))
                .unwrap_or(Color::BLACK),
            ..Style::default()
        })
    }

    fn label(&self, words: &str, style: &Rc<Style>) -> Label {
        let words = words.replace(['\n', '\r', '\t'], " ");
        let text =
            self.desk
                .shaper
                .shape(vec![Span::Text(words.clone(), style.clone())], style, false);
        let (ascent, descent, _) = text.empty_heights();
        Label {
            words,
            width: text.widths().1,
            height: ascent + descent,
            ascent,
            text,
        }
    }

    fn wrapped(&self, words: &str, style: &Rc<Style>, width: f32) -> Vec<Label> {
        let mut lines = Vec::new();
        for paragraph in words.split('\n').take(20) {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let longer = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && self.label(&longer, style).width > width {
                    lines.push(self.label(&line, style));
                    line = word.to_owned();
                } else {
                    line = longer;
                }
            }
            if !line.is_empty() {
                lines.push(self.label(&line, style));
            }
        }
        lines
    }

    fn drawn(&self, label: &Label) -> Vec<Item> {
        let line = label.text.line(0, 0., f32::MAX, &Stops::default());
        let mut items = Vec::new();
        label.text.draw(
            &line,
            (0., label.width),
            label.ascent,
            (0., label.height),
            Align::Left,
            &mut items,
        );
        items
    }

    /// Puts a label with the middle of its height, and `side` of its width,
    /// at a spot.
    fn put(&mut self, label: &Label, (x, y): Spot, side: f32) {
        let items = page::shift(
            self.drawn(label),
            x - label.width * side,
            y - label.height / 2.,
        );
        self.items.extend(items);
    }

    /// The same turned around the spot.
    fn put_turned(&mut self, label: &Label, (x, y): Spot, side: f32, degrees: f32) {
        let by = Affine::shift(-label.width * side, -label.height / 2.)
            .then(Affine::turn(degrees))
            .then(Affine::shift(x, y));
        let items = page::place(self.drawn(label), &by, &self.desk.shaper.fonts);
        self.items.extend(items);
    }

    /// The colour of a series, or of a point where each has its own, being
    /// one of `count`.
    fn accent(&self, index: usize, count: usize) -> Color {
        const NAMES: [&str; 6] = [
            "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
        ];
        // In most looks all have one colour, from dark to light.
        let shades = match (self.style - 1) % 8 {
            0 => Some(Color::rgb(0x80, 0x80, 0x80)),
            1 => None,
            look => self.skin.named(NAMES[look - 2]),
        };
        if let Some(color) = shades {
            let by = (index + 1) as f32 / (count + 1) as f32 * 1.4 - 0.7;
            return if by < 0. {
                color.mix(Color::BLACK, by.abs() * 0.7)
            } else {
                color.mix(Color::WHITE, (by * 1.5).min(0.8))
            };
        }
        let color = self
            .skin
            .named(NAMES[index % 6])
            .unwrap_or(Color::rgb(0x44, 0x72, 0xc4));
        // Those past the sixth are told apart by how dark they are.
        match index / 6 % 4 {
            0 => color,
            1 => color.mix(Color::BLACK, 0.4),
            2 => color.mix(Color::WHITE, 0.4),
            _ => color.mix(Color::BLACK, 0.2),
        }
    }

    fn groups(&self, plot: Node<'a>) -> Vec<Group<'a>> {
        let mut groups = Vec::new();
        let mut count = 0;
        for node in plot.kids() {
            let kind = match node.name() {
                "barChart" | "bar3DChart" => Kind::Bars,
                "lineChart" | "line3DChart" => Kind::Lines,
                "areaChart" | "area3DChart" => Kind::Areas,
                "pieChart" | "pie3DChart" | "ofPieChart" => Kind::Pie,
                "doughnutChart" => Kind::Ring,
                "scatterChart" => Kind::Scatter,
                "bubbleChart" => Kind::Bubbles,
                "radarChart" => Kind::Radar,
                "stockChart" => Kind::Stock,
                _ => continue,
            };
            let get = |name| node.child(name).and_then(|node| node.val());
            let number = |name| get(name).and_then(crate::xml::number);
            let stack = match get("grouping") {
                Some("stacked") => Stack::Sum,
                Some("percentStacked") => Stack::Share,
                _ => Stack::None,
            };
            let style = get("scatterStyle")
                .or(get("radarStyle"))
                .unwrap_or("marker");
            let has_markers = match kind {
                Kind::Lines => node.switch("marker").unwrap_or(false),
                Kind::Scatter | Kind::Radar => style.to_lowercase().contains("marker"),
                _ => false,
            };
            let axes: Vec<String> = node
                .all("axId")
                .filter_map(|axis| axis.val())
                .map(str::to_owned)
                .collect();
            let is_varied = node.switch("varyColors").unwrap_or(false);
            let sources: Vec<Node> = node.all("ser").take(256).collect();
            let is_alone = sources.len() == 1;
            let series = sources
                .iter()
                .map(|ser| {
                    let index = ser
                        .child("idx")
                        .and_then(|node| node.number("val"))
                        .map_or(count, |index| index.max(0.) as usize);
                    count += 1;
                    let mut series = self.series(*ser, kind, (index, sources.len()), has_markers);
                    let labels = ser.child("dLbls").or(node.child("dLbls"));
                    series.labels =
                        labels.filter(|labels| !labels.switch("delete").unwrap_or(false));
                    let is_each = matches!(kind, Kind::Pie | Kind::Ring)
                        || (is_varied && is_alone && kind == Kind::Bars);
                    if is_each && ser.child("spPr").and_then(|node| self.fill(node)).is_none() {
                        let all = series.values.len();
                        for index in 0..all {
                            series
                                .points
                                .entry(index)
                                .or_insert_with(|| Fill::Solid(self.accent(index, all)));
                        }
                    }
                    series
                })
                .collect();
            groups.push(Group {
                kind,
                stack,
                is_sideways: get("barDir") == Some("bar"),
                series,
                gap: number("gapWidth").unwrap_or(150.).clamp(0., 500.) / 100.,
                overlap: number("overlap")
                    .unwrap_or(if stack == Stack::None { 0. } else { 100. })
                    .clamp(-100., 100.)
                    / 100.,
                hole: number("holeSize").unwrap_or(50.).clamp(1., 90.) / 100.,
                start: number("firstSliceAng").unwrap_or(0.),
                along: axes.first().cloned(),
                up: axes.get(1).cloned(),
            });
        }
        groups
    }

    fn series(
        &self,
        ser: Node<'a>,
        kind: Kind,
        (index, count): (usize, usize),
        has_markers: bool,
    ) -> Series<'a> {
        let accent = self.accent(index, count);
        let properties = ser.child("spPr");
        let fill = properties.and_then(|node| self.fill(node));
        let is_line = matches!(
            kind,
            Kind::Lines | Kind::Scatter | Kind::Radar | Kind::Stock
        );
        let own_line = properties.and_then(|node| node.child("ln"));
        let says_line =
            own_line.is_some_and(|line| line.kids().any(|node| node.name().ends_with("Fill")));
        let line = match (own_line, is_line) {
            (Some(_), _) if says_line => properties.and_then(|node| self.stroke(node)),
            (Some(line), true) => Some(Stroke::plain(
                accent,
                line.number("w").map_or(3., |width| width / EMU),
            )),
            (None, true) if kind != Kind::Stock => Some(Stroke::plain(accent, 3.)),
            _ => None,
        };
        let color = line
            .as_ref()
            .map(|line| line.pen.color)
            .or_else(|| fill.as_ref()?.color())
            .unwrap_or(accent);
        let marker = is_line.then(|| {
            let node = ser.child("marker");
            let kind = node
                .and_then(|node| node.child("symbol"))
                .and_then(|node| node.val());
            let usual = ["diamond", "square", "triangle", "x", "star", "circle"][index % 6];
            let kind = match kind {
                Some("none") => return None,
                Some("auto") | None if !has_markers => return None,
                Some("auto") | None => usual,
                Some(kind) => kind,
            };
            Some(Marker {
                kind: kind.to_owned(),
                size: node
                    .and_then(|node| node.child("size"))
                    .and_then(|node| node.number("val"))
                    .unwrap_or(5.)
                    .clamp(2., 72.)
                    / 0.75,
                color: node
                    .and_then(|node| node.child("spPr"))
                    .and_then(|node| self.fill(node)?.color())
                    .unwrap_or(color),
            })
        });
        let categories = ser.child("cat").or(ser.child("xVal"));
        let values = ser.child("val").or(ser.child("yVal"));
        let code = |node: Option<Node>| {
            node?
                .deep("formatCode")
                .and_then(|node| node.text())
                .map(str::to_owned)
        };
        let format = code(categories).map(|code| Format::new(&code));
        let is_numbers = categories.is_some_and(|node| node.deep("numCache").is_some());
        Series {
            name: cached(ser.child("tx"))
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
            names: cached(categories)
                .into_iter()
                .map(|text| {
                    let text = text.unwrap_or_default();
                    match (&format, text.trim().parse::<f64>()) {
                        (Some(format), Ok(number)) if is_numbers => {
                            format.show(number, self.is_1904)
                        }
                        _ => text.to_owned(),
                    }
                })
                .collect(),
            xs: numbers(categories),
            values: numbers(values),
            sizes: numbers(ser.child("bubbleSize")),
            code: code(values).unwrap_or_else(|| "General".into()),
            fill: fill.or_else(|| (!is_line).then_some(Fill::Solid(accent))),
            line,
            points: ser
                .all("dPt")
                .filter_map(|point| {
                    let index = point.child("idx")?.number("val")? as usize;
                    Some((index, self.fill(point.child("spPr")?)?))
                })
                .collect(),
            marker: marker.flatten(),
            is_smooth: ser.switch("smooth").unwrap_or(false),
            labels: None,
        }
    }

    /// Draws the legend and gives back the room it leaves.
    fn legend(&mut self, node: Node<'a>, groups: &[Group<'a>], rect: Rect, room: Rect) -> Rect {
        let style = self.style(text_look(node).as_slice(), 1., false);
        let hidden: Vec<usize> = node
            .all("legendEntry")
            .filter(|entry| entry.switch("delete").unwrap_or(false))
            .filter_map(|entry| Some(entry.child("idx")?.number("val")? as usize))
            .collect();
        let mut entries: Vec<Entry> = Vec::new();
        for group in groups {
            if matches!(group.kind, Kind::Pie | Kind::Ring) {
                let Some(series) = group.series.first() else {
                    continue;
                };
                for (index, name) in series.names.iter().enumerate().take(60) {
                    let fill = series.points.get(&index).or(series.fill.as_ref()).cloned();
                    entries.push(Entry {
                        label: self.label(name, &style),
                        fill,
                        line: None,
                        marker: None,
                    });
                }
                continue;
            }
            for series in group.series.iter().take(60) {
                let is_line = matches!(
                    group.kind,
                    Kind::Lines | Kind::Scatter | Kind::Radar | Kind::Stock
                );
                entries.push(Entry {
                    label: self.label(&series.name, &style),
                    fill: series.fill.clone().filter(|_| !is_line),
                    line: series.line.clone().filter(|_| is_line),
                    marker: series.marker.clone(),
                });
            }
        }
        let mut index = 0;
        entries.retain(|_| {
            index += 1;
            !hidden.contains(&(index - 1))
        });
        // Bars side by side are named as they stand, from the top.
        if let [group] = groups
            && group.is_sideways
            && group.stack == Stack::None
        {
            entries.reverse();
        }
        if entries.is_empty() {
            return room;
        }
        let place = node
            .child("legendPos")
            .and_then(|node| node.val())
            .unwrap_or("r");
        let has_lines = entries.iter().any(|entry| entry.line.is_some());
        let key = if has_lines { 24. } else { style.size * 0.6 };
        let (gap, between) = (5., 14.);
        let height = entries
            .iter()
            .map(|entry| entry.label.height)
            .fold(0., f32::max)
            + 3.;
        let widest = entries
            .iter()
            .map(|entry| entry.label.width)
            .fold(0., f32::max);
        let is_across = matches!(place, "t" | "b");
        let given = manual(node);
        // Rows of entries, or one under another.
        let width = given.map_or(
            room.w,
            |[_, _, w, _]| if w > 0. { w * rect.w } else { room.w },
        );
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0.;
        for (index, entry) in entries.iter().enumerate() {
            let needed = key + gap + entry.label.width + between;
            let is_full = if is_across {
                used + needed - between > width
            } else {
                true
            };
            if is_full && rows.last().is_some_and(|row| !row.is_empty()) {
                rows.push(Vec::new());
                used = 0.;
            }
            used += needed;
            if let Some(row) = rows.last_mut() {
                row.push(index);
            }
        }
        let row_width = |row: &[usize]| {
            row.iter()
                .map(|index| key + gap + entries[*index].label.width + between)
                .sum::<f32>()
                - between
        };
        let tall = (rows.len() as f32 * height).min(room.h);
        let wide = if is_across {
            rows.iter().map(|row| row_width(row)).fold(0., f32::max)
        } else {
            (key + gap + widest).min(room.w * 0.5)
        };
        let mut area = match place {
            "t" => Rect::new(room.x + (room.w - wide) / 2., room.y, wide, tall),
            "b" => Rect::new(
                room.x + (room.w - wide) / 2.,
                room.bottom() - tall,
                wide,
                tall,
            ),
            "l" => Rect::new(room.x, room.y + (room.h - tall) / 2., wide, tall),
            "tr" => Rect::new(room.right() - wide, room.y, wide, tall),
            _ => Rect::new(
                room.right() - wide,
                room.y + (room.h - tall) / 2.,
                wide,
                tall,
            ),
        };
        if let Some([left, top, _, _]) = given {
            (area.x, area.y) = (rect.x + left * rect.w, rect.y + top * rect.h);
        }
        for (at, row) in rows.iter().enumerate() {
            let y = area.y + (at as f32 + 0.5) * height;
            if y > rect.bottom() {
                break;
            }
            let mut x = if is_across {
                area.x + (area.w - row_width(row)) / 2.
            } else {
                area.x
            };
            for index in row {
                let Entry {
                    label,
                    fill,
                    line,
                    marker,
                } = &entries[*index];
                if let Some(line) = line {
                    let mut line = line.clone();
                    line.pen.width = line.pen.width.min(4.);
                    line.along(Outline::line(&[(x, y), (x + key, y)]), &mut self.items);
                }
                if let Some(marker) = marker {
                    self.mark(marker, (x + key / 2., y));
                }
                if let Some(fill) = fill {
                    let side = style.size * 0.6;
                    let square = Rect::new(x + (key - side) / 2., y - side / 2., side, side);
                    self.items.extend(fill.over(Outline::rect(square), square));
                }
                let items = page::shift(self.drawn(label), x + key + gap, y - label.height / 2.);
                self.items.extend(items);
                x += key + gap + label.width + between;
            }
        }
        if node.switch("overlay").unwrap_or(false) {
            return room;
        }
        match place {
            "t" => room.inset([0., tall + 8., 0., 0.]),
            "b" => room.inset([0., 0., 0., tall + 8.]),
            "l" => room.inset([wide + 10., 0., 0., 0.]),
            _ => room.inset([0., 0., wide + 10., 0.]),
        }
    }

    fn mark(&mut self, marker: &Marker, (x, y): Spot) {
        let half = marker.size / 2.;
        let box_ = Rect::new(x - half, y - half, marker.size, marker.size);
        let cross = |spots: &[(Spot, Spot)]| {
            let mut outline = Outline::default();
            for (from, to) in spots {
                outline.0.push(Step::Move(*from));
                outline.0.push(Step::Line(*to));
            }
            outline
        };
        let outline = match marker.kind.as_str() {
            "square" => Outline::rect(box_),
            "diamond" => {
                Outline::polygon(&[(x, y - half), (x + half, y), (x, y + half), (x - half, y)])
            }
            "triangle" => {
                Outline::polygon(&[(x, y - half), (x + half, y + half), (x - half, y + half)])
            }
            "dash" => Outline::rect(Rect::new(x - half, y - 1., marker.size, 2.)),
            "x" | "star" | "plus" => {
                let mut arms = Vec::new();
                if marker.kind != "plus" {
                    arms.push(((x - half, y - half), (x + half, y + half)));
                    arms.push(((x - half, y + half), (x + half, y - half)));
                }
                if marker.kind != "x" {
                    arms.push(((x, y - half), (x, y + half)));
                }
                if marker.kind == "plus" {
                    arms.push(((x - half, y), (x + half, y)));
                }
                Stroke::plain(marker.color, 1.4).along(cross(&arms), &mut self.items);
                return;
            }
            _ => Outline::ellipse(box_),
        };
        self.items
            .push(Item::Shape(Arc::new(outline), marker.color));
    }

    fn plot(&mut self, node: Node<'a>, groups: Vec<Group<'a>>, rect: Rect, room: Rect) {
        let given = manual(node).map(|[x, y, w, h]| {
            Rect::new(
                rect.x + x * rect.w,
                rect.y + y * rect.h,
                w * rect.w,
                h * rect.h,
            )
        });
        let is_inner = node
            .at(&["layout", "manualLayout", "layoutTarget"])
            .and_then(|node| node.val())
            == Some("inner");
        let backdrop = node.child("spPr");
        if groups
            .iter()
            .any(|group| matches!(group.kind, Kind::Pie | Kind::Ring))
        {
            let area = given.unwrap_or(room);
            for group in &groups {
                self.pie(group, area);
            }
            return;
        }
        let Some(first) = groups.first() else {
            return;
        };
        if first.kind == Kind::Radar {
            self.radar(first, given.unwrap_or(room), node);
            return;
        }

        let mut axes: Vec<Axis> = node
            .kids()
            .filter(|node| matches!(node.name(), "catAx" | "valAx" | "dateAx"))
            .map(|node| self.axis(node, &groups))
            .collect();
        let is_sideways = groups.iter().any(|group| group.is_sideways);
        let names = groups
            .iter()
            .flat_map(|group| &group.series)
            .map(|series| series.names.as_slice())
            .max_by_key(|names| names.len())
            .unwrap_or_default()
            .to_vec();
        let count = groups
            .iter()
            .flat_map(|group| &group.series)
            .map(|series| series.values.len())
            .max()
            .unwrap_or(0)
            .max(names.len())
            .max(1);

        // Room for the numbers and names along the sides comes off first.
        let outer = given.filter(|_| !is_inner).unwrap_or(room);
        let mut area = given.unwrap_or(outer);
        let mut sides: Vec<(usize, bool, Vec<Label>, f32)> = Vec::new();
        let mut taken = [0f32; 4];
        for axis in &axes {
            let style = self.style(text_look(axis.node).as_slice(), 1., false);
            // Whether it runs up the side rather than along the bottom.
            let is_upright = axis_is_upright(axis, &groups, is_sideways);
            let mut deep = 0f32;
            let mut labels = Vec::new();
            if !axis.is_hidden {
                if axis.has_labels {
                    let words: Vec<String> = if axis.is_values {
                        let format = Format::new(axis.format.as_deref().unwrap_or("General"));
                        axis.ticks()
                            .into_iter()
                            .map(|tick| format.show(tidy(tick, axis.step), self.is_1904))
                            .collect()
                    } else {
                        (0..count)
                            .map(|at| {
                                names
                                    .get(at)
                                    .cloned()
                                    .unwrap_or_else(|| (at + 1).to_string())
                            })
                            .collect()
                    };
                    labels = words
                        .iter()
                        .take(4_000)
                        .map(|words| self.label(words, &style))
                        .collect();
                    let widest = labels.iter().map(|label| label.width).fold(0., f32::max);
                    let height = labels.iter().map(|label| label.height).fold(0., f32::max);
                    deep = if is_upright {
                        widest.min(outer.w * 0.4) + 8.
                    } else if axis.is_values {
                        height + 6.
                    } else {
                        let slot = outer.w * 0.85 / count as f32;
                        let lines = if widest > slot { 2.2 } else { 1. };
                        if widest > slot * 2. {
                            // Turned to fit.
                            (widest * 0.72 + height).min(outer.h * 0.4) + 6.
                        } else {
                            height * lines + 6.
                        }
                    };
                }
                if axis.node.child("title").is_some() {
                    deep += self
                        .title_style(axis.node.child("title").unwrap_or(axis.node), 1.)
                        .size
                        * 1.6;
                }
            }
            let side = match (is_upright, axis.is_far) {
                (true, false) => 0,
                (true, true) => 2,
                (false, true) => 1,
                (false, false) => 3,
            };
            taken[side] += deep;
            sides.push((side, is_upright, labels, deep));
        }
        if given.is_none() || !is_inner {
            area = area.inset([
                taken[0].max(4.),
                taken[1].max(6.),
                taken[2].max(6.),
                taken[3].max(4.),
            ]);
        }
        if area.w < 4. || area.h < 4. {
            return;
        }
        // Steps are as close as leaves room for their numbers.
        for (axis, (_, is_upright, labels, _)) in axes.iter_mut().zip(&mut sides) {
            if !axis.is_values || axis.base.is_some() || axis.node.child("majorUnit").is_some() {
                continue;
            }
            let length = if *is_upright { area.h } else { area.w };
            let mut last = 0.;
            for _ in 0..4 {
                let needed = labels
                    .iter()
                    .map(|label| {
                        if *is_upright {
                            label.height * 2.3
                        } else {
                            (label.width + 36.).max(label.height * 2.8)
                        }
                    })
                    .fold(1., f32::max);
                let step = round_step((axis.span.1 - axis.span.0) * f64::from(needed / length));
                if step <= last {
                    break;
                }
                last = step;
                axis.count_by(step);
                let style = self.style(text_look(axis.node).as_slice(), 1., false);
                let format = Format::new(axis.format.as_deref().unwrap_or("General"));
                *labels = axis
                    .ticks()
                    .into_iter()
                    .map(|tick| {
                        self.label(&format.show(tidy(tick, axis.step), self.is_1904), &style)
                    })
                    .collect();
            }
        }

        if let Some(fill) = backdrop.and_then(|node| self.fill(node)) {
            self.items.extend(fill.over(Outline::rect(area), area));
        }
        for (axis, (_, is_upright, ..)) in axes.iter().zip(&sides) {
            self.grid(axis, *is_upright, area, count);
        }
        for group in &groups {
            let find = |id: &Option<String>| axes.iter().find(|axis| Some(&axis.id) == id.as_ref());
            let up = find(&group.up)
                .filter(|axis| axis.is_values)
                .or_else(|| axes.iter().rfind(|axis| axis.is_values));
            let along = find(&group.along).or_else(|| axes.first());
            if let (Some(along), Some(up)) = (along, up) {
                self.group(group, along, up, area, count);
            }
        }
        if let Some(line) = backdrop.and_then(|node| self.stroke(node)) {
            line.along(Outline::rect(area), &mut self.items);
        }
        for (axis, (side, is_upright, labels, deep)) in axes.iter().zip(&sides) {
            if !axis.is_hidden {
                self.side(axis, *side, *is_upright, labels, *deep, area, &axes);
            }
        }
    }

    fn axis(&self, node: Node<'a>, groups: &[Group<'a>]) -> Axis<'a> {
        let get = |name| node.child(name).and_then(|node| node.val());
        let id = get("axId").unwrap_or_default().to_owned();
        let is_values = node.name() == "valAx";
        let scaling = node.child("scaling");
        let limit = |name| {
            scaling
                .and_then(|node| node.child(name))
                .and_then(|node| node.val())
                .and_then(|text| text.trim().parse::<f64>().ok())
                .filter(|value| value.is_finite())
        };
        let mut axis = Axis {
            node,
            id,
            is_values,
            is_hidden: node.switch("delete").unwrap_or(false),
            is_reversed: scaling
                .and_then(|node| node.child("orientation"))
                .and_then(|node| node.val())
                == Some("maxMin"),
            is_far: matches!(get("axPos"), Some("r" | "t")),
            low: 0.,
            high: 1.,
            step: 1.,
            span: (0., 1.),
            base: limit("logBase").filter(|base| *base > 1.),
            format: node.child("numFmt").and_then(|format| {
                let is_linked = format.attr("sourceLinked").is_some_and(is_true);
                format
                    .attr("formatCode")
                    .filter(|code| !is_linked || *code != "General")
                    .map(str::to_owned)
            }),
            has_labels: get("tickLblPos") != Some("none"),
        };
        if !is_values {
            return axis;
        }
        let mut is_share = false;
        let mut has_bars = false;
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for group in groups {
            let is_along = group.along.as_ref() == Some(&axis.id)
                && matches!(group.kind, Kind::Scatter | Kind::Bubbles);
            let is_up = group.up.as_ref() == Some(&axis.id);
            if !is_along && !is_up {
                continue;
            }
            has_bars |= is_up && matches!(group.kind, Kind::Bars | Kind::Areas);
            is_share |= is_up && group.stack == Stack::Share;
            if axis.format.is_none() {
                axis.format = group.series.first().map(|series| {
                    if is_share {
                        "0%".to_owned()
                    } else if is_along {
                        "General".to_owned()
                    } else {
                        series.code.clone()
                    }
                });
            }
            if is_along {
                for value in group.series.iter().flat_map(|series| &series.xs).flatten() {
                    low = low.min(*value);
                    high = high.max(*value);
                }
                if group
                    .series
                    .iter()
                    .all(|series| series.xs.iter().flatten().count() == 0)
                {
                    let count = group.series.iter().map(|series| series.values.len()).max();
                    (low, high) = (1., count.unwrap_or(1) as f64);
                }
                continue;
            }
            for (from, to) in stacked(group).into_iter().flatten().flatten() {
                low = low.min(from.min(to));
                high = high.max(from.max(to));
            }
        }
        if low > high {
            (low, high) = (0., 1.);
        }
        if let Some(base) = axis.base {
            let edge = |value: f64, up: bool| {
                let power = value.max(1e-9).log(base);
                base.powf(if up { power.ceil() } else { power.floor() })
            };
            axis.low = limit("min")
                .filter(|low| *low > 0.)
                .unwrap_or(edge(low, false));
            axis.high = limit("max")
                .unwrap_or(edge(high, true))
                .max(axis.low * base);
            return axis;
        }
        let (given_low, given_high) = (limit("min"), limit("max"));
        // Nothing is in view unless it is a good way off.
        if low > 0. && (has_bars || low < high * 5. / 6.) {
            low = 0.;
        }
        if high < 0. && (has_bars || high > low * 5. / 6.) {
            high = 0.;
        }
        if high - low <= 0. {
            high = low + if low == 0. { 1. } else { low.abs() };
        }
        let (from, to) = (given_low.unwrap_or(low), given_high.unwrap_or(high));
        // Room above the highest, except where all is a share of one.
        let over = if is_share { 0. } else { (high - low) * 0.05 };
        axis.span = (
            given_low.unwrap_or(if low < 0. { low - over } else { low }),
            given_high.unwrap_or(if high > 0. { high + over } else { 0. }),
        );
        let usual = round_step((to - from).abs() / 6.5);
        axis.count_by(
            get("majorUnit")
                .and_then(|text| text.trim().parse::<f64>().ok())
                .filter(|step| *step > 0. && (to - from).abs() / step < 200.)
                .unwrap_or(usual),
        );
        axis
    }

    /// The lines across the plot at each step.
    fn grid(&mut self, axis: &Axis<'a>, is_upright: bool, area: Rect, count: usize) {
        let Some(node) = axis.node.child("majorGridlines") else {
            return;
        };
        let line = match node.child("spPr") {
            Some(properties) if properties.child("ln").is_some() => self.stroke(properties),
            _ => Some(Stroke::plain(LINE, 1.)),
        };
        let Some(line) = line else {
            return;
        };
        let places: Vec<f32> = if axis.is_values {
            axis.ticks().into_iter().map(|tick| axis.at(tick)).collect()
        } else {
            (0..=count).map(|at| at as f32 / count as f32).collect()
        };
        for place in places {
            let ends = if is_upright {
                let y = area.bottom() - place * area.h;
                [(area.x, y), (area.right(), y)]
            } else {
                let x = area.x + place * area.w;
                [(x, area.y), (x, area.bottom())]
            };
            line.along(Outline::line(&ends), &mut self.items);
        }
    }

    /// An axis itself: its line, numbers or names, and title.
    #[allow(clippy::too_many_arguments)]
    fn side(
        &mut self,
        axis: &Axis<'a>,
        side: usize,
        is_upright: bool,
        labels: &[Label],
        deep: f32,
        area: Rect,
        axes: &[Axis<'a>],
    ) {
        // Where the other axis is nothing, unless the numbers are told to
        // keep to the edge.
        let other = axes.iter().find(|other| {
            other.is_values
                && axis.node.child("crossAx").and_then(|node| node.val()) == Some(other.id.as_str())
        });
        let is_low = axis.node.child("tickLblPos").and_then(|node| node.val()) == Some("low");
        let zero = other
            .filter(|other| !axis.is_far && other.base.is_none())
            .map(|other| other.at(0f64.clamp(other.low, other.high)));
        let edge = match side {
            0 => area.x,
            1 => area.y,
            2 => area.right(),
            _ => area.bottom(),
        };
        let base = match (side, zero) {
            (0, Some(zero)) => area.x + zero * area.w,
            (3, Some(zero)) => area.bottom() - zero * area.h,
            _ => edge,
        };
        let properties = axis.node.child("spPr");
        let line = match properties.filter(|node| node.child("ln").is_some()) {
            Some(properties) => self.stroke(properties),
            None => Some(Stroke::plain(LINE, 1.)),
        };
        if let Some(line) = &line {
            let ends = if is_upright {
                [(base, area.y), (base, area.bottom())]
            } else {
                [(area.x, base), (area.right(), base)]
            };
            line.along(Outline::line(&ends), &mut self.items);
        }

        let from = if is_low { edge } else { base };
        let out = if matches!(side, 0 | 1) { -1. } else { 1. };
        let count = labels.len().max(1);
        let is_on_edge = count > 1
            && other.is_some_and(|other| {
                other.node.child("crossBetween").and_then(|node| node.val()) == Some("midCat")
            });
        let places: Vec<f32> = if axis.is_values {
            axis.ticks().into_iter().map(|tick| axis.at(tick)).collect()
        } else {
            (0..count)
                .map(|at| {
                    let place = if is_on_edge {
                        at as f32 / (count - 1) as f32
                    } else {
                        (at as f32 + 0.5) / count as f32
                    };
                    if axis.is_reversed { 1. - place } else { place }
                })
                .collect()
        };
        // Names stand between the marks, unless the plot starts on one.
        let marks: Vec<f32> = if axis.is_values || is_on_edge {
            places.clone()
        } else {
            (0..=count).map(|at| at as f32 / count as f32).collect()
        };
        let (inward, outward) = match axis.node.child("majorTickMark").and_then(|node| node.val()) {
            Some("none") => (0., 0.),
            Some("in") => (4., 0.),
            Some("out") => (0., 4.),
            _ => (4., 4.),
        };
        if let Some(line) = &line
            && inward + outward > 0.
            && marks.len() < 200
        {
            for mark in marks {
                let ends = if is_upright {
                    let y = area.bottom() - mark * area.h;
                    [(base - out * inward, y), (base + out * outward, y)]
                } else {
                    let x = area.x + mark * area.w;
                    [(x, base - out * inward), (x, base + out * outward)]
                };
                line.along(Outline::line(&ends), &mut self.items);
            }
        }
        if is_upright {
            let height = labels.first().map_or(1., |label| label.height);
            let skip = ((count as f32 * height / area.h).ceil() as usize).max(1);
            let skip = if axis.is_values { 1 } else { skip };
            for (label, place) in labels.iter().zip(&places).step_by(skip) {
                let y = area.bottom() - place * area.h;
                let side = if out < 0. { 1. } else { 0. };
                self.put(label, (from + out * 6., y), side);
            }
        } else {
            let slot = area.w / count as f32;
            let widest = labels.iter().map(|label| label.width).fold(0., f32::max);
            let height = labels.first().map_or(1., |label| label.height);
            let style = self.style(text_look(axis.node).as_slice(), 1., false);
            let asked = axis
                .node
                .at(&["txPr", "bodyPr"])
                .and_then(|node| node.number("rot"))
                .map(|angle| angle / 60_000.)
                .filter(|angle| angle.abs() <= 90. && *angle != 0.);
            let is_turned = asked.is_some() || (!axis.is_values && widest > slot * 2.);
            let skip = axis
                .node
                .child("tickLblSkip")
                .and_then(|node| node.number("val"))
                .map_or(1, |skip| skip.max(1.) as usize);
            let least = if is_turned { height } else { height * 1.5 };
            let skip = if axis.is_values {
                1
            } else {
                skip.max((least / slot).ceil() as usize)
            };
            for (label, place) in labels.iter().zip(&places).step_by(skip) {
                let x = area.x + place * area.w;
                let y = from + out * (4. + height / 2.);
                if is_turned {
                    let degrees = asked.unwrap_or(-45.);
                    let side = if degrees < 0. { 1. } else { 0. };
                    self.put_turned(label, (x, y), side, degrees);
                } else if !axis.is_values && label.width > slot * skip as f32 {
                    for (line, label) in self
                        .wrapped(&label.words, &style, slot * skip as f32)
                        .iter()
                        .take(3)
                        .enumerate()
                    {
                        self.put(label, (x, y + line as f32 * height), 0.5);
                    }
                } else {
                    self.put(label, (x, y), 0.5);
                }
            }
        }

        if let Some(title) = axis.node.child("title") {
            let words = self.words(title);
            let style = self.title_style(title, 1.);
            let label = self.label(&words, &style);
            let far = edge + out * (deep - style.size * 0.7);
            if is_upright {
                let degrees = title
                    .at(&["tx", "rich", "bodyPr"])
                    .and_then(|node| node.number("rot"))
                    .map_or(-90., |angle| angle / 60_000.);
                self.put_turned(&label, (far, area.y + area.h / 2.), 0.5, degrees);
            } else {
                self.put(&label, (area.x + area.w / 2., far), 0.5);
            }
        }
    }

    fn group(
        &mut self,
        group: &Group<'a>,
        along: &Axis<'a>,
        up: &Axis<'a>,
        area: Rect,
        count: usize,
    ) {
        let spot = |place: f32, height: f32| {
            if group.is_sideways {
                (area.x + height * area.w, area.bottom() - place * area.h)
            } else {
                (area.x + place * area.w, area.bottom() - height * area.h)
            }
        };
        let place = |at: f32| {
            let place = at / count as f32;
            if along.is_reversed { 1. - place } else { place }
        };
        let is_on_edge = up.node.child("crossBetween").and_then(|node| node.val())
            == Some("midCat")
            && count > 1;
        let middle = |at: usize| {
            if is_on_edge {
                let place = at as f32 / (count - 1) as f32;
                if along.is_reversed { 1. - place } else { place }
            } else {
                place(at as f32 + 0.5)
            }
        };
        let ranges = stacked(group);
        let mut labels = Vec::new();
        match group.kind {
            Kind::Bars => {
                let side_by_side = if group.stack == Stack::None {
                    group.series.len().max(1) as f32
                } else {
                    1.
                };
                let overlap = if group.stack == Stack::None {
                    group.overlap
                } else {
                    0.
                };
                let width = 1. / (side_by_side - (side_by_side - 1.) * overlap + group.gap);
                for (index, (series, ranges)) in group.series.iter().zip(&ranges).enumerate() {
                    let step = if group.stack == Stack::None {
                        index as f32 * width * (1. - overlap)
                    } else {
                        0.
                    };
                    for (at, range) in ranges.iter().enumerate() {
                        let Some((from, to)) = *range else {
                            continue;
                        };
                        let start = at as f32 + group.gap * width / 2. + step;
                        let one = spot(place(start), up.at(from.clamp(up.low, up.high)));
                        let two = spot(place(start + width), up.at(to.clamp(up.low, up.high)));
                        let bar = page::bounds_of([one, two]);
                        let fill = series.points.get(&at).or(series.fill.as_ref());
                        if let Some(fill) = fill {
                            self.items.extend(fill.over(Outline::rect(bar), bar));
                        }
                        if let Some(line) = &series.line {
                            line.along(Outline::rect(bar), &mut self.items);
                        }
                        labels.push((index, at, bar, to < from));
                    }
                }
            }
            Kind::Areas => {
                for (series, ranges) in group.series.iter().zip(&ranges) {
                    let points: Vec<(usize, f64, f64)> = ranges
                        .iter()
                        .enumerate()
                        .filter_map(|(at, range)| range.map(|(from, to)| (at, from, to)))
                        .collect();
                    let edge = |high: bool| {
                        points
                            .iter()
                            .map(|(at, from, to)| {
                                spot(middle(*at), up.at(if high { *to } else { *from }))
                            })
                            .collect::<Vec<Spot>>()
                    };
                    let mut spots = edge(true);
                    spots.extend(edge(false).into_iter().rev());
                    if spots.len() < 4 {
                        continue;
                    }
                    let outline = Outline::polygon(&spots);
                    if let Some(fill) = &series.fill {
                        self.items
                            .extend(fill.over(outline.clone(), outline.bounds()));
                    }
                    if let Some(line) = &series.line {
                        line.along(outline, &mut self.items);
                    }
                }
            }
            Kind::Lines | Kind::Stock => {
                if group.kind == Kind::Stock {
                    self.stock(group, &middle, up, area);
                }
                for (index, (series, ranges)) in group.series.iter().zip(&ranges).enumerate() {
                    let spots: Vec<Option<Spot>> = ranges
                        .iter()
                        .enumerate()
                        .map(|(at, range)| range.map(|(_, to)| spot(middle(at), up.at(to))))
                        .collect();
                    self.run(series, &spots);
                    for (at, spot) in spots.iter().enumerate() {
                        if let Some((x, y)) = spot {
                            labels.push((index, at, Rect::new(x - 1., y - 6., 2., 4.), false));
                        }
                    }
                }
            }
            Kind::Scatter | Kind::Bubbles => {
                let largest = group
                    .series
                    .iter()
                    .flat_map(|series| &series.sizes)
                    .flatten()
                    .fold(0f64, |most, size| most.max(size.abs()));
                for (index, series) in group.series.iter().enumerate() {
                    let spots: Vec<Option<Spot>> = series
                        .values
                        .iter()
                        .enumerate()
                        .map(|(at, value)| {
                            let x = match series.xs.get(at) {
                                Some(x) => (*x)?,
                                None if series.xs.is_empty() => (at + 1) as f64,
                                None => return None,
                            };
                            let across = if along.is_values {
                                along.at(x)
                            } else {
                                middle(at)
                            };
                            Some(spot(across, up.at((*value)?)))
                        })
                        .collect();
                    if group.kind == Kind::Bubbles {
                        let most = area.w.min(area.h) * 0.125;
                        for (at, spot) in spots.iter().enumerate() {
                            let size = series.sizes.get(at).copied().flatten().unwrap_or(0.);
                            let (Some((x, y)), true) = (spot, largest > 0. && size > 0.) else {
                                continue;
                            };
                            let radius = most * (size / largest).sqrt() as f32;
                            let circle =
                                Rect::new(x - radius, y - radius, radius * 2., radius * 2.);
                            let fill = series.points.get(&at).or(series.fill.as_ref());
                            if let Some(fill) = fill {
                                self.items
                                    .extend(fill.over(Outline::ellipse(circle), circle));
                            }
                            if let Some(line) = &series.line {
                                line.along(Outline::ellipse(circle), &mut self.items);
                            }
                        }
                    } else {
                        self.run(series, &spots);
                    }
                    for (at, spot) in spots.iter().enumerate() {
                        if let Some((x, y)) = spot {
                            labels.push((index, at, Rect::new(x - 1., y - 6., 2., 4.), false));
                        }
                    }
                }
            }
            _ => {}
        }
        for (index, at, rect, is_down) in labels.into_iter().take(2_000) {
            let series = &group.series[index];
            self.point_label(group, series, at, rect, is_down);
        }
    }

    /// The lines between highest and lowest, and boxes from open to close.
    fn stock(
        &mut self,
        group: &Group<'a>,
        middle: &dyn Fn(usize) -> f32,
        up: &Axis<'a>,
        area: Rect,
    ) {
        let count = group
            .series
            .iter()
            .map(|series| series.values.len())
            .max()
            .unwrap_or(0);
        let line = Stroke::plain(self.skin.named("tx1").unwrap_or(Color::BLACK), 1.);
        for at in 0..count {
            let values: Vec<f64> = group
                .series
                .iter()
                .filter_map(|series| series.values.get(at).copied().flatten())
                .collect();
            let (Some(first), Some(last)) = (values.first(), values.last()) else {
                continue;
            };
            let x = area.x + middle(at) * area.w;
            let y = |value: f64| area.bottom() - up.at(value) * area.h;
            let high = values.iter().copied().fold(f64::MIN, f64::max);
            let low = values.iter().copied().fold(f64::MAX, f64::min);
            line.along(Outline::line(&[(x, y(low)), (x, y(high))]), &mut self.items);
            if values.len() >= 4 {
                let half = (area.w / count as f32 * 0.25).min(8.);
                let body = page::bounds_of([(x - half, y(*first)), (x + half, y(*last))]);
                let color = if last >= first {
                    Color::WHITE
                } else {
                    Color::BLACK
                };
                self.items.push(Item::Fill(body, color));
                line.along(Outline::rect(body), &mut self.items);
            }
        }
    }

    /// A line through points, broken where there are none, and their marks.
    fn run(&mut self, series: &Series<'a>, spots: &[Option<Spot>]) {
        if let Some(line) = &series.line {
            for part in spots.split(Option::is_none) {
                let part: Vec<Spot> = part.iter().flatten().copied().collect();
                if part.len() < 2 {
                    continue;
                }
                let outline = if series.is_smooth {
                    smooth(&part)
                } else {
                    Outline::line(&part)
                };
                let mut line = line.clone();
                line.pen.round = line.pen.dash.is_empty();
                line.along(outline, &mut self.items);
            }
        }
        if let Some(marker) = &series.marker {
            for spot in spots.iter().flatten() {
                self.mark(marker, *spot);
            }
        }
    }

    /// What a series' labels say of a point, if they say anything.
    fn point_words(
        &self,
        series: &Series<'a>,
        at: usize,
        share: Option<f64>,
    ) -> Option<(String, Node<'a>)> {
        let labels = series.labels?;
        let own = labels.all("dLbl").find(|label| {
            label.child("idx").and_then(|node| node.number("val")) == Some(at as f32)
        });
        if own.is_some_and(|own| own.switch("delete").unwrap_or(false)) {
            return None;
        }
        let source = own.unwrap_or(labels);
        if let Some(rich) = source.at(&["tx", "rich"]) {
            return Some((rich.words(), labels));
        }
        let shows = |name| source.switch(name).unwrap_or(false);
        let mut parts = Vec::new();
        if shows("showSerName") {
            parts.push(series.name.clone());
        }
        if shows("showCatName") {
            parts.extend(series.names.get(at).cloned());
        }
        let code = source
            .child("numFmt")
            .or(labels.child("numFmt"))
            .filter(|node| !node.attr("sourceLinked").is_some_and(is_true))
            .and_then(|node| node.attr("formatCode"));
        if shows("showVal") {
            let value = series.values.get(at).copied().flatten()?;
            let format = Format::new(
                code.filter(|_| !shows("showPercent"))
                    .unwrap_or(&series.code),
            );
            parts.push(format.show(value, self.is_1904));
        }
        if let Some(share) = share.filter(|_| shows("showPercent")) {
            parts.push(Format::new(code.unwrap_or("0%")).show(share, false));
        }
        if parts.is_empty() {
            return None;
        }
        let between = source
            .child("separator")
            .and_then(|node| node.text())
            .unwrap_or("; ");
        Some((parts.join(between), labels))
    }

    fn point_label(
        &mut self,
        group: &Group<'a>,
        series: &Series<'a>,
        at: usize,
        rect: Rect,
        is_down: bool,
    ) {
        let Some((words, node)) = self.point_words(series, at, None) else {
            return;
        };
        let style = self.style(text_look(node).as_slice(), 1., false);
        let label = self.label(&words, &style);
        let place = node.child("dLblPos").and_then(|node| node.val());
        let (x, y) = rect.center();
        if group.kind == Kind::Bars {
            let place = place.unwrap_or(if group.stack == Stack::None {
                "outEnd"
            } else {
                "ctr"
            });
            let half = if group.is_sideways {
                label.width / 2.
            } else {
                label.height / 2.
            } + 2.;
            let side = if is_down { -1. } else { 1. };
            if group.is_sideways {
                let (base, end) = if is_down {
                    (rect.right(), rect.x)
                } else {
                    (rect.x, rect.right())
                };
                let x = match place {
                    "outEnd" => end + side * half,
                    "inEnd" => end - side * half,
                    "inBase" => base + side * half,
                    _ => x,
                };
                self.put(&label, (x, y), 0.5);
            } else {
                let (base, end) = if is_down {
                    (rect.y, rect.bottom())
                } else {
                    (rect.bottom(), rect.y)
                };
                let y = match place {
                    "outEnd" => end - side * half,
                    "inEnd" => end + side * half,
                    "inBase" => base - side * half,
                    _ => y,
                };
                self.put(&label, (x, y), 0.5);
            }
            return;
        }
        // The spot itself is just under the small box around it.
        let spot = (x, rect.y + 6.);
        match place.unwrap_or("r") {
            "t" => self.put(&label, (x, spot.1 - label.height * 0.7), 0.5),
            "b" => self.put(&label, (x, spot.1 + label.height * 0.7), 0.5),
            "l" => self.put(&label, (x - 6., spot.1), 1.),
            "ctr" => self.put(&label, spot, 0.5),
            _ => self.put(&label, (x + 6., spot.1), 0.),
        }
    }

    fn pie(&mut self, group: &Group<'a>, area: Rect) {
        let has_outside = group.series.iter().any(|series| {
            series.labels.is_some_and(|labels| {
                matches!(
                    labels.child("dLblPos").and_then(|node| node.val()),
                    Some("outEnd" | "bestFit")
                )
            })
        });
        let margin = if has_outside { 0.82 } else { 0.96 };
        let radius = area.w.min(area.h) / 2. * margin;
        let (x, y) = area.center();
        let rings = group.series.len().max(1) as f32;
        let shown = if group.kind == Kind::Pie {
            1
        } else {
            group.series.len()
        };
        for (index, series) in group.series.iter().take(shown).enumerate() {
            let total: f64 = series
                .values
                .iter()
                .flatten()
                .map(|value| value.abs())
                .sum();
            if total <= 0. {
                continue;
            }
            let (inner, outer) = if group.kind == Kind::Ring {
                let thick = radius * (1. - group.hole) / rings;
                let inner = radius * group.hole + thick * index as f32;
                (inner, inner + thick)
            } else {
                (0., radius)
            };
            let mut angle = group.start - 90.;
            let mut labels = Vec::new();
            for (at, value) in series.values.iter().enumerate() {
                let share = value.unwrap_or(0.).abs() / total;
                let sweep = share as f32 * 360.;
                if sweep <= 0. {
                    continue;
                }
                let spot = |radius: f32, angle: f32| {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    (x + radius * cos, y + radius * sin)
                };
                let mut outline = Outline::default();
                if inner > 0. {
                    outline.0.push(Step::Move(spot(inner, angle)));
                    outline.0.push(Step::Line(spot(outer, angle)));
                    outline.arc((outer, outer), angle, sweep);
                    outline.0.push(Step::Line(spot(inner, angle + sweep)));
                    outline.arc((inner, inner), angle + sweep, -sweep);
                } else {
                    outline.0.push(Step::Move((x, y)));
                    outline.0.push(Step::Line(spot(outer, angle)));
                    outline.arc((outer, outer), angle, sweep);
                }
                outline.0.push(Step::Close);
                let around = Rect::new(x - outer, y - outer, outer * 2., outer * 2.);
                if let Some(fill) = series.points.get(&at).or(series.fill.as_ref()) {
                    self.items.extend(fill.over(outline.clone(), around));
                }
                if let Some(line) = &series.line {
                    line.along(outline, &mut self.items);
                }
                labels.push((at, share, angle + sweep / 2.));
                angle += sweep;
            }
            for (at, share, angle) in labels {
                let Some((words, node)) = self.point_words(series, at, Some(share)) else {
                    continue;
                };
                let style = self.style(text_look(node).as_slice(), 1., false);
                let label = self.label(&words, &style);
                let (sin, cos) = angle.to_radians().sin_cos();
                let place = node.child("dLblPos").and_then(|node| node.val());
                let fits = share > 0.06 && label.width < outer * 0.8;
                let is_out = match place {
                    Some("outEnd") => true,
                    Some("bestFit") => !fits,
                    _ => false,
                };
                let away = if inner > 0. {
                    (inner + outer) / 2.
                } else if is_out {
                    outer + 4. + (label.width / 2. * cos.abs()) + (label.height / 2. * sin.abs())
                } else if place == Some("inEnd") {
                    outer * 0.8
                } else {
                    outer * 0.62
                };
                self.put(&label, (x + away * cos, y + away * sin), 0.5);
            }
        }
    }

    fn radar(&mut self, group: &Group<'a>, area: Rect, plot: Node<'a>) {
        let Some(axis) = plot
            .child("valAx")
            .map(|node| self.axis(node, std::slice::from_ref(group)))
        else {
            return;
        };
        let count = group
            .series
            .iter()
            .map(|series| series.values.len())
            .max()
            .unwrap_or(0);
        if count < 3 {
            return;
        }
        let style = self.style(
            plot.child("catAx").and_then(text_look).as_slice(),
            1.,
            false,
        );
        let radius = area.w.min(area.h) / 2. - style.size * 1.8;
        let (x, y) = area.center();
        let spot = |at: usize, part: f32| {
            let (sin, cos) = (at as f32 / count as f32 * 360.).to_radians().sin_cos();
            (x + radius * part * sin, y - radius * part * cos)
        };
        let ring =
            |part: f32| Outline::polygon(&(0..count).map(|at| spot(at, part)).collect::<Vec<_>>());
        let line = axis
            .node
            .at(&["majorGridlines", "spPr"])
            .and_then(|node| self.stroke(node))
            .unwrap_or_else(|| Stroke::plain(LINE, 1.));
        if axis.node.child("majorGridlines").is_some() {
            for tick in axis.ticks() {
                line.along(ring(axis.at(tick)), &mut self.items);
            }
        }
        if let Some(spoke) = axis.node.child("spPr").and_then(|node| self.stroke(node)) {
            for at in 0..count {
                spoke.along(Outline::line(&[(x, y), spot(at, 1.)]), &mut self.items);
            }
        }
        for series in &group.series {
            let spots: Vec<Spot> = series
                .values
                .iter()
                .enumerate()
                .map(|(at, value)| spot(at, axis.at(value.unwrap_or(axis.low)).max(0.)))
                .collect();
            let outline = Outline::polygon(&spots);
            if let Some(fill) = &series.fill {
                self.items
                    .extend(fill.over(outline.clone(), outline.bounds()));
            }
            if let Some(line) = &series.line {
                line.along(outline, &mut self.items);
            }
            if let Some(marker) = &series.marker {
                for spot in spots {
                    self.mark(marker, spot);
                }
            }
        }
        let names = group
            .series
            .first()
            .map(|series| series.names.clone())
            .unwrap_or_default();
        for (at, name) in names.iter().enumerate().take(count) {
            let label = self.label(name, &style);
            let (tip_x, tip_y) = spot(at, 1. + style.size * 0.9 / radius.max(1.));
            let side = if (tip_x - x).abs() < radius * 0.1 {
                0.5
            } else if tip_x > x {
                0.
            } else {
                1.
            };
            self.put(&label, (tip_x, tip_y), side);
        }
        let format = Format::new(axis.format.as_deref().unwrap_or("General"));
        for tick in axis.ticks() {
            let label = self.label(&format.show(tidy(tick, axis.step), self.is_1904), &style);
            self.put(&label, (x - 4., y - radius * axis.at(tick)), 1.);
        }
    }
}

/// Where it is put by hand: left, top, width and height, as parts of all.
fn manual(node: Node) -> Option<[f32; 4]> {
    let layout = node.at(&["layout", "manualLayout"])?;
    let get = |name| layout.child(name).and_then(|node| node.number("val"));
    Some([
        get("x")?.clamp(0., 1.),
        get("y")?.clamp(0., 1.),
        get("w").unwrap_or(0.).clamp(0., 1.),
        get("h").unwrap_or(0.).clamp(0., 1.),
    ])
}

fn axis_is_upright(axis: &Axis, groups: &[Group], is_sideways: bool) -> bool {
    if axis.is_values {
        let is_along = groups.iter().any(|group| {
            matches!(group.kind, Kind::Scatter | Kind::Bubbles)
                && group.along.as_ref() == Some(&axis.id)
        });
        !is_along && !is_sideways
    } else {
        is_sideways
    }
}

/// A step's number without what adding up steps leaves behind.
fn tidy(value: f64, step: f64) -> f64 {
    if value.abs() < step.abs() * 1e-9 {
        0.
    } else {
        value
    }
}

/// From where to where each value reaches, on those it is stacked on.
fn stacked(group: &Group) -> Vec<Vec<Option<(f64, f64)>>> {
    let count = group
        .series
        .iter()
        .map(|series| series.values.len())
        .max()
        .unwrap_or(0);
    let mut above = vec![0f64; count];
    let mut below = vec![0f64; count];
    let totals: Vec<f64> = (0..count)
        .map(|at| {
            group
                .series
                .iter()
                .filter_map(|series| series.values.get(at).copied().flatten())
                .map(f64::abs)
                .sum()
        })
        .collect();
    let is_line = matches!(
        group.kind,
        Kind::Lines | Kind::Scatter | Kind::Stock | Kind::Bubbles
    );
    group
        .series
        .iter()
        .map(|series| {
            series
                .values
                .iter()
                .enumerate()
                .map(|(at, value)| {
                    let mut value = (*value)?;
                    if group.stack == Stack::None {
                        return Some((if is_line { value } else { 0. }, value));
                    }
                    if group.stack == Stack::Share {
                        value = if totals[at] > 0. {
                            value / totals[at]
                        } else {
                            0.
                        };
                    }
                    let base = if value < 0. {
                        &mut below[at]
                    } else {
                        &mut above[at]
                    };
                    let from = *base;
                    *base += value;
                    Some((if is_line { *base } else { from }, *base))
                })
                .collect()
        })
        .collect()
}

/// A curve through all the points.
fn smooth(spots: &[Spot]) -> Outline {
    let mut outline = Outline::line(&spots[..1]);
    let at = |index: isize| spots[index.clamp(0, spots.len() as isize - 1) as usize];
    for index in 0..spots.len() as isize - 1 {
        let (before, from, to, after) = (at(index - 1), at(index), at(index + 1), at(index + 2));
        let lean = |from: Spot, one: Spot, two: Spot, side: f32| {
            (
                from.0 + side * (two.0 - one.0) / 6.,
                from.1 + side * (two.1 - one.1) / 6.,
            )
        };
        outline.0.push(Step::Cubic(
            lean(from, before, to, 1.),
            lean(to, from, after, -1.),
            to,
        ));
    }
    outline
}
