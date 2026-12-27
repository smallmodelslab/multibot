//! Tables: how wide their columns are, how tall their rows, and which of the
//! borders that meet is drawn.

use super::{
    Word,
    anchor::{At, Base, Place},
    build::{Block, Builder},
    look::{Border, Dress, Stand, TWIP, align, length},
    set::{Area, Layers, Piece, Strip},
    styles::{PARTS, TableStyle, Touch},
};
use crate::{
    page::{self, Affine, Color, Item, Rect},
    text::Align,
    xml::{Look as _, Node, is_true},
};

/// The most columns a table has.
const MOST_COLUMNS: usize = 300;
/// The space left and right of what is in a cell, unless it is given.
const PAD: f32 = 7.2;

#[derive(Clone, Copy)]
enum Width {
    Length(f32),
    /// A part of the room there is.
    Part(f32),
}

pub struct Table<'a> {
    rows: Vec<Row<'a>>,
    grid: Vec<f32>,
    width: Option<Width>,
    /// How much wider than the text one as wide as that is.
    wider: f32,
    indent: f32,
    align: Align,
    is_rtl: bool,
    /// Its columns are as wide as is said, whatever is in them.
    is_fixed: bool,
    apart: Option<Apart>,
    /// Where it stands, for one that text goes around, and what that keeps
    /// away from it.
    pub float: Option<(Place, Place, [f32; 4])>,
}

/// A table whose cells stand apart, each with borders of its own.
#[derive(Clone, Copy)]
struct Apart {
    /// Half the space between two of them.
    space: f32,
    /// The table's borders: left, top, right, bottom.
    around: [Option<Border>; 4],
}

struct Row<'a> {
    cells: Vec<Cell<'a>>,
    /// Columns left out before its first cell.
    before: usize,
    height: Option<f32>,
    is_fixed: bool,
    can_split: bool,
    is_head: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Merge {
    None,
    Start,
    Continue,
}

/// A cell's edge, and whether the cell says so itself.
type Edge = (Option<Border>, bool);

struct Cell<'a> {
    blocks: Vec<Block<'a>>,
    span: usize,
    merge: Merge,
    width: Option<Width>,
    /// Left, top, right, bottom.
    edges: [Edge; 4],
    inset: [f32; 4],
    shade: Option<Color>,
    stand: Stand,
    degrees: f32,
}

/// Those inside of something a document may put around rows and cells.
fn flat<'a>(parent: Node<'a>, name: &str, found: &mut Vec<Node<'a>>) {
    for node in parent.kids() {
        match node.name() {
            "sdt" => {
                if let Some(content) = node.child("sdtContent") {
                    flat(content, name, found);
                }
            }
            "customXml" | "ins" | "moveTo" => flat(node, name, found),
            other if other == name => found.push(node),
            _ => {}
        }
    }
}

fn width(node: Option<Node>) -> Option<Width> {
    let node = node?;
    let size = node.attr("w")?;
    if node.attr("type") == Some("pct") || size.ends_with('%') {
        let part = crate::xml::number(size.trim_end_matches('%'))?;
        let part = if size.ends_with('%') {
            part / 100.
        } else {
            part / 5_000.
        };
        return (part > 0.).then_some(Width::Part(part));
    }
    length(node)
        .filter(|width| *width > 0. && node.attr("type") != Some("nil"))
        .map(Width::Length)
}

/// Which parts of a table are to look different.
#[derive(Clone, Copy, Default)]
struct Parts {
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    has_rows: bool,
    has_columns: bool,
}

impl Parts {
    fn read(node: Option<Node>) -> Self {
        let bits = node
            .and_then(|node| u32::from_str_radix(node.val()?, 16).ok())
            .unwrap_or(0);
        let has = |name, bit| {
            node.and_then(|node| node.attr(name))
                .map_or(bits & bit != 0, is_true)
        };
        Self {
            first_row: has("firstRow", 0x20),
            last_row: has("lastRow", 0x40),
            first_column: has("firstColumn", 0x80),
            last_column: has("lastColumn", 0x100),
            has_rows: node.is_some() && !has("noHBand", 0x200),
            has_columns: node.is_some() && !has("noVBand", 0x400),
        }
    }

    /// The rows and columns that a part takes up, where that has a cell in it.
    fn region(
        &self,
        part: &str,
        (row, rows): (usize, usize),
        (from, to, columns): (usize, usize, usize),
        bands: (usize, usize),
    ) -> Option<([usize; 2], [usize; 2])> {
        let all_rows = [0, rows];
        let all_columns = [0, columns];
        let is_top = self.first_row && row == 0;
        let is_bottom = self.last_row && row + 1 == rows && rows > 1;
        let is_left = self.first_column && from == 0;
        let is_right = self.last_column && to == columns && columns > 1;
        let band = |at: usize, starts: bool, size: usize| {
            let start = usize::from(starts);
            let band = at.checked_sub(start)? / size;
            Some((band % 2, start + band * size))
        };
        Some(match part {
            "firstRow" if is_top => ([0, 1], all_columns),
            "lastRow" if is_bottom => ([rows - 1, rows], all_columns),
            "firstCol" if is_left => (all_rows, [0, to]),
            "lastCol" if is_right => (all_rows, [from, columns]),
            "nwCell" if is_top && is_left => ([row, row + 1], [from, to]),
            "neCell" if is_top && is_right => ([row, row + 1], [from, to]),
            "swCell" if is_bottom && is_left => ([row, row + 1], [from, to]),
            "seCell" if is_bottom && is_right => ([row, row + 1], [from, to]),
            "band1Horz" | "band2Horz" if self.has_rows && !is_top && !is_bottom => {
                let (band, start) = band(row, self.first_row, bands.0)?;
                if band != usize::from(part == "band2Horz") {
                    return None;
                }
                ([start, start + bands.0], all_columns)
            }
            "band1Vert" | "band2Vert" if self.has_columns && !is_left && !is_right => {
                let (band, start) = band(from, self.first_column, bands.1)?;
                if band != usize::from(part == "band2Vert") {
                    return None;
                }
                (all_rows, [start, start + bands.1])
            }
            _ => return None,
        })
    }
}

/// The borders a dress puts around a cell in some region of a table.
fn edges_in(
    dress: &Dress,
    row: usize,
    (from, to): (usize, usize),
    (rows, columns): ([usize; 2], [usize; 2]),
) -> [Option<Option<Border>>; 4] {
    let pick = |is_edge: bool, edge, inside| if is_edge { edge } else { inside };
    [
        pick(from <= columns[0], dress.left, dress.inside_down),
        pick(row <= rows[0], dress.top, dress.inside_across),
        pick(to >= columns[1], dress.right, dress.inside_down),
        pick(row + 1 >= rows[1], dress.bottom, dress.inside_across),
    ]
}

impl<'a> Builder<'_, 'a, '_> {
    pub fn table(&mut self, node: Node<'a>) -> Option<Table<'a>> {
        let word = self.word;
        let skin = &word.skin;
        let own = node.child("tblPr");
        let child = |name| own.and_then(|own| own.child(name));
        let id = child("tblStyle")
            .and_then(|node| node.val())
            .or(word.styles.usual_table);
        let style = word.styles.table(id, skin);
        let dress = Dress::read(own, skin).over(&style.whole.table);
        let looks = Parts::read(child("tblLook"));
        let from_style = |name| child(name).or_else(|| word.styles.find(id?, &["tblPr", name]));

        let mut row_nodes = Vec::new();
        flat(node, "tr", &mut row_nodes);
        // Those struck out while changes were tracked.
        row_nodes.retain(|row| row.at(&["trPr", "del"]).is_none());
        let grid: Vec<f32> = node
            .child("tblGrid")
            .into_iter()
            .flat_map(|grid| grid.all("gridCol"))
            .map(|column| column.number("w").unwrap_or(0.).max(0.) * TWIP)
            .take(MOST_COLUMNS)
            .collect();
        let count = |row: Node<'a>, name| {
            row.at(&["trPr", name])
                .and_then(|node| node.number("val"))
                .map_or(0, |count| count.clamp(0., MOST_COLUMNS as f32) as usize)
        };
        let span = |cell: Node<'a>| {
            cell.at(&["tcPr", "gridSpan"])
                .and_then(|node| node.number("val"))
                .map_or(1, |span| span.clamp(1., MOST_COLUMNS as f32) as usize)
        };
        let cells: Vec<Vec<Node<'a>>> = row_nodes
            .iter()
            .map(|row| {
                let mut cells = Vec::new();
                flat(*row, "tc", &mut cells);
                cells
            })
            .collect();
        let columns = row_nodes
            .iter()
            .zip(&cells)
            .map(|(row, cells)| {
                count(*row, "gridBefore")
                    + cells.iter().map(|cell| span(*cell)).sum::<usize>()
                    + count(*row, "gridAfter")
            })
            .max()
            .unwrap_or(0)
            .min(MOST_COLUMNS);
        if columns == 0 {
            return None;
        }

        let apart = from_style("tblCellSpacing")
            .and_then(length)
            .map(|space| Apart {
                space: space.clamp(0., 50.),
                around: [dress.left, dress.top, dress.right, dress.bottom].map(Option::flatten),
            });
        let mut rows = Vec::with_capacity(row_nodes.len());
        for (index, (row, cells)) in row_nodes.iter().zip(&cells).enumerate() {
            // A row may dress itself as another table.
            let changed = row
                .child("tblPrEx")
                .map(|node| Dress::read(Some(node), skin).over(&dress));
            let mut dress = changed.unwrap_or_else(|| dress.clone());
            if apart.is_some() {
                (dress.left, dress.right) = (dress.inside_down, dress.inside_down);
                (dress.top, dress.bottom) = (dress.inside_across, dress.inside_across);
            }
            let before = count(*row, "gridBefore");
            let mut at = before;
            let mut set: Vec<Cell<'a>> = Vec::with_capacity(cells.len());
            for cell in cells {
                let span = span(*cell).min(columns.saturating_sub(at).max(1));
                let merged = cell.at(&["tcPr", "hMerge"]);
                if let Some(last) = set.last_mut()
                    && merged.is_some_and(|node| node.val() != Some("restart"))
                {
                    last.span += span;
                    at += span;
                    continue;
                }
                set.push(self.cell(
                    *cell,
                    (index, row_nodes.len()),
                    (at, at + span, columns),
                    (&style, &dress, looks),
                ));
                at += span;
            }
            let about = |name| row.at(&["trPr", name]);
            let height = about("trHeight");
            rows.push(Row {
                cells: set,
                before,
                height: height
                    .and_then(|node| node.number("val"))
                    .map(|height| (height * TWIP).clamp(0., 4_000.)),
                is_fixed: height.and_then(|node| node.attr("hRule")) == Some("exact"),
                can_split: !about("cantSplit").is_some_and(|node| node.on()),
                is_head: about("tblHeader").is_some_and(|node| node.on()),
            });
        }

        let float = child("tblpPr").map(|node| {
            let twips = |name| node.number(name).map_or(0., |length| length * TWIP);
            let base = |name, usual| match node.attr(name) {
                Some("page") => Base::Page,
                Some("margin") => Base::Margin,
                Some("text") => Base::Text,
                _ => usual,
            };
            let at = |name, offset| match node.attr(name) {
                Some("center") => At::Middle,
                Some("right" | "outside" | "bottom") => At::End,
                Some("left" | "inside" | "top") => At::Start,
                _ => At::Offset(twips(offset)),
            };
            (
                Place {
                    base: base("horzAnchor", Base::Text),
                    at: at("tblpXSpec", "tblpX"),
                },
                Place {
                    base: base("vertAnchor", Base::Margin),
                    at: at("tblpYSpec", "tblpY"),
                },
                [
                    twips("leftFromText"),
                    twips("topFromText"),
                    twips("rightFromText"),
                    twips("bottomFromText"),
                ],
            )
        });
        let is_rtl = child("bidiVisual").is_some_and(|node| node.on());
        let mut indent = from_style("tblInd").and_then(length).unwrap_or(0.);
        let mut wider = 0.;
        if word.settings.mode < 15 {
            // Its text used to stand at the margin, instead of its edge.
            let pad = dress.pad_left.unwrap_or(PAD);
            indent -= pad;
            wider = pad + dress.pad_right.unwrap_or(PAD);
        }
        Some(Table {
            rows,
            grid,
            width: width(child("tblW")),
            wider,
            apart,
            indent,
            align: from_style("jc")
                .and_then(|node| node.val())
                .map(align)
                .unwrap_or(if is_rtl { Align::Right } else { Align::Left }),
            is_rtl,
            is_fixed: from_style("tblLayout").and_then(|node| node.attr("type")) == Some("fixed"),
            float,
        })
    }

    fn cell(
        &mut self,
        node: Node<'a>,
        (row, rows): (usize, usize),
        (from, to, columns): (usize, usize, usize),
        (style, table, looks): (&TableStyle, &Dress, Parts),
    ) -> Cell<'a> {
        let whole = ([0, rows], [0, columns]);
        let mut touch = Touch {
            cell: style.whole.cell.clone(),
            ..style.whole.clone()
        };
        let mut edges: [Edge; 4] =
            edges_in(table, row, (from, to), whole).map(|edge| (edge.flatten(), false));
        let mut lay = |found: [Option<Option<Border>>; 4]| {
            for (edge, found) in edges.iter_mut().zip(found) {
                if let Some(found) = found {
                    *edge = (found, true);
                }
            }
        };
        lay(edges_in(&style.whole.cell, row, (from, to), whole));
        for part in PARTS {
            let region = looks.region(part, (row, rows), (from, to, columns), style.bands);
            if let (Some(region), Some(over)) = (region, style.parts.get(part)) {
                lay(edges_in(&over.table, row, (from, to), region));
                lay(edges_in(&over.cell, row, (from, to), region));
                touch = over.over(&touch);
            }
        }
        let own = node.child("tcPr");
        let direct = Dress::read(own, &self.word.skin);
        lay([direct.left, direct.top, direct.right, direct.bottom]);
        let dress = direct.over(&touch.cell);
        let shade = dress.shade.or(table.shade).flatten();

        let under = std::mem::replace(
            &mut self.under,
            (
                touch.manner.over(&self.word.styles.base.0),
                touch.letters.over(&self.word.styles.base.1),
            ),
        );
        let behind = self.behind;
        self.behind = shade.or(behind);
        self.left -= 1;
        let was_in_cell = std::mem::replace(&mut self.is_in_cell, true);
        let mut blocks = self.blocks(node);
        self.is_in_cell = was_in_cell;
        self.left += 1;
        // The paragraph that has to end a cell takes no room under a table.
        if let [.., Block::Table(_), Block::Paragraph(last)] = &blocks[..]
            && last.text.is_empty()
            && last.marks.is_empty()
        {
            blocks.pop();
        }
        self.behind = behind;
        self.under = under;

        let merge = own.and_then(|own| own.child("vMerge"));
        let pad = |own: Option<f32>, usual: Option<f32>, last: f32| own.or(usual).unwrap_or(last);
        Cell {
            blocks,
            span: to - from,
            merge: match merge {
                None => Merge::None,
                Some(node) if node.val() == Some("restart") => Merge::Start,
                Some(_) => Merge::Continue,
            },
            width: width(own.and_then(|own| own.child("tcW"))),
            edges,
            inset: [
                pad(dress.pad_left, table.pad_left, PAD),
                pad(dress.pad_top, table.pad_top, 0.),
                pad(dress.pad_right, table.pad_right, PAD),
                pad(dress.pad_bottom, table.pad_bottom, 0.),
            ],
            shade,
            stand: dress.stand.unwrap_or_default(),
            degrees: match own.and_then(|own| own.child("textDirection")?.val()) {
                Some("btLr" | "lr") => -90.,
                Some("tbRl" | "rl" | "tbRlV" | "rlV") => 90.,
                _ => 0.,
            },
        }
    }
}

/// A table with its rows as tall as they come out.
pub struct TableSet<'a> {
    /// How far it stands from the left of its column.
    pub x: f32,
    pub width: f32,
    pub rows: Vec<RowSet<'a>>,
    /// Where its columns end, from its left.
    lines: Vec<f32>,
    /// The borders above each row and under the last, column by column.
    across: Vec<Vec<Option<Border>>>,
    /// Those left of each column and right of the last, row by row.
    down: Vec<Vec<Option<Border>>>,
    /// How many of its rows are shown again on each page.
    pub heads: usize,
    is_rtl: bool,
}

pub struct RowSet<'a> {
    /// The room its upper border takes.
    pub top: f32,
    /// The rest of it.
    pub height: f32,
    is_fixed: bool,
    pub can_split: bool,
    /// How much room there has to be to start it on a page.
    pub least: f32,
    pub is_glued: bool,
    pub cells: Vec<CellSet<'a>>,
}

pub struct CellSet<'a> {
    from: usize,
    to: usize,
    /// How many rows it goes through; none where it is one from above.
    pub rows: usize,
    inset: [f32; 4],
    shade: Option<Color>,
    /// Its own borders, and how far they stay from the lines between cells.
    alone: Option<([Option<Border>; 4], [f32; 4])>,
    stand: Stand,
    pub pieces: Vec<Piece<'a>>,
}

impl RowSet<'_> {
    pub fn total(&self) -> f32 {
        self.top + self.height
    }
}

impl CellSet<'_> {
    pub fn around(&self) -> f32 {
        self.inset[1] + self.inset[3]
    }

    /// How tall some of what is in it is.
    pub fn depth(&self, from: usize, to: usize) -> f32 {
        self.pieces[from..to]
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                // The space above goes where a page starts.
                let before = if index == 0 && from > 0 {
                    0.
                } else {
                    piece.before
                };
                before + piece.height
            })
            .sum()
    }
}

impl Table<'_> {
    /// Whether it goes by the room there is.
    pub fn gives_way(&self) -> bool {
        matches!(self.width, Some(Width::Part(_)))
    }
}

impl<'a> Word<'a, '_> {
    /// How wide a table's columns are.
    pub fn columns(&self, table: &Table<'a>, room: f32) -> Vec<f32> {
        let room = room + table.wider;
        let count = table
            .rows
            .iter()
            .map(|row| row.before + row.cells.iter().map(|cell| cell.span).sum::<usize>())
            .max()
            .unwrap_or(1)
            .max(1);
        let given = |width: Option<Width>, room: f32| match width? {
            Width::Length(width) => Some(width),
            Width::Part(part) => Some(part * room),
        };
        let whole = given(table.width, room);
        let mut wanted: Vec<Option<f32>> = vec![None; count];
        for row in &table.rows {
            let mut at = row.before;
            for cell in &row.cells {
                if cell.span == 1
                    && let Some(width) = given(cell.width, whole.unwrap_or(room))
                    && let Some(slot) = wanted.get_mut(at)
                {
                    *slot = Some(slot.map_or(width, |last: f32| last.max(width)));
                }
                at += cell.span;
            }
        }
        let mut widths = table.grid.clone();
        widths.resize(count, 0.);
        let first = widths[0];
        let is_even = widths.iter().all(|width| (width - first).abs() < 1.);
        let differs = wanted
            .iter()
            .zip(&widths)
            .any(|(wanted, width)| wanted.is_some_and(|wanted| (wanted - width).abs() > 3.));
        // Some writers put in a grid that means nothing.
        let is_made_up = table.grid.is_empty()
            || widths.iter().sum::<f32>() < 6. * count as f32
            || is_even && differs && wanted.iter().any(Option::is_some);
        if is_made_up {
            let known: f32 = wanted.iter().flatten().sum();
            let unknown = wanted.iter().filter(|wanted| wanted.is_none()).count();
            let sizes = self.sizes(table, count);
            let left = (whole.unwrap_or(room) - known).max(0.);
            let most: f32 = wanted
                .iter()
                .zip(&sizes)
                .filter(|(wanted, _)| wanted.is_none())
                .map(|(_, size)| size.1)
                .sum();
            for ((width, wanted), (least, natural)) in widths.iter_mut().zip(&wanted).zip(&sizes) {
                *width = match wanted {
                    Some(wanted) => wanted.max(*least),
                    // Each as wide as what is in it, where that fits.
                    None if most <= left && whole.is_none() => *natural,
                    None if most > 0. => (natural / most * left).max(*least),
                    None => left / unknown as f32,
                };
            }
        }
        for width in &mut widths {
            *width = width.max(2.);
        }
        if !table.is_fixed {
            // Words aren't cut where another column has room to give.
            let least: Vec<f32> = self.sizes(table, count).iter().map(|size| size.0).collect();
            let short: f32 = widths
                .iter()
                .zip(&least)
                .map(|(width, least)| (least - width).max(0.))
                .sum();
            let spare: f32 = widths
                .iter()
                .zip(&least)
                .map(|(width, least)| (width - least).max(0.))
                .sum();
            let given = short.min(spare);
            if given > 1. {
                for (width, least) in widths.iter_mut().zip(&least) {
                    *width += if least > width {
                        (least - *width) / short * given
                    } else {
                        (least - *width) / spare * given
                    };
                }
            }
        }
        let sum: f32 = widths.iter().sum();
        let target = match table.width {
            Some(Width::Part(part)) => part * room,
            Some(Width::Length(width)) if is_made_up => width,
            _ => sum,
        };
        for width in &mut widths {
            *width *= target / sum;
        }
        widths
    }

    /// The least and the most room what is in each column can use.
    fn sizes(&self, table: &Table<'a>, count: usize) -> Vec<(f32, f32)> {
        let mut sizes = vec![(4f32, 4f32); count];
        for row in &table.rows {
            let mut at = row.before;
            for cell in &row.cells {
                let around = cell.inset[0] + cell.inset[2];
                let (mut least, mut most) = (0f32, 0f32);
                for block in &cell.blocks {
                    let (low, high) = self.widths(block);
                    (least, most) = (least.max(low), most.max(high));
                }
                let share = cell.span as f32;
                for size in sizes.iter_mut().skip(at).take(cell.span) {
                    if cell.span == 1 {
                        size.0 = size.0.max(least + around);
                    }
                    size.1 = size.1.max((most + around + 1.) / share);
                }
                at += cell.span;
            }
        }
        sizes
    }

    pub fn set_table(&self, table: &Table<'a>, room: f32) -> TableSet<'a> {
        let widths = self.columns(table, room);
        let columns = widths.len();
        let mut lines = vec![0.];
        for width in &widths {
            lines.push(lines[lines.len() - 1] + width);
        }
        let width = lines[columns];
        let count = table.rows.len();

        // Which cell is where: its row and its place in it.
        let mut owners: Vec<Vec<Option<(usize, usize)>>> = vec![vec![None; columns]; count];
        for (row_at, row) in table.rows.iter().enumerate() {
            let mut at = row.before;
            for (cell_at, cell) in row.cells.iter().enumerate() {
                let above = (cell.merge == Merge::Continue && row_at > 0)
                    .then(|| owners[row_at - 1].get(at).copied().flatten())
                    .flatten()
                    .filter(|(row, cell)| table.rows[*row].cells[*cell].merge != Merge::None);
                let owner = above.unwrap_or((row_at, cell_at));
                for slot in owners[row_at].iter_mut().skip(at).take(cell.span) {
                    *slot = Some(owner);
                }
                at += cell.span;
            }
        }
        let edge = |owner: Option<(usize, usize)>, side: usize| {
            owner.map(|(row, cell)| table.rows[row].cells[cell].edges[side])
        };
        let meet = |one: Option<(usize, usize)>, first, other: Option<(usize, usize)>, second| {
            if one == other {
                return None;
            }
            match (edge(one, first), edge(other, second)) {
                // What a cell says itself goes before what it is given.
                (Some((border, true)), Some((_, false)))
                | (Some((_, false)), Some((border, true))) => border,
                (one, other) => {
                    Border::stronger(one.and_then(|edge| edge.0), other.and_then(|edge| edge.0))
                }
            }
        };
        let owner = |row: Option<usize>, column: Option<usize>| -> Option<(usize, usize)> {
            *owners.get(row?)?.get(column?)?
        };
        let across: Vec<Vec<Option<Border>>> = (0..=count)
            .map(|row| {
                (0..columns)
                    .map(|column| {
                        if let Some(apart) = &table.apart {
                            return match row {
                                0 => apart.around[1],
                                row if row == count => apart.around[3],
                                _ => None,
                            };
                        }
                        meet(
                            owner(row.checked_sub(1), Some(column)),
                            3,
                            owner(Some(row), Some(column)),
                            1,
                        )
                    })
                    .collect()
            })
            .collect();
        let down: Vec<Vec<Option<Border>>> = (0..count)
            .map(|row| {
                (0..=columns)
                    .map(|column| {
                        if let Some(apart) = &table.apart {
                            return match column {
                                0 => apart.around[0],
                                column if column == columns => apart.around[2],
                                _ => None,
                            };
                        }
                        meet(
                            owner(Some(row), column.checked_sub(1)),
                            2,
                            owner(Some(row), Some(column)),
                            0,
                        )
                    })
                    .collect()
            })
            .collect();

        let mut rows: Vec<RowSet<'a>> = Vec::with_capacity(count);
        for (row_at, row) in table.rows.iter().enumerate() {
            let mut at = row.before;
            let mut cells = Vec::with_capacity(row.cells.len());
            for cell in &row.cells {
                let (from, to) = (at.min(columns), (at + cell.span).min(columns));
                at += cell.span;
                if from == to {
                    continue;
                }
                let own = owner(Some(row_at), Some(from));
                let is_own = own.is_some_and(|(row, _)| row == row_at);
                let source = own.map_or(cell, |(row, cell)| &table.rows[row].cells[cell]);
                let through = (row_at..count)
                    .take_while(|row| owner(Some(*row), Some(from)) == own)
                    .count();
                let mut inset = cell.inset;
                let half = down[row_at][from].map_or(0., |border| border.width() / 2.);
                let mut alone = None;
                if let Some(Apart { space, .. }) = table.apart {
                    let mut borders = source.edges.map(|(border, _)| border);
                    let twice = |is_edge: bool| if is_edge { space * 2. } else { space };
                    let mut gaps = [
                        twice(from == 0),
                        twice(row_at == 0),
                        twice(to == columns),
                        twice(row_at + 1 == count),
                    ];
                    // It has no end where it goes on in another row.
                    for (side, is_end) in [(1, is_own), (3, through == 1)] {
                        if !is_end {
                            (borders[side], gaps[side]) = (None, 0.);
                        }
                    }
                    for side in 0..4 {
                        inset[side] += gaps[side] + borders[side].map_or(0., |it| it.width());
                    }
                    alone = Some((borders, gaps));
                } else {
                    inset[0] += half;
                    inset[2] -= half;
                }
                let room = (lines[to] - lines[from] - inset[0] - inset[2]).max(4.);
                let pieces = if !is_own {
                    Vec::new()
                } else if cell.degrees == 0. {
                    self.strip(&cell.blocks, &Area::plain(room), 0.).pieces
                } else {
                    vec![self.turned(cell, room, row.height)]
                };
                cells.push(CellSet {
                    from,
                    to,
                    rows: if is_own { through } else { 0 },
                    inset,
                    shade: source.shade,
                    alone,
                    stand: cell.stand,
                    pieces,
                });
            }
            let top = across[row_at]
                .iter()
                .flatten()
                .map(Border::width)
                .fold(0., f32::max);
            let content = cells
                .iter()
                .filter(|cell| cell.rows == 1)
                .map(|cell| cell.around() + cell.depth(0, cell.pieces.len()))
                .fold(0., f32::max);
            let is_fixed = row.is_fixed && row.height.is_some();
            let height = match row.height {
                Some(height) if is_fixed => height,
                Some(height) => height.max(content),
                None => content,
            };
            let is_glued = row
                .cells
                .first()
                .is_some_and(|cell| match cell.blocks.first() {
                    Some(Block::Paragraph(paragraph)) => paragraph.manner.keep_next == Some(true),
                    _ => false,
                });
            rows.push(RowSet {
                top,
                height: height.max(1.),
                is_fixed,
                can_split: row.can_split && !is_fixed && !row.is_head,
                least: row.height.unwrap_or(0.),
                is_glued,
                cells,
            });
        }
        // What goes through several rows makes the last of them taller.
        for row_at in 0..count {
            for cell_at in 0..rows[row_at].cells.len() {
                let cell = &rows[row_at].cells[cell_at];
                if cell.rows < 2 {
                    continue;
                }
                let last = row_at + cell.rows - 1;
                let needs = cell.around() + cell.depth(0, cell.pieces.len());
                let has: f32 =
                    rows[row_at..=last].iter().map(RowSet::total).sum::<f32>() - rows[row_at].top;
                if needs > has && !rows[last].is_fixed {
                    rows[last].height += needs - has;
                }
            }
        }
        let heads = table.rows.iter().take_while(|row| row.is_head).count();
        TableSet {
            x: match table.align {
                Align::Center => (room - width) / 2.,
                Align::Right => room - width,
                _ => table.indent,
            },
            width,
            heads: if heads == count { 0 } else { heads },
            rows,
            lines,
            across,
            down,
            is_rtl: table.is_rtl,
        }
    }

    /// Text that runs up or down in a cell, all in one piece.
    fn turned(&self, cell: &Cell<'a>, room: f32, height: Option<f32>) -> Piece<'a> {
        let widest = || {
            cell.blocks
                .iter()
                .map(|block| self.widths(block).1)
                .fold(8., f32::max)
                .min(500.)
        };
        let length = height
            .map(|height| height - cell.inset[1] - cell.inset[3])
            .unwrap_or_else(widest)
            .max(8.);
        let strip: Strip = self.strip(&cell.blocks, &Area::plain(length), 0.);
        // Along the cell's width it stands as the text would down it.
        let aside = ((room - strip.height) * cell.stand.along()).max(0.);
        let turn = if cell.degrees < 0. {
            Affine::turn(-90.).then(Affine::shift(aside, length))
        } else {
            Affine::turn(90.).then(Affine::shift(room - aside, 0.))
        };
        let items = page::place(strip.into_items(), &turn, &self.desk.shaper.fonts);
        Piece {
            height: length,
            layers: Layers {
                text: items,
                ..Layers::default()
            },
            ..Piece::default()
        }
    }
}

impl<'a> TableSet<'a> {
    fn between(&self, from: usize, to: usize) -> (f32, f32) {
        if self.is_rtl {
            (self.width - self.lines[to], self.width - self.lines[from])
        } else {
            (self.lines[from], self.lines[to])
        }
    }

    /// What some of a cell's pieces show, in a cell so tall. Its top is what
    /// is drawn from.
    pub fn content(&self, cell: &CellSet<'a>, from: usize, to: usize, height: f32) -> Layers {
        let (left, right) = self.between(cell.from, cell.to);
        let depth = cell.depth(from, to);
        let mut y = cell.inset[1];
        if from == 0 && to == cell.pieces.len() {
            y += ((height - cell.around() - depth) * cell.stand.along()).max(0.);
        }
        let mut layers = Layers::default();
        for (index, piece) in cell.pieces[from..to].iter().enumerate() {
            if index > 0 || from == 0 {
                y += piece.before;
                layers
                    .text
                    .extend(page::shift(piece.gap.clone(), left + cell.inset[0], y));
            }
            layers.add(piece.layers.clone(), left + cell.inset[0], y);
            y += piece.height;
        }
        if depth + cell.around() > height + 1. {
            layers.text = vec![Item::Clip(
                Rect::new(left, 0., right - left, height),
                layers.text,
            )];
        }
        layers
    }

    /// The colours and borders of a row so tall, its upper border included.
    pub fn frame(&self, row_at: usize, height: f32) -> Vec<Item> {
        let row = &self.rows[row_at];
        let mut items = Vec::new();
        for cell in &row.cells {
            let (left, right) = self.between(cell.from, cell.to);
            let mut rect = Rect::new(left, 0., right - left, height);
            if let Some((_, gaps)) = cell.alone {
                rect = rect.inset(gaps);
                rect.y += row.top;
                rect.h -= row.top;
            }
            if let Some(shade) = cell.shade {
                items.push(Item::Fill(rect, shade));
            }
            for (side, border) in cell
                .alone
                .iter()
                .flat_map(|(borders, _)| borders)
                .enumerate()
            {
                let Some(border) = border else {
                    continue;
                };
                let half = border.width() / 2.;
                let (left, right) = (rect.x, rect.right());
                let (top, bottom) = (rect.y, rect.bottom());
                let (from, to) = match side {
                    0 => ((left + half, top), (left + half, bottom)),
                    1 => ((left, top + half), (right, top + half)),
                    2 => ((right - half, top), (right - half, bottom)),
                    _ => ((left, bottom - half), (right, bottom - half)),
                };
                border.draw(from, to, &mut items);
            }
        }
        let columns = self.lines.len() - 1;
        for column in 0..=columns {
            if let Some(border) = self.down[row_at][column] {
                let x = self.between(column, column).0;
                border.draw((x, 0.), (x, height), &mut items);
            }
        }
        self.edge(row_at, &self.across[row_at], row.top / 2., &mut items);
        items
    }

    /// The border under a row that no other follows on the page.
    pub fn close(&self, row_at: usize) -> Vec<Item> {
        let mut borders = self.across[row_at + 1].clone();
        if row_at + 1 < self.rows.len() {
            // In the middle of a cell, it is closed as its upper side is.
            for (border, above) in borders.iter_mut().zip(&self.across[row_at]) {
                *border = border.or(*above);
            }
        }
        let mut items = Vec::new();
        self.edge(row_at, &borders, self.foot(row_at) / 2., &mut items);
        items
    }

    fn edge(&self, row_at: usize, borders: &[Option<Border>], y: f32, items: &mut Vec<Item>) {
        // Out to the far side of the borders it meets.
        let half = |at: usize| self.down[row_at][at].map_or(0., |border| border.width() / 2.);
        let mut from = 0;
        while from < borders.len() {
            let mut to = from + 1;
            while to < borders.len() && borders[to] == borders[from] {
                to += 1;
            }
            if let Some(border) = borders[from] {
                let (left, right) = self.between(from, to);
                let (before, after) = if self.is_rtl {
                    (half(to), half(from))
                } else {
                    (half(from), half(to))
                };
                border.draw((left - before, y), (right + after, y), items);
            }
            from = to;
        }
    }

    /// The room the border under a row takes, where that is the last.
    pub fn foot(&self, row_at: usize) -> f32 {
        if row_at + 1 < self.rows.len() {
            return 0.;
        }
        self.across[row_at + 1]
            .iter()
            .flatten()
            .map(Border::width)
            .fold(0., f32::max)
    }

    /// A whole row, for a table in something that no page breaks.
    pub fn piece(&self, row_at: usize) -> Piece<'a> {
        let row = &self.rows[row_at];
        let mut piece = Piece {
            height: row.total() + self.foot(row_at),
            is_glued: row.is_glued || row.cells.iter().any(|cell| cell.rows != 1),
            ..Piece::default()
        };
        piece.layers.text = self.frame(row_at, row.total());
        if row_at + 1 == self.rows.len() {
            let end = page::shift(self.close(row_at), 0., row.total());
            piece.layers.text.extend(end);
        }
        for cell in &row.cells {
            if cell.rows == 0 {
                continue;
            }
            let height: f32 = self.rows[row_at..row_at + cell.rows]
                .iter()
                .map(RowSet::total)
                .sum::<f32>()
                - row.top;
            let content = self.content(cell, 0, cell.pieces.len(), height);
            piece.layers.add(content, 0., row.top);
            piece
                .notes
                .extend(cell.pieces.iter().flat_map(|piece| piece.notes.clone()));
        }
        piece
    }

    /// All of it, for one that text goes around.
    pub fn whole(&self) -> (Layers, f32) {
        let mut layers = Layers::default();
        let mut y = 0.;
        for row in 0..self.rows.len() {
            let piece = self.piece(row);
            layers.add(piece.layers, 0., y);
            y += piece.height;
        }
        (layers, y)
    }
}
