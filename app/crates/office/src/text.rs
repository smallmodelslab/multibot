//! Paragraphs: letters shaped once, then broken into lines as wide as there
//! is room for.

use std::{ops::Range, rc::Rc, sync::Arc};

use gpui::{FontId, SharedString, TextRun, TextSystem, WindowTextSystem, px};
use unicode_bidi::{BidiInfo, Level};

use crate::{
    fonts::Fonts,
    page::{Color, Glyph, Glyphs, Item, Outline, Pen, Rect, Step, Target},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Thick,
    Dotted,
    Dashed,
    Wavy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Caps {
    #[default]
    None,
    Small,
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub family: Arc<str>,
    /// The font for Chinese, Japanese and Korean, where it is another.
    pub wide_family: Option<Arc<str>>,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Color,
    pub underline: Underline,
    pub underline_color: Option<Color>,
    pub strikes: u8,
    /// The colour behind the text.
    pub mark: Option<Color>,
    /// How far above the line it stands.
    pub raise: f32,
    /// Space added after each letter.
    pub spacing: f32,
    pub caps: Caps,
    pub link: Option<Arc<Target>>,
    pub kerning: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            family: "Times New Roman".into(),
            wide_family: None,
            size: 10. / 0.75,
            bold: false,
            italic: false,
            color: Color::BLACK,
            underline: Underline::None,
            underline_color: None,
            strikes: 0,
            mark: None,
            raise: 0.,
            spacing: 0.,
            caps: Caps::None,
            link: None,
            kerning: false,
        }
    }
}

/// Something drawn in a line as if it were a letter, from where the line's
/// baseline meets its left edge.
#[derive(Clone, Debug, Default)]
pub struct Object {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Break {
    Line,
    Column,
    Page,
}

pub enum Span {
    Text(String, Rc<Style>),
    Tab(Rc<Style>),
    Break(Break, Rc<Style>),
    Object(Object, Rc<Style>),
    /// Takes no room: something for whoever lays out the lines to find.
    Mark(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Letter,
    Space,
    Tab,
    Object(usize),
    Break(Break),
    /// A hyphen that shows only where a line ends with it.
    Hyphen,
}

/// Letters that can't be parted.
#[derive(Clone, Debug)]
struct Cluster {
    width: f32,
    segment: usize,
    glyphs: Range<usize>,
    kind: Kind,
    character: char,
    /// Whether a line may end after it.
    ends: bool,
    level: u8,
}

struct Segment {
    style: Rc<Style>,
    size: f32,
    ascent: f32,
    descent: f32,
    gap: f32,
}

/// A paragraph's letters, before it is known how wide its lines are.
pub struct Text {
    clusters: Vec<Cluster>,
    segments: Vec<Segment>,
    glyphs: Vec<(FontId, Glyph)>,
    objects: Vec<Object>,
    marks: Vec<(usize, usize)>,
    /// How tall a line is with nothing in it.
    empty: (f32, f32, f32),
    /// Whether spaces make a line as tall as letters do.
    counts_spaces: bool,
    is_rtl: bool,
    /// How much of its spaces a line gives up for one more word to fit.
    pub squeeze: f32,
    /// Where what may go on another line starts.
    held: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stop {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

#[derive(Clone, Debug, Default)]
pub struct Tab {
    pub at: f32,
    pub kind: Stop,
    pub leader: Option<char>,
}

#[derive(Clone, Debug, Default)]
pub struct Stops {
    pub tabs: Vec<Tab>,
    /// Where they stand past those.
    pub every: f32,
}

impl Stops {
    fn after(&self, x: f32) -> Tab {
        self.tabs
            .iter()
            .find(|tab| tab.at > x + 0.5)
            .cloned()
            .unwrap_or_else(|| {
                let every = if self.every > 1. { self.every } else { 48. };
                Tab {
                    at: ((x + 0.5) / every).floor() * every + every,
                    ..Tab::default()
                }
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    /// The last line too.
    Spread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The room ran out.
    Full,
    Asked(Break),
    /// The paragraph did.
    Last,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub from: usize,
    /// Where the next one starts.
    pub to: usize,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
    /// How tall its letters alone would make it, if it has any.
    pub letters: Option<f32>,
    pub end: End,
    tabs: Vec<(usize, f32, Option<char>)>,
}

pub struct Shaper {
    system: WindowTextSystem,
    pub fonts: Fonts,
    /// How tall every font's lines are, as times of its size, where that is
    /// not left to the font.
    pitch: Option<f32>,
}

fn is_wide(character: char) -> bool {
    matches!(character as u32,
        0x1100..=0x11ff | 0x2e80..=0xa4cf | 0xa960..=0xa97f | 0xac00..=0xd7ff
        | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff)
}

pub fn is_rtl(character: char) -> bool {
    matches!(character as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff)
}

/// What a span leaves in the paragraph's text.
enum Piece {
    Text {
        style: Rc<Style>,
        is_wide: bool,
        size: f32,
    },
    Tab(Rc<Style>),
    Object(Object, Rc<Style>),
    Break(Break, Rc<Style>),
    Hyphen(Rc<Style>),
}

impl Shaper {
    pub fn new(system: Arc<TextSystem>, pitch: Option<f32>) -> Self {
        Self {
            pitch,
            fonts: Fonts::new(system.clone()),
            system: WindowTextSystem::new(system),
        }
    }

    /// `end` is the style of the paragraph's own mark, which an empty one is
    /// as tall as.
    pub fn shape(&self, spans: Vec<Span>, end: &Rc<Style>, is_right_to_left: bool) -> Text {
        let mut text = String::new();
        let mut pieces: Vec<(Range<usize>, Piece)> = Vec::new();
        let mut marks: Vec<(usize, usize)> = Vec::new();
        for span in spans {
            let start = text.len();
            match span {
                Span::Text(words, style) => {
                    push_words(&self.fonts, &mut text, &mut pieces, &words, &style)
                }
                Span::Tab(style) => {
                    text.push('\t');
                    pieces.push((start..text.len(), Piece::Tab(style)));
                }
                Span::Object(object, style) => {
                    text.push('\u{fffc}');
                    pieces.push((start..text.len(), Piece::Object(object, style)));
                }
                Span::Break(kind, style) => {
                    text.push('\u{2028}');
                    pieces.push((start..text.len(), Piece::Break(kind, style)));
                }
                Span::Mark(id) => marks.push((start, id)),
            }
        }

        let mut ends = vec![false; text.len() + 1];
        for (at, _) in unicode_linebreak::linebreaks(&text) {
            ends[at] = true;
        }
        // Office breaks after any space, and between two numbers.
        let mut last = [' '; 2];
        for (at, character) in text.char_indices() {
            ends[at] |= last[1] == ' ' && character != ' ' && at > 0
                || last[1] == '-' && last[0].is_numeric() && character.is_numeric();
            last = [last[1], character];
        }
        let levels = (is_right_to_left || text.chars().any(is_rtl)).then(|| {
            let level = if is_right_to_left {
                Level::rtl()
            } else {
                Level::ltr()
            };
            BidiInfo::new(&text, Some(level)).levels
        });
        let level_at = |at: usize| {
            levels
                .as_ref()
                .and_then(|levels| levels.get(at))
                .map_or(0, |level| level.number())
        };

        let mut shaped = Text {
            clusters: Vec::new(),
            segments: Vec::new(),
            glyphs: Vec::new(),
            objects: Vec::new(),
            marks: Vec::new(),
            empty: self.heights(end, false, end.size),
            counts_spaces: self.pitch.is_some(),
            is_rtl: is_right_to_left,
            squeeze: 0.,
            held: 0,
        };
        // Where each cluster starts in the text, to place the marks by.
        let mut starts: Vec<usize> = Vec::new();
        for (range, piece) in pieces {
            let mut single = |style: Rc<Style>, kind: Kind, width: f32, heights| {
                let (ascent, descent, gap) = heights;
                shaped.segments.push(Segment {
                    size: style.size,
                    style,
                    ascent,
                    descent,
                    gap,
                });
                starts.push(range.start);
                shaped.clusters.push(Cluster {
                    width,
                    segment: shaped.segments.len() - 1,
                    glyphs: 0..0,
                    kind,
                    character: '\u{fffc}',
                    ends: ends[range.end],
                    level: level_at(range.start),
                });
            };
            match piece {
                Piece::Tab(style) => {
                    let heights = self.heights(&style, false, style.size);
                    single(style, Kind::Tab, 0., heights);
                }
                Piece::Break(kind, style) => {
                    let heights = self.heights(&style, false, style.size);
                    single(style, Kind::Break(kind), 0., heights);
                }
                Piece::Object(object, style) => {
                    let kind = Kind::Object(shaped.objects.len());
                    let heights = (
                        object.ascent + style.raise,
                        object.descent - style.raise,
                        0.,
                    );
                    single(style, kind, object.width, heights);
                    shaped.objects.push(object);
                }
                Piece::Hyphen(style) => {
                    let level = level_at(range.start);
                    let look = (&style, false, style.size);
                    self.shape_segment(
                        &mut shaped,
                        &mut starts,
                        "-",
                        range.start,
                        &ends,
                        level,
                        look,
                    );
                    if let Some(hyphen) = shaped.clusters.last_mut() {
                        hyphen.kind = Kind::Hyphen;
                        hyphen.ends = true;
                    }
                }
                Piece::Text {
                    style,
                    is_wide,
                    size,
                } => {
                    // Each direction on its own.
                    let mut from = range.start;
                    while from < range.end {
                        let level = level_at(from);
                        let to = text[from..range.end]
                            .char_indices()
                            .map(|(at, _)| from + at)
                            .find(|at| level_at(*at) != level)
                            .unwrap_or(range.end);
                        self.shape_segment(
                            &mut shaped,
                            &mut starts,
                            &text[from..to],
                            from,
                            &ends,
                            level,
                            (&style, is_wide, size),
                        );
                        from = to;
                    }
                }
            }
        }
        shaped.marks = marks
            .into_iter()
            .map(|(at, id)| (starts.partition_point(|start| *start < at), id))
            .collect();
        shaped
    }

    fn family(style: &Style, is_wide: bool) -> &Arc<str> {
        match &style.wide_family {
            Some(family) if is_wide => family,
            _ => &style.family,
        }
    }

    fn heights(&self, style: &Style, is_wide: bool, size: f32) -> (f32, f32, f32) {
        let face = self.fonts.face(Self::family(style, is_wide), style);
        let (mut scale, mut gap) = (size, face.gap * size);
        if let Some(pitch) = self.pitch {
            scale = pitch * size / (face.ascent + face.descent).max(0.1);
            gap = 0.;
        }
        (
            face.ascent * scale + style.raise,
            face.descent * scale - style.raise,
            gap,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_segment(
        &self,
        shaped: &mut Text,
        starts: &mut Vec<usize>,
        words: &str,
        offset: usize,
        ends: &[bool],
        level: u8,
        (style, is_wide, size): (&Rc<Style>, bool, f32),
    ) {
        let face = self.fonts.face(Self::family(style, is_wide), style);
        let layout = self.system.layout_line(
            SharedString::from(words.to_owned()),
            px(size),
            &[TextRun {
                len: words.len(),
                font: face.font.clone(),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let mut glyphs: Vec<(FontId, usize, Glyph)> = Vec::new();
        for run in &layout.runs {
            let font = self.fonts.shown(&face, run.font_id);
            for glyph in run.glyphs.iter() {
                glyphs.push((
                    font,
                    glyph.index,
                    Glyph {
                        id: glyph.id,
                        x: f32::from(glyph.position.x),
                        y: f32::from(glyph.position.y),
                        character: words
                            .get(glyph.index..)
                            .and_then(|rest| rest.chars().next())
                            .unwrap_or(' '),
                        is_emoji: glyph.is_emoji,
                    },
                ));
            }
        }
        glyphs.sort_by(|one, other| one.2.x.total_cmp(&other.2.x));
        let (ascent, descent, gap) = self.heights(style, is_wide, size);
        shaped.segments.push(Segment {
            style: style.clone(),
            size,
            ascent,
            descent,
            gap,
        });
        let segment = shaped.segments.len() - 1;

        // Glyphs of the same letters, one after the other.
        let mut groups: Vec<(usize, f32, Range<usize>)> = Vec::new();
        let mut at = 0;
        while at < glyphs.len() {
            let index = glyphs[at].1;
            let mut to = at + 1;
            while to < glyphs.len() && glyphs[to].1 == index {
                to += 1;
            }
            let x = glyphs[at].2.x;
            let end = glyphs
                .get(to)
                .map_or(f32::from(layout.width), |next| next.2.x);
            let first = shaped.glyphs.len();
            for (font, _, glyph) in &glyphs[at..to] {
                shaped.glyphs.push((
                    *font,
                    Glyph {
                        x: glyph.x - x,
                        ..*glyph
                    },
                ));
            }
            groups.push((index, (end - x).max(0.), first..shaped.glyphs.len()));
            at = to;
        }
        groups.sort_by_key(|(index, ..)| *index);
        for (at, (index, width, glyphs)) in groups.iter().enumerate() {
            let end = groups.get(at + 1).map_or(words.len(), |next| next.0);
            let character = words[*index..].chars().next().unwrap_or(' ');
            starts.push(offset + index);
            shaped.clusters.push(Cluster {
                width: width + style.spacing,
                segment,
                glyphs: glyphs.clone(),
                kind: if matches!(character, ' ' | '\u{3000}' | '\u{2002}'..='\u{200a}') {
                    Kind::Space
                } else {
                    Kind::Letter
                },
                character,
                ends: (offset + index + 1..=offset + end).any(|at| ends[at]),
                level,
            });
        }
    }
}

fn push_words(
    fonts: &Fonts,
    text: &mut String,
    pieces: &mut Vec<(Range<usize>, Piece)>,
    words: &str,
    style: &Rc<Style>,
) {
    let mut push = |character: char, wide: bool, size: f32| {
        let start = text.len();
        text.push(character);
        if character == '\u{ad}' {
            pieces.push((start..text.len(), Piece::Hyphen(style.clone())));
            return;
        }
        if let Some((
            range,
            Piece::Text {
                style: last,
                is_wide,
                size: last_size,
            },
        )) = pieces.last_mut()
            && range.end == start
            && Rc::ptr_eq(last, style)
            && (*is_wide == wide || character == ' ')
            && *last_size == size
        {
            range.end = text.len();
            return;
        }
        pieces.push((
            start..text.len(),
            Piece::Text {
                style: style.clone(),
                is_wide: wide,
                size,
            },
        ));
    };
    for character in words.chars() {
        let character = fonts.symbol(&style.family, character);
        if character.is_control() || matches!(character, '\u{feff}' | '\u{2028}') {
            continue;
        }
        let wide = is_wide(character);
        match style.caps {
            Caps::None => push(character, wide, style.size),
            Caps::All => {
                for character in character.to_uppercase() {
                    push(character, wide, style.size);
                }
            }
            Caps::Small => {
                let size = if character.is_lowercase() {
                    style.size * 0.8
                } else {
                    style.size
                };
                for character in character.to_uppercase() {
                    push(character, wide, size);
                }
            }
        }
    }
}

impl Text {
    pub fn is_empty(&self) -> bool {
        self.clusters.is_empty()
    }

    pub fn len(&self) -> usize {
        self.clusters.len()
    }

    /// How tall a line would be with nothing in it.
    pub fn empty_heights(&self) -> (f32, f32, f32) {
        self.empty
    }

    /// Keeps the number it starts with, and the tab after that, on the line
    /// of what follows.
    pub fn hold_number(&mut self) {
        let tab = self
            .clusters
            .iter()
            .position(|cluster| cluster.kind == Kind::Tab);
        self.held = tab.map_or(0, |tab| tab + 1);
        for cluster in &mut self.clusters[..self.held] {
            cluster.ends = false;
        }
    }

    /// Whether nothing is seen from there on.
    fn is_blank(&self, from: usize) -> bool {
        self.clusters[from..]
            .iter()
            .all(|cluster| matches!(cluster.kind, Kind::Space | Kind::Tab))
    }

    /// The marks left between two places in the paragraph.
    pub fn marks_in(&self, line: &Line) -> impl Iterator<Item = usize> {
        let is_last = line.to >= self.clusters.len();
        self.marks
            .iter()
            .filter(move |(at, _)| *at >= line.from && (*at < line.to || is_last))
            .map(|(_, id)| *id)
    }

    /// The least and the most room it can use.
    pub fn widths(&self) -> (f32, f32) {
        let (mut least, mut most) = (0f32, 0f32);
        let (mut word, mut line, mut spaces) = (0f32, 0f32, 0f32);
        for cluster in &self.clusters {
            match cluster.kind {
                Kind::Space => {
                    spaces += cluster.width;
                }
                Kind::Break(_) => {
                    most = most.max(line);
                    line = 0.;
                    spaces = 0.;
                }
                Kind::Tab => line += 48.,
                Kind::Hyphen => {}
                _ => {
                    line += spaces + cluster.width;
                    spaces = 0.;
                    word += cluster.width;
                }
            }
            if cluster.ends {
                least = least.max(word);
                word = 0.;
            }
        }
        (least.max(word), most.max(line))
    }

    /// The line from `from` on, in the room between `left` and `right`.
    pub fn line(&self, from: usize, left: f32, right: f32, stops: &Stops) -> Line {
        let mut x = left;
        let mut at = from;
        // What has to be on it, however little room there is.
        let first = from.max(self.held);
        // How wide the spaces are that may give way.
        let mut spaces = 0.;
        let mut last_end: Option<usize> = None;
        let mut tabs = Vec::new();
        let mut end = End::Last;
        let mut to = self.clusters.len();
        while at < self.clusters.len() {
            let cluster = &self.clusters[at];
            let mut width = cluster.width;
            let mut may_end = cluster.ends;
            match cluster.kind {
                Kind::Hyphen => {
                    may_end &= x + width <= right;
                    width = 0.;
                }
                Kind::Break(kind) => {
                    end = End::Asked(kind);
                    to = at + 1;
                    break;
                }
                Kind::Space => spaces += width,
                Kind::Tab => {
                    spaces = 0.;
                    let stop = stops.after(x);
                    width = match stop.kind {
                        Stop::Left => stop.at - x,
                        kind => stop.at - x - self.held_back(at + 1, kind),
                    }
                    .max(0.);
                    if x + width > right + 0.5
                        && at > first
                        && stop.kind == Stop::Left
                        && !self.is_blank(at)
                    {
                        end = End::Full;
                        to = at;
                        break;
                    }
                    tabs.push((at, width, stop.leader));
                }
                Kind::Letter | Kind::Object(_) => {
                    if x + width > right + 0.05 + spaces * self.squeeze && at > first {
                        end = End::Full;
                        to = last_end.unwrap_or(at);
                        break;
                    }
                }
            }
            x += width;
            at += 1;
            if may_end && at < self.clusters.len() {
                last_end = Some(at);
            }
        }
        tabs.retain(|(at, ..)| *at < to);

        let mut line = Line {
            from,
            to,
            width: 0.,
            ascent: 0.,
            descent: 0.,
            gap: 0.,
            letters: None,
            end,
            tabs,
        };
        let visible = self.visible_end(&line);
        line.width = (from..visible)
            .map(|at| self.width_of(&line, at))
            .sum::<f32>();
        let tallest = |of_objects: bool| {
            self.clusters[from..to]
                .iter()
                .filter(|cluster| {
                    self.counts_spaces || !matches!(cluster.kind, Kind::Space | Kind::Tab)
                })
                .filter(|cluster| matches!(cluster.kind, Kind::Object(_)) == of_objects)
                .map(|cluster| {
                    let segment = &self.segments[cluster.segment];
                    (segment.ascent, segment.descent, segment.gap)
                })
                .reduce(|one, other| (one.0.max(other.0), one.1.max(other.1), one.2.max(other.2)))
        };
        let (objects, letters) = (tallest(true), tallest(false));
        let (above, below, gap) = letters.or(objects).unwrap_or(self.empty);
        let objects = objects.unwrap_or((above, below, gap));
        line.ascent = above.max(objects.0);
        line.descent = below.max(objects.1);
        line.gap = gap;
        line.letters = letters.map(|(above, below, gap)| above + below + gap);
        line
    }

    /// How much of what follows a tab goes before its stop.
    fn held_back(&self, from: usize, kind: Stop) -> f32 {
        let rest = &self.clusters[from..];
        let end = rest
            .iter()
            .position(|cluster| matches!(cluster.kind, Kind::Tab | Kind::Break(_)))
            .unwrap_or(rest.len());
        let mut held = &rest[..end];
        if kind == Stop::Decimal
            && let Some(point) = held
                .iter()
                .rposition(|cluster| matches!(cluster.character, '.' | ','))
        {
            let digits = held[point + 1..]
                .iter()
                .take_while(|cluster| cluster.character.is_ascii_digit())
                .count();
            // A comma before three digits only parts thousands.
            if held[point].character == '.' || digits != 3 {
                held = &held[..point];
            }
        }
        let width: f32 = held
            .iter()
            .filter(|cluster| cluster.kind != Kind::Hyphen)
            .map(|cluster| cluster.width)
            .sum();
        if kind == Stop::Center {
            width / 2.
        } else {
            width
        }
    }

    fn width_of(&self, line: &Line, at: usize) -> f32 {
        match self.clusters[at].kind {
            Kind::Tab => line
                .tabs
                .iter()
                .find(|(tab, ..)| *tab == at)
                .map_or(0., |(_, width, _)| *width),
            Kind::Hyphen if at + 1 != line.to || line.end != End::Full => 0.,
            _ => self.clusters[at].width,
        }
    }

    /// Where a line's letters end and the spaces it was broken at start.
    fn visible_end(&self, line: &Line) -> usize {
        let mut end = line.to;
        while end > line.from && matches!(self.clusters[end - 1].kind, Kind::Space | Kind::Break(_))
        {
            end -= 1;
        }
        end
    }

    /// The order clusters stand in from left to right.
    fn visual_order(&self, range: Range<usize>) -> Vec<usize> {
        let mut order: Vec<usize> = range.collect();
        let level = |at: &usize| self.clusters[*at].level;
        let highest = order.iter().map(level).max().unwrap_or(0);
        for turning in (1..=highest).rev() {
            let mut at = 0;
            while at < order.len() {
                if level(&order[at]) < turning {
                    at += 1;
                    continue;
                }
                let mut to = at;
                while to < order.len() && level(&order[to]) >= turning {
                    to += 1;
                }
                order[at..to].reverse();
                at = to;
            }
        }
        order
    }

    /// Draws a line with its baseline at `y`. `left` and `right` are those it
    /// was broken with, plus `x`. `top` and `bottom` are how far the colour
    /// behind its text reaches.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        line: &Line,
        (left, right): (f32, f32),
        y: f32,
        (top, bottom): (f32, f32),
        align: Align,
        items: &mut Vec<Item>,
    ) {
        let visible = self.visible_end(line);
        let slack = right - left - line.width;
        let mut spread = 0.;
        let mut spread_from = line.from;
        let is_stretched =
            align == Align::Spread || (align == Align::Justify && line.end == End::Full);
        let align = match align {
            // Left is where a paragraph starts, whichever way it runs.
            Align::Left | Align::Justify | Align::Spread if self.is_rtl && !is_stretched => {
                Align::Right
            }
            Align::Right if self.is_rtl => Align::Left,
            align => align,
        };
        let mut x = match align {
            Align::Center => left + slack / 2.,
            Align::Right => left + slack,
            _ => left,
        };
        let is_squeezed = align == Align::Justify && self.squeeze > 0. && slack < 0.;
        if is_stretched && slack > 0. || is_squeezed {
            spread_from = line.tabs.last().map_or(line.from, |(at, ..)| at + 1);
            let spaces = (spread_from..visible)
                .filter(|at| self.clusters[*at].kind == Kind::Space)
                .count();
            if spaces > 0 {
                spread = slack / spaces as f32;
            }
        }

        let mut behind: Vec<Item> = Vec::new();
        let mut above: Vec<Item> = Vec::new();
        let mut run: Option<(FontId, usize, Glyphs)> = None;
        // Where the style now being drawn started.
        let mut started: Option<(usize, f32)> = None;
        let mut finish = |started: &mut Option<(usize, f32)>, x: f32| {
            if let Some((segment, from)) = started.take() {
                self.decorate(
                    segment,
                    (from, x),
                    y,
                    (top, bottom),
                    &mut behind,
                    &mut above,
                );
            }
        };
        let flush = |run: &mut Option<(FontId, usize, Glyphs)>, items: &mut Vec<Item>| {
            if let Some((_, _, glyphs)) = run.take() {
                items.push(Item::Glyphs(glyphs));
            }
        };
        let mut letters: Vec<Item> = Vec::new();
        for at in self.visual_order(line.from..visible) {
            let cluster = &self.clusters[at];
            let segment = &self.segments[cluster.segment];
            if let Some((other, _)) = started
                && other != cluster.segment
                && !self.look_the_same(other, cluster.segment)
            {
                finish(&mut started, x);
            }
            started.get_or_insert((cluster.segment, x));
            let mut width = self.width_of(line, at);
            match cluster.kind {
                Kind::Space if at >= spread_from => width += spread,
                Kind::Object(index) => {
                    letters.extend(crate::page::shift(
                        self.objects[index].items.clone(),
                        x,
                        y - segment.style.raise,
                    ));
                }
                Kind::Tab => {
                    let leader = line
                        .tabs
                        .iter()
                        .find(|(tab, ..)| *tab == at)
                        .and_then(|(.., leader)| *leader);
                    if let Some(leader) = leader {
                        letters.extend(lead(leader, segment, x, x + width, y));
                    }
                }
                _ => {}
            }
            for (font, glyph) in &self.glyphs[cluster.glyphs.clone()] {
                if cluster.kind == Kind::Space || width <= 0. && cluster.kind == Kind::Hyphen {
                    break;
                }
                let is_same = run
                    .as_ref()
                    .is_some_and(|(last, of, _)| last == font && *of == cluster.segment);
                if !is_same {
                    flush(&mut run, &mut letters);
                    run = Some((
                        *font,
                        cluster.segment,
                        Glyphs {
                            font: *font,
                            size: segment.size,
                            color: segment.style.color,
                            x,
                            y: y - segment.style.raise,
                            glyphs: Vec::new(),
                        },
                    ));
                }
                if let Some((.., run)) = &mut run {
                    run.glyphs.push(Glyph {
                        x: x + glyph.x - run.x,
                        ..*glyph
                    });
                }
            }
            x += width;
        }
        finish(&mut started, x);
        flush(&mut run, &mut letters);
        items.append(&mut behind);
        items.append(&mut letters);
        items.append(&mut above);
    }

    fn look_the_same(&self, one: usize, other: usize) -> bool {
        let (one, other) = (&self.segments[one].style, &self.segments[other].style);
        Rc::ptr_eq(one, other)
            || (one.underline == other.underline
                && one.underline_color == other.underline_color
                && one.strikes == other.strikes
                && one.mark == other.mark
                && one.link == other.link
                && one.color == other.color
                && one.size == other.size
                && one.raise == other.raise)
    }

    /// The colour behind some text, the lines under and through it, and where
    /// it leads.
    fn decorate(
        &self,
        segment: usize,
        (from, to): (f32, f32),
        y: f32,
        (top, bottom): (f32, f32),
        behind: &mut Vec<Item>,
        above: &mut Vec<Item>,
    ) {
        let segment = &self.segments[segment];
        let style = &segment.style;
        if to - from <= 0. {
            return;
        }
        if let Some(mark) = style.mark {
            behind.push(Item::Fill(
                Rect::new(from, top, to - from, bottom - top),
                mark,
            ));
        }
        if let Some(target) = &style.link {
            above.push(Item::Link(
                Rect::new(from, top, to - from, bottom - top),
                target.clone(),
            ));
        }
        let y = y - style.raise;
        let thin = (style.size * if style.bold { 0.08 } else { 0.055 }).max(0.5);
        let color = style.underline_color.unwrap_or(style.color);
        let under = y + style.size * 0.1;
        let bar =
            |y: f32, height: f32, color| Item::Fill(Rect::new(from, y, to - from, height), color);
        let dashed = |dash: Vec<f32>| {
            Item::Stroke(
                Arc::new(Outline::line(&[
                    (from, under + thin / 2.),
                    (to, under + thin / 2.),
                ])),
                Arc::new(Pen {
                    color,
                    width: thin,
                    dash,
                    round: false,
                }),
            )
        };
        match style.underline {
            Underline::None => {}
            Underline::Single => above.push(bar(under, thin, color)),
            Underline::Thick => above.push(bar(under, thin * 2., color)),
            Underline::Double => {
                above.push(bar(under, thin * 0.8, color));
                above.push(bar(under + thin * 1.9, thin * 0.8, color));
            }
            Underline::Dotted => above.push(dashed(vec![thin, thin])),
            Underline::Dashed => above.push(dashed(vec![thin * 4., thin * 2.])),
            Underline::Wavy => {
                let mut wave = vec![Step::Move((from, under + thin))];
                let (half, mut x, mut side) = (thin * 2., from, 1.);
                while x < to {
                    let next = (x + half).min(to);
                    let peak = under + thin + side * thin * 1.6;
                    let middle = (x + next) / 2.;
                    wave.push(Step::Cubic(
                        (middle, peak),
                        (middle, peak),
                        (next, under + thin),
                    ));
                    x = next;
                    side = -side;
                    if wave.len() > 4_000 {
                        break;
                    }
                }
                above.push(Item::Stroke(
                    Arc::new(Outline(wave)),
                    Arc::new(Pen {
                        color,
                        width: thin * 0.8,
                        ..Pen::default()
                    }),
                ));
            }
        }
        let through = y - style.size * 0.26;
        match style.strikes {
            0 => {}
            1 => above.push(bar(through, thin, style.color)),
            _ => {
                above.push(bar(through - thin, thin * 0.8, style.color));
                above.push(bar(through + thin * 0.8, thin * 0.8, style.color));
            }
        }
    }
}

/// What fills the room a tab leaves, as in a table of contents.
fn lead(leader: char, segment: &Segment, from: f32, to: f32, y: f32) -> Option<Item> {
    let (gap, dash, at) = match leader {
        '-' => (0.2, 0.3, -0.25),
        '_' => (0., 0., 0.08),
        '·' => (0.25, 0.08, -0.25),
        _ => (0.25, 0.08, -0.03),
    };
    let (from, to) = (from + segment.size * 0.15, to - segment.size * 0.15);
    if to <= from {
        return None;
    }
    let y = y + at * segment.size;
    let width = segment.size * 0.08;
    // Dots of one line stand under those of the last.
    let step = (dash + gap) * segment.size;
    let from = if step > 0. {
        (from / step).ceil() * step
    } else {
        from
    };
    Some(Item::Stroke(
        Arc::new(Outline::line(&[(from, y), (to.max(from), y)])),
        Arc::new(Pen {
            color: segment.style.color,
            width: if dash == 0.08 { width } else { width * 0.7 },
            dash: if dash > 0. {
                vec![dash * segment.size, gap * segment.size]
            } else {
                Vec::new()
            },
            round: false,
        }),
    ))
}
