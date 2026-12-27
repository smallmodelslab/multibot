//! Sections: the size of their pages, their margins, columns, heads and feet.

use std::collections::HashMap;

use super::{
    Word,
    look::{Border, Stand, TWIP},
};
use crate::{
    page::Rect,
    xml::{Look as _, Node, is_true},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// Right under what comes before it.
    Here,
    Column,
    Page,
    Even,
    Odd,
}

pub struct Section<'a> {
    pub size: (f32, f32),
    /// Left, top, right, bottom.
    pub margins: [f32; 4],
    /// Margins that hold however tall the head and foot are.
    pub is_firm: [bool; 2],
    pub head: f32,
    pub foot: f32,
    /// Where columns start, from the left margin, and how wide they are.
    pub columns: Vec<(f32, f32)>,
    /// Whether lines are drawn between them.
    pub has_lines: bool,
    pub start: Start,
    /// The first page has a head and foot of its own.
    pub has_first: bool,
    /// The number of its first page, where it doesn't count on.
    pub first: Option<i64>,
    /// How its pages are numbered.
    pub count: &'a str,
    /// The parts its heads and feet are in, by whether they are feet and which
    /// pages they are for.
    pub edges: HashMap<(bool, &'a str), String>,
    pub stand: Stand,
    /// Around its pages: left, top, right, bottom.
    pub borders: [Option<Border>; 4],
    pub borders_from_page: bool,
    /// Which pages have them.
    pub bordered: &'a str,
    /// How far lines are from one another, where they are held to a grid.
    pub grid: Option<f32>,
}

impl<'a> Section<'a> {
    pub fn read(node: Option<Node<'a>>, before: Option<&Self>, word: &Word<'a, '_>) -> Self {
        let child = |name| node.and_then(|node| node.child(name));
        let twips = |parent: Option<Node<'a>>, name| {
            parent
                .and_then(|node| node.number(name))
                .map(|length| length * TWIP)
        };
        let page = child("pgSz");
        let size = (
            twips(page, "w").unwrap_or(816.).clamp(40., 4_000.),
            twips(page, "h").unwrap_or(1056.).clamp(40., 4_000.),
        );
        let around = child("pgMar");
        let gutter = twips(around, "gutter").unwrap_or(0.);
        let margin = |name, most: f32| twips(around, name).unwrap_or(96.).clamp(-most, most);
        let mut margins = [
            margin("left", size.0 * 0.9).max(0.) + gutter,
            margin("top", size.1 * 0.9),
            margin("right", size.0 * 0.9).max(0.),
            margin("bottom", size.1 * 0.9),
        ];
        let is_firm = [margins[1] < 0., margins[3] < 0.];
        margins[1] = margins[1].abs();
        margins[3] = margins[3].abs();
        if size.0 - margins[0] - margins[2] < 24. {
            (margins[0], margins[2]) = (0., 0.);
        }
        if size.1 - margins[1] - margins[3] < 24. {
            (margins[1], margins[3]) = (0., 0.);
        }
        let width = size.0 - margins[0] - margins[2];

        let columns = child("cols");
        let count = columns
            .and_then(|node| node.number("num"))
            .map_or(1, |count| count.clamp(1., 45.) as usize);
        let given: Vec<(f32, f32)> = columns
            .filter(|node| node.attr("equalWidth").is_some_and(|value| !is_true(value)))
            .into_iter()
            .flat_map(|node| node.all("col"))
            .scan(0., |x, node| {
                let width = twips(Some(node), "w")?.max(8.);
                let from = *x;
                *x += width + twips(Some(node), "space").unwrap_or(0.);
                Some((from, width))
            })
            .collect();
        let columns_at = if given.is_empty() {
            let between = twips(columns, "space").unwrap_or(48.);
            let each = (width - between * (count as f32 - 1.)) / count as f32;
            if each < 12. {
                vec![(0., width)]
            } else {
                (0..count)
                    .map(|index| (index as f32 * (each + between), each))
                    .collect()
            }
        } else {
            given
        };

        let mut edges = before
            .map(|before| before.edges.clone())
            .unwrap_or_default();
        for edge in node.into_iter().flat_map(|node| node.kids()) {
            let is_foot = match edge.name() {
                "headerReference" => false,
                "footerReference" => true,
                _ => continue,
            };
            let part = edge
                .relation("id")
                .and_then(|id| word.desk.parts.target(&word.main, id));
            if let Some(part) = part {
                edges.insert((is_foot, edge.attr("type").unwrap_or("default")), part);
            }
        }
        let numbers = child("pgNumType");
        let borders = child("pgBorders");
        let grid = child("docGrid").filter(|node| {
            matches!(
                node.attr("type"),
                Some("lines" | "linesAndChars" | "snapToChars")
            )
        });
        Self {
            size,
            margins,
            is_firm,
            head: twips(around, "header").unwrap_or(48.),
            foot: twips(around, "footer").unwrap_or(48.),
            columns: columns_at,
            has_lines: columns
                .and_then(|node| node.attr("sep"))
                .is_some_and(is_true),
            start: match child("type").and_then(|node| node.val()) {
                Some("continuous") => Start::Here,
                Some("nextColumn") => Start::Column,
                Some("evenPage") => Start::Even,
                Some("oddPage") => Start::Odd,
                _ => Start::Page,
            },
            has_first: node
                .and_then(|node| node.switch("titlePg"))
                .unwrap_or(false),
            first: numbers
                .and_then(|node| node.number("start"))
                .map(|start| start as i64),
            count: numbers
                .and_then(|node| node.attr("fmt"))
                .unwrap_or("decimal"),
            edges,
            stand: match child("vAlign").and_then(|node| node.val()) {
                Some("center") => Stand::Middle,
                Some("bottom") => Stand::Bottom,
                _ => Stand::Top,
            },
            borders: ["left", "top", "right", "bottom"]
                .map(|side| Border::read(borders?.child(side)?, &word.skin)),
            borders_from_page: borders.and_then(|node| node.attr("offsetFrom")) == Some("page"),
            bordered: borders
                .and_then(|node| node.attr("display"))
                .unwrap_or("allPages"),
            grid: twips(grid, "linePitch").filter(|pitch| *pitch > 4.),
        }
    }

    pub fn page(&self) -> Rect {
        Rect::new(0., 0., self.size.0, self.size.1)
    }

    pub fn body(&self) -> Rect {
        self.page().inset(self.margins)
    }
}
