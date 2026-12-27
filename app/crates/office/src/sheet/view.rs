//! A workbook's sheets, of which only the cells in sight are drawn.

use std::{ops::Range, rc::Rc, sync::Arc};

use gpui::{
    App, Bounds, ContentMask, Context, Corners, FocusHandle, Focusable, Font, FontFeatures, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render,
    ScrollHandle, ShapedLine, SharedString, Size, StatefulInteractiveElement as _, Styled as _,
    Task, TextAlign, TextRun, Window, WindowTextSystem, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::{
    ActiveTheme as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::{Scrollbar, ScrollbarAxis},
    tooltip::Tooltip,
};

use super::{Cell, Grid};
use crate::{
    bytes::Unreadable,
    reading::{self, Reading},
    zoom::{self, Zoomed},
};

const ROW: f32 = 24.;
/// The numbers of the rows stand in this.
const GUTTER: f32 = 52.;
/// The space around a cell's text.
const PADDING: f32 = 8.;
/// Cells narrower than this keep less space around it.
const NARROW: f32 = 40.;
const NARROWEST: f32 = 64.;
const WIDEST: f32 = 320.;
const TEXT: f32 = 13.;
const SMALL: f32 = 11.;
/// The most letters drawn of a cell.
const MOST_DRAWN: usize = 1_000;

/// A spreadsheet: what its cells show, a tab for each sheet.
pub struct Sheet {
    grids: Reading<Vec<Rc<Laid>>>,
    chosen: usize,
    scale: f32,
    scroll: ScrollHandle,
    room: Size<Pixels>,
    focus: FocusHandle,
    _reading: Task<()>,
}

/// A grid, and where each of its columns starts and the last ends.
struct Laid {
    grid: Grid,
    starts: Vec<f32>,
}

/// A cell as drawn, from the corner of the first.
struct Shown {
    bounds: Bounds<Pixels>,
    line: ShapedLine,
    padding: Pixels,
    is_number: bool,
    /// Whether it lies over others.
    covers: bool,
    text: SharedString,
}

impl Laid {
    /// Columns are as wide as the file says, or as their first rows need. A
    /// number is never cut there: what is left would read as another.
    fn new(grid: Grid, font: &Font, system: &WindowTextSystem) -> Self {
        let mut widths: Vec<f32> = grid
            .widths
            .iter()
            .map(|width| width.unwrap_or(NARROWEST))
            .collect();
        for (row, cells) in grid.rows.iter().take(100).enumerate() {
            for cell in cells {
                let width = widths[cell.column];
                let is_given = grid.widths[cell.column].is_some();
                let is_kept = is_given
                    && (!cell.is_number
                        || width == 0.
                        || grid.merges.contains_key(&(row, cell.column)));
                if is_kept || width >= WIDEST {
                    continue;
                }
                let words = beginning(&cell.text, 200);
                let run = run(words.len(), font, Hsla::default());
                let text = f32::from(system.layout_line(words, px(TEXT), &[run], None).width);
                if !is_given || text + 2. * padding(width) > width {
                    widths[cell.column] = width.max((text + 2. * PADDING + 4.).min(WIDEST));
                }
            }
        }
        let mut starts = vec![0.];
        let mut end = 0.;
        starts.extend(widths.into_iter().map(|width| {
            end += width;
            end
        }));
        Self { grid, starts }
    }

    fn width(&self) -> f32 {
        self.starts.last().copied().unwrap_or(0.)
    }

    /// The column at a distance from the first.
    fn column_at(&self, x: f32) -> usize {
        self.starts
            .partition_point(|start| *start <= x)
            .saturating_sub(1)
            .min(self.grid.columns)
    }
}

impl Sheet {
    /// Reads a workbook: `.xlsx`, `.xlsm`, `.xltx`, `.xlsb`, `.xls` or `.ods`.
    pub fn workbook(
        bytes: impl Into<Arc<[u8]>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(bytes.into(), super::read, window, cx)
    }

    /// Reads text whose cells are parted by a sign: this one, or the likeliest.
    pub fn delimited(
        bytes: impl Into<Arc<[u8]>>,
        sign: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let read = move |bytes: &Arc<[u8]>| super::read_delimited(bytes, sign);
        Self::new(bytes.into(), read, window, cx)
    }

    fn new(
        bytes: Arc<[u8]>,
        read: impl FnOnce(&Arc<[u8]>) -> Result<Vec<Grid>, Unreadable> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let system = WindowTextSystem::new(cx.text_system().clone());
        let font = font(cx);
        let reading = reading::apart(move || {
            let grids = read(&bytes)?;
            let laid = grids
                .into_iter()
                .map(|grid| Laid::new(grid, &font, &system));
            Ok(laid.collect::<Vec<_>>())
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.grids = match result {
                    Ok(grids) => Reading::Done(grids.into_iter().map(Rc::new).collect()),
                    Err(error) => Reading::Failed(error),
                };
                cx.notify();
            });
        });
        Self {
            grids: Reading::Under,
            chosen: 0,
            scale: 1.,
            scroll: ScrollHandle::new(),
            room: Size::default(),
            focus: cx.focus_handle(),
            _reading: task,
        }
    }

    /// Whether there is something to see: the cells, or why there are none.
    pub fn is_ready(&self) -> bool {
        !matches!(self.grids, Reading::Under)
    }

    /// How many sheets there are.
    pub fn len(&self) -> usize {
        self.grids.done().map_or(0, Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Shows a sheet, counted from nothing.
    pub fn go_to(&mut self, sheet: usize, cx: &mut Context<Self>) {
        self.chosen = sheet.min(self.len().saturating_sub(1));
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// The rows and columns in sight, or partly so.
    fn in_sight(&self, laid: &Laid) -> (Range<usize>, Range<usize>) {
        let offset = self.scroll.offset();
        let left = -f32::from(offset.x) / self.scale;
        let top = -f32::from(offset.y) / self.scale;
        let right = left + f32::from(self.room.width) / self.scale - GUTTER;
        let bottom = top + f32::from(self.room.height) / self.scale - ROW;
        let rows = (top / ROW).max(0.) as usize..(bottom / ROW).max(0.).ceil() as usize;
        let columns = laid.column_at(left)..laid.column_at(right) + 1;
        (
            rows.start..rows.end.min(laid.grid.rows.len()),
            columns.start..columns.end.min(laid.grid.columns),
        )
    }

    fn cells(&self, laid: &Laid, window: &Window, cx: &App) -> Vec<Shown> {
        let (rows, columns) = self.in_sight(laid);
        let grid = &laid.grid;
        let mut shown = Vec::new();
        for row in rows.clone() {
            let cells = &grid.rows[row];
            // The last one before those in sight may run on into them.
            let first = cells
                .partition_point(|cell| cell.column < columns.start)
                .saturating_sub(1);
            for (at, cell) in cells.iter().enumerate().skip(first) {
                if cell.column >= columns.end {
                    break;
                }
                if !grid.merges.contains_key(&(row, cell.column)) {
                    let next = cells.get(at + 1).map_or(grid.columns, |next| next.column);
                    shown.extend(self.cell(laid, row, cell, next, window, cx));
                }
            }
        }
        // Those that cover others go over them, and may start out of sight.
        for (&(row, column), &(down, across)) in &grid.merges {
            if row < rows.end
                && row + down > rows.start
                && column < columns.end
                && column + across > columns.start
                && let Some(cells) = grid.rows.get(row)
                && let Ok(at) = cells.binary_search_by_key(&column, |cell| cell.column)
            {
                shown.extend(self.cell(laid, row, &cells[at], column, window, cx));
            }
        }
        shown
    }

    /// A cell, whose text runs on over the empty ones up to `next`.
    fn cell(
        &self,
        laid: &Laid,
        row: usize,
        cell: &Cell,
        next: usize,
        window: &Window,
        cx: &App,
    ) -> Option<Shown> {
        let grid = &laid.grid;
        let merge = grid.merges.get(&(row, cell.column));
        let (down, across) = merge.copied().unwrap_or((1, 1));
        let down = down.min(grid.rows.len() - row);
        let mut end = (cell.column + across).min(grid.columns);
        let start = laid.starts[cell.column];
        // One in a hidden column isn't shown.
        if laid.starts[end] <= start {
            return None;
        }
        let font = font(cx);
        let shape = |words: SharedString| {
            let run = run(words.len(), &font, cx.theme().foreground);
            window
                .text_system()
                .shape_line(words, px(TEXT * self.scale), &[run], None)
        };
        let mut line = shape(beginning(&cell.text, MOST_DRAWN));
        let text = f32::from(line.width()) / self.scale;
        let needed = text + 2. * PADDING;
        if merge.is_none() && !cell.is_number {
            while end < next && laid.starts[end] < start + needed {
                end += 1;
            }
        }
        let room = laid.starts[end] - start;
        let padding = padding(room);
        if text + 2. * padding > room + 0.5 {
            let dots = shape("…".into());
            let left = px((room - 2. * padding) * self.scale) - dots.width();
            let cut = line.index_for_x(left.max(px(0.))).unwrap_or(line.len());
            line = shape(format!("{}…", line.text[..cut].trim_end()).into());
        }
        let place = |x: f32, y: f32| point(px(x * self.scale), px(y * self.scale));
        let height = ROW * down as f32 - 1. / self.scale;
        Some(Shown {
            bounds: Bounds::from_corners(
                place(start, ROW * row as f32),
                place(start + room, ROW * row as f32 + height),
            ),
            line,
            padding: px(padding * self.scale),
            is_number: cell.is_number,
            covers: merge.is_some(),
            text: cell.text.clone(),
        })
    }

    /// The letters over the columns in sight, and the numbers beside the rows.
    fn names(&self, laid: &Laid, window: &Window, cx: &App) -> [Vec<(f32, f32, ShapedLine)>; 2] {
        let (rows, columns) = self.in_sight(laid);
        let mut font = font(cx);
        font.weight = gpui::FontWeight::NORMAL;
        let shape = |words: String| {
            let run = run(words.len(), &font, cx.theme().muted_foreground);
            window
                .text_system()
                .shape_line(words.into(), px(SMALL * self.scale), &[run], None)
        };
        let over = columns
            .filter(|column| laid.starts[column + 1] > laid.starts[*column])
            .map(|column| {
                let (from, to) = (laid.starts[column], laid.starts[column + 1]);
                (from, to - from, shape(letters(column)))
            });
        let beside = rows.map(|row| (ROW * row as f32, ROW, shape((row + 1).to_string())));
        [over.collect(), beside.collect()]
    }

    fn grid(
        &self,
        laid: &Rc<Laid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let scale = self.scale;
        let across = px((GUTTER + laid.width()) * scale);
        let down = px(ROW * (laid.grid.rows.len() + 1) as f32 * scale);
        let content = size(across, down + zoom::UNDER).max(&self.room);
        let cells = self.cells(laid, window, cx);
        let [over, beside] = self.names(laid, window, cx);
        let corner = point(px(GUTTER * scale), px(ROW * scale));
        let first = corner + self.scroll.offset();
        let end = first.x + px(laid.width() * scale);
        let (rows, _) = self.in_sight(laid);
        let is_cut = laid.grid.is_cut;
        let bottom = first.y + px(ROW * laid.grid.rows.len() as f32 * scale);

        // All of a long text, where it is cut or not.
        let hints = cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.text.chars().nth(30).is_some())
            .map(|(index, cell)| {
                let bounds = (cell.bounds + first)
                    .intersect(&Bounds::from_corners(corner, self.room.into()));
                let text = beginning(&cell.text, 2 * MOST_DRAWN);
                div()
                    .id(("cell", index))
                    .absolute()
                    .left(bounds.origin.x)
                    .top(bounds.origin.y)
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .tooltip(move |window, cx| {
                        let text = text.clone();
                        Tooltip::element(move |_, _| div().max_w(px(420.)).child(text.clone()))
                            .build(window, cx)
                    })
            })
            .collect::<Vec<_>>();

        let (paper, side, border) = {
            let theme = cx.theme();
            (theme.background, theme.secondary, theme.border)
        };
        let drawing = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let first = bounds.origin + first;
                let edge = bounds.origin + corner;
                let height = px(ROW * scale);
                let mask = |bounds| Some(ContentMask { bounds });
                let write =
                    |line: &ShapedLine, at, align, width, window: &mut Window, cx: &mut App| {
                        let _ = line.paint(at, height - px(1.), align, Some(width), window, cx);
                    };
                let inner = Bounds::from_corners(edge, bounds.bottom_right());
                window.with_content_mask(mask(inner), |window| {
                    for row in rows {
                        let y = first.y + px(ROW * scale * (row + 1) as f32) - px(1.);
                        let to = point(bounds.origin.x + end, y + px(1.));
                        window.paint_quad(fill(Bounds::from_corners(point(edge.x, y), to), border));
                    }
                    for cell in &cells {
                        let bounds = cell.bounds + first;
                        if cell.covers {
                            window.paint_quad(fill(bounds, paper));
                        }
                        window.with_content_mask(mask(bounds), |window| {
                            let align = if cell.is_number {
                                TextAlign::Right
                            } else {
                                TextAlign::Left
                            };
                            let at = bounds.origin + point(cell.padding, px(0.));
                            let width = bounds.size.width - 2. * cell.padding;
                            write(&cell.line, at, align, width, window, cx);
                        });
                    }
                });
                let top = Bounds::from_corners(bounds.origin, point(bounds.right(), edge.y));
                let bottom = bounds.bottom().min(bounds.top() + bottom);
                let left = Bounds::from_corners(bounds.origin, point(edge.x, bottom));
                let rounding = if bottom < bounds.bottom() || is_cut {
                    px(0.)
                } else {
                    zoom::CORNER
                };
                window.paint_quad(fill(left, side).corner_radii(Corners {
                    bottom_left: rounding,
                    ..Default::default()
                }));
                window.with_content_mask(mask(left), |window| {
                    for (y, _, line) in &beside {
                        let at = point(bounds.origin.x, first.y + px(y * scale));
                        let width = corner.x - px(10. * scale);
                        write(line, at, TextAlign::Right, width, window, cx);
                    }
                });
                window.paint_quad(fill(top, side));
                let top = Bounds::from_corners(point(edge.x, top.top()), top.bottom_right());
                window.with_content_mask(mask(top), |window| {
                    for (x, width, line) in &over {
                        let at = point(first.x + px(x * scale), bounds.origin.y);
                        write(line, at, TextAlign::Center, px(width * scale), window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let ground = div().size_full().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
        );
        div()
            .size_full()
            .child(zoom::scroller(self, content, ground, cx))
            .child(drawing)
            .children(hints)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::new(&self.scroll).axis(ScrollbarAxis::Both)),
            )
    }

    /// The sheets to go to, where there are more.
    fn tabs(&self, grids: &[Rc<Laid>], cx: &mut Context<Self>) -> Vec<Button> {
        if grids.len() < 2 {
            return Vec::new();
        }
        grids
            .iter()
            .enumerate()
            .map(|(index, laid)| {
                let is_chosen = index == self.chosen;
                Button::new(("tab", index))
                    .ghost()
                    .small()
                    .label(laid.grid.name.clone())
                    .selected(is_chosen)
                    .map(|button| match is_chosen {
                        true => button.bg(cx.theme().foreground.opacity(0.06)),
                        false => button.text_color(cx.theme().muted_foreground),
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to(index, cx)))
            })
            .collect()
    }
}

impl Zoomed for Sheet {
    const HOME: &'static str = "Full size";

    fn scale(&self) -> f32 {
        self.scale
    }

    fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn room(&mut self) -> &mut Size<Pixels> {
        &mut self.room
    }

    fn zoom_by(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let scale = (self.scale * factor).clamp(0.25, 5.);
        let grown = scale / self.scale;
        let at = at.unwrap_or_default();
        let offset = self.scroll.offset();
        // The names beside the cells grow, but don't move.
        let keep = |at: Pixels, offset: Pixels, side: f32| {
            let side = px(side * self.scale);
            let inside = (at - side).max(px(0.));
            (inside - (inside - offset) * grown).min(px(0.))
        };
        self.scroll.set_offset(point(
            keep(at.x, offset.x, GUTTER),
            keep(at.y, offset.y, ROW),
        ));
        self.scale = scale;
        cx.notify();
    }

    fn zoom_home(&mut self, cx: &mut Context<Self>) {
        self.zoom_by(1. / self.scale, None, cx);
    }
}

impl Focusable for Sheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grids = match &self.grids {
            Reading::Done(grids) => grids.clone(),
            other => return reading::stand_in(other, cx),
        };
        let laid = grids
            .get(self.chosen)
            .filter(|laid| !laid.grid.rows.is_empty());
        let note = laid.filter(|laid| laid.grid.is_cut).map(|laid| {
            div()
                .flex_none()
                .px(px(16.))
                .py(px(10.))
                .text_color(cx.theme().muted_foreground)
                .child(format!("The first {} rows.", parted(laid.grid.rows.len())))
        });
        let middle = match laid {
            Some(laid) => self.grid(laid, window, cx).into_any_element(),
            None => reading::notice("This sheet is empty.", cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded_b(zoom::CORNER)
            .bg(cx.theme().background)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(zoom::on_key))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(zoom::watch(cx))
                    .child(middle)
                    .child(zoom::controls(self, self.tabs(&grids, cx), cx)),
            )
            .children(note)
            .into_any_element()
    }
}

/// The space around the text of a cell so wide.
fn padding(width: f32) -> f32 {
    if width < NARROW { 3. } else { PADDING }
}

/// The app's own, with figures as wide as each other.
fn font(cx: &App) -> Font {
    Font {
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        ..gpui::font(cx.theme().font_family.clone())
    }
}

fn run(length: usize, font: &Font, color: Hsla) -> TextRun {
    TextRun {
        len: length,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn beginning(text: &SharedString, most: usize) -> SharedString {
    match text.char_indices().nth(most) {
        Some((end, _)) => text[..end].to_owned().into(),
        None => text.clone(),
    }
}

/// A column's name: A to Z, then AA.
fn letters(column: usize) -> String {
    let mut name = if column >= 26 {
        letters(column / 26 - 1)
    } else {
        String::new()
    };
    name.push(char::from(b'A' + (column % 26) as u8));
    name
}

/// A count with its thousands parted.
fn parted(count: usize) -> String {
    let digits = count.to_string();
    let mut parted = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            parted.push(',');
        }
        parted.push(digit);
    }
    parted
}
