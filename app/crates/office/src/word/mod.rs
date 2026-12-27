//! Word documents: read into paragraphs and tables, then set on pages.

mod anchor;
mod build;
mod compose;
mod look;
mod section;
mod set;
mod styles;
mod table;
mod vml;

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use gpui::TextSystem;

use crate::{
    bytes::{DAMAGED, Unreadable, refuse_locked},
    drawing::{
        Desk,
        color::{Skin, Theme},
    },
    package::Package,
    page::{Color, Rect},
    pages::Document,
    parts::{Parts, Store},
    text::Shaper,
    xml::{Look as _, Node},
};
use look::TWIP;
use section::Section;
use styles::{Lists, Styles};

pub fn read(bytes: Arc<[u8]>, system: Arc<TextSystem>) -> Result<Document, Unreadable> {
    refuse_locked(&bytes)?;
    let package = Arc::new(Package::open(bytes)?);
    let main = package.main("word/document.xml");
    let store = Store::default();
    let desk = Desk {
        parts: Parts::new(package, &store),
        shaper: Shaper::new(system, None),
    };
    let root = desk.parts.root(&main)?;
    let body = root.child("body").ok_or(DAMAGED)?;
    let word = Word::new(&desk, main, root);
    Ok(Document::new(compose::pages(&word, body), 1.))
}

/// A document and all that its text goes by.
struct Word<'a, 's> {
    desk: &'s Desk<'a>,
    /// The part the text is in.
    main: String,
    skin: Skin<'a>,
    styles: Styles<'a>,
    lists: Lists<'a>,
    settings: Settings<'a>,
    /// Notes at the foot of pages, and those at the end.
    notes: [Notes<'a>; 2],
    /// How many of each there have been.
    counts: RefCell<[usize; 2]>,
    /// The colour behind the pages.
    background: Option<Color>,
    /// The page, and what its margins leave: what some shapes are sized by.
    paper: [Rect; 2],
}

struct Settings<'a> {
    /// How far tab stops are from one another where none are set.
    tab: f32,
    /// Even pages have heads and feet of their own.
    has_even: bool,
    /// Which version of Word it is laid out as.
    mode: usize,
    /// The space after a paragraph and before the next are both kept.
    adds_spaces: bool,
    /// Lines that end with a break are not stretched when others are.
    keeps_broken: bool,
    /// How notes are numbered.
    signs: [&'a str; 2],
}

#[derive(Default)]
struct Notes<'a> {
    part: String,
    by_id: HashMap<&'a str, Node<'a>>,
}

/// What a page's own numbers are, for heads and feet.
#[derive(Clone, Debug, Default, PartialEq)]
struct Numbers {
    page: String,
    pages: String,
    section: String,
}

impl<'a, 's> Word<'a, 's> {
    fn new(desk: &'s Desk<'a>, main: String, root: Node<'a>) -> Self {
        let parts = &desk.parts;
        let of_kind = |kind| {
            let part = parts.of_kind(&main, kind)?;
            let root = parts.root(&part).ok()?;
            Some((part, root))
        };
        let settings = of_kind("settings").map(|(_, root)| root);
        let theme = of_kind("theme")
            .map(|(part, root)| Theme::read(root, part))
            .unwrap_or_default();
        let map = settings
            .and_then(|node| node.child("clrSchemeMapping"))
            .into_iter()
            .flat_map(|node| node.attributes())
            .map(|entry| {
                let to = match entry.value() {
                    "light1" => "lt1",
                    "dark1" => "dk1",
                    "light2" => "lt2",
                    "dark2" => "dk2",
                    name => name,
                };
                let from = match entry.name() {
                    "t1" => "tx1",
                    "t2" => "tx2",
                    name => name,
                };
                (from.to_owned(), to.to_owned())
            })
            .collect();
        let skin = Skin {
            theme: Rc::new(theme),
            map: Rc::new(map),
            hold: None,
        };
        let notes = |kind, name| {
            of_kind(kind)
                .map(|(part, root)| Notes {
                    part,
                    by_id: root
                        .all(name)
                        .filter_map(|note| Some((note.attr("id")?, note)))
                        .collect(),
                })
                .unwrap_or_default()
        };
        let switch = |name| settings.and_then(|node| node.switch(name)).unwrap_or(false);
        let compat = settings.and_then(|node| node.child("compat"));
        let compat_has = |name| compat.and_then(|node| node.switch(name)).unwrap_or(false);
        let background = root
            .child("background")
            .filter(|_| switch("displayBackgroundShape"))
            .and_then(|node| look::color(node, "color", &skin));
        if let Some((_, root)) = of_kind("fontTable") {
            for font in root.all("font") {
                let about = |name| font.child(name).and_then(|node| node.val());
                if let Some(name) = font.attr("name") {
                    desk.shaper
                        .fonts
                        .describe(name, about("altName"), about("family"));
                }
            }
        }
        let sign = |name, usual| {
            settings
                .and_then(|node| node.at(&[name, "numFmt"])?.val())
                .unwrap_or(usual)
        };
        let mut word = Self {
            styles: Styles::read(of_kind("styles").map(|(_, root)| root), &skin),
            lists: Lists::read(of_kind("numbering").map(|(_, root)| root)),
            settings: Settings {
                tab: settings
                    .and_then(|node| node.child("defaultTabStop")?.number("val"))
                    .map_or(48., |every| every * TWIP),
                has_even: switch("evenAndOddHeaders"),
                mode: compat
                    .into_iter()
                    .flat_map(|node| node.all("compatSetting"))
                    .find(|node| node.attr("name") == Some("compatibilityMode"))
                    .and_then(|node| node.number("val"))
                    .map_or(12, |mode| mode as usize),
                adds_spaces: compat_has("doNotUseHTMLParagraphAutoSpacing"),
                keeps_broken: compat_has("doNotExpandShiftReturn"),
                signs: [
                    sign("footnotePr", "decimal"),
                    sign("endnotePr", "lowerRoman"),
                ],
            },
            notes: [notes("footnotes", "footnote"), notes("endnotes", "endnote")],
            counts: RefCell::default(),
            background,
            paper: Default::default(),
            desk,
            main,
            skin,
        };
        let last = root
            .child("body")
            .and_then(|body| body.kids().filter(|node| node.name() == "sectPr").last());
        let section = Section::read(last, None, &word);
        word.paper = [section.page(), section.body()];
        word
    }
}
