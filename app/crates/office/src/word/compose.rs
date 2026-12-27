//! Pages: lines and rows put one after the other until there is no more room.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::{
    Numbers, Word,
    anchor::{Base, Float, Wrap},
    build::{Block, Builder, Mark, Note, Paragraph},
    section::{Section, Start},
    set::{Area, Around, Layers, Piece},
    styles::count_in,
    table::{Table, TableSet},
};
use crate::{
    page::{self, Color, Item, Page, Rect},
    text::Break,
    xml::{Look as _, Node},
};

/// The most pages set.
const MOST_PAGES: usize = 3_000;

pub fn pages<'a>(word: &Word<'a, '_>, body: Node<'a>) -> Vec<Page> {
    let mut builder = Builder::new(word, &word.main);
    let mut blocks = builder.blocks(body);
    let ends = std::mem::take(&mut builder.ends);

    let mut sections: Vec<(Rc<Section<'a>>, usize)> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if let Block::Paragraph(paragraph) = block
            && let Some(node) = paragraph.section
        {
            let before = sections.last().map(|(section, _)| &**section);
            let section = Section::read(Some(node), before, word);
            sections.push((Rc::new(section), index + 1));
        }
    }
    if !ends.is_empty() {
        blocks.extend(separator(word, 1, "separator"));
    }
    for note in &ends {
        blocks.extend(note_blocks(word, 1, note));
    }
    let done = sections.last().map_or(0, |(_, end)| *end);
    if done < blocks.len() || sections.is_empty() {
        let before = sections.last().map(|(section, _)| &**section);
        let last = body.kids().filter(|node| node.name() == "sectPr").last();
        let section = Section::read(last, before, word);
        sections.push((Rc::new(section), blocks.len()));
    }

    let mut composer = Composer::new(word, &blocks, sections[0].0.clone());
    for (index, (section, end)) in sections.iter().enumerate() {
        composer.begin(index, section);
        composer.run(*end);
        let goes_on = sections
            .get(index + 1)
            .is_some_and(|(next, _)| next.start == Start::Here);
        if goes_on && section.columns.len() > 1 {
            composer.balance(*end);
        }
        composer.end_section();
    }
    composer.finish()
}

/// What a note says, its number in it.
fn note_blocks<'a>(word: &Word<'a, '_>, kind: usize, note: &Note<'a>) -> Vec<Block<'a>> {
    let notes = &word.notes[kind];
    let Some(node) = notes.by_id.get(note.id) else {
        return Vec::new();
    };
    let mut builder = Builder::new(word, &notes.part);
    builder.sign = Some(&note.sign);
    builder.blocks(*node)
}

/// What stands between the text and the notes.
fn separator<'a>(word: &Word<'a, '_>, kind: usize, name: &str) -> Vec<Block<'a>> {
    let notes = &word.notes[kind];
    let found = notes
        .by_id
        .values()
        .find(|note| note.attr("type") == Some(name));
    let Some(node) = found else {
        return Vec::new();
    };
    Builder::new(word, &notes.part).blocks(*node)
}

/// How far into the document the pages have come.
#[derive(Clone, Default)]
struct Cursor {
    block: usize,
    /// Where in a paragraph's text, or which of a table's rows.
    at: usize,
    /// How much of each cell is on the page before, in a row begun there.
    used: Vec<usize>,
    /// Cells that go on through the rows to come.
    open: Vec<Open>,
}

#[derive(Clone)]
struct Open {
    row: usize,
    cell: usize,
    /// Where it starts on this page.
    y: f32,
    used: usize,
}

/// How the top of a column came about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Top {
    /// The one before was full.
    Full,
    Asked,
    /// It is under something else on the same page.
    Under,
}

/// All there is to go back to.
#[derive(Clone)]
struct Snap<'a> {
    cursor: Cursor,
    column: usize,
    y: f32,
    deepest: f32,
    start: Top,
    /// How much was drawn, in each layer.
    drawn: [usize; 3],
    blocked: usize,
    notes: Vec<Piece<'a>>,
    carried: Vec<Piece<'a>>,
}

struct Placed<'a> {
    /// How things were before it.
    snap: Snap<'a>,
    is_glued: bool,
}

struct Sheet<'a> {
    section: Rc<Section<'a>>,
    section_at: usize,
    /// Which of its section's pages it is.
    index: usize,
    number: i64,
    layers: Layers,
    /// The room there was for text, and how far down it came.
    room: (f32, f32),
    deepest: f32,
}

struct Composer<'w, 'a, 's> {
    word: &'w Word<'a, 's>,
    blocks: &'w [Block<'a>],
    sheets: Vec<Sheet<'a>>,
    section: Rc<Section<'a>>,
    section_at: usize,
    cursor: Cursor,
    column: usize,
    y: f32,
    /// Where columns start on this page, and where they end.
    top: f32,
    bottom: f32,
    deepest: f32,
    start: Top,
    /// What stands in the way of text on this page.
    blocked: Vec<Rect>,
    /// What was put in this column.
    placed: Vec<Placed<'a>>,
    /// The notes under this column, and what is left of them for the next.
    notes: Vec<Piece<'a>>,
    carried: Vec<Piece<'a>>,
    /// The start of this section's part of this page.
    region: Option<Snap<'a>>,
    /// Those that text was set around from the top of their page.
    known: HashSet<(usize, usize)>,
    /// Paragraphs with what is beside them on the page before.
    done: HashSet<usize>,
    tables: HashMap<usize, Rc<TableSet<'a>>>,
    /// How tall heads and feet are, by section and kind.
    heights: HashMap<(usize, &'static str, bool), f32>,
    /// Trying whether the rest fits on this page.
    is_trying: bool,
    has_failed: bool,
}

fn height_of(pieces: &[Piece]) -> f32 {
    pieces.iter().map(|piece| piece.before + piece.height).sum()
}

impl<'w, 'a, 's> Composer<'w, 'a, 's> {
    fn new(word: &'w Word<'a, 's>, blocks: &'w [Block<'a>], section: Rc<Section<'a>>) -> Self {
        Self {
            word,
            blocks,
            sheets: Vec::new(),
            section,
            section_at: 0,
            cursor: Cursor::default(),
            column: 0,
            y: 0.,
            top: 0.,
            bottom: 0.,
            deepest: 0.,
            start: Top::Asked,
            blocked: Vec::new(),
            placed: Vec::new(),
            notes: Vec::new(),
            carried: Vec::new(),
            region: None,
            known: HashSet::new(),
            done: HashSet::new(),
            tables: HashMap::new(),
            heights: HashMap::new(),
            is_trying: false,
            has_failed: false,
        }
    }

    fn sheet(&mut self) -> &mut Sheet<'a> {
        let last = self.sheets.len() - 1;
        &mut self.sheets[last]
    }

    fn area(&self) -> Area {
        let margins = self.section.body();
        let (x, width) = self.section.columns[self.column.min(self.section.columns.len() - 1)];
        Area {
            left: margins.x + x,
            right: margins.x + x + width,
            page: self.section.page(),
            margins,
            grid: self.section.grid,
        }
    }

    fn snap(&self) -> Snap<'a> {
        let layers = &self.sheets[self.sheets.len() - 1].layers;
        Snap {
            cursor: self.cursor.clone(),
            column: self.column,
            y: self.y,
            deepest: self.deepest,
            start: self.start,
            drawn: [layers.under.len(), layers.text.len(), layers.over.len()],
            blocked: self.blocked.len(),
            notes: self.notes.clone(),
            carried: self.carried.clone(),
        }
    }

    fn back_to(&mut self, snap: Snap<'a>) {
        let layers = &mut self.sheet().layers;
        layers.under.truncate(snap.drawn[0]);
        layers.text.truncate(snap.drawn[1]);
        layers.over.truncate(snap.drawn[2]);
        self.blocked.truncate(snap.blocked);
        self.cursor = snap.cursor;
        self.column = snap.column;
        self.y = snap.y;
        self.deepest = snap.deepest;
        self.start = snap.start;
        self.notes = snap.notes;
        self.carried = snap.carried;
    }

    /// Goes over this page again, now that something is known to be on it.
    fn start_over(&mut self, blocked: Rect) {
        let Some(region) = self.region.clone() else {
            return;
        };
        self.back_to(region);
        self.placed.clear();
        self.blocked.push(blocked);
        self.region = Some(self.snap());
    }

    fn begin(&mut self, index: usize, section: &Rc<Section<'a>>) {
        let is_first = self.sheets.is_empty();
        let has_same_page = self.section.size == section.size;
        self.section = section.clone();
        self.section_at = index;
        self.tables.clear();
        match section.start {
            _ if is_first => self.new_page(Top::Asked),
            Start::Here | Start::Column if has_same_page => {
                self.column = 0;
                self.top = self.deepest;
                self.y = self.top;
                self.start = Top::Under;
                self.placed.clear();
                self.region = Some(self.snap());
            }
            start => {
                self.new_page(Top::Asked);
                let is_even = self.sheet().number % 2 == 0;
                if start == Start::Even && !is_even || start == Start::Odd && is_even {
                    self.new_page(Top::Asked);
                }
            }
        }
    }

    fn end_section(&mut self) {
        self.leave_column();
        self.draw_lines();
    }

    /// The lines between columns.
    fn draw_lines(&mut self) {
        if !self.section.has_lines || self.section.columns.len() < 2 {
            return;
        }
        let left = self.section.body().x;
        let (top, bottom) = (self.top, self.deepest);
        let lines: Vec<Item> = self
            .section
            .columns
            .windows(2)
            .map(|pair| {
                let x = left + (pair[0].0 + pair[0].1 + pair[1].0) / 2.;
                Item::Fill(Rect::new(x, top, 0.67, bottom - top), Color::BLACK)
            })
            .collect();
        self.sheet().layers.text.extend(lines);
    }

    fn new_page(&mut self, start: Top) {
        if self.sheets.len() >= MOST_PAGES {
            self.has_failed = true;
            return;
        }
        let last = self.sheets.last();
        let is_new = last.is_none_or(|last| last.section_at != self.section_at);
        let number = match (self.section.first, last) {
            (Some(first), _) if is_new => first,
            (_, Some(last)) => last.number + 1,
            _ => 1,
        };
        let index = last.filter(|_| !is_new).map_or(0, |last| last.index + 1);
        let section = self.section.clone();
        let margins = section.body();
        let kind = self.kind(&section, index, number);
        let mut room = (margins.y, margins.bottom());
        if !section.is_firm[0] {
            let head = self.edge_height(kind, false);
            if head > 0. {
                room.0 = room.0.max(section.head + head);
            }
        }
        if !section.is_firm[1] {
            let foot = self.edge_height(kind, true);
            if foot > 0. {
                room.1 = room.1.min(section.size.1 - section.foot - foot);
            }
        }
        // Heads and feet leave some of the page.
        if room.1 - room.0 < 48. {
            room = (margins.y, margins.bottom());
        }
        self.sheets.push(Sheet {
            section,
            section_at: self.section_at,
            index,
            number,
            layers: Layers::default(),
            room,
            deepest: room.0,
        });
        (self.top, self.bottom) = room;
        self.y = self.top;
        self.deepest = self.top;
        self.column = 0;
        self.start = start;
        self.blocked.clear();
        self.placed.clear();
        self.enter_column();
        self.region = Some(self.snap());
    }

    /// Makes room for what is left of the notes of the last column.
    fn enter_column(&mut self) {
        if self.carried.is_empty() {
            return;
        }
        let width = self.area().width();
        let blocks = separator(self.word, 0, "continuationSeparator");
        self.notes = self.word.strip(&blocks, &Area::plain(width), 0.).pieces;
        let room = (self.bottom - self.top) * 0.85;
        let mut carried = std::mem::take(&mut self.carried).into_iter();
        for piece in carried.by_ref() {
            self.notes.push(piece);
            if height_of(&self.notes) > room {
                break;
            }
        }
        self.carried = carried.collect();
    }

    /// Ends a column: its notes are drawn at its foot, and a table that goes
    /// on is closed.
    fn leave_column(&mut self) {
        self.deepest = self.deepest.max(self.y);
        if let Some(Block::Table(table)) = self.blocks.get(self.cursor.block)
            && !self.placed.is_empty()
        {
            let is_begun = !self.cursor.used.is_empty();
            if let Some(last) = (self.cursor.at + usize::from(is_begun)).checked_sub(1) {
                let set = self.table_set(self.cursor.block, table);
                let x = self.area().left + set.x;
                let y = self.y;
                self.fill_open(&set, None);
                let end = page::shift(set.close(last), x, y);
                self.sheet().layers.text.extend(end);
            }
        }
        if self.notes.is_empty() {
            return;
        }
        let notes = std::mem::take(&mut self.notes);
        let left = self.area().left;
        let mut y = self.bottom - height_of(&notes);
        for piece in notes {
            y += piece.before;
            self.sheet().layers.add(piece.layers, left, y);
            y += piece.height;
        }
        self.deepest = self.bottom;
    }

    fn next_column(&mut self, start: Top) {
        self.leave_column();
        if self.column + 1 < self.section.columns.len() {
            self.column += 1;
            self.y = self.top;
            self.start = start;
            self.placed.clear();
            self.enter_column();
        } else {
            self.next_page(start);
        }
    }

    fn next_page(&mut self, start: Top) {
        if self.is_trying {
            self.has_failed = true;
            return;
        }
        self.draw_lines();
        self.sheet().deepest = self.deepest;
        self.new_page(start);
    }

    /// Whether going on to the next page would give no more room.
    fn is_at_top(&mut self) -> bool {
        self.placed.is_empty() && self.top <= self.sheet().room.0 + 0.5 && !self.is_trying
    }

    /// Goes on where there is room for what didn't fit here, along with what
    /// is to stay with it.
    fn overflow(&mut self, before: Snap<'a>) {
        self.back_to(before);
        let mut cut = self.placed.len();
        while cut > 0 && self.placed[cut - 1].is_glued {
            cut -= 1;
        }
        // Where all of a column is to stay together, it can't.
        if cut > 0 && cut < self.placed.len() {
            let snap = self.placed[cut].snap.clone();
            self.placed.truncate(cut);
            self.back_to(snap);
        }
        self.next_column(Top::Full);
    }

    fn run(&mut self, end: usize) {
        while self.cursor.block < end && !self.has_failed {
            match &self.blocks[self.cursor.block] {
                Block::Paragraph(paragraph) => self.paragraph(paragraph),
                Block::Table(table) => self.row(table),
            }
        }
    }

    /// Makes the columns of a section that ends on this page as tall as one
    /// another.
    fn balance(&mut self, end: usize) {
        let Some(region) = self.region.clone() else {
            return;
        };
        if self.has_failed || self.cursor.block < end {
            return;
        }
        let bottom = self.bottom;
        let used = self.column as f32 * (self.deepest - self.top) + self.y - self.top;
        let mut height = used / self.section.columns.len() as f32;
        let step = (used * 0.02).max(6.);
        self.is_trying = true;
        while self.top + height < bottom {
            self.back_to(region.clone());
            self.placed.clear();
            self.bottom = self.top + height;
            self.has_failed = false;
            self.run(end);
            if !self.has_failed {
                break;
            }
            height += step;
        }
        if self.has_failed || self.top + height >= bottom {
            self.back_to(region);
            self.placed.clear();
            self.bottom = bottom;
            self.is_trying = false;
            self.has_failed = false;
            self.run(end);
        }
        self.bottom = bottom;
        self.is_trying = false;
    }

    /// The space above what comes next.
    fn space(&self, above: Option<&Paragraph>, paragraph: &Paragraph) -> f32 {
        if !self.placed.is_empty() || self.start == Top::Under {
            self.word.gap(above, paragraph)
        } else if self.start == Top::Full {
            0.
        } else {
            self.word.gap(None, paragraph)
        }
    }

    /// The notes of some lines, set, with what goes above the first of them.
    fn set_notes(&self, notes: &[Note<'a>]) -> Vec<Piece<'a>> {
        if notes.is_empty() {
            return Vec::new();
        }
        let area = Area::plain(self.area().width());
        let mut pieces = Vec::new();
        if self.notes.is_empty() {
            let blocks = separator(self.word, 0, "separator");
            pieces = self.word.strip(&blocks, &area, 0.).pieces;
            for piece in &mut pieces {
                piece.is_glued = true;
            }
        }
        for note in notes {
            let blocks = note_blocks(self.word, 0, note);
            pieces.extend(self.word.strip(&blocks, &area, 0.).pieces);
        }
        pieces
    }

    /// Whether something so tall fits with the notes it brings, or some of
    /// them.
    fn fits(&self, height: f32, notes: &[Piece<'a>]) -> bool {
        // Up to the first line of a note, and what is above it.
        let least = notes
            .iter()
            .position(|piece| !piece.is_glued)
            .map_or(notes.len(), |last| last + 1);
        let taken = height_of(&self.notes) + height_of(&notes[..least]);
        self.y + height + taken <= self.bottom + 0.5
    }

    /// Puts notes under the column, as many as fit once `self.y` has moved.
    fn add_notes(&mut self, notes: Vec<Piece<'a>>) {
        for piece in notes {
            let taken = height_of(&self.notes) + piece.before + piece.height;
            if self.carried.is_empty() && (self.y + taken <= self.bottom + 0.5 || piece.is_glued) {
                self.notes.push(piece);
            } else {
                self.carried.push(piece);
            }
        }
    }

    /// Whether something the text goes around is known too late: what is
    /// above it on the page is then set again.
    fn is_late(&mut self, key: (usize, usize), float: &Float, rect: Rect, y: f32) -> bool {
        let Some(blocks) = float.blocks(rect) else {
            return false;
        };
        let start = self.region.as_ref().map_or(self.top, |region| region.y);
        if blocks.y < y - 1.
            && blocks.bottom() > start
            && (y > start + 1. || self.column > 0)
            && self.known.insert(key)
        {
            self.start_over(blocks);
            return true;
        }
        false
    }

    fn paragraph(&mut self, paragraph: &'w Paragraph<'a>) {
        let word = self.word;
        let index = self.cursor.block;
        let at = self.cursor.at;
        let around = Around::of(self.blocks, index);
        if at == 0
            && paragraph.manner.break_before == Some(true)
            && !(self.is_at_top() && self.column == 0)
        {
            self.leave_column();
            self.next_page(Top::Asked);
            return;
        }
        let snap = self.snap();
        let area = self.area();
        let before = if at == 0 {
            self.space(around.above, paragraph)
        } else {
            0.
        };
        let y = self.y + before;
        let mut floats = Layers::default();
        let has_floats = at == 0 && !self.done.contains(&index);
        if has_floats {
            for (mark_at, mark) in paragraph.marks.iter().enumerate() {
                if let Mark::Float(float) = mark
                    && self.is_late((index, mark_at), float, float.stand(&area, y), y)
                {
                    return;
                }
            }
            floats = word.floats(paragraph, &area, y, &mut self.blocked);
        }
        let set = word.line(paragraph, around, at, y, &area, &self.blocked);
        let piece = set.piece;
        let is_last = set.next.is_none();
        if is_last
            && at > 0
            && paragraph.keeps_pairs()
            && let Some(last) = self.placed.last_mut()
        {
            last.is_glued = true;
        }
        let notes = self.set_notes(&piece.notes);
        if !self.fits(before + piece.height, &notes) {
            if paragraph.section.is_some() && paragraph.text.is_empty() {
                // Only the end of its section, which needs no page.
                self.cursor.block += 1;
                return;
            }
            if !self.is_at_top() {
                self.overflow(snap);
                return;
            }
            if has_floats && self.blocked.len() > snap.blocked {
                // What it brings fills the page, and it goes on the next.
                self.sheet().layers.add(floats, 0., 0.);
                self.done.insert(index);
                self.next_column(Top::Full);
                return;
            }
        }
        let layers = &mut self.sheet().layers;
        if before > 0. {
            layers.text.extend(page::shift(piece.gap, 0., y));
        }
        layers.add(floats, 0., 0.);
        layers.add(piece.layers, 0., y);
        self.y = y + piece.height;
        self.deepest = self.deepest.max(self.y);
        self.add_notes(notes);
        self.placed.push(Placed {
            snap,
            is_glued: paragraph.is_glued(at == 0, is_last),
        });
        match set.next {
            Some(next) => self.cursor.at = next,
            None => {
                self.cursor.at = 0;
                self.cursor.block += 1;
            }
        }
        if self.cursor.block < self.blocks.len() && paragraph.section.is_none() {
            match set.asked {
                Some(Break::Page) => {
                    self.leave_column();
                    self.next_page(Top::Asked);
                }
                Some(Break::Column) => self.next_column(Top::Asked),
                _ => {}
            }
        }
    }

    fn table_set(&mut self, index: usize, table: &Table<'a>) -> Rc<TableSet<'a>> {
        let room = self.area().width();
        let word = self.word;
        self.tables
            .entry(index)
            .or_insert_with(|| Rc::new(word.set_table(table, room)))
            .clone()
    }

    /// Stands a table that text goes around. False where it is to be set as
    /// any other.
    fn stand_table(&mut self, table: &'w Table<'a>, set: &TableSet<'a>) -> bool {
        let Some((across, down, gaps)) = table.float else {
            return false;
        };
        let index = self.cursor.block;
        let (layers, height) = set.whole();
        if height > (self.bottom - self.top) * 0.95 {
            return false;
        }
        let float = Float {
            size: (set.width, height),
            across,
            down,
            wrap: Wrap::Around,
            gaps,
            is_behind: false,
            z: 0,
            items: Vec::new(),
        };
        let above = Around::of(self.blocks, index).above;
        let y = self.y
            + above
                .filter(|_| !self.placed.is_empty())
                .map_or(0., Word::after);
        let area = self.area();
        let mut rect = float.stand(&area, y);
        if down.base == Base::Text {
            if rect.bottom() > self.bottom + 0.5 && !self.is_at_top() {
                let snap = self.snap();
                self.overflow(snap);
                return true;
            }
            rect.y = rect.y.max(self.top);
        }
        if self.is_late((index, usize::MAX), &float, rect, y) {
            return true;
        }
        self.blocked.extend(float.blocks(rect));
        self.sheet().layers.add(layers, rect.x, rect.y);
        self.cursor.block += 1;
        true
    }

    /// Sets the next row of a table, or as much of it as fits.
    fn row(&mut self, table: &'w Table<'a>) {
        let index = self.cursor.block;
        let set = self.table_set(index, table);
        let row_at = self.cursor.at;
        if row_at == 0 && self.cursor.used.is_empty() && self.stand_table(table, &set) {
            return;
        }
        let snap = self.snap();
        let x = self.area().left + set.x;
        if self.placed.is_empty() {
            if self.start == Top::Full && row_at >= set.heads {
                for head in 0..set.heads {
                    let piece = set.piece(head);
                    let y = self.y;
                    self.sheet().layers.add(piece.layers, x, y);
                    self.y += piece.height;
                }
            }
            for open in &mut self.cursor.open {
                open.y = self.y;
            }
        }
        let before = if row_at == 0 && self.cursor.used.is_empty() && !self.placed.is_empty() {
            Around::of(self.blocks, index).above.map_or(0., Word::after)
        } else {
            0.
        };
        let row = &set.rows[row_at];
        let is_rest = !self.cursor.used.is_empty();
        let used = if is_rest {
            self.cursor.used.clone()
        } else {
            vec![0; row.cells.len()]
        };
        let single = || {
            row.cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.rows == 1)
        };
        let mut height = row.height;
        if is_rest {
            height = single()
                .map(|(at, cell)| cell.around() + cell.depth(used[at], cell.pieces.len()))
                .fold(1., f32::max);
        }
        let mut to: Vec<usize> = row.cells.iter().map(|cell| cell.pieces.len()).collect();
        let notes_in = |to: &[usize]| -> Vec<Note<'a>> {
            row.cells
                .iter()
                .enumerate()
                .flat_map(|(at, cell)| &cell.pieces[used[at].min(to[at])..to[at]])
                .flat_map(|piece| piece.notes.clone())
                .collect()
        };
        let mut notes = self.set_notes(&notes_in(&to));
        let mut is_whole = true;
        if !self.fits(before + row.top + height, &notes) {
            let room = self.bottom - height_of(&self.notes) - self.y - before - row.top;
            let is_alone = self.is_at_top();
            let has_room = is_rest || room + 0.5 >= row.least;
            let mut goes_on = (row.can_split && has_room || is_alone) && room > 4.;
            let mut has_more = false;
            if goes_on {
                for (at, cell) in single() {
                    let mut fit = used[at];
                    while fit < cell.pieces.len()
                        && cell.around() + cell.depth(used[at], fit + 1) <= room + 0.5
                    {
                        fit += 1;
                    }
                    let most = fit;
                    while fit > used[at] && fit < cell.pieces.len() && cell.pieces[fit - 1].is_glued
                    {
                        fit -= 1;
                    }
                    if fit == used[at] && is_alone {
                        fit = most.max((used[at] + 1).min(cell.pieces.len()));
                    }
                    goes_on &= fit > used[at] || used[at] == cell.pieces.len();
                    has_more |= fit < cell.pieces.len();
                    to[at] = fit;
                }
            }
            if goes_on && has_more {
                is_whole = false;
                height = room;
                notes = self.set_notes(&notes_in(&to));
            } else if is_alone {
                to = row.cells.iter().map(|cell| cell.pieces.len()).collect();
            } else {
                self.overflow(snap);
                return;
            }
        }

        let y = self.y + before;
        let mut layers = Layers {
            text: set.frame(row_at, row.top + height),
            ..Layers::default()
        };
        for (at, cell) in row.cells.iter().enumerate() {
            if cell.rows == 1 {
                layers.add(set.content(cell, used[at], to[at], height), 0., row.top);
            } else if cell.rows > 1 && !is_rest {
                self.cursor.open.push(Open {
                    row: row_at,
                    cell: at,
                    y: y + row.top,
                    used: 0,
                });
            }
        }
        self.sheet().layers.add(layers, x, y);
        self.y = y + row.top + height;
        let is_glued = is_whole && (row.is_glued || row_at < set.heads);
        if is_whole {
            self.cursor.used.clear();
            self.fill_open(&set, Some(row_at));
            self.cursor.at += 1;
            if self.cursor.at == set.rows.len() {
                let end = page::shift(set.close(row_at), x, self.y);
                self.sheet().layers.text.extend(end);
                self.y += set.foot(row_at);
                self.cursor = Cursor {
                    block: index + 1,
                    ..Cursor::default()
                };
            }
        } else {
            self.cursor.used = to;
        }
        self.deepest = self.deepest.max(self.y);
        self.add_notes(notes);
        self.placed.push(Placed { snap, is_glued });
        if !is_whole {
            self.next_column(Top::Full);
        }
    }

    /// Fills cells that go through several rows, down to where the page now
    /// is: those that end with a row, or all of them as the page ends.
    fn fill_open(&mut self, set: &TableSet<'a>, row_at: Option<usize>) {
        let x = self.area().left + set.x;
        let y = self.y;
        let mut left = Vec::new();
        for mut open in std::mem::take(&mut self.cursor.open) {
            let cell = &set.rows[open.row].cells[open.cell];
            let is_last = match row_at {
                Some(row_at) => {
                    if row_at + 1 < open.row + cell.rows {
                        left.push(open);
                        continue;
                    }
                    true
                }
                None => false,
            };
            let height = y - open.y;
            let mut to = cell.pieces.len();
            if !is_last {
                to = open.used;
                while to < cell.pieces.len()
                    && cell.around() + cell.depth(open.used, to + 1) <= height + 0.5
                {
                    to += 1;
                }
            }
            let layers = set.content(cell, open.used, to, height);
            self.sheet().layers.add(layers, x, open.y);
            if !is_last {
                open.used = to;
                left.push(open);
            }
        }
        self.cursor.open = left;
    }

    /// Which of its section's heads and feet a page has.
    fn kind(&self, section: &Section, index: usize, number: i64) -> &'static str {
        if section.has_first && index == 0 {
            "first"
        } else if self.word.settings.has_even && number % 2 == 0 {
            "even"
        } else {
            "default"
        }
    }

    fn edge_height(&mut self, kind: &'static str, is_foot: bool) -> f32 {
        let key = (self.section_at, kind, is_foot);
        if let Some(height) = self.heights.get(&key) {
            return *height;
        }
        let numbers = Numbers {
            page: "1".into(),
            pages: "1".into(),
            section: "1".into(),
        };
        let height = self
            .edge(&self.section, kind, is_foot, &numbers)
            .map_or(0., |(_, height)| height);
        self.heights.insert(key, height);
        height
    }

    /// Sets a head or a foot where it goes on the page.
    fn edge(
        &self,
        section: &Section<'a>,
        kind: &str,
        is_foot: bool,
        numbers: &Numbers,
    ) -> Option<(Layers, f32)> {
        let part = section.edges.get(&(is_foot, kind))?;
        let root = self.word.desk.parts.root(part).ok()?;
        let mut builder = Builder::new(self.word, part);
        builder.numbers = Some(numbers);
        let blocks = builder.blocks(root);
        let margins = section.body();
        let area = Area {
            left: margins.x,
            right: margins.right(),
            page: section.page(),
            margins,
            grid: None,
        };
        let mut y = section.head;
        if is_foot {
            let height = self.word.strip(&blocks, &area, section.size.1 * 0.9).height;
            y = section.size.1 - section.foot - height;
        }
        let strip = self.word.strip(&blocks, &area, y);
        let height = strip.height;
        let mut layers = Layers::default();
        layers.add(strip.into_layers(), 0., y);
        Some((layers, height))
    }

    /// Draws heads and feet, now that it is known how many pages there are.
    fn finish(mut self) -> Vec<Page> {
        let deepest = self.deepest;
        self.sheet().deepest = deepest;
        let sheets = std::mem::take(&mut self.sheets);
        let count = sheets.len();
        let mut in_section: HashMap<usize, usize> = HashMap::new();
        for sheet in &sheets {
            *in_section.entry(sheet.section_at).or_default() += 1;
        }
        sheets
            .into_iter()
            .map(|sheet| {
                let section = sheet.section.clone();
                let numbers = Numbers {
                    page: count_in(section.count, sheet.number),
                    pages: count.to_string(),
                    section: in_section[&sheet.section_at].to_string(),
                };
                let kind = self.kind(&section, sheet.index, sheet.number);
                let mut items = Vec::new();
                if let Some(color) = self.word.background {
                    items.push(Item::Fill(section.page(), color));
                }
                let mut edges = Layers::default();
                for is_foot in [false, true] {
                    if let Some((layers, _)) = self.edge(&section, kind, is_foot, &numbers) {
                        edges.add(layers, 0., 0.);
                    }
                }
                items.extend(edges.into_items());
                self.draw_borders(&sheet, &mut items);
                let left = sheet.room.1 - sheet.deepest;
                let mut layers = Layers::default();
                layers.add(sheet.layers, 0., (left * section.stand.along()).max(0.));
                items.extend(layers.into_items());
                Page {
                    width: section.size.0,
                    height: section.size.1,
                    items,
                }
            })
            .collect()
    }

    fn draw_borders(&self, sheet: &Sheet, items: &mut Vec<Item>) {
        let section = &sheet.section;
        let shows = match section.bordered {
            "firstPage" => sheet.index == 0,
            "notFirstPage" => sheet.index > 0,
            _ => true,
        };
        if !shows {
            return;
        }
        let page = section.page();
        let inside = if section.borders_from_page {
            page
        } else {
            section.body()
        };
        // Away from the page's edge, or from the text.
        let place = |side: usize| {
            let border = section.borders[side]?;
            let by = if section.borders_from_page {
                border.space + border.width() / 2.
            } else {
                -border.space - border.width() / 2.
            };
            Some(by)
        };
        let left = inside.x + place(0).unwrap_or(0.);
        let top = inside.y + place(1).unwrap_or(0.);
        let right = inside.right() - place(2).unwrap_or(0.);
        let bottom = inside.bottom() - place(3).unwrap_or(0.);
        for (border, from, to) in [
            (section.borders[0], (left, top), (left, bottom)),
            (section.borders[1], (left, top), (right, top)),
            (section.borders[2], (right, top), (right, bottom)),
            (section.borders[3], (left, bottom), (right, bottom)),
        ] {
            if let Some(border) = border {
                border.draw(from, to, items);
            }
        }
    }
}
