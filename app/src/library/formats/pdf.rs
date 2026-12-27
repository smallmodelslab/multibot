//! The pages of a PDF under one another, scrolled and zoomed, with their links
//! and words.

use std::{collections::HashMap, ops::Range, sync::Arc};

use feuillet::{
    DecryptionError, Document, LoadPdfError, PixelFormat, RenderTarget, Renderer,
    page::{Action, Link, TextLayer},
};
use gpui::{
    App, AppContext as _, BoxShadow, ClipboardItem, Context, CursorStyle, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, PinchEvent, Pixels, Point, Render, RenderImage,
    ScrollEvent, ScrollHandle, Size, StatefulInteractiveElement as _, Styled as _, Task, Window,
    black, canvas, div, img, point, prelude::FluentBuilder as _, px, size, white,
};
use gpui_component::{
    h_flex,
    scroll::{Scrollbar, ScrollbarAxis},
};
use image::{Frame, RgbaImage};

use super::{DAMAGED, LOCKED};
use crate::{
    links::browse,
    shortcuts::label,
    theme::ActivePalette as _,
    ui::{Floating as _, IconName, icon_button, quiet_button},
};

/// The space kept around the pages, and between them, whatever their scale.
const EDGE: f32 = 24.;
const GAP: f32 = 16.;
const STEP: f32 = 1.2;
/// The most a page grows to fit a wide window: a point is a pixel and a third.
const WIDEST: f32 = 1.6;
const SMALLEST: f32 = 0.25;
const LARGEST: f32 = 6.;
/// The most a page is drawn in either way, past which it is stretched.
const MOST_PIXELS: f32 = 6000.;
/// The most memory pages out of sight are kept in.
const MOST_KEPT: usize = 192 << 20;
/// How far from the pages in sight the words of others are kept.
const WORDS_NEAR: usize = 40;

pub struct Paper {
    renderer: Renderer,
    /// Of each page, in points.
    sizes: Vec<(f32, f32)>,
}

pub fn read(data: Vec<u8>) -> Result<Paper, &'static str> {
    let document = Document::new(data).map_err(|error| match error {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => LOCKED,
        _ => DAMAGED,
    })?;
    let renderer = document.renderer();
    let sizes: Vec<_> = (0..renderer.page_count())
        .map(|page| {
            let size = renderer.page_size(page);
            (size.width as f32, size.height as f32)
        })
        .collect();
    if sizes.is_empty() {
        return Err(DAMAGED);
    }
    Ok(Paper { renderer, sizes })
}

/// A page once drawn, or on its way.
#[derive(Default)]
struct Drawn {
    image: Option<Arc<RenderImage>>,
    /// The width in pixels it was drawn at, or is being.
    width: u32,
    used: u64,
    drawing: Option<Task<()>>,
}

/// What is on a page besides how it looks.
#[derive(Default)]
struct Words {
    links: Vec<Link>,
    text: TextLayer,
}

/// A letter on a page: the page, its line and its place there.
type Place = (usize, usize, usize);

/// A page, and where on it in points.
type Spot = (usize, f64, f64);

pub struct Pages {
    paper: Paper,
    /// Pixels to a point.
    scale: f32,
    /// Whether it keeps to the width of what it is in.
    fits: bool,
    scroll: ScrollHandle,
    room: Size<Pixels>,
    drawn: HashMap<usize, Drawn>,
    words: HashMap<usize, Arc<Words>>,
    reading: HashMap<usize, Task<()>>,
    turn: u64,
    /// The words selected, from where the pointer was pressed to where it is.
    selected: Option<(Place, Place)>,
    selecting: bool,
    pressed: Option<Spot>,
    focus: FocusHandle,
}

fn draw(renderer: &Renderer, page: usize, width: u32) -> Option<Arc<RenderImage>> {
    let paper = renderer.page_size(page);
    let tall = paper.height / paper.width * f64::from(width);
    let edge = tall.max(f64::from(width)).round().clamp(1., 65535.) as u16;
    let region = paper.to_rect();
    let (width, height) = renderer.snapshot_dimensions(page, region, edge)?;
    let mut pixels = vec![0; usize::from(width) * usize::from(height) * 4];
    let mut target = RenderTarget {
        pixels: &mut pixels,
        stride: usize::from(width) * 4,
        format: PixelFormat::Bgra8,
    };
    renderer
        .render_into(page, region, edge, &mut target, None)
        .ok()?;
    let pixels = RgbaImage::from_raw(width.into(), height.into(), pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

impl Pages {
    pub fn new(paper: Paper, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for image in this.drawn.drain().filter_map(|(_, drawn)| drawn.image) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            paper,
            scale: 1.,
            fits: true,
            scroll: ScrollHandle::new(),
            room: Size::default(),
            drawn: HashMap::new(),
            words: HashMap::new(),
            reading: HashMap::new(),
            turn: 0,
            selected: None,
            selecting: false,
            pressed: None,
            focus: cx.focus_handle(),
        }
    }

    fn widest(&self) -> f32 {
        let widths = self.paper.sizes.iter().map(|(width, _)| *width);
        widths.fold(1., f32::max)
    }

    /// Where each page starts, and the last ends.
    fn tops(&self) -> Vec<f32> {
        let mut at = EDGE;
        let mut tops = vec![at];
        for (_, height) in &self.paper.sizes {
            at += height * self.scale + GAP;
            tops.push(at);
        }
        tops
    }

    fn wide(&self) -> f32 {
        (self.widest() * self.scale + 2. * EDGE).max(f32::from(self.room.width))
    }

    fn fit(&mut self) {
        self.fits = true;
        if self.room.width > px(0.) {
            let free = f32::from(self.room.width) - 2. * EDGE;
            self.set((free / self.widest()).clamp(0.1, WIDEST), None);
        }
    }

    /// Zooms by a factor, keeping what is at `at`, from the view's corner,
    /// where it is.
    fn zoom_by(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.fits = false;
        self.set((self.scale * factor).clamp(SMALLEST, LARGEST), at);
        cx.notify();
    }

    fn set(&mut self, scale: f32, at: Option<Point<Pixels>>) {
        let at = at.unwrap_or(point(self.room.width / 2., px(0.)));
        let grown = scale / self.scale;
        let offset = self.scroll.offset();
        let keep = |at: Pixels, offset: Pixels| at - ((at - offset - px(EDGE)) * grown + px(EDGE));
        let next = point(keep(at.x, offset.x), keep(at.y, offset.y));
        self.scale = scale;
        self.scroll
            .set_offset(point(next.x.min(px(0.)), next.y.min(px(0.))));
    }

    /// The pages in sight, and so many rooms before and after.
    fn seen(&self, more: f32) -> Range<usize> {
        let tops = self.tops();
        let room = f32::from(self.room.height);
        let top = -f32::from(self.scroll.offset().y);
        let first = tops.partition_point(|at| *at <= top - room * more).max(1) - 1;
        let last = tops.partition_point(|at| *at < top + room * (1. + more));
        let count = self.paper.sizes.len();
        first.min(count)..last.clamp(first.min(count), count)
    }

    /// Where a page's corner is in what is scrolled.
    fn corner(&self, page: usize) -> Point<Pixels> {
        let (width, _) = self.paper.sizes[page];
        let before: f32 = self.paper.sizes[..page]
            .iter()
            .map(|(_, height)| height * self.scale + GAP)
            .sum();
        point(
            px((self.wide() - width * self.scale) / 2.),
            px(EDGE + before),
        )
    }

    /// The place on the pages under a point of the window.
    fn on_page(&self, at: Point<Pixels>) -> Option<Spot> {
        let at = at - self.scroll.bounds().origin - self.scroll.offset();
        let page = self.seen(0.).min_by(|a, b| {
            let far = |page: usize| {
                let top = self.corner(page).y;
                let bottom = top + px(self.paper.sizes[page].1 * self.scale);
                f32::from((top - at.y).max(at.y - bottom).max(px(0.)))
            };
            far(*a).total_cmp(&far(*b))
        })?;
        let from = at - self.corner(page);
        let points = |pixels: Pixels| f64::from(f32::from(pixels) / self.scale);
        Some((page, points(from.x), points(from.y)))
    }

    fn link_at(&self, (page, x, y): Spot) -> Option<&Link> {
        let links = &self.words.get(&page)?.links;
        links.iter().rev().find(|link| {
            let rect = link.rect;
            (rect.x0..=rect.x1).contains(&x) && (rect.y0..=rect.y1).contains(&y)
        })
    }

    /// The letter nearest to a place, and whether that is on it.
    fn letter_at(&self, (page, x, y): Spot) -> Option<(Place, bool)> {
        let text = &self.words.get(&page)?.text;
        let off = |from: f64, to: f64, at: f64| (from - at).max(at - to).max(0.);
        let far =
            |rect: feuillet::kurbo::Rect| off(rect.y0, rect.y1, y) * 4. + off(rect.x0, rect.x1, x);
        let (line, in_line) = text
            .lines
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| far(a.bounds).total_cmp(&far(b.bounds)))?;
        let (letter, _) = in_line.glyphs.iter().enumerate().min_by(|(_, a), (_, b)| {
            let from = |rect: feuillet::kurbo::Rect| off(rect.x0, rect.x1, x);
            from(a.bounds).total_cmp(&from(b.bounds))
        })?;
        Some(((page, line, letter), far(in_line.bounds) == 0.))
    }

    fn open(&mut self, action: &Action, cx: &mut Context<Self>) {
        match action {
            Action::Open(address) => browse(address, cx),
            Action::GoTo(place) if place.page < self.paper.sizes.len() => {
                let down = place.point.map_or(0., |point| point.y as f32 * self.scale);
                let top = self.corner(place.page).y + px(down) - px(8.);
                self.scroll.set_offset(point(self.scroll.offset().x, -top));
                cx.notify();
            }
            Action::GoTo(_) => {}
        }
    }

    /// The selected part of a page's lines, each by its letters.
    fn chosen(&self, page: usize) -> Vec<(usize, Range<usize>)> {
        let (Some((from, to)), Some(words)) = (self.selected, self.words.get(&page)) else {
            return Vec::new();
        };
        let (first, last) = (from.min(to), from.max(to));
        words
            .text
            .lines
            .iter()
            .enumerate()
            .filter_map(|(line, text)| {
                let count = text.glyphs.len();
                let start = match first.cmp(&(page, line, 0)) {
                    std::cmp::Ordering::Greater if (first.0, first.1) == (page, line) => first.2,
                    std::cmp::Ordering::Greater => return None,
                    _ => 0,
                };
                let end = if (last.0, last.1) == (page, line) {
                    last.2 + 1
                } else if (last.0, last.1) > (page, line) {
                    count
                } else {
                    return None;
                };
                (start < end.min(count)).then(|| (line, start..end.min(count)))
            })
            .collect()
    }

    fn copied(&self) -> String {
        let Some((from, to)) = self.selected else {
            return String::new();
        };
        let mut lines = Vec::new();
        for page in from.0.min(to.0)..=from.0.max(to.0) {
            let Some(words) = self.words.get(&page) else {
                continue;
            };
            for (line, letters) in self.chosen(page) {
                let line = &words.text.lines[line];
                let start = line.glyphs[letters.start].bytes.start;
                let end = line.glyphs[letters.end - 1].bytes.end;
                lines.push(line.text[start..end].to_owned());
            }
        }
        lines.join("\n")
    }

    /// Has the pages in sight drawn at the size they are shown, and lets go of
    /// those long out of it.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        let seen = self.seen(0.75);
        let near = seen.start.saturating_sub(WORDS_NEAR)..seen.end + WORDS_NEAR;
        // What is selected is there to be copied, however far it goes.
        let selected = self
            .selected
            .map(|(from, to)| from.0.min(to.0)..=from.0.max(to.0));
        self.words.retain(|page, _| {
            near.contains(page) || selected.as_ref().is_some_and(|all| all.contains(page))
        });
        for page in seen {
            let (width, height) = self.paper.sizes[page];
            let full = width.max(height) * self.scale * window.scale_factor();
            let part = (MOST_PIXELS / full).min(1.);
            let width = (width * self.scale * window.scale_factor() * part).round() as u32;
            let drawn = self.drawn.entry(page).or_default();
            drawn.used = self.turn;
            if drawn.width != width.max(1) {
                drawn.width = width.max(1);
                let renderer = self.paper.renderer.clone();
                let coming = drawn.image.is_some();
                let drawing = cx.background_executor().clone();
                drawn.drawing = Some(cx.spawn_in(window, async move |this, cx| {
                    // While it is being zoomed, what there is does.
                    if coming {
                        drawing.timer(std::time::Duration::from_millis(120)).await;
                    }
                    let image = drawing
                        .spawn(async move { draw(&renderer, page, width.max(1)) })
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        let Some(drawn) = this.drawn.get_mut(&page) else {
                            return;
                        };
                        if let Some(old) = image.and_then(|image| drawn.image.replace(image)) {
                            window.drop_image(old).ok();
                        }
                        cx.notify();
                    })
                    .ok();
                }));
            }
            if !self.words.contains_key(&page) && !self.reading.contains_key(&page) {
                let renderer = self.paper.renderer.clone();
                let reading = cx.background_spawn(async move {
                    Words {
                        links: renderer.links(page),
                        text: renderer.text_layer(page),
                    }
                });
                let task = cx.spawn(async move |this, cx| {
                    let words = reading.await;
                    this.update(cx, |this, cx| {
                        this.words.insert(page, Arc::new(words));
                        this.reading.remove(&page);
                        cx.notify();
                    })
                    .ok();
                });
                self.reading.insert(page, task);
            }
        }
        let weight = |drawn: &Drawn| {
            drawn.image.as_ref().map_or(0, |image| {
                let size = image.size(0);
                size.width.0.max(0) as usize * size.height.0.max(0) as usize * 4
            })
        };
        let mut total: usize = self.drawn.values().map(weight).sum();
        let mut old: Vec<_> = self
            .drawn
            .iter()
            .filter(|(_, drawn)| drawn.used < self.turn)
            .map(|(page, drawn)| (drawn.used, *page))
            .collect();
        old.sort_unstable();
        for (_, page) in old {
            if total <= MOST_KEPT {
                break;
            }
            if let Some(gone) = self.drawn.remove(&page) {
                total -= weight(&gone);
                if let Some(image) = gone.image {
                    window.drop_image(image).ok();
                }
            }
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let page = self.room.height * 0.9;
        let by = |pixels: Pixels| {
            let offset = self.scroll.offset();
            let most = self.scroll.max_offset().y;
            let to = (offset.y - pixels).clamp(-most, px(0.));
            self.scroll.set_offset(point(offset.x, to));
        };
        if stroke.modifiers.secondary(cx) && !stroke.modifiers.alt {
            match stroke.key.as_str() {
                "=" | "+" => self.zoom_by(STEP, None, cx),
                "-" | "_" => self.zoom_by(1. / STEP, None, cx),
                "0" => self.fit(),
                "c" if self.selected.is_some() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.copied()));
                }
                _ => return,
            }
        } else if stroke.modifiers.modified() && stroke.key != "space" {
            return;
        } else {
            match stroke.key.as_str() {
                "down" => by(px(48.)),
                "up" => by(px(-48.)),
                "pagedown" => by(page),
                "pageup" => by(-page),
                "space" if stroke.modifiers.shift => by(-page),
                "space" => by(page),
                "home" => by(px(-1e9)),
                "end" => by(px(1e9)),
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A trackpad's pinch arrives like this on Windows and Linux.
        if !event.modifiers.secondary(cx) && !event.modifiers.control {
            return;
        }
        let turned = f32::from(event.delta.pixel_delta(window.line_height()).y);
        // A mouse's notch counts for no more than a step.
        let factor = (turned.clamp(-18., 18.) / 100.).exp();
        let at = event.position - self.scroll.bounds().origin;
        self.zoom_by(factor, Some(at), cx);
        cx.stop_propagation();
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.pressed = self.on_page(event.position);
        self.selected = None;
        self.selecting = self
            .pressed
            .is_some_and(|spot| self.link_at(spot).is_none());
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) || !self.selecting {
            return;
        }
        let (Some(from), Some(to)) = (self.pressed, self.on_page(event.position)) else {
            return;
        };
        let (Some((from, _)), Some((to, _))) = (self.letter_at(from), self.letter_at(to)) else {
            return;
        };
        self.selected = Some((from, to));
        cx.notify();
    }

    fn release(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selecting = false;
        let (Some(pressed), Some(at)) = (self.pressed.take(), self.on_page(at)) else {
            return;
        };
        let link = self.link_at(pressed).cloned();
        if let Some(link) = link
            && self.link_at(at) == Some(&link)
        {
            self.open(&link.action, cx);
        }
    }

    fn page(&self, page: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (width, height) = self.paper.sizes[page];
        let corner = self.corner(page);
        let at = |rect: feuillet::kurbo::Rect| {
            let place = |value: f64| px(value as f32 * self.scale);
            div()
                .absolute()
                .left(place(rect.x0))
                .top(place(rect.y0))
                .w(place(rect.width()))
                .h(place(rect.height()))
        };
        let words = self.words.get(&page);
        let chosen = words.map_or_else(Vec::new, |words| {
            self.chosen(page)
                .into_iter()
                .map(|(line, letters)| {
                    let letters = &words.text.lines[line].glyphs[letters];
                    letters
                        .iter()
                        .map(|letter| letter.bounds)
                        .reduce(|all, next| all.union(next))
                        .unwrap_or_default()
                })
                .collect()
        });
        let focus = cx.palette().focus.opacity(0.35);
        div()
            .absolute()
            .left(corner.x)
            .top(corner.y)
            .w(px(width * self.scale))
            .h(px(height * self.scale))
            .bg(white())
            .shadow(vec![BoxShadow {
                color: black().opacity(0.16),
                offset: point(px(0.), px(1.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            }])
            .when_some(
                self.drawn.get(&page).and_then(|drawn| drawn.image.clone()),
                |sheet, image| sheet.child(img(image).size_full()),
            )
            .children(chosen.into_iter().map(|rect| at(rect).bg(focus)))
            .children(words.into_iter().flat_map(|words| {
                words
                    .links
                    .iter()
                    .map(|link| at(link.rect).cursor_pointer())
                    .collect::<Vec<_>>()
            }))
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let fit = format!("Fit  {}", label("secondary-0", cx));
        h_flex()
            .absolute()
            .bottom(px(14.))
            .right(px(18.))
            .occlude()
            .gap(px(2.))
            .p(px(3.))
            .floating(px(16.), cx)
            .shadow_md()
            .child(
                icon_button("zoom-out", IconName::Minus, "Zoom out")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1. / STEP, None, cx))),
            )
            .child(
                div().min_w(px(50.)).flex().justify_center().child(
                    // As the page is on paper: 96 pixels to an inch of 72 points.
                    quiet_button("fit", format!("{}%", (self.scale * 75.).round()))
                        .map(gpui_component::button::ButtonVariants::ghost)
                        .tooltip(fit)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fit();
                            cx.notify();
                        })),
                ),
            )
            .child(
                icon_button("zoom-in", IconName::Plus, "Zoom in")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(STEP, None, cx))),
            )
    }
}

impl Focusable for Pages {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                this.update(cx, |this, cx| {
                    if this.room != bounds.size {
                        this.room = bounds.size;
                        if this.fits {
                            this.fit();
                        }
                        cx.notify();
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let ready = self.room.width > px(0.);
        if ready {
            self.load(window, cx);
        }
        let whole = size(
            px(self.wide()),
            px(self.tops().last().copied().unwrap_or(0.) - GAP + EDGE),
        );
        let pages: Vec<_> = if ready {
            self.seen(0.25).map(|page| self.page(page, cx)).collect()
        } else {
            Vec::new()
        };
        let over_words = !self.selecting
            && self
                .on_page(window.mouse_position())
                .and_then(|spot| self.letter_at(spot))
                .is_some_and(|(_, on)| on);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            // As the viewer is, whose bottom this fills.
            .rounded_b(px(13.))
            .bg(cx.palette().background_1)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(measure)
            .child(
                div()
                    .id("pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .w(whole.width)
                            .h(whole.height)
                            .when(over_words || self.selecting, |sheet| {
                                sheet.cursor(CursorStyle::IBeam)
                            })
                            .on_scroll(cx.listener(Self::on_wheel))
                            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                                let at = event.position - this.scroll.bounds().origin;
                                this.zoom_by(1. + event.delta, Some(at), cx);
                                cx.stop_propagation();
                            }))
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                            .on_mouse_move(cx.listener(|this, event, window, cx| {
                                this.drag(event, window, cx);
                                cx.notify();
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                                    this.release(event.position, cx);
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.selecting = false;
                                    this.pressed = None;
                                    cx.notify();
                                }),
                            )
                            .children(pages),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::new(&self.scroll).axis(ScrollbarAxis::Both)),
            )
            .child(self.controls(cx))
    }
}
