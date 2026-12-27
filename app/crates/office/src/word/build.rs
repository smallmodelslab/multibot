//! A document's XML, read into paragraphs and tables that are yet to be set.

use std::{rc::Rc, sync::Arc};

use super::{
    Numbers, Word,
    anchor::{At, Base, Drawn, Float, Place, Rule, Wrap},
    look::{Letters, Manner, Raise, TWIP},
    set::Area,
    styles::{Level, count_in},
    table::Table,
};
use crate::{
    page::{Color, Item, Outline, Pen, Rect, Target},
    text::{self, Align, Break, Caps, Object, Span, Stop, Stops, Style, Tab, Text, Underline},
    xml::{Look as _, Node, is_true, number},
};

/// How deep tables and boxes may stand in one another.
const DEEPEST: usize = 24;
/// How much of its spaces a stretched line may lose instead, for one more
/// word.
const SQUEEZE: f32 = 0.25;

pub enum Block<'a> {
    Paragraph(Box<Paragraph<'a>>),
    Table(Box<Table<'a>>),
}

pub struct Paragraph<'a> {
    pub text: Text,
    pub manner: Manner,
    pub stops: Stops,
    /// Stops that go by the room there is, instead of the others.
    pub spread: Vec<Stop>,
    pub has_tabs: bool,
    pub style: Option<&'a str>,
    pub is_listed: bool,
    pub marks: Vec<Mark<'a>>,
    /// The section that ends with it.
    pub section: Option<Node<'a>>,
}

pub enum Mark<'a> {
    Note(Note<'a>),
    /// Somewhere links lead to.
    Place(Arc<str>),
    Float(Rc<Float>),
    Rule(Rule),
}

/// A note that a line refers to.
#[derive(Clone)]
pub struct Note<'a> {
    pub id: &'a str,
    pub sign: String,
}

struct Field<'a> {
    node: Node<'a>,
    code: String,
    is_result: bool,
    /// What is kept as its result isn't shown, as it was worked out here.
    is_known: bool,
    link: Option<Arc<Target>>,
}

/// Reads one body of text: the document's, a head, a note, a box or a cell.
pub struct Builder<'w, 'a, 's> {
    pub word: &'w Word<'a, 's>,
    /// The part it is in, which its links and pictures are named from.
    pub part: &'w str,
    /// What text and paragraphs are like before their own styles say more.
    pub under: (Manner, Letters),
    /// The colour text stands on, where there is one.
    pub behind: Option<Color>,
    /// The page's numbers, in its head and foot.
    pub numbers: Option<&'w Numbers>,
    /// The number of the note this is.
    pub sign: Option<&'w str>,
    fields: Vec<Field<'a>>,
    /// What waits for the next paragraph.
    waiting: Vec<Mark<'a>>,
    /// Notes at the end, as they are come upon.
    pub ends: Vec<Note<'a>>,
    /// Whether what is read now is right in a cell.
    pub is_in_cell: bool,
    pub left: usize,
}

/// What a run of letters takes from where it is.
#[derive(Clone)]
struct Within {
    base: Letters,
    behind: Option<Color>,
    link: Option<Arc<Target>>,
}

#[derive(Default)]
struct Line<'a> {
    spans: Vec<Span>,
    marks: Vec<Mark<'a>>,
    spread: Vec<Stop>,
    has_tabs: bool,
}

impl<'a> Line<'a> {
    fn mark(&mut self, mark: Mark<'a>) {
        self.spans.push(Span::Mark(self.marks.len()));
        self.marks.push(mark);
    }
}

impl<'w, 'a, 's> Builder<'w, 'a, 's> {
    pub fn new(word: &'w Word<'a, 's>, part: &'w str) -> Self {
        Self {
            word,
            part,
            under: word.styles.base.clone(),
            behind: None,
            numbers: None,
            sign: None,
            fields: Vec::new(),
            waiting: Vec::new(),
            ends: Vec::new(),
            is_in_cell: false,
            left: DEEPEST,
        }
    }

    /// One for something inside of what this reads.
    pub fn inner(&self) -> Self {
        Self {
            numbers: self.numbers,
            sign: self.sign,
            behind: self.behind,
            left: self.left - 1,
            ..Self::new(self.word, self.part)
        }
    }

    pub fn blocks(&mut self, parent: Node<'a>) -> Vec<Block<'a>> {
        let mut blocks = Vec::new();
        let mut frame = None;
        if self.left > 0 {
            self.gather(parent, &mut blocks, &mut frame);
            self.finish_frame(&mut frame, &mut blocks);
        }
        blocks
    }

    fn gather(
        &mut self,
        parent: Node<'a>,
        blocks: &mut Vec<Block<'a>>,
        frame: &mut Option<(Node<'a>, Vec<Block<'a>>)>,
    ) {
        for node in parent.kids() {
            match node.name() {
                "p" => {
                    let own = self.frame_of(node);
                    let is_same = match (&frame, own) {
                        (Some((last, _)), Some(own)) => is_alike(*last, own),
                        (None, None) => true,
                        _ => false,
                    };
                    if !is_same {
                        self.finish_frame(frame, blocks);
                    }
                    if let Some(own) = own {
                        let (_, inside) = frame.get_or_insert_with(|| (own, Vec::new()));
                        let paragraph = self.paragraph(node);
                        inside.extend(paragraph.map(|it| Block::Paragraph(Box::new(it))));
                    } else if let Some(paragraph) = self.paragraph(node) {
                        blocks.push(Block::Paragraph(Box::new(paragraph)));
                    }
                }
                "tbl" => {
                    self.finish_frame(frame, blocks);
                    if let Some(table) = self.table(node) {
                        blocks.push(Block::Table(Box::new(table)));
                    }
                }
                "sdt" => {
                    if let Some(content) = node.child("sdtContent") {
                        self.gather(content, blocks, frame);
                    }
                }
                "customXml" | "ins" | "moveTo" => self.gather(node, blocks, frame),
                "bookmarkStart" => {
                    let name = node.attr("name").map(|name| Mark::Place(name.into()));
                    self.waiting.extend(name);
                }
                _ => {}
            }
        }
    }

    /// Where a paragraph says it stands apart from the text around it.
    fn frame_of(&self, node: Node<'a>) -> Option<Node<'a>> {
        let own = node.child("pPr")?;
        let through = || {
            let style = own.child("pStyle")?.val()?;
            self.word.styles.find(style, &["pPr", "framePr"])
        };
        let frame = own.child("framePr").or_else(through)?;
        // Some only say what the first letter of a paragraph is.
        [
            "w", "x", "y", "xAlign", "yAlign", "hAnchor", "vAnchor", "wrap", "dropCap",
        ]
        .iter()
        .any(|name| frame.attr(name).is_some())
        .then_some(frame)
    }

    fn finish_frame(
        &mut self,
        frame: &mut Option<(Node<'a>, Vec<Block<'a>>)>,
        blocks: &mut Vec<Block<'a>>,
    ) {
        let Some((node, inside)) = frame.take() else {
            return;
        };
        if inside.is_empty() {
            return;
        }
        let twips = |name: &str| node.number(name).map(|length| length * TWIP);
        let widest = || {
            inside
                .iter()
                .map(|block| self.word.widths(block).1)
                .fold(8., f32::max)
        };
        let is_dropped = node.attr("dropCap").is_some_and(|kind| kind != "none");
        let width = twips("w").unwrap_or_else(widest).clamp(1., 4_000.);
        let strip = self.word.strip(&inside, &Area::plain(width), 0.);
        let mut height = strip.height;
        if let Some(given) = twips("h") {
            height = match node.attr("hRule") {
                Some("exact") => given,
                _ => height.max(given),
            };
        }
        let at = |align: &str, offset: &str| match node.attr(align) {
            Some("center") => At::Middle,
            Some("right" | "outside" | "bottom") => At::End,
            Some("left" | "inside" | "top") => At::Start,
            _ => At::Offset(twips(offset).unwrap_or(0.)),
        };
        let base = |name| match node.attr(name) {
            Some("page") => Base::Page,
            Some("margin") => Base::Margin,
            _ => Base::Text,
        };
        let float = Float {
            size: (width, height),
            across: Place {
                base: base("hAnchor"),
                at: at("xAlign", "x"),
            },
            down: Place {
                base: if is_dropped {
                    Base::Text
                } else {
                    base("vAnchor")
                },
                at: at("yAlign", "y"),
            },
            wrap: match node.attr("wrap") {
                Some("notBeside" | "none") => Wrap::Below,
                _ => Wrap::Around,
            },
            gaps: [
                twips("hSpace").unwrap_or(0.),
                twips("vSpace").unwrap_or(0.),
                twips("hSpace").unwrap_or(0.),
                twips("vSpace").unwrap_or(0.),
            ],
            is_behind: false,
            z: 0,
            items: strip.into_items(),
        };
        if self.left == DEEPEST {
            self.waiting.push(Mark::Float(Rc::new(float)));
        } else {
            // Inside of something it stays where it was written.
            blocks.extend(inside);
        }
    }

    fn paragraph(&mut self, node: Node<'a>) -> Option<Paragraph<'a>> {
        let word = self.word;
        let (styles, lists, skin) = (&word.styles, &word.lists, &word.skin);
        let own = node.child("pPr");
        let style = own
            .and_then(|own| own.child("pStyle")?.val())
            .or(styles.usual_paragraph);
        let look = style.map(|id| styles.get(id, skin)).unwrap_or_default();
        let direct = Manner::read(own, skin);

        let list = direct.list.clone().or_else(|| look.0.list.clone());
        let list = list.filter(|list| &**list != "0");
        let level = list.as_deref().and_then(|list| {
            let index = direct
                .level
                .or(look.0.level)
                .unwrap_or_else(|| style.map_or(0, |style| lists.level_of(list, style, styles)));
            Some((index, lists.level(list, index, styles)?))
        });
        let mut manner = direct.over(&look.0);
        if let Some((_, level)) = &level {
            let level = Manner::read(level.node.child("pPr"), skin);
            // A list asked for here goes before the style, one that comes with
            // the style after it.
            manner = if direct.list.is_some() {
                direct.over(&level).over(&look.0)
            } else {
                manner.over(&level)
            };
        }
        let manner = manner.over(&self.under.0);

        let behind = manner.shade.flatten().or(self.behind);
        let within = Within {
            base: look.1.over(&self.under.1),
            behind,
            link: None,
        };
        let mark = own.and_then(|own| own.child("rPr"));
        let end = self.letters(mark, &within);
        let end_style = self.style(&end, &within, false);

        let mut line = Line::default();
        for mark in std::mem::take(&mut self.waiting) {
            line.mark(mark);
        }
        let before = line.spans.len();
        self.walk(node, &within, &mut line);
        let shows = line.spans.len() > before;
        let is_gone =
            mark.is_some_and(|mark| mark.child("del").is_some()) || end.hidden == Some(true);
        if is_gone && !shows {
            self.waiting = line.marks;
            return None;
        }

        let mut stops = Stops {
            tabs: manner
                .tabs
                .0
                .iter()
                .filter_map(|(_, tab)| tab.clone())
                .collect(),
            every: word.settings.tab,
        };
        let left = manner.left.unwrap_or(0.);
        if manner.first.is_some_and(|first| first < 0.) {
            stops.tabs.push(Tab {
                at: left,
                ..Tab::default()
            });
        }
        stops.tabs.sort_by(|one, other| one.at.total_cmp(&other.at));
        let mut has_tab = false;
        if let (Some(list), Some((index, level))) = (&list, &level) {
            has_tab = self.number(list, *index, *level, &end, &within, &mut line);
        } else if self.is_in_cell
            && !line.has_tabs
            && stops
                .tabs
                .first()
                .is_some_and(|tab| tab.kind == Stop::Decimal)
        {
            // Numbers in a cell go by such a stop on their own.
            line.spans.insert(0, Span::Tab(end_style.clone()));
            line.has_tabs = true;
        }
        let is_rtl = manner.rtl.unwrap_or(false);
        let mut text = word.desk.shaper.shape(line.spans, &end_style, is_rtl);
        if has_tab {
            text.hold_number();
        }
        if word.settings.mode >= 15 && manner.align == Some(Align::Justify) {
            text.squeeze = SQUEEZE;
        }
        Some(Paragraph {
            text,
            manner,
            stops,
            spread: line.spread,
            has_tabs: line.has_tabs,
            style,
            is_listed: level.is_some(),
            marks: line.marks,
            section: own.and_then(|own| own.child("sectPr")),
        })
    }

    /// Puts a paragraph's place in its list before it. True where a tab
    /// follows that.
    fn number(
        &self,
        list: &str,
        index: usize,
        level: Level<'a>,
        end: &Letters,
        within: &Within,
        line: &mut Line<'a>,
    ) -> bool {
        let word = self.word;
        let words = word.lists.next(list, index, &word.styles);
        let own = Letters::read(level.node.child("rPr"), &word.skin);
        let mut letters = own.over(end);
        letters.underline = own.underline;
        letters.highlight = own.highlight;
        letters.raise = own.raise;
        let has_sign = level.node.child("lvlPicBulletId").is_some();
        let words = if has_sign { "•".to_owned() } else { words };
        if has_sign {
            letters.family = Some("Arial".into());
        }
        let style = self.style(&letters, within, false);
        let mut spans = Vec::new();
        let align = level.node.child("lvlJc").and_then(|node| node.val());
        let back = match align {
            Some("right" | "end") => 1.,
            Some("center") => 0.5,
            _ => 0.,
        };
        if back > 0. {
            let text =
                word.desk
                    .shaper
                    .shape(vec![Span::Text(words, style.clone())], &style, false);
            let mut object = still(&text);
            object.items = crate::page::shift(object.items, -object.width * back, 0.);
            object.width *= 1. - back;
            spans.push(Span::Object(object, style.clone()));
        } else if !words.is_empty() {
            spans.push(Span::Text(words, style.clone()));
        }
        let mut has_tab = false;
        match level.node.child("suff").and_then(|node| node.val()) {
            Some("nothing") => {}
            Some("space") => spans.push(Span::Text(" ".into(), style)),
            _ => {
                has_tab = true;
                line.has_tabs = true;
                spans.push(Span::Tab(style));
            }
        }
        line.spans.splice(0..0, spans);
        has_tab
    }

    /// All that is said of some letters: by themselves, by their style, and by
    /// where they are.
    fn letters(&self, node: Option<Node<'a>>, within: &Within) -> Letters {
        let word = self.word;
        let own = Letters::read(node, &word.skin);
        let named = node.and_then(|node| node.child("rStyle")?.val());
        match named {
            Some(name) => {
                let style = word.styles.get(name, &word.skin);
                own.over(&style.1.over_style(&within.base))
            }
            None => own.over(&within.base),
        }
    }

    fn style(&self, letters: &Letters, within: &Within, is_rtl: bool) -> Rc<Style> {
        let is_complex = is_rtl || letters.complex == Some(true) || letters.rtl == Some(true);
        let pick = |complex: Option<bool>, plain: Option<bool>| {
            if is_complex { complex } else { plain }.unwrap_or(false)
        };
        let usual: Arc<str> = "Times New Roman".into();
        let family = letters.family.clone().unwrap_or_else(|| usual.clone());
        let size = if is_complex {
            letters.complex_size.or(letters.size)
        } else {
            letters.size
        };
        let full = size.unwrap_or(10. / 0.75).clamp(0.5, 3_000.);
        let mark = letters
            .highlight
            .flatten()
            .or_else(|| letters.shade.flatten());
        let color = letters.color.flatten().unwrap_or_else(|| {
            if mark
                .or(within.behind)
                .is_some_and(|behind| behind.is_very_dark())
            {
                Color::WHITE
            } else {
                Color::BLACK
            }
        });
        let (size, raise) = match letters.raise {
            Some(Raise::Above) => (full * 0.65, full * 0.33),
            Some(Raise::Below) => (full * 0.65, full * -0.14),
            _ => (full, 0.),
        };
        Rc::new(Style {
            family: if is_complex {
                letters.complex_family.clone().unwrap_or(family)
            } else {
                family
            },
            wide_family: letters.wide_family.clone(),
            size,
            bold: pick(letters.complex_bold, letters.bold),
            italic: pick(letters.complex_italic, letters.italic),
            color,
            underline: letters.underline.unwrap_or(Underline::None),
            underline_color: letters.underline_color.flatten(),
            strikes: match (letters.strike, letters.double_strike) {
                (_, Some(true)) => 2,
                (Some(true), _) => 1,
                _ => 0,
            },
            mark,
            raise: raise + letters.shift.unwrap_or(0.),
            spacing: letters.spacing.unwrap_or(0.),
            caps: match (letters.caps, letters.small_caps) {
                (Some(true), _) => Caps::All,
                (_, Some(true)) => Caps::Small,
                _ => Caps::None,
            },
            link: within.link.clone(),
            kerning: letters
                .kerning
                .is_some_and(|from| from > 0. && full + 0.01 >= from),
        })
    }

    fn walk(&mut self, parent: Node<'a>, within: &Within, line: &mut Line<'a>) {
        for node in parent.kids() {
            match node.name() {
                "r" => self.run(node, within, line),
                "hyperlink" => {
                    let link = self.link(node).map(Arc::new);
                    let within = Within {
                        link: link.or_else(|| within.link.clone()),
                        ..within.clone()
                    };
                    self.walk(node, &within, line);
                }
                "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo" => {
                    self.walk(node, within, line);
                }
                "sdt" => {
                    if let Some(content) = node.child("sdtContent") {
                        self.walk(content, within, line);
                    }
                }
                "fldSimple" => {
                    self.fields.push(Field {
                        node,
                        code: node.attr("instr").unwrap_or_default().to_owned(),
                        is_result: false,
                        is_known: false,
                        link: None,
                    });
                    let letters =
                        self.letters(node.child("r").and_then(|run| run.child("rPr")), within);
                    self.show_field(&letters, within, line);
                    self.walk(node, within, line);
                    self.fields.pop();
                }
                "bookmarkStart" => {
                    if let Some(name) = node.attr("name") {
                        line.mark(Mark::Place(name.into()));
                    }
                }
                "oMath" | "oMathPara" => {
                    let style = self.style(&within.base, within, false);
                    for object in self.word.desk.equations(node, &style) {
                        line.spans.push(Span::Object(object, style.clone()));
                    }
                }
                _ => {}
            }
        }
    }

    fn link(&self, node: Node<'a>) -> Option<Target> {
        if let Some(id) = node.relation("id") {
            let relations = self.word.desk.parts.relations(self.part);
            let relation = relations.get(id)?;
            if relation.is_outside {
                return Target::web(&relation.target);
            }
        }
        Some(Target::Place(node.attr("anchor")?.to_owned()))
    }

    /// Whether what comes now is to be seen, and not what a field is made of.
    fn is_shown(&self) -> bool {
        self.fields
            .iter()
            .all(|field| field.is_result && !field.is_known)
    }

    fn run(&mut self, node: Node<'a>, within: &Within, line: &mut Line<'a>) {
        let letters = self.letters(node.child("rPr"), within);
        if letters.hidden == Some(true) {
            // What it is made of still counts.
            for piece in node
                .kids()
                .filter(|piece| matches!(piece.name(), "fldChar" | "instrText"))
            {
                self.field_piece(piece, &letters, within, line);
            }
            return;
        }
        let link = self
            .fields
            .iter()
            .rev()
            .find_map(|field| field.link.clone())
            .or_else(|| within.link.clone());
        let within = &Within {
            link,
            ..within.clone()
        };
        let style = self.style(&letters, within, false);
        for piece in node.kids() {
            if matches!(piece.name(), "fldChar" | "instrText") {
                self.field_piece(piece, &letters, within, line);
                continue;
            }
            if self.is_shown() {
                self.piece(piece, &letters, &style, within, line);
            }
        }
    }

    fn words(
        &self,
        words: &str,
        letters: &Letters,
        style: &Rc<Style>,
        within: &Within,
        line: &mut Line<'a>,
    ) {
        if words.is_empty() {
            return;
        }
        let style = if words.chars().any(text::is_rtl) {
            self.style(letters, within, true)
        } else {
            style.clone()
        };
        for (index, words) in words.split('\t').enumerate() {
            if index > 0 {
                line.has_tabs = true;
                line.spans.push(Span::Tab(style.clone()));
            }
            if !words.is_empty() {
                let words = words.replace('\n', " ");
                line.spans.push(Span::Text(words, style.clone()));
            }
        }
    }

    fn piece(
        &mut self,
        node: Node<'a>,
        letters: &Letters,
        style: &Rc<Style>,
        within: &Within,
        line: &mut Line<'a>,
    ) {
        match node.name() {
            "t" => self.words(
                node.text().unwrap_or_default(),
                letters,
                style,
                within,
                line,
            ),
            "tab" => {
                line.has_tabs = true;
                line.spans.push(Span::Tab(style.clone()));
            }
            "ptab" => {
                let stop = match node.attr("alignment") {
                    Some("center") => Stop::Center,
                    Some("right") => Stop::Right,
                    _ => Stop::Left,
                };
                line.spread.push(stop);
                line.has_tabs = true;
                line.spans.push(Span::Tab(style.clone()));
            }
            "br" => {
                let kind = match node.attr("type") {
                    Some("page") => Break::Page,
                    Some("column") => Break::Column,
                    _ => Break::Line,
                };
                line.spans.push(Span::Break(kind, style.clone()));
            }
            "cr" => line.spans.push(Span::Break(Break::Line, style.clone())),
            "noBreakHyphen" => self.words("\u{2011}", letters, style, within, line),
            "softHyphen" => self.words("\u{ad}", letters, style, within, line),
            "sym" => {
                let character = node
                    .attr("char")
                    .and_then(|code| u32::from_str_radix(code, 16).ok())
                    .and_then(char::from_u32);
                if let Some(character) = character {
                    let family = node.attr("font").map_or(style.family.clone(), Arc::from);
                    let style = Rc::new(Style {
                        family,
                        ..Style::clone(style)
                    });
                    line.spans.push(Span::Text(character.to_string(), style));
                }
            }
            "pgNum" => {
                if let Some(numbers) = self.numbers {
                    self.words(&numbers.page, letters, style, within, line);
                }
            }
            "footnoteReference" | "endnoteReference" => {
                let is_end = node.name() == "endnoteReference";
                let Some(id) = node.attr("id") else {
                    return;
                };
                let mut sign = String::new();
                if !node.attr("customMarkFollows").is_some_and(is_true) {
                    let count = &mut self.word.counts.borrow_mut()[usize::from(is_end)];
                    *count += 1;
                    let kind = self.word.settings.signs[usize::from(is_end)];
                    sign = count_in(kind, *count as i64);
                }
                self.words(&sign, letters, style, within, line);
                let note = Note { id, sign };
                if is_end {
                    self.ends.push(note);
                } else {
                    line.mark(Mark::Note(note));
                }
            }
            "footnoteRef" | "endnoteRef" => {
                if let Some(sign) = self.sign {
                    self.words(sign, letters, style, within, line);
                }
            }
            "separator" | "continuationSeparator" => {
                let width = if node.name() == "separator" {
                    192.
                } else {
                    576.
                };
                let object = Object {
                    width,
                    ascent: style.size * 0.7,
                    descent: style.size * 0.2,
                    items: vec![Item::Fill(
                        Rect::new(0., style.size * -0.28, width, 0.67),
                        Color::BLACK,
                    )],
                };
                line.spans.push(Span::Object(object, style.clone()));
            }
            "drawing" | "pict" | "object" => {
                for drawn in self.drawing(node) {
                    match drawn {
                        Drawn::Inline(object) => {
                            line.spans.push(Span::Object(object, style.clone()));
                        }
                        Drawn::Float(float) => line.mark(Mark::Float(Rc::new(float))),
                        Drawn::Rule(rule) => {
                            line.mark(Mark::Rule(rule));
                            let object = Object {
                                ascent: rule.height,
                                ..Object::default()
                            };
                            line.spans.push(Span::Object(object, style.clone()));
                        }
                    }
                }
            }
            "ruby" => {
                if let Some(base) = node.child("rubyBase") {
                    self.walk(base, within, line);
                }
            }
            _ => {}
        }
    }

    fn field_piece(
        &mut self,
        node: Node<'a>,
        letters: &Letters,
        within: &Within,
        line: &mut Line<'a>,
    ) {
        if node.name() == "instrText" {
            if let Some(field) = self.fields.last_mut().filter(|field| !field.is_result) {
                field.code.push_str(node.text().unwrap_or_default());
            }
            return;
        }
        match node.attr("fldCharType") {
            Some("begin") => self.fields.push(Field {
                node,
                code: String::new(),
                is_result: false,
                is_known: false,
                link: None,
            }),
            Some("separate") => self.show_field(letters, within, line),
            Some("end") => {
                if self.fields.last().is_some_and(|field| !field.is_result) {
                    self.show_field(letters, within, line);
                }
                self.fields.pop();
            }
            _ => {}
        }
    }

    /// Works out what the field just read shows, where that isn't what was
    /// kept of it.
    fn show_field(&mut self, letters: &Letters, within: &Within, line: &mut Line<'a>) {
        let Some(mut field) = self.fields.pop() else {
            return;
        };
        field.is_result = true;
        if !self.is_shown() {
            self.fields.push(field);
            return;
        }
        let words = field_words(&field.code);
        let mut words = words.iter().map(String::as_str);
        let name = words.next().unwrap_or_default().to_uppercase();
        let words: Vec<&str> = words.collect();
        let after = |switch: &str| {
            let at = words
                .iter()
                .position(|word| word.eq_ignore_ascii_case(switch))?;
            words.get(at + 1).copied()
        };
        let mut style = self.style(letters, within, false);
        if name == "FORMCHECKBOX" {
            let node = field.node.at(&["ffData", "checkBox"]);
            let is_on = node
                .and_then(|node| node.switch("checked").or_else(|| node.switch("default")))
                .unwrap_or(false);
            let size = node
                .and_then(|node| node.child("size")?.number("val"))
                .map_or(style.size, |size| (size / 1.5).clamp(1., 200.));
            line.spans.push(Span::Object(check_box(size, is_on), style));
            field.is_known = true;
            self.fields.push(field);
            return;
        }
        let shown = match name.as_str() {
            "PAGE" => self.numbers.map(|numbers| {
                match after("\\*").and_then(|kind| {
                    let count: usize = numbers.page.parse().ok()?;
                    Some((kind, count))
                }) {
                    Some(("ROMAN", count)) => count_in("upperRoman", count as i64),
                    Some(("roman", count)) => count_in("lowerRoman", count as i64),
                    _ => numbers.page.clone(),
                }
            }),
            "NUMPAGES" => self.numbers.map(|numbers| numbers.pages.clone()),
            "SECTIONPAGES" => self.numbers.map(|numbers| numbers.section.clone()),
            "HYPERLINK" => {
                let place = after("\\l").map(|name| Target::Place(name.to_owned()));
                let address = words.first().filter(|word| !word.starts_with('\\'));
                field.link = address
                    .and_then(|address| Target::web(address))
                    .or(place)
                    .map(Arc::new);
                None
            }
            "REF" | "PAGEREF" | "NOTEREF" => {
                if words.iter().any(|word| word.eq_ignore_ascii_case("\\h")) {
                    let place = words.first().map(|name| Target::Place((*name).to_owned()));
                    field.link = place.map(Arc::new);
                }
                None
            }

            "FORMDROPDOWN" => field.node.at(&["ffData", "ddList"]).and_then(|list| {
                let index = list
                    .child("result")
                    .or(list.child("default"))
                    .and_then(|node| node.number("val"))
                    .unwrap_or(0.);
                let entry = list.all("listEntry").nth(index.max(0.) as usize)?;
                Some(entry.val()?.to_owned())
            }),
            "SYMBOL" => words
                .first()
                .and_then(|code| match code.strip_prefix("0x") {
                    Some(code) => u32::from_str_radix(code, 16).ok(),
                    None => code.parse().ok(),
                })
                .and_then(char::from_u32)
                .map(|character| {
                    let mut changed = Style::clone(&style);
                    if let Some(family) = after("\\f") {
                        changed.family = family.into();
                    }
                    if let Some(size) = after("\\s").and_then(number) {
                        changed.size = size / 0.75;
                    }
                    style = Rc::new(changed);
                    character.to_string()
                }),
            "MACROBUTTON" => Some(words.get(1..).unwrap_or_default().join(" ")),
            _ => None,
        };
        if let Some(shown) = shown {
            field.is_known = true;
            self.words(&shown, letters, &style, within, line);
        }
        self.fields.push(field);
    }
}

/// A box to check in a form, as wide as letters of this size are tall.
fn check_box(size: f32, is_on: bool) -> Object {
    let side = size * 0.8;
    let (left, top) = (size * 0.1, side * -0.9);
    let (right, bottom) = (left + side, top + side);
    let pen = Arc::new(Pen {
        color: Color::BLACK,
        width: 1.,
        ..Pen::default()
    });
    let mut outline = Outline::rect(Rect::new(left, top, side, side));
    if is_on {
        outline
            .0
            .extend(Outline::line(&[(left, top), (right, bottom)]).0);
        outline
            .0
            .extend(Outline::line(&[(left, bottom), (right, top)]).0);
    }
    Object {
        width: size,
        ascent: side * 0.9,
        descent: side * 0.1,
        items: vec![Item::Stroke(Arc::new(outline), pen)],
    }
}

/// The words of a field's code, those in quotes being one.
fn field_words(code: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut is_quoted = false;
    for character in code.chars() {
        match character {
            '"' | '“' | '”' => is_quoted = !is_quoted,
            _ if character.is_whitespace() && !is_quoted => {
                if words.last().is_some_and(|word| !word.is_empty()) {
                    words.push(String::new());
                }
            }
            _ => {
                if let Some(word) = words.last_mut() {
                    word.push(character);
                }
            }
        }
    }
    words
}

/// Whether two elements say the same.
fn is_alike(one: Node, other: Node) -> bool {
    one.attributes().len() == other.attributes().len()
        && one
            .attributes()
            .all(|entry| other.attr(entry.name()) == Some(entry.value()))
}

/// A line of text, as something drawn.
pub fn still(text: &Text) -> Object {
    let width = text.widths().1;
    let line = text.line(0, 0., width + 1., &Stops::default());
    let mut items = Vec::new();
    text.draw(
        &line,
        (0., width),
        0.,
        (-line.ascent, line.descent),
        Align::Left,
        &mut items,
    );
    Object {
        width,
        ascent: line.ascent,
        descent: line.descent,
        items,
    }
}
