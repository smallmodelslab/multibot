//! The styles a document names, and its numbered lists.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::look::{Dress, Letters, Manner};
use crate::{
    drawing::color::Skin,
    numerals,
    xml::{Look as _, Node},
};

/// How many styles may stand on one another.
const DEEPEST: usize = 40;

pub struct Styles<'a> {
    nodes: HashMap<&'a str, Node<'a>>,
    pub usual_paragraph: Option<&'a str>,
    pub usual_table: Option<&'a str>,
    /// What everything starts from.
    pub base: (Manner, Letters),
    known: RefCell<HashMap<&'a str, Rc<(Manner, Letters)>>>,
}

/// The part of a table a style may dress on its own, the most general first.
pub const PARTS: &[&str] = &[
    "band1Vert",
    "band2Vert",
    "band1Horz",
    "band2Horz",
    "firstCol",
    "lastCol",
    "firstRow",
    "lastRow",
    "neCell",
    "nwCell",
    "seCell",
    "swCell",
];

/// What a table's style makes of the whole of it, or of a part.
#[derive(Clone, Default)]
pub struct Touch {
    pub manner: Manner,
    pub letters: Letters,
    pub table: Dress,
    pub cell: Dress,
}

impl Touch {
    fn read(node: Node, skin: &Skin) -> Self {
        Self {
            manner: Manner::read(node.child("pPr"), skin),
            letters: Letters::read(node.child("rPr"), skin),
            table: Dress::read(node.child("tblPr"), skin),
            cell: Dress::read(node.child("tcPr"), skin),
        }
    }

    pub fn over(&self, under: &Self) -> Self {
        Self {
            manner: self.manner.over(&under.manner),
            letters: self.letters.over(&under.letters),
            table: self.table.over(&under.table),
            cell: self.cell.over(&under.cell),
        }
    }
}

#[derive(Default)]
pub struct TableStyle {
    pub whole: Touch,
    pub parts: HashMap<&'static str, Touch>,
    /// How many rows and columns make a band.
    pub bands: (usize, usize),
}

impl<'a> Styles<'a> {
    pub fn read(root: Option<Node<'a>>, skin: &Skin<'a>) -> Self {
        let mut nodes = HashMap::new();
        let (mut usual_paragraph, mut usual_table) = (None, None);
        for style in root.into_iter().flat_map(|root| root.all("style")) {
            let Some(id) = style.attr("styleId") else {
                continue;
            };
            nodes.insert(id, style);
            if style.attr("default").is_some_and(crate::xml::is_true) {
                match style.attr("type") {
                    Some("paragraph") => usual_paragraph = Some(id),
                    Some("table") => usual_table = Some(id),
                    _ => {}
                }
            }
        }
        let base = |path: &[&str]| root.and_then(|root| root.at(path));
        Self {
            nodes,
            usual_paragraph,
            usual_table,
            base: (
                Manner::read(base(&["docDefaults", "pPrDefault", "pPr"]), skin),
                Letters::read(base(&["docDefaults", "rPrDefault", "rPr"]), skin),
            ),
            known: RefCell::default(),
        }
    }

    /// A style and those it stands on, itself first.
    fn chain(&self, id: &str) -> Vec<Node<'a>> {
        let mut chain: Vec<Node<'a>> = Vec::new();
        let mut next = self.nodes.get(id).copied();
        while let Some(node) = next
            && chain.len() < DEEPEST
            && !chain.contains(&node)
        {
            chain.push(node);
            next = node
                .child("basedOn")
                .and_then(|node| self.nodes.get(node.val()?).copied());
        }
        chain
    }

    /// Something a style says, or one it stands on.
    pub fn find(&self, id: &str, path: &[&str]) -> Option<Node<'a>> {
        self.chain(id).into_iter().find_map(|node| node.at(path))
    }

    /// What a paragraph or character style says, with those it stands on.
    pub fn get(&self, id: &str, skin: &Skin<'a>) -> Rc<(Manner, Letters)> {
        let Some((id, _)) = self.nodes.get_key_value(id) else {
            return Rc::default();
        };
        if let Some(known) = self.known.borrow().get(id) {
            return known.clone();
        }
        let mut look = (Manner::default(), Letters::default());
        for node in self.chain(id) {
            look = (
                look.0.over(&Manner::read(node.child("pPr"), skin)),
                look.1.over(&Letters::read(node.child("rPr"), skin)),
            );
        }
        let look = Rc::new(look);
        self.known.borrow_mut().insert(id, look.clone());
        look
    }

    pub fn table(&self, id: Option<&str>, skin: &Skin<'a>) -> TableStyle {
        let mut style = TableStyle::default();
        let size = |node: Node, name| {
            node.child("tblPr")?
                .child(name)?
                .number("val")
                .map(|size| size.clamp(1., 100.) as usize)
        };
        let mut bands = (None, None);
        for node in id.map(|id| self.chain(id)).unwrap_or_default() {
            style.whole = style.whole.over(&Touch::read(node, skin));
            bands.0 = bands.0.or(size(node, "tblStyleRowBandSize"));
            bands.1 = bands.1.or(size(node, "tblStyleColBandSize"));
            for part in node.all("tblStylePr") {
                let Some(name) = part
                    .attr("type")
                    .and_then(|name| PARTS.iter().find(|part| **part == name))
                else {
                    continue;
                };
                let touch = Touch::read(part, skin);
                let touch = match style.parts.get(name) {
                    Some(above) => above.over(&touch),
                    None => touch,
                };
                style.parts.insert(name, touch);
            }
        }
        style.bands = (bands.0.unwrap_or(1), bands.1.unwrap_or(1));
        style
    }
}

/// One level of a list, as one of the lists made from it has it.
#[derive(Clone, Copy)]
pub struct Level<'a> {
    pub node: Node<'a>,
    /// Where counting starts instead.
    start: Option<i64>,
}

impl<'a> Level<'a> {
    fn start(&self) -> i64 {
        self.start.unwrap_or_else(|| {
            self.node
                .child("start")
                .and_then(|node| node.number("val"))
                .map_or(0, |start| start.clamp(0., 1e9) as i64)
        })
    }
}

#[derive(Default)]
pub struct Lists<'a> {
    /// What lists are made from.
    patterns: HashMap<&'a str, Node<'a>>,
    lists: HashMap<&'a str, Node<'a>>,
    /// How far each pattern has counted on each level.
    counts: RefCell<HashMap<&'a str, [Option<i64>; 9]>>,
    /// The lists and levels that have started over where they say to.
    started: RefCell<HashSet<(&'a str, usize)>>,
}

impl<'a> Lists<'a> {
    pub fn read(root: Option<Node<'a>>) -> Self {
        let all = |name: &'static str, id: &'static str| {
            root.into_iter()
                .flat_map(move |root| root.all(name))
                .filter_map(move |node| Some((node.attr(id)?, node)))
                .collect()
        };
        Self {
            patterns: all("abstractNum", "abstractNumId"),
            lists: all("num", "numId"),
            ..Self::default()
        }
    }

    fn pattern(&self, list: &str, styles: &Styles<'a>) -> Option<(&'a str, Node<'a>)> {
        let find = |list: &str| {
            let id = self.lists.get(list)?.child("abstractNumId")?.val()?;
            Some((id, *self.patterns.get(id)?))
        };
        let (id, node) = find(list)?;
        // Some only name a style that has the list.
        let through = || {
            let style = node.child("numStyleLink")?.val()?;
            let list = styles
                .nodes
                .get(style)?
                .at(&["pPr", "numPr", "numId"])?
                .val()?;
            find(list)
        };
        Some(through().unwrap_or((id, node)))
    }

    pub fn level(&self, list: &str, level: usize, styles: &Styles<'a>) -> Option<Level<'a>> {
        let at = |node: &Node| node.number("ilvl") == Some(level as f32);
        let own = self.lists.get(list)?.all("lvlOverride").find(at);
        let start = own
            .and_then(|own| own.child("startOverride")?.number("val"))
            .map(|start| start.clamp(0., 1e9) as i64);
        let node = own
            .and_then(|own| own.child("lvl"))
            .or_else(|| self.pattern(list, styles)?.1.all("lvl").find(at))?;
        Some(Level { node, start })
    }

    /// The level of a list that a paragraph style stands for.
    pub fn level_of(&self, list: &str, style: &str, styles: &Styles<'a>) -> usize {
        self.pattern(list, styles)
            .and_then(|(_, node)| {
                node.all("lvl")
                    .find(|level| level.child("pStyle").and_then(|node| node.val()) == Some(style))?
                    .number("ilvl")
            })
            .map_or(0, |level| level.clamp(0., 8.) as usize)
    }

    /// Counts one more on a level, and writes its number.
    pub fn next(&self, list: &str, level: usize, styles: &Styles<'a>) -> String {
        let Some((list, _)) = self.lists.get_key_value(list) else {
            return String::new();
        };
        let Some((pattern, _)) = self.pattern(list, styles) else {
            return String::new();
        };
        let levels: Vec<Option<Level>> = (0..=level)
            .map(|level| self.level(list, level, styles))
            .collect();
        let Some(Some(own)) = levels.last() else {
            return String::new();
        };
        let mut counts = self.counts.borrow_mut();
        let counts = counts.entry(pattern).or_default();
        let starts_over = own.start.is_some() && self.started.borrow_mut().insert((list, level));
        counts[level] = Some(match counts[level] {
            Some(count) if !starts_over => count.saturating_add(1),
            _ => own.start(),
        });
        // Those further in start again, unless they only do so after a level
        // further out than this.
        for (deeper, count) in counts.iter_mut().enumerate().skip(level + 1) {
            let restart = self
                .level(list, deeper, styles)
                .and_then(|it| it.node.child("lvlRestart")?.number("val"));
            if restart.is_none_or(|after| after != 0. && level < after as usize) {
                *count = None;
            }
        }
        let is_plain = own.node.switch("isLgl").unwrap_or(false);
        let mut words = String::new();
        let pattern = own.node.child("lvlText").and_then(|node| node.val());
        let mut characters = pattern.unwrap_or_default().chars().peekable();
        while let Some(character) = characters.next() {
            let place = characters
                .peek()
                .and_then(|next| next.to_digit(10))
                .filter(|digit| character == '%' && *digit > 0);
            let Some(place) = place else {
                words.push(character);
                continue;
            };
            characters.next();
            let place = place as usize - 1;
            if let Some(Some(level)) = levels.get(place) {
                let count = *counts[place].get_or_insert_with(|| level.start());
                let kind = level.node.child("numFmt").and_then(|node| node.val());
                let kind = kind.filter(|kind| !is_plain || *kind == "none");
                words.push_str(&count_in(kind.unwrap_or("decimal"), count));
            }
        }
        words
    }
}

/// A number, written in one of the ways the format names.
pub fn count_in(kind: &str, number: i64) -> String {
    let Ok(count) = usize::try_from(number) else {
        return number.to_string();
    };
    match kind {
        "none" | "bullet" => String::new(),
        "upperLetter" => numerals::letters(count).to_uppercase(),
        "lowerLetter" => numerals::letters(count),
        "upperRoman" => numerals::roman(count).to_uppercase(),
        "lowerRoman" => numerals::roman(count),
        "ordinal" => numerals::ordinal(count),
        "decimalZero" => format!("{count:02}"),
        "numberInDash" => format!("- {count} -"),
        "chicago" => {
            const MARKS: [&str; 4] = ["*", "†", "‡", "§"];
            let at = count.max(1) - 1;
            MARKS[at % 4].repeat((at / 4 + 1).min(20))
        }
        "decimalEnclosedCircle" | "decimalEnclosedCircleChinese" if (1..=20).contains(&count) => {
            char::from_u32(0x2460 + count as u32 - 1)
                .unwrap_or('•')
                .to_string()
        }
        kind if kind.contains("hinese")
            || kind.contains("apanese")
            || kind.contains("deograph")
            || kind.contains("aiwanese") =>
        {
            numerals::han(count)
        }
        _ => number.to_string(),
    }
}
