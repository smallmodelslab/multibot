//! A picture as large as fits; clicked, as large as it is, or twice what fits
//! when that is more, where it was clicked, and scrolled about from there.

use std::sync::Arc;

use gpui::{
    Bounds, ClickEvent, Context, EventEmitter, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollEvent, Size,
    StatefulInteractiveElement as _, Styled as _, SvgRenderer, Window, canvas, div, img, point, px,
    size,
};
use image::{Frame, RgbaImage, imageops::FilterType};

use super::super::kinds::ending;
use crate::{theme::ActivePalette as _, ui::moving};

/// The most a side has on every graphics card.
const LARGEST: u32 = 8192;
const EDGE: f32 = 16.;

pub fn read(name: &str, data: Vec<u8>, svg: SvgRenderer) -> Result<Arc<RenderImage>, &'static str> {
    const NONE: &str = "This file can’t be shown.";
    let format = match image::guess_format(&data) {
        Ok(image::ImageFormat::Ico) => Some(ImageFormat::Ico),
        Ok(format) => ImageFormat::from_mime_type(format.to_mime_type()),
        Err(_) => (ending(name) == "svg").then_some(ImageFormat::Svg),
    };
    let image = Image::from_bytes(format.ok_or(NONE)?, data);
    let image = image.to_image_data(svg).map_err(|_| NONE)?;
    let full = image.size(0);
    let (width, height) = (full.width.0.cast_unsigned(), full.height.0.cast_unsigned());
    if width == 0 || height == 0 {
        return Err(NONE);
    }
    if width.max(height) <= LARGEST {
        return Ok(image);
    }
    let pixels = image.as_bytes(0).map(<[u8]>::to_vec).ok_or(NONE)?;
    let pixels = RgbaImage::from_raw(width, height, pixels).ok_or(NONE)?;
    let part = LARGEST as f32 / width.max(height) as f32;
    let smaller = image::imageops::resize(
        &pixels,
        ((width as f32 * part) as u32).max(1),
        ((height as f32 * part) as u32).max(1),
        FilterType::Triangle,
    );
    Ok(Arc::new(RenderImage::new(vec![Frame::new(smaller)])))
}

/// A click beside it.
pub struct Beside;

pub struct Picture {
    image: Arc<RenderImage>,
    zoomed: bool,
    /// Where it is while zoomed, from the middle of its room.
    at: Point<Pixels>,
    room: Bounds<Pixels>,
}

impl EventEmitter<Beside> for Picture {}

impl Picture {
    pub fn new(image: Arc<RenderImage>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| cx.drop_image(this.image.clone(), None))
            .detach();
        Self {
            image,
            zoomed: false,
            at: Point::default(),
            room: Bounds::default(),
        }
    }

    fn natural(&self, window: &Window) -> Size<Pixels> {
        self.image
            .size(0)
            .map(|side| px(side.0 as f32 / window.scale_factor()))
    }

    fn fitting(&self, window: &Window) -> Size<Pixels> {
        let natural = self.natural(window);
        let free = |side: Pixels| (side - px(2. * EDGE)).max(px(1.));
        let part = (free(self.room.size.width) / natural.width)
            .min(free(self.room.size.height) / natural.height)
            .min(1.);
        natural.map(|side| side * part)
    }

    fn zoom(&self, window: &Window) -> Size<Pixels> {
        let (natural, fitting) = (self.natural(window), self.fitting(window));
        let part = (natural.width / fitting.width).max(2.);
        fitting.map(|side| side * part)
    }

    /// No further than its edges.
    fn keep(&self, at: Point<Pixels>, whole: Size<Pixels>) -> Point<Pixels> {
        let within = |at: Pixels, whole: Pixels, room: Pixels| {
            let most = ((whole - room) / 2. + px(EDGE)).max(px(0.));
            at.clamp(-most, most)
        };
        point(
            within(at.x, whole.width, self.room.size.width),
            within(at.y, whole.height, self.room.size.height),
        )
    }

    fn click(&mut self, event: &ClickEvent, window: &Window) {
        self.zoomed = !self.zoomed;
        if !self.zoomed {
            return;
        }
        if matches!(event, ClickEvent::Keyboard(_)) {
            self.at = Point::default();
            return;
        }
        // The place clicked stays under the pointer.
        let from = event.position() - self.room.center();
        let (fitting, whole) = (self.fitting(window), self.zoom(window));
        let grown = whole.width / fitting.width;
        self.at = self.keep(from - from * grown, whole);
    }
}

impl Render for Picture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                this.update(cx, |this, cx| {
                    if this.room != bounds {
                        this.room = bounds;
                        cx.notify();
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let stage = div()
            .id("stage")
            .size_full()
            .relative()
            .overflow_hidden()
            .child(measure)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Beside)));
        if self.room.size.width <= px(0.) {
            return stage;
        }
        let near = moving("zoomed", f32::from(u8::from(self.zoomed)), 260, window, cx);
        let (fitting, whole) = (self.fitting(window), self.zoom(window));
        self.at = self.keep(self.at, whole);
        let shown = size(
            fitting.width + (whole.width - fitting.width) * near,
            fitting.height + (whole.height - fitting.height) * near,
        );
        let left = (self.room.size.width - shown.width) / 2. + self.at.x * near;
        let top = (self.room.size.height - shown.height) / 2. + self.at.y * near;
        stage
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                if !this.zoomed {
                    return;
                }
                let by = event.delta.pixel_delta(window.line_height());
                this.at = this.keep(this.at + by, this.zoom(window));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .id("picture")
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_2().border_color(cx.palette().focus))
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(shown.width)
                    .h(shown.height)
                    .cursor_pointer()
                    // Pictures that move do so only with an id.
                    .child(
                        img(self.image.clone())
                            .id("frames")
                            .size_full()
                            .rounded(px(6.)),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.click(event, window);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
    }
}
