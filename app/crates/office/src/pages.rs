//! Pages under one another, scrolled and zoomed.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use gpui::{
    App, AppContext as _, Bounds, Context, CursorStyle, FocusHandle, Focusable, HitboxBehavior,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, RenderImage, ScrollHandle, Size, Styled as _, Task,
    TextSystem, Window, canvas, div, point, px, size,
};
use gpui_component::{
    ActiveTheme as _,
    scroll::{Scrollbar, ScrollbarAxis},
};

use crate::{
    bytes::Unreadable,
    page::{Item, Page, Rect, Target},
    paint::{self, Place},
    pictures::{self, Picture},
    reading::{self, Reading},
    zoom::{self, Zoomed},
};

/// The space kept around pages, which stays as it is whatever their scale.
const EDGE: f32 = 24.;
/// The space between them, in their own units.
const GAP: f32 = 16.;
/// The most a page grows to fit a wide window.
const WIDEST: f32 = 1.25;
/// The most memory pictures out of sight are kept in.
const MOST_KEPT: usize = 192 << 20;

pub struct Document {
    pub pages: Vec<Page>,
    /// How large a page's units are at full size.
    pub unit: f32,
    /// Where each page starts, in its units.
    tops: Vec<f32>,
    width: f32,
    places: HashMap<Arc<str>, (usize, f32)>,
}

impl Document {
    pub fn new(pages: Vec<Page>, unit: f32) -> Self {
        let mut tops = Vec::with_capacity(pages.len() + 1);
        let mut top = 0.;
        let mut width = 1f32;
        let mut places = HashMap::new();
        for (index, page) in pages.iter().enumerate() {
            tops.push(top);
            top += page.height + GAP;
            width = width.max(page.width);
            walk(&page.items, &mut |item| {
                if let Item::Place(name, (_, y)) = item {
                    places.entry(name.clone()).or_insert((index, *y));
                }
            });
        }
        tops.push(top);
        Self {
            pages,
            unit,
            tops,
            width,
            places,
        }
    }

    fn height(&self) -> f32 {
        (self.tops.last().copied().unwrap_or(0.) - GAP).max(0.)
    }

    /// The pages between two heights.
    fn between(&self, top: f32, bottom: f32) -> Range<usize> {
        let first = self.tops.partition_point(|at| *at <= top).max(1) - 1;
        let last = self.tops.partition_point(|at| *at < bottom);
        first.min(self.pages.len())..last.clamp(first, self.pages.len())
    }
}

fn walk<'a>(items: &'a [Item], see: &mut impl FnMut(&'a Item)) {
    for item in items {
        see(item);
        if let Item::Clip(_, items) = item {
            walk(items, see);
        }
    }
}

/// A picture as painted, or on its way.
struct Kept {
    image: Option<Arc<RenderImage>>,
    level: i32,
    used: u64,
    loading: Option<(i32, Task<()>)>,
}

/// A document of pages: one that came from Word, or slides.
pub struct Pages {
    document: Reading<Rc<Document>>,
    scale: f32,
    /// Whether it keeps to the room it is in.
    fits: bool,
    /// Whether that is for a whole page to be in sight, or only its width.
    whole: bool,
    scroll: ScrollHandle,
    /// The room there was when last painted.
    room: Size<Pixels>,
    pictures: Rc<RefCell<HashMap<u64, Kept>>>,
    turn: u64,
    pressed: Option<Point<Pixels>>,
    focus: FocusHandle,
    _reading: Task<()>,
}

impl Pages {
    /// Reads a Word document: `.docx`, `.docm`, `.dotx` or `.dotm`.
    pub fn word(bytes: impl Into<Arc<[u8]>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(bytes.into(), crate::word::read, false, window, cx)
    }

    /// Reads slides: `.pptx`, `.pptm`, `.ppsx`, `.ppsm` or `.potx`.
    pub fn slides(
        bytes: impl Into<Arc<[u8]>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(bytes.into(), crate::slides::read, true, window, cx)
    }

    fn new(
        bytes: Arc<[u8]>,
        read: impl FnOnce(Arc<[u8]>, Arc<TextSystem>) -> Result<Document, Unreadable> + Send + 'static,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let system = cx.text_system().clone();
        let reading = reading::apart(move || read(bytes, system));
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.document = match result {
                    Ok(document) => Reading::Done(Rc::new(document)),
                    Err(error) => Reading::Failed(error),
                };
                this.fit(cx);
            });
        });
        Self {
            document: Reading::Under,
            scale: 1.,
            fits: true,
            whole,
            scroll: ScrollHandle::new(),
            room: Size::default(),
            pictures: Rc::default(),
            turn: 0,
            pressed: None,
            focus: cx.focus_handle(),
            _reading: task,
        }
    }

    /// Whether there is something to see: the document, or why there is none.
    pub fn is_ready(&self) -> bool {
        !matches!(self.document, Reading::Under)
    }

    /// How many pages or slides there are.
    pub fn len(&self) -> usize {
        self.document.done().map_or(0, |it| it.pages.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How large the pages are, as a part of their full size.
    pub fn zoom(&self) -> f32 {
        self.scale
    }

    /// Goes to the top of a page, counted from nothing.
    pub fn go_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.reveal(page, 0., cx);
    }

    /// Back to fitting the room, which it then keeps to.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.fits = true;
        if let Some(document) = self.document.done().cloned()
            && self.room.width > px(0.)
        {
            let part =
                |room: Pixels, page: f32| (f32::from(room) - 2. * EDGE) / (page * document.unit);
            let mut scale = part(self.room.width, document.width);
            if self.whole {
                let tall = document.pages.iter().map(|page| page.height);
                scale = scale.min(part(self.room.height, tall.fold(1., f32::max)));
            }
            self.set(scale.clamp(0.1, WIDEST), None);
        }
        cx.notify();
    }

    fn set(&mut self, scale: f32, at: Option<Point<Pixels>>) {
        let at = at.unwrap_or(point(self.room.width / 2., px(0.)));
        let grown = scale / self.scale;
        let offset = self.scroll.offset();
        let edge = px(EDGE);
        let keep = |at: Pixels, offset: Pixels| at - ((at - offset - edge) * grown + edge);
        let next = point(keep(at.x, offset.x), keep(at.y, offset.y));
        self.scale = scale;
        self.scroll
            .set_offset(point(next.x.min(px(0.)), next.y.min(px(0.))));
    }

    fn reveal(&mut self, page: usize, y: f32, cx: &mut Context<Self>) {
        let Some(document) = self.document.done() else {
            return;
        };
        let Some(top) = document.tops.get(page) else {
            return;
        };
        let top = (top + y) * document.unit * self.scale + if y > 0. { 0. } else { EDGE - 8. };
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(-top)));
        cx.notify();
    }

    /// Where the pages are on the screen, one by one.
    fn place(
        &self,
        document: &Document,
        page: usize,
        corner: Point<Pixels>,
        wide: Pixels,
    ) -> Place {
        let scale = document.unit * self.scale;
        let width = px(document.pages[page].width * scale);
        Place {
            origin: corner
                + point(
                    ((wide - width) / 2.).max(px(EDGE)),
                    px(EDGE + document.tops[page] * scale),
                ),
            scale,
        }
    }

    fn content(&self, document: &Document) -> Size<Pixels> {
        let scale = document.unit * self.scale;
        size(
            px(document.width * scale + 2. * EDGE).max(self.room.width),
            px(document.height() * scale + 2. * EDGE),
        )
    }

    /// The link under a point of the window.
    fn link_at(&self, position: Point<Pixels>) -> Option<Arc<Target>> {
        let document = self.document.done()?;
        let corner = self.scroll.bounds().origin + self.scroll.offset();
        let wide = self.content(document).width;
        for page in self.shown(document, 0.) {
            let place = self.place(document, page, corner, wide);
            let mut found = None;
            walk(&document.pages[page].items, &mut |item| {
                if let Item::Link(rect, target) = item
                    && place.rect(*rect).contains(&position)
                {
                    found = Some(target.clone());
                }
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The pages in sight, and so many rooms before and after.
    fn shown(&self, document: &Document, more: f32) -> Range<usize> {
        let scale = document.unit * self.scale;
        let room = f32::from(self.room.height);
        let top = -f32::from(self.scroll.offset().y) - EDGE;
        document.between(
            (top - room * more) / scale,
            (top + room * (1. + more)) / scale,
        )
    }

    fn open(&mut self, target: &Target, cx: &mut Context<Self>) {
        match target {
            Target::Web(address) => cx.open_url(address),
            Target::Place(name) => {
                let place = self
                    .document
                    .done()
                    .and_then(|document| document.places.get(name.as_str()).copied());
                if let Some((page, y)) = place {
                    self.reveal(page, y, cx);
                }
            }
        }
    }

    /// Has the pictures in sight painted at the size they are shown, and lets
    /// go of those long out of it.
    fn load_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.done().cloned() else {
            return;
        };
        self.turn += 1;
        let scale = document.unit * self.scale * window.scale_factor();
        // Not at every scale it passes through.
        let level = scale.log2().ceil().clamp(-2., 3.) as i32;
        let mut wanted: Vec<Arc<Picture>> = Vec::new();
        for page in self.shown(&document, 0.75) {
            walk(&document.pages[page].items, &mut |item| {
                if let Item::Picture(_, picture) = item {
                    wanted.push(picture.clone());
                }
            });
        }
        let mut kept = self.pictures.borrow_mut();
        let mut seen = HashSet::new();
        for picture in wanted {
            let key = picture.key;
            if !seen.insert(key) {
                continue;
            }
            let entry = kept.entry(key).or_insert(Kept {
                image: None,
                level: i32::MIN,
                used: 0,
                loading: None,
            });
            entry.used = self.turn;
            let is_coming = entry.loading.as_ref().is_some_and(|(to, _)| *to == level);
            if entry.level == level || is_coming {
                continue;
            }
            let painting = cx.background_spawn(async move {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    picture.render(2f32.powi(level)).map(pictures::frame)
                }))
                .ok()
                .flatten()
            });
            let task = cx.spawn_in(window, async move |this, cx| {
                let image = painting.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let mut kept = this.pictures.borrow_mut();
                    let Some(entry) = kept.get_mut(&key) else {
                        return;
                    };
                    entry.level = level;
                    if let Some(image) = image
                        && let Some(old) = entry.image.replace(image)
                    {
                        let _ = window.drop_image(old);
                    }
                    cx.notify();
                });
            });
            entry.loading = Some((level, task));
        }

        let weight = |kept: &Kept| {
            kept.image.as_ref().map_or(0, |image| {
                let size = image.size(0);
                size.width.0.max(0) as usize * size.height.0.max(0) as usize * 4
            })
        };
        let mut total: usize = kept.values().map(weight).sum();
        if total > MOST_KEPT {
            let mut old: Vec<(u64, u64)> = kept
                .iter()
                .filter(|(_, it)| it.used < self.turn)
                .map(|(key, it)| (it.used, *key))
                .collect();
            old.sort_unstable();
            for (_, key) in old {
                if total <= MOST_KEPT {
                    break;
                }
                if let Some(gone) = kept.remove(&key) {
                    total -= weight(&gone);
                    if let Some(image) = gone.image {
                        let _ = window.drop_image(image);
                    }
                }
            }
        }
    }
}

impl Zoomed for Pages {
    const HOME: &'static str = "Fit";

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
        self.fits = false;
        self.set((self.scale * factor).clamp(0.25, 5.), at);
        cx.notify();
    }

    fn zoom_home(&mut self, cx: &mut Context<Self>) {
        self.fit(cx);
    }

    fn on_room(&mut self, cx: &mut Context<Self>) {
        if self.fits {
            self.fit(cx);
        }
    }
}

impl Focusable for Pages {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let document = match &self.document {
            Reading::Done(document) => document.clone(),
            other => return reading::stand_in(other, cx),
        };
        self.load_pictures(window, cx);
        let content = self.content(&document);
        let shown = self.shown(&document, 0.);
        let places: Vec<(usize, Place)> = shown
            .map(|page| {
                (
                    page,
                    self.place(&document, page, Point::default(), content.width),
                )
            })
            .collect();
        let kept = self.pictures.clone();
        let sheets = canvas(
            {
                let (document, places) = (document.clone(), places.clone());
                move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
                    let mut links = Vec::new();
                    for (page, place) in &places {
                        let place = Place {
                            origin: bounds.origin + place.origin,
                            ..*place
                        };
                        walk(&document.pages[*page].items, &mut |item| {
                            if let Item::Link(rect, _) = item {
                                links.push(
                                    window.insert_hitbox(place.rect(*rect), HitboxBehavior::Normal),
                                );
                            }
                        });
                    }
                    links
                }
            },
            move |bounds, links, window, _| {
                for (page, place) in &places {
                    let page = &document.pages[*page];
                    let place = Place {
                        origin: bounds.origin + place.origin,
                        ..*place
                    };
                    let paper = place.rect(Rect::new(0., 0., page.width, page.height));
                    paint::paper(paper, window);
                    let kept = kept.borrow();
                    let find = |picture: &Picture| kept.get(&picture.key)?.image.clone();
                    window.with_content_mask(Some(gpui::ContentMask { bounds: paper }), |window| {
                        paint::paint(&page.items, place, &find, window);
                    });
                }
                for link in &links {
                    window.set_cursor_style(CursorStyle::PointingHand, link);
                }
            },
        )
        .size_full();
        let sheets = div()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.pressed = Some(event.position);
                    window.focus(&this.focus, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    let Some(pressed) = this.pressed.take() else {
                        return;
                    };
                    if let (Some(from), Some(to)) =
                        (this.link_at(pressed), this.link_at(event.position))
                        && from == to
                    {
                        this.open(&to, cx);
                    }
                }),
            )
            .child(sheets);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .rounded_b(zoom::CORNER)
            .bg(cx.theme().secondary)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(zoom::on_key))
            .child(zoom::watch(cx))
            .child(zoom::scroller(self, content, sheets, cx))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::new(&self.scroll).axis(ScrollbarAxis::Both)),
            )
            .child(zoom::controls(self, Vec::new(), cx))
            .into_any_element()
    }
}
