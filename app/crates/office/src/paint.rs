//! Puts a page on the screen.

use std::sync::Arc;

use gpui::{
    BorderStyle, Bounds, ContentMask, Corners, Hsla, LineCap, LineJoin, PathBuilder, PathStyle,
    Pixels, Point, RenderImage, StrokeOptions, Window, fill, point, px, size,
};

use crate::{
    page::{Item, Outline, Rect, Spot, Step},
    pictures::Picture,
};

/// Where a page is on the screen, and how large.
#[derive(Clone, Copy)]
pub struct Place {
    pub origin: Point<Pixels>,
    pub scale: f32,
}

impl Place {
    pub fn spot(&self, (x, y): Spot) -> Point<Pixels> {
        self.origin + point(px(x * self.scale), px(y * self.scale))
    }

    pub fn rect(&self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.spot((rect.x, rect.y)),
            size(px(rect.w * self.scale), px(rect.h * self.scale)),
        )
    }
}

/// The pixels of a picture, once there are any.
pub type Find<'a> = &'a dyn Fn(&Picture) -> Option<Arc<RenderImage>>;

pub fn paint(items: &[Item], place: Place, find: Find, window: &mut Window) {
    let hair = px(1. / window.scale_factor());
    let shown = window.content_mask().bounds;
    for item in items {
        match item {
            Item::Fill(rect, color) => {
                let mut bounds = place.rect(*rect);
                // A line however thin is still seen.
                bounds.size.width = bounds.size.width.max(hair);
                bounds.size.height = bounds.size.height.max(hair);
                if bounds.intersects(&shown) {
                    window.paint_quad(fill(bounds, Hsla::from(*color)));
                }
            }
            Item::Shape(outline, color) => {
                if place.rect(outline.bounds()).intersects(&shown) {
                    let mut path = PathBuilder::fill();
                    trace(outline, place, &mut path);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, Hsla::from(*color));
                    }
                }
            }
            Item::Stroke(outline, pen) => {
                let width = px(pen.width * place.scale).max(hair);
                let reach = place.rect(outline.bounds()).dilate(width * 2.);
                if !reach.intersects(&shown) {
                    continue;
                }
                let mut path = PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: width.into(),
                    line_cap: if pen.round {
                        LineCap::Round
                    } else {
                        LineCap::Butt
                    },
                    line_join: if pen.round {
                        LineJoin::Round
                    } else {
                        LineJoin::Miter
                    },
                    ..StrokeOptions::default()
                }));
                if !pen.dash.is_empty() {
                    let dash: Vec<Pixels> = pen
                        .dash
                        .iter()
                        .map(|length| px(length * place.scale).max(px(0.1)))
                        .collect();
                    path = path.dash_array(&dash);
                }
                trace(outline, place, &mut path);
                if let Ok(path) = path.build() {
                    window.paint_path(path, Hsla::from(pen.color));
                }
            }
            Item::Glyphs(run) => {
                let origin = place.spot((run.x, run.y));
                let size = px(run.size * place.scale);
                if origin.y + size < shown.top() || origin.y - size * 2. > shown.bottom() {
                    continue;
                }
                let color = Hsla::from(run.color);
                for glyph in &run.glyphs {
                    let at = origin + point(px(glyph.x * place.scale), px(glyph.y * place.scale));
                    // A letter that can't be drawn leaves its room empty.
                    let _ = if glyph.is_emoji {
                        window.paint_emoji(at, run.font, glyph.id, size)
                    } else {
                        window.paint_glyph(at, run.font, glyph.id, size, color)
                    };
                }
            }
            Item::Picture(rect, picture) => {
                let bounds = place.rect(*rect);
                if bounds.intersects(&shown)
                    && let Some(image) = find(picture)
                {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
                }
            }
            Item::Clip(rect, items) => {
                let mask = ContentMask {
                    bounds: place.rect(*rect),
                };
                window.with_content_mask(Some(mask), |window| paint(items, place, find, window));
            }
            Item::Link(..) | Item::Place(..) => {}
        }
    }
}

fn trace(outline: &Outline, place: Place, path: &mut PathBuilder) {
    for step in &outline.0 {
        match *step {
            Step::Move(spot) => path.move_to(place.spot(spot)),
            Step::Line(spot) => path.line_to(place.spot(spot)),
            Step::Cubic(one, two, spot) => {
                path.cubic_bezier_to(place.spot(spot), place.spot(one), place.spot(two));
            }
            Step::Close => path.close(),
        }
    }
}

/// White paper, with the shadow it casts.
pub fn paper(bounds: Bounds<Pixels>, window: &mut Window) {
    window.paint_drop_shadows(
        bounds,
        Corners::default(),
        &[gpui::BoxShadow {
            color: gpui::black().opacity(0.16),
            offset: point(px(0.), px(1.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        }],
    );
    window.paint_quad(gpui::quad(
        bounds,
        Corners::default(),
        gpui::white(),
        gpui::Edges::default(),
        gpui::transparent_black(),
        BorderStyle::default(),
    ));
}
