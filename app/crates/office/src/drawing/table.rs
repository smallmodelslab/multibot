//! Tables on slides.

use super::{Desk, EMU, body::Body, color::Skin, fill::Fill, line::Stroke};
use crate::{
    page::{self, Affine, Color, Item, Outline, Rect},
    xml::{Look as _, Node, is_true},
};

/// A cell's own space around its text.
const SIDES: (f32, f32) = (9.6, 4.8);
const MOST_CELLS: usize = 20_000;

/// What a table's style makes of a cell.
#[derive(Default)]
struct Touch {
    fill: Option<Fill>,
    color: Option<Color>,
    bold: Option<bool>,
    /// Left, top, right and bottom.
    borders: [Option<Option<Stroke>>; 4],
}

pub struct Table<'a, 's> {
    pub node: Node<'a>,
    pub skin: &'s Skin<'a>,
    pub part: &'s str,
    /// The table styles the file defines.
    pub styles: Option<Node<'a>>,
    /// What gives its text its look.
    pub text: &'s [Node<'a>],
    pub number: usize,
}

struct Cell<'a> {
    node: Node<'a>,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
}

impl<'a> Desk<'a> {
    pub fn table(&self, table: &Table<'a, '_>, rect: Rect, by: &Affine, items: &mut Vec<Item>) {
        let mut widths: Vec<f32> = table
            .node
            .child("tblGrid")
            .into_iter()
            .flat_map(|grid| grid.all("gridCol"))
            .map(|column| column.number("w").unwrap_or(0.).max(0.) / EMU)
            .collect();
        let whole: f32 = widths.iter().sum();
        if whole > 0. && rect.w > 0. {
            for width in &mut widths {
                *width *= rect.w / whole;
            }
        }
        let mut cells = Vec::new();
        let mut heights = Vec::new();
        for (row, line) in table.node.all("tr").enumerate() {
            heights.push(line.number("h").unwrap_or(0.).max(0.) / EMU);
            for (column, node) in line.all("tc").enumerate().take(widths.len()) {
                let is_covered = |name| node.attr(name).is_some_and(is_true);
                if is_covered("hMerge") || is_covered("vMerge") || cells.len() >= MOST_CELLS {
                    continue;
                }
                let span = |name| node.number(name).map_or(1, |span| span.max(1.) as usize);
                cells.push(Cell {
                    node,
                    row,
                    column,
                    rows: span("rowSpan"),
                    columns: span("gridSpan").min(widths.len() - column),
                });
            }
        }

        let look = self.styles_of(table);
        let count = (heights.len(), widths.len());
        // Text first, as rows grow to hold it.
        let mut set = Vec::new();
        for cell in &cells {
            let touch = look.touch(self, cell, count);
            let width: f32 = widths[cell.column..cell.column + cell.columns].iter().sum();
            let properties = cell.node.child("tcPr");
            let side = |name, usual| {
                properties
                    .and_then(|node| node.number(name))
                    .map_or(usual, |side| side / EMU)
            };
            let inset = [
                side("marL", SIDES.0),
                side("marT", SIDES.1),
                side("marR", SIDES.0),
                side("marB", SIDES.1),
            ];
            let is_turned = properties
                .and_then(|node| node.attr("vert"))
                .is_some_and(|vert| vert != "horz");
            let flow = cell
                .node
                .child("txBody")
                .filter(|_| !is_turned)
                .map(|node| {
                    let body = Body {
                        node,
                        styles: table.text,
                        frames: &[],
                        skin: table.skin,
                        part: table.part,
                        color: touch.color,
                        bold: touch.bold,
                        family: None,
                        number: table.number,
                    };
                    self.column(&body, (width - inset[0] - inset[2]).max(4.))
                });
            if cell.rows == 1
                && let Some(flow) = &flow
            {
                let needed = flow.height + inset[1] + inset[3];
                heights[cell.row] = heights[cell.row].max(needed);
            }
            set.push((touch, inset, flow, is_turned));
        }

        let edges = |sizes: &[f32], from: f32| {
            let mut at = from;
            let mut edges = vec![from];
            for size in sizes {
                at += size;
                edges.push(at);
            }
            edges
        };
        let (across, down) = (edges(&widths, rect.x), edges(&heights, rect.y));
        let mut drawn = Vec::new();
        let mut lines: Vec<Item> = Vec::new();
        for (cell, (touch, inset, flow, is_turned)) in cells.iter().zip(set) {
            let last = (cell.row + cell.rows).min(heights.len());
            let area = Rect::new(
                across[cell.column],
                down[cell.row],
                across[cell.column + cell.columns] - across[cell.column],
                down[last] - down[cell.row],
            );
            let properties = cell.node.child("tcPr");
            let fill = properties
                .and_then(|node| self.fill(node, table.skin, table.part))
                .or(touch.fill);
            if let Some(fill) = fill {
                drawn.extend(fill.over(Outline::rect(area), area));
            }
            let corners = [
                (area.x, area.y),
                (area.right(), area.y),
                (area.right(), area.bottom()),
                (area.x, area.bottom()),
            ];
            let sides = [
                ("lnL", corners[3], corners[0]),
                ("lnT", corners[0], corners[1]),
                ("lnR", corners[1], corners[2]),
                ("lnB", corners[2], corners[3]),
            ];
            for ((name, from, to), themed) in sides.into_iter().zip(touch.borders) {
                let own = properties
                    .and_then(|node| node.child(name))
                    .filter(|node| node.kids().next().is_some());
                let line = match own {
                    Some(node) => self.line(&[(node, table.skin.clone())]),
                    None => themed.flatten(),
                };
                if let Some(line) = line {
                    line.along(Outline::line(&[from, to]), &mut lines);
                }
            }
            for (name, from, to) in [
                ("lnTlToBr", corners[0], corners[2]),
                ("lnBlToTr", corners[3], corners[1]),
            ] {
                if let Some(line) = properties
                    .and_then(|node| node.child(name))
                    .and_then(|node| self.line(&[(node, table.skin.clone())]))
                {
                    line.along(Outline::line(&[from, to]), &mut lines);
                }
            }
            if is_turned && let Some(node) = cell.node.child("txBody") {
                let body = Body {
                    node,
                    styles: table.text,
                    frames: properties.as_slice(),
                    skin: table.skin,
                    part: table.part,
                    color: touch.color,
                    bold: touch.bold,
                    family: None,
                    number: table.number,
                };
                self.body(&body, area, &Affine::SAME, &mut drawn);
            } else if let Some(flow) = flow {
                let room = area.inset(inset);
                let y = match properties.and_then(|node| node.attr("anchor")) {
                    Some("ctr") => room.y + ((room.h - flow.height) / 2.).max(0.),
                    Some("b") => room.y + (room.h - flow.height).max(0.),
                    _ => room.y,
                };
                drawn.extend(page::shift(flow.items, room.x, y));
            }
        }
        drawn.append(&mut lines);
        items.extend(page::place(drawn, by, &self.shaper.fonts));
    }

    fn styles_of<'s>(&self, table: &'s Table<'a, 's>) -> Styles<'a, 's> {
        let properties = table.node.child("tblPr");
        let is_on = |name| {
            properties
                .and_then(|node| node.attr(name))
                .is_some_and(is_true)
        };
        let id = properties
            .and_then(|node| node.child("tableStyleId"))
            .and_then(|node| node.text())
            .unwrap_or_default();
        Styles {
            node: table.styles.and_then(|styles| {
                styles
                    .all("tblStyle")
                    .find(|style| style.attr("styleId") == Some(id))
            }),
            accent: usual_accent(id),
            has_grid: id == "{5940675A-B579-460E-94D1-54222C63F5DA}",
            skin: table.skin,
            is_first_row: is_on("firstRow"),
            is_last_row: is_on("lastRow"),
            is_first_column: is_on("firstCol"),
            is_last_column: is_on("lastCol"),
            has_bands: is_on("bandRow"),
            has_columns: is_on("bandCol"),
        }
    }
}

struct Styles<'a, 's> {
    node: Option<Node<'a>>,
    /// For the usual style, which files name without saying what it is.
    accent: Option<&'static str>,
    has_grid: bool,
    skin: &'s Skin<'a>,
    is_first_row: bool,
    is_last_row: bool,
    is_first_column: bool,
    is_last_column: bool,
    has_bands: bool,
    has_columns: bool,
}

fn usual_accent(id: &str) -> Option<&'static str> {
    Some(match id {
        "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}" => "accent1",
        "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}" => "accent2",
        "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}" => "accent3",
        "{00A15C55-8517-42AA-B614-E9B94910E393}" => "accent4",
        "{7DF18680-E054-41AD-8BC1-D1AEF772440D}" => "accent5",
        "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}" => "accent6",
        "{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}" => "dk1",
        _ => return None,
    })
}

impl<'a> Styles<'a, '_> {
    fn touch(&self, desk: &Desk<'a>, cell: &Cell, (rows, columns): (usize, usize)) -> Touch {
        let is_top = self.is_first_row && cell.row == 0;
        let is_bottom = self.is_last_row && cell.row + cell.rows >= rows;
        let is_left = self.is_first_column && cell.column == 0;
        let is_right = self.is_last_column && cell.column + cell.columns >= columns;
        let row = cell.row - usize::from(self.is_first_row && cell.row > 0);
        let column = cell.column - usize::from(self.is_first_column && cell.column > 0);

        // From the whole table to the narrowest part.
        let parts = [
            (true, "wholeTbl"),
            (self.has_columns && column.is_multiple_of(2), "band1V"),
            (self.has_columns && !column.is_multiple_of(2), "band2V"),
            (self.has_bands && row.is_multiple_of(2) && !is_top, "band1H"),
            (
                self.has_bands && !row.is_multiple_of(2) && !is_top,
                "band2H",
            ),
            (is_right, "lastCol"),
            (is_left, "firstCol"),
            (is_bottom, "lastRow"),
            (is_top, "firstRow"),
        ];
        let mut touch = Touch::default();
        let Some(node) = self.node else {
            self.usual(&mut touch, is_top, is_bottom, is_left || is_right, row);
            return touch;
        };
        for (_, name) in parts.iter().filter(|(is_so, _)| *is_so) {
            let Some(part) = node.child(name) else {
                continue;
            };
            if let Some(text) = part.child("tcTxStyle") {
                touch.color = self.skin.color(text).or(touch.color);
                touch.bold = match text.attr("b") {
                    Some("on") => Some(true),
                    Some("off") => Some(false),
                    _ => touch.bold,
                };
            }
            let Some(style) = part.child("tcStyle") else {
                continue;
            };
            let fill = style
                .child("fill")
                .and_then(|node| desk.fill(node, self.skin, ""))
                .or_else(|| {
                    let chosen = style.child("fillRef")?;
                    let skin = self.skin.with(self.skin.color(chosen));
                    let (node, part) = desk.themed(&skin, chosen.number("idx")? as usize)?;
                    desk.read_fill(node, &skin, part)
                });
            touch.fill = fill.or(touch.fill);
            let Some(borders) = style.child("tcBdr") else {
                continue;
            };
            let is_whole = *name == "wholeTbl" || name.starts_with("band");
            let row_wide = !matches!(*name, "firstCol" | "lastCol");
            let inner = [
                (cell.column > 0 && row_wide, "left", "insideV"),
                (cell.row > 0 && (is_whole || !row_wide), "top", "insideH"),
                (
                    cell.column + cell.columns < columns && row_wide,
                    "right",
                    "insideV",
                ),
                (
                    cell.row + cell.rows < rows && (is_whole || !row_wide),
                    "bottom",
                    "insideH",
                ),
            ];
            for (index, (is_inner, outer, inside)) in inner.into_iter().enumerate() {
                let Some(border) = borders.child(if is_inner { inside } else { outer }) else {
                    continue;
                };
                let line = if let Some(line) = border.child("ln") {
                    desk.line(&[(line, self.skin.clone())])
                } else {
                    border.child("lnRef").and_then(|chosen| {
                        let index = (chosen.number("idx")? as usize).checked_sub(1)?;
                        let formats = self.skin.theme.node?.at(&["themeElements", "fmtScheme"])?;
                        let node = formats.child("lnStyleLst")?.kids().nth(index)?;
                        desk.line(&[(node, self.skin.with(self.skin.color(chosen)))])
                    })
                };
                touch.borders[index] = Some(line);
            }
        }
        touch
    }

    /// The look of the styles that come with the program.
    fn usual(&self, touch: &mut Touch, is_top: bool, is_bottom: bool, is_side: bool, row: usize) {
        if self.has_grid {
            let line = Stroke::plain(self.skin.named("tx1").unwrap_or(Color::BLACK), 4. / 3.);
            touch.borders = [(); 4].map(|()| Some(Some(line.clone())));
        }
        let Some(accent) = self.accent.and_then(|name| self.skin.named(name)) else {
            return;
        };
        let paper = self.skin.named("lt1").unwrap_or(Color::WHITE);
        let line = |width| Some(Some(Stroke::plain(paper, width)));
        touch.borders = [line(1.33), line(1.33), line(1.33), line(1.33)];
        if is_top || is_bottom || is_side {
            touch.fill = Some(Fill::Solid(accent));
            touch.color = Some(paper);
            touch.bold = Some(true);
            if is_top {
                touch.borders[3] = line(4.);
            }
        } else {
            let by = if self.has_bands && row.is_multiple_of(2) {
                0.6
            } else {
                0.8
            };
            touch.fill = Some(Fill::Solid(accent.mix(Color::WHITE, by)));
            touch.color = self.skin.named("dk1");
        }
    }
}
