//! Slides: each laid over its layout and its master, which give it what it
//! doesn't say itself.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use gpui::TextSystem;

use crate::{
    bytes::{DAMAGED, Unreadable, refuse_locked},
    drawing::{
        Desk, EMU,
        body::{Body, PITCH},
        color::{Skin, Theme},
        fill::Fill,
        shape::{Look, upright},
        stand::{Frame, Stand},
        table::Table,
    },
    package::Package,
    page::{Item, Outline, Page, Rect, Target},
    pages::Document,
    parts::{Parts, Store},
    text::Shaper,
    xml::{Look as _, Node, is_true},
};

/// How wide a slide is at full size.
const WIDTH: f32 = 960.;
/// How deep shapes may be grouped.
const DEEPEST: usize = 60;

pub fn read(bytes: Arc<[u8]>, system: Arc<TextSystem>) -> Result<Document, Unreadable> {
    refuse_locked(&bytes)?;
    let package = Arc::new(Package::open(bytes)?);
    let main = package.main("ppt/presentation.xml");
    let store = Store::default();
    let desk = Desk {
        parts: Parts::new(package, &store),
        shaper: Shaper::new(system, Some(PITCH)),
    };
    let root = desk.parts.root(&main)?;
    let size = root.child("sldSz").ok_or(DAMAGED)?;
    let side = |name| Some((size.number(name)? / EMU).clamp(10., 10_000.));
    let (width, height) = side("cx").zip(side("cy")).ok_or(DAMAGED)?;
    let deck = Deck {
        desk: &desk,
        text: root.child("defaultTextStyle"),
        tables: desk
            .parts
            .of_kind(&main, "tableStyles")
            .and_then(|part| desk.parts.root(&part).ok()),
        themes: RefCell::default(),
    };
    let slides: Vec<String> = root
        .child("sldIdLst")
        .into_iter()
        .flat_map(|list| list.all("sldId"))
        .filter_map(|slide| desk.parts.target(&main, slide.relation("id")?))
        .collect();
    let mut pages = Vec::with_capacity(slides.len());
    for (index, part) in slides.iter().enumerate() {
        let mut page = Page {
            width,
            height,
            items: vec![Item::Place(part.as_str().into(), (0., 0.))],
        };
        // One slide that can't be read doesn't take the others with it.
        if let Ok(root) = desk.parts.root(part) {
            deck.slide(root, part, index + 1, &mut page);
        }
        pages.push(page);
    }
    if pages.is_empty() {
        return Err(Unreadable("There are no slides in this file."));
    }
    Ok(Document::new(pages, WIDTH / width))
}

struct Deck<'a, 's> {
    desk: &'s Desk<'a>,
    /// The look of text that nothing else gives one.
    text: Option<Node<'a>>,
    tables: Option<Node<'a>>,
    themes: RefCell<HashMap<String, Rc<Theme<'a>>>>,
}

/// A slide, a layout or a master, as it is being drawn.
struct Sheet<'a> {
    part: String,
    skin: Skin<'a>,
    /// Those under it that give its placeholders their look, the closest
    /// first.
    under: Vec<Node<'a>>,
    /// The master's, by what kind of text it is.
    styles: Option<Node<'a>>,
    is_slide: bool,
    number: usize,
}

/// Which of the master's styles a placeholder's text has.
fn class(kind: &str) -> &str {
    match kind {
        "title" | "ctrTitle" => "title",
        "dt" | "ftr" | "sldNum" | "hdr" => kind,
        _ => "body",
    }
}

fn placeholder(shape: Node<'_>) -> Option<Node<'_>> {
    shape
        .kids()
        .find(|node| node.name().starts_with("nv"))?
        .at(&["nvPr", "ph"])
}

/// The placeholder of a layout or master that a shape stands in for.
fn stands_for<'a>(tree: Node<'a>, wanted: Node<'a>, is_master: bool) -> Option<Node<'a>> {
    let kind = |node: Node<'a>| node.attr("type").unwrap_or("obj");
    let all = || {
        tree.kids()
            .filter_map(|shape| Some((shape, placeholder(shape)?)))
    };
    if !is_master && let Some(index) = wanted.attr("idx") {
        let found = all().find(|(_, node)| node.attr("idx") == Some(index));
        if let Some((shape, _)) = found {
            return Some(shape);
        }
    }
    all()
        .find(|(_, node)| kind(*node) == kind(wanted))
        .or_else(|| all().find(|(_, node)| class(kind(*node)) == class(kind(wanted))))
        .map(|(shape, _)| shape)
}

impl<'a> Deck<'a, '_> {
    fn theme(&self, part: Option<String>) -> Rc<Theme<'a>> {
        let Some(part) = part else {
            return Rc::default();
        };
        self.themes
            .borrow_mut()
            .entry(part)
            .or_insert_with_key(|part| {
                Rc::new(
                    self.desk
                        .parts
                        .root(part)
                        .map(|root| Theme::read(root, part.clone()))
                        .unwrap_or_default(),
                )
            })
            .clone()
    }

    fn slide(&self, slide: Node<'a>, part: &str, number: usize, page: &mut Page) {
        let parts = &self.desk.parts;
        let layout_part = parts.of_kind(part, "slideLayout").unwrap_or_default();
        let master_part = parts
            .of_kind(&layout_part, "slideMaster")
            .unwrap_or_default();
        let (layout, master) = (parts.root(&layout_part).ok(), parts.root(&master_part).ok());
        let theme = self.theme(parts.of_kind(&master_part, "theme"));

        let map = |node: Node<'a>| -> HashMap<String, String> {
            node.attributes()
                .map(|entry| (entry.name().to_owned(), entry.value().to_owned()))
                .collect()
        };
        let usual = master
            .and_then(|master| master.child("clrMap"))
            .map(map)
            .unwrap_or_default();
        // A slide goes by its layout's, where that has one of its own.
        let skin = |nodes: &[Option<Node<'a>>]| {
            let own = nodes
                .iter()
                .flatten()
                .find_map(|node| node.at(&["clrMapOvr", "overrideClrMapping"]))
                .map(map);
            Skin {
                theme: theme.clone(),
                map: Rc::new(own.unwrap_or_else(|| usual.clone())),
                hold: None,
            }
        };
        let tree = |node: Option<Node<'a>>| node?.at(&["cSld", "spTree"]);
        let styles = master.and_then(|master| master.child("txStyles"));
        let sheet = |node: Option<Node<'a>>, part: &str, under: &[Option<Node<'a>>]| Sheet {
            part: part.to_owned(),
            skin: skin(&[node]),
            under: under.iter().copied().flatten().collect(),
            styles,
            is_slide: false,
            number,
        };
        let own = Sheet {
            is_slide: true,
            skin: skin(&[Some(slide), layout]),
            ..sheet(Some(slide), part, &[tree(layout), tree(master)])
        };

        let whole = Rect::new(0., 0., page.width, page.height);
        let backdrop = [
            (Some(slide), part),
            (layout, &layout_part),
            (master, &master_part),
        ]
        .into_iter()
        .find_map(|(node, part)| Some((node?.at(&["cSld", "bg"])?, part)));
        if let Some((node, part)) = backdrop
            && let Some(fill) = self.backdrop(node, &own.skin, part)
        {
            page.items.extend(fill.over(Outline::rect(whole), whole));
        }

        let shows = |node: Option<Node<'a>>| {
            node.and_then(|node| node.attr("showMasterSp"))
                .is_none_or(is_true)
        };
        if shows(Some(slide)) {
            if shows(layout)
                && let Some(tree) = tree(master)
            {
                let sheet = sheet(master, &master_part, &[]);
                self.tree(tree, &sheet, Frame::SAME, None, DEEPEST, &mut page.items);
            }
            if let Some(shapes) = tree(layout) {
                let sheet = sheet(layout, &layout_part, &[tree(master)]);
                self.tree(shapes, &sheet, Frame::SAME, None, DEEPEST, &mut page.items);
            }
        }
        if let Some(tree) = tree(Some(slide)) {
            self.tree(tree, &own, Frame::SAME, None, DEEPEST, &mut page.items);
        }
    }

    fn backdrop(&self, node: Node<'a>, skin: &Skin<'a>, part: &str) -> Option<Fill> {
        if let Some(properties) = node.child("bgPr") {
            return self.desk.fill(properties, skin, part);
        }
        let chosen = node.child("bgRef")?;
        let skin = skin.with(skin.color(chosen));
        let (node, part) = self.desk.themed(&skin, chosen.number("idx")? as usize)?;
        self.desk.read_fill(node, &skin, part)
    }

    fn tree(
        &self,
        tree: Node<'a>,
        sheet: &Sheet<'a>,
        frame: Frame,
        group: Option<&Fill>,
        left: usize,
        items: &mut Vec<Item>,
    ) {
        let Some(left) = left.checked_sub(1) else {
            return;
        };
        for shape in tree.kids() {
            let about = shape
                .kids()
                .find(|node| node.name().starts_with("nv"))
                .and_then(|node| node.child("cNvPr"));
            if about
                .and_then(|node| node.attr("hidden"))
                .is_some_and(is_true)
            {
                continue;
            }
            let from = items.len();
            match shape.name() {
                "sp" | "cxnSp" | "pic" => self.shape(shape, sheet, frame, group, items),
                "graphicFrame" => self.graphic(shape, sheet, frame, left, items),
                "grpSp" => {
                    let properties = shape.child("grpSpPr");
                    let place = properties.and_then(|node| node.child("xfrm"));
                    let mut inner = frame;
                    if let Some(node) = place
                        && let Some(stand) = Stand::read(node)
                    {
                        inner = stand.inside(node, frame);
                    }
                    let fill =
                        properties.and_then(|node| self.desk.fill(node, &sheet.skin, &sheet.part));
                    self.tree(shape, sheet, inner, fill.as_ref().or(group), left, items);
                }
                _ => {}
            }
            // The whole of a shape may lead somewhere.
            let link = about
                .and_then(|node| node.child("hlinkClick"))
                .and_then(|node| {
                    let relations = self.desk.parts.relations(&sheet.part);
                    let relation = relations.get(node.relation("id")?)?;
                    if relation.is_outside {
                        Target::web(&relation.target)
                    } else {
                        Some(Target::Place(relation.target.clone()))
                    }
                });
            if let Some(target) = link
                && let Some(area) = self.stand(shape, sheet).map(|(stand, _)| {
                    let rect = frame.rect(stand.rect);
                    stand.turn(rect).then(frame.turn).around_rect(rect)
                })
                && items.len() > from
            {
                items.push(Item::Link(area, Arc::new(target)));
            }
        }
    }

    /// Where a shape stands, and what it stands in for.
    fn stand(&self, shape: Node<'a>, sheet: &Sheet<'a>) -> Option<(Stand, Vec<Node<'a>>)> {
        let above = placeholder(shape)
            .map(|wanted| {
                let last = sheet.under.len().saturating_sub(1);
                sheet
                    .under
                    .iter()
                    .enumerate()
                    .filter_map(|(at, tree)| {
                        let is_master = at == last && (sheet.is_slide || last == 0);
                        stands_for(*tree, wanted, is_master)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let own = shape
            .child("xfrm")
            .or(shape.at(&["spPr", "xfrm"]))
            .and_then(Stand::read);
        let stand = own.or_else(|| {
            above
                .iter()
                .find_map(|shape| Stand::read(shape.at(&["spPr", "xfrm"])?))
        })?;
        Some((stand, above))
    }

    fn shape(
        &self,
        shape: Node<'a>,
        sheet: &Sheet<'a>,
        frame: Frame,
        group: Option<&Fill>,
        items: &mut Vec<Item>,
    ) {
        let holder = placeholder(shape);
        // Placeholders are for what is laid over them to fill.
        if holder.is_some() && !sheet.is_slide {
            return;
        }
        let Some((stand, above)) = self.stand(shape, sheet) else {
            return;
        };
        let rect = frame.rect(stand.rect);
        let by = stand.turn(rect).then(frame.turn);
        let looks: Vec<Node> = above
            .iter()
            .filter_map(|shape| shape.child("spPr"))
            .collect();
        let style = shape.child("style");
        let look = Look {
            own: shape.child("spPr"),
            style,
            above: &looks,
            photo: self.desk.fill(shape, &sheet.skin, &sheet.part),
            skin: &sheet.skin,
            part: &sheet.part,
            group,
        };
        let text = self.desk.shape(&look, rect, &by, items);
        let Some(node) = shape.child("txBody") else {
            return;
        };
        let kind = holder.map(|node| class(node.attr("type").unwrap_or("obj")));
        let named = |name| sheet.styles.and_then(|styles| styles.child(name));
        let mut styles: Vec<Node> = above
            .iter()
            .filter_map(|shape| shape.at(&["txBody", "lstStyle"]))
            .collect();
        match kind {
            Some("title") => styles.extend(named("titleStyle")),
            Some("body") => styles.extend(named("bodyStyle")),
            _ => {
                styles.extend(self.text);
                styles.extend(named("otherStyle"));
            }
        }
        let frames: Vec<Node> = above
            .iter()
            .filter_map(|shape| shape.at(&["txBody", "bodyPr"]))
            .collect();
        let family = style
            .and_then(|style| style.child("fontRef"))
            .and_then(|node| match node.attr("idx") {
                Some("major") => sheet.skin.theme.major.latin.clone(),
                Some("minor") => sheet.skin.theme.minor.latin.clone(),
                _ => None,
            });
        // Diagrams say where their text goes.
        let text = shape
            .child("txXfrm")
            .and_then(Stand::read)
            .map_or(text, |stand| frame.rect(stand.rect));
        self.desk.body(
            &Body {
                node,
                styles: &styles,
                frames: &frames,
                skin: &sheet.skin,
                part: &sheet.part,
                color: self.desk.text_color(style, &sheet.skin),
                bold: None,
                family,
                number: sheet.number,
            },
            text,
            &upright(&by, rect),
            items,
        );
    }

    /// Tables, charts, diagrams and what other programs put in.
    fn graphic(
        &self,
        shape: Node<'a>,
        sheet: &Sheet<'a>,
        frame: Frame,
        left: usize,
        items: &mut Vec<Item>,
    ) {
        let Some((stand, _)) = self.stand(shape, sheet) else {
            return;
        };
        let rect = frame.rect(stand.rect);
        let by = stand.turn(rect).then(frame.turn);
        let Some(data) = shape.at(&["graphic", "graphicData"]) else {
            return;
        };
        let parts = &self.desk.parts;
        if let Some(node) = data.child("tbl") {
            let text: Vec<Node> = self.text.into_iter().collect();
            self.desk.table(
                &Table {
                    node,
                    skin: &sheet.skin,
                    part: &sheet.part,
                    styles: self.tables,
                    text: &text,
                    number: sheet.number,
                },
                rect,
                &by,
                items,
            );
        } else if let Some(chart) = data.child("chart") {
            if let Some(part) = chart
                .relation("id")
                .and_then(|id| parts.target(&sheet.part, id))
            {
                self.desk.chart(&part, &sheet.skin, rect, items);
            }
        } else if let Some(ids) = data.child("relIds") {
            self.diagram(ids, sheet, rect, Frame { turn: by, ..frame }, left, items);
        } else if let Some(photo) = data.deep("pic") {
            // What another program made shows as the picture it left of it.
            let look = Look {
                own: photo.child("spPr"),
                style: None,
                above: &[],
                photo: self.desk.fill(photo, &sheet.skin, &sheet.part),
                skin: &sheet.skin,
                part: &sheet.part,
                group: None,
            };
            self.desk.shape(&look, rect, &by, items);
        }
    }

    /// A diagram, from the shapes that were kept of it.
    fn diagram(
        &self,
        ids: Node<'a>,
        sheet: &Sheet<'a>,
        rect: Rect,
        frame: Frame,
        left: usize,
        items: &mut Vec<Item>,
    ) {
        let parts = &self.desk.parts;
        let drawing = ids
            .relation("dm")
            .and_then(|id| parts.target(&sheet.part, id))
            .and_then(|part| parts.root(&part).ok())
            .and_then(|data| data.deep("dataModelExt")?.attr("relId"))
            .and_then(|id| parts.target(&sheet.part, id))
            .or_else(|| parts.of_kind(&sheet.part, "diagramDrawing"));
        let Some(part) = drawing else {
            return;
        };
        let Ok(root) = parts.root(&part) else {
            return;
        };
        if let Some(tree) = root.child("spTree") {
            let inner = Frame {
                offset: (rect.x, rect.y),
                ..frame
            };
            let sheet = Sheet {
                part,
                skin: sheet.skin.clone(),
                under: Vec::new(),
                styles: None,
                is_slide: true,
                number: sheet.number,
            };
            self.tree(tree, &sheet, inner, None, left, items);
        }
    }
}

/// Draws a diagram that isn't on a slide.
pub fn diagram<'a>(
    desk: &Desk<'a>,
    ids: Node<'a>,
    part: &str,
    skin: &Skin<'a>,
    rect: Rect,
    items: &mut Vec<Item>,
) {
    let deck = Deck {
        desk,
        text: None,
        tables: None,
        themes: RefCell::default(),
    };
    let sheet = Sheet {
        part: part.to_owned(),
        skin: skin.clone(),
        under: Vec::new(),
        styles: None,
        is_slide: true,
        number: 1,
    };
    deck.diagram(ids, &sheet, rect, Frame::SAME, DEEPEST, items);
}
