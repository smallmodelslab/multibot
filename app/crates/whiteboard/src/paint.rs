//! Painting a board in a window: its elements, and over them what is selected
//! and what the pointer is doing.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    BorderStyle, ContentMask, Corners, Edges, FillOptions, FillRule, Hsla, PathBuilder, PathStyle,
    Pixels, RenderImage, Rgba, Window, point, px, quad, size,
};
use image::RgbaImage;
use tiny_skia::PathSegment;

use crate::arrange::{self, is_in};
use crate::board::{Board, frame_name};
use crate::color::{self, Color};
use crate::editor::{Editor, View};
use crate::files::{self, Picture};
use crate::geometry::{Bounds, add, rotate};
use crate::png::{self, Look};
use crate::resize::{HANDLE, Handle};
use crate::scene::{Crop, Element, Image, Kind, Point};
use crate::shape::{self, Shape, corner_radius, rounded_box, to_path};

/// Pictures kept ready to paint though they are out of view.
const KEEP_PICTURES: usize = 48;
/// The longest side a turned picture is drawn at.
const MAX_TURNED: f64 = 2048.;
/// How visible what the eraser went over stays.
const ERASING: f64 = 0.2;

/// Excalidraw's own colour for what is selected.
fn selection(dark: bool) -> Color {
    if dark {
        Color::hex(0x3530c4).in_dark()
    } else {
        Color::hex(0x6965db)
    }
}

pub fn paint_of(color: Color) -> Hsla {
    let part = |part: f64| part as f32;
    Rgba {
        r: part(color.r),
        g: part(color.g),
        b: part(color.b),
        a: part(color.a),
    }
    .into()
}

/// Where a board is in its window.
#[derive(Clone, Copy)]
pub struct Stage {
    /// The canvas's top left.
    pub origin: Point,
    pub view: View,
    pub dark: bool,
    /// The screen's pixels in one of the window's.
    pub density: f64,
    /// Behind selected text.
    pub highlight: Hsla,
    /// Whether the caret is in its visible half.
    pub caret: bool,
}

impl Stage {
    fn at(&self, place: Point) -> Point {
        let [x, y] = self.view.to_screen(place);
        [x + self.origin[0], y + self.origin[1]]
    }

    fn box_at(&self, bounds: Bounds) -> gpui::Bounds<Pixels> {
        in_window(Bounds::between(
            self.at([bounds.left, bounds.top]),
            self.at([bounds.right, bounds.bottom]),
        ))
    }

    fn shown(&self, color: Color) -> Color {
        if self.dark { color.in_dark() } else { color }
    }
}

fn in_window(bounds: Bounds) -> gpui::Bounds<Pixels> {
    gpui::Bounds::new(
        dot([bounds.left, bounds.top]),
        size(px(bounds.width() as f32), px(bounds.height() as f32)),
    )
}

fn dot([x, y]: Point) -> gpui::Point<Pixels> {
    point(px(x as f32), px(y as f32))
}

/// From an element's own coordinates to the window's.
#[derive(Clone, Copy, PartialEq)]
struct Matrix {
    x: Point,
    y: Point,
    at: Point,
}

impl Matrix {
    fn of(stage: &Stage, board: &Board, element: &Element) -> Self {
        let extent = board.extent(element);
        let start = match element.points() {
            Some(_) => [element.x, element.y],
            None => [extent.left, extent.top],
        };
        let (sin, cos) = element.angle.sin_cos();
        let zoom = stage.view.zoom;
        Self {
            x: [cos * zoom, sin * zoom],
            y: [-sin * zoom, cos * zoom],
            at: stage.at(rotate(start, extent.center(), element.angle)),
        }
    }

    fn place(&self, [x, y]: Point) -> Point {
        [
            x * self.x[0] + y * self.y[0] + self.at[0],
            x * self.x[1] + y * self.y[1] + self.at[1],
        ]
    }
}

fn filled(path: &tiny_skia::Path, even_odd: bool, matrix: &Matrix) -> Option<gpui::Path> {
    let fill_rule = if even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    };
    let mut out = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule }));
    let at = |at: tiny_skia::Point| dot(matrix.place([f64::from(at.x), f64::from(at.y)]));
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(to) => out.move_to(at(to)),
            PathSegment::LineTo(to) => out.line_to(at(to)),
            PathSegment::QuadTo(a, to) => out.curve_to(at(to), at(a)),
            PathSegment::CubicTo(a, b, to) => out.cubic_bezier_to(at(to), at(a), at(b)),
            PathSegment::Close => out.close(),
        }
    }
    out.build().ok()
}

/// What an element's paths were built from, to know when they can be used
/// again.
struct Built {
    shape: Arc<Shape>,
    matrix: Matrix,
    dark: bool,
    opacity: f64,
    paths: Vec<(gpui::Path, Hsla)>,
    frame: u64,
}

/// How a picture's pixels are readied for the screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Readied {
    source: usize,
    /// How often it was halved, to be drawn small without shimmering.
    halved: u32,
    flipped: [bool; 2],
    opacity: u8,
}

struct Ready {
    /// Kept for its address to stay its own.
    _source: Arc<RgbaImage>,
    image: Arc<RenderImage>,
    frame: u64,
}

/// A turned picture, drawn as it is on screen.
struct Turned {
    version: i64,
    nonce: i64,
    scale: f64,
    dark: bool,
    opacity: f64,
    pictures: usize,
    /// The part of the board it shows.
    room: Bounds,
    image: Arc<RenderImage>,
    frame: u64,
}

#[derive(Default)]
pub struct Painter {
    built: HashMap<String, Built>,
    ready: HashMap<Readied, Ready>,
    turned: HashMap<String, Turned>,
    frame: u64,
}

/// Pixels as the window takes them.
fn render_image(mut pixels: RgbaImage, opacity: f64) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
        if opacity < 1. {
            pixel.0[3] = (f64::from(pixel.0[3]) * opacity).round() as u8;
        }
    }
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
        pixels
    )]))
}

impl Painter {
    pub fn paint(
        &mut self,
        editor: &Editor,
        pictures: &HashMap<String, Arc<Picture>>,
        stage: &Stage,
        window: &mut Window,
    ) {
        self.frame += 1;
        let board = &editor.board;
        for element in board.live() {
            if board.container(element).is_some() {
                continue;
            }
            let label = board.label(element);
            // A line breaks where it is written on.
            let gap = label.filter(|label| {
                element.is_arrow() && label.text().is_some_and(|text| !text.text.is_empty())
            });
            self.element(editor, element, gap, pictures, stage, window);
            // What is written on another is drawn right after it.
            if let Some(label) = label {
                self.element(editor, label, None, pictures, stage, window);
            }
        }
        for name in board
            .live()
            .filter_map(|element| frame_name(element, stage.view.zoom))
        {
            self.element(editor, &name, None, pictures, stage, window);
        }
        self.over(editor, stage, window);
        self.forget(window);
    }

    /// Lets go of what was not painted for a while.
    fn forget(&mut self, window: &mut Window) {
        let frame = self.frame;
        self.built.retain(|_, built| built.frame == frame);
        self.turned.retain(|_, turned| {
            let stays = turned.frame == frame;
            if !stays {
                window.drop_image(turned.image.clone()).ok();
            }
            stays
        });
        if self.ready.len() > KEEP_PICTURES {
            let mut frames: Vec<u64> = self.ready.values().map(|ready| ready.frame).collect();
            frames.sort_unstable();
            let oldest = frames[frames.len() - KEEP_PICTURES].min(frame);
            self.ready.retain(|_, ready| {
                let stays = ready.frame >= oldest;
                if !stays {
                    window.drop_image(ready.image.clone()).ok();
                }
                stays
            });
        }
    }

    fn element(
        &mut self,
        editor: &Editor,
        element: &Element,
        gap: Option<&Element>,
        pictures: &HashMap<String, Arc<Picture>>,
        stage: &Stage,
        window: &mut Window,
    ) {
        let board = &editor.board;
        let view = stage.view.bounds();
        // Heads and strokes reach a little past the bounds.
        if !board
            .bounds(element)
            .grow(element.stroke_width * 2. + 24.)
            .meets(view)
        {
            return;
        }
        let frame = element.frame_id.as_deref().and_then(|id| board.get(id));
        let mut opacity = element.opacity / 100. * frame.map_or(1., |frame| frame.opacity / 100.);
        if editor.erasing.contains(&element.id) {
            opacity *= ERASING;
        }
        let mut areas = vec![match frame {
            Some(frame) => stage.box_at(board.extent(frame)),
            None => window.content_mask().bounds,
        }];
        if let Some(gap) = gap {
            areas = around(areas[0], stage.box_at(board.extent(gap).grow(5.)));
        }
        for bounds in areas {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.shape(board, element, opacity, pictures, stage, window);
            });
        }
    }

    fn shape(
        &mut self,
        board: &Board,
        element: &Element,
        opacity: f64,
        pictures: &HashMap<String, Arc<Picture>>,
        stage: &Stage,
        window: &mut Window,
    ) {
        let shape = board.shape(element);
        let matrix = Matrix::of(stage, board, element);
        let has_pixels = !shape.pictures.is_empty() || element.is_image();
        // The window paints pictures upright only.
        if has_pixels && element.angle != 0. {
            self.turned(board, element, opacity, pictures, stage, window);
            return;
        }
        let same = self.built.get(&element.id).is_some_and(|built| {
            Arc::ptr_eq(&built.shape, &shape)
                && built.matrix == matrix
                && built.dark == stage.dark
                && built.opacity == opacity
        });
        if !same {
            let paths = shape
                .parts
                .iter()
                .filter_map(|part| {
                    let color = stage.shown(part.color).faded(opacity);
                    Some((filled(&part.path, part.even_odd, &matrix)?, paint_of(color)))
                })
                .collect();
            let (dark, frame) = (stage.dark, self.frame);
            let built = Built {
                shape: shape.clone(),
                matrix,
                dark,
                opacity,
                paths,
                frame,
            };
            self.built.insert(element.id.clone(), built);
        }
        if let Some(built) = self.built.get_mut(&element.id) {
            built.frame = self.frame;
            for (path, color) in &built.paths {
                window.paint_path(path.clone(), *color);
            }
        }
        for picture in &shape.pictures {
            let [left, top] = matrix.place([picture.bounds.left, picture.bounds.top]);
            let zoom = stage.view.zoom;
            let bounds = Bounds::new(
                left,
                top,
                left + picture.bounds.width() * zoom,
                top + picture.bounds.height() * zoom,
            );
            let look = Pasted {
                bounds,
                crop: None,
                flipped: [false; 2],
                radius: 0.,
                opacity,
            };
            self.paste(&picture.rgba, look, stage, window);
        }
        match &element.kind {
            Kind::Image(image) => self.image(element, image, opacity, pictures, stage, window),
            Kind::Frame { .. } => {
                let bounds = Bounds::new(0., 0., element.width, element.height);
                let zoom = stage.view.zoom;
                let outline = to_path(&rounded_box(bounds, crate::FRAME_RADIUS / zoom))
                    .and_then(|path| shape::stroke(&path, crate::FRAME_WIDTH / zoom, None))
                    .and_then(|path| filled(&path, false, &matrix));
                if let Some(outline) = outline {
                    let color = stage.shown(Color::hex(crate::FRAME_COLOR)).faded(opacity);
                    window.paint_path(outline, paint_of(color));
                }
            }
            _ => {}
        }
    }

    fn image(
        &mut self,
        element: &Element,
        image: &Image,
        opacity: f64,
        pictures: &HashMap<String, Arc<Picture>>,
        stage: &Stage,
        window: &mut Window,
    ) {
        let [left, top] = stage.at([element.x, element.y]);
        let zoom = stage.view.zoom;
        let bounds = Bounds::new(
            left,
            top,
            left + element.width * zoom,
            top + element.height * zoom,
        );
        let Some(picture) = image.file_id.as_ref().and_then(|id| pictures.get(id)) else {
            let color = stage.shown(Color::hex(0xe7e7e7)).faded(opacity);
            window.paint_quad(gpui::fill(in_window(bounds), paint_of(color)));
            return;
        };
        let look = Pasted {
            bounds,
            crop: image.crop.as_ref().map(|crop| share(crop, picture)),
            flipped: image.scale.map(|scale| scale < 0.),
            radius: corner_radius(element.width.min(element.height), element) * zoom,
            opacity,
        };
        self.paste(&picture.pixels, look, stage, window);
    }

    fn paste(&mut self, pixels: &Arc<RgbaImage>, look: Pasted, stage: &Stage, window: &mut Window) {
        let crop = look.crop.unwrap_or(Bounds::new(0., 0., 1., 1.));
        let [flip_x, flip_y] = look.flipped;
        let crop = Bounds::new(
            if flip_x { 1. - crop.right } else { crop.left },
            if flip_y { 1. - crop.bottom } else { crop.top },
            if flip_x { 1. - crop.left } else { crop.right },
            if flip_y { 1. - crop.top } else { crop.bottom },
        );
        let (width, height) = (
            look.bounds.width() / crop.width(),
            look.bounds.height() / crop.height(),
        );
        let left = look.bounds.left - crop.left * width;
        let top = look.bounds.top - crop.top * height;
        let whole = Bounds::new(left, top, left + width, top + height);
        let times = f64::from(pixels.width()) / (width * stage.density).max(1.);
        let key = Readied {
            source: Arc::as_ptr(pixels) as usize,
            halved: times.log2().floor().clamp(0., 8.) as u32,
            flipped: look.flipped,
            opacity: (look.opacity * 255.).round() as u8,
        };
        let frame = self.frame;
        let ready = self.ready.entry(key).or_insert_with(|| {
            let side = |side: u32| (side >> key.halved).max(1);
            let mut own = if key.halved > 0 {
                image::imageops::thumbnail(&**pixels, side(pixels.width()), side(pixels.height()))
            } else {
                RgbaImage::clone(pixels)
            };
            if flip_x {
                image::imageops::flip_horizontal_in_place(&mut own);
            }
            if flip_y {
                image::imageops::flip_vertical_in_place(&mut own);
            }
            Ready {
                _source: pixels.clone(),
                image: render_image(own, look.opacity),
                frame,
            }
        });
        ready.frame = frame;
        window
            .paint_image(
                in_window(look.bounds),
                in_window(whole),
                Corners::all(px(look.radius as f32)),
                ready.image.clone(),
                0,
                false,
            )
            .ok();
    }

    /// Paints an element with pictures that is turned, as pixels of its own.
    fn turned(
        &mut self,
        board: &Board,
        element: &Element,
        opacity: f64,
        pictures: &HashMap<String, Arc<Picture>>,
        stage: &Stage,
        window: &mut Window,
    ) {
        let room = png::room_for(board, &[element]);
        let most = room.width().max(room.height());
        let scale = (stage.view.zoom * stage.density).min(MAX_TURNED / most);
        let same = self.turned.get(&element.id).is_some_and(|turned| {
            turned.version == element.version
                && turned.nonce == element.version_nonce
                && turned.scale == scale
                && turned.dark == stage.dark
                && turned.opacity == opacity
                && turned.pictures == pictures.len()
        });
        if !same {
            let look = Look {
                scale,
                dark: stage.dark,
                background: false,
            };
            // Alone, it is not cut to its frame, which the window does.
            let mut alone = element.clone();
            alone.frame_id = None;
            alone.opacity = 100.;
            let Ok(pixels) = png::render(board, &[&alone], pictures, look) else {
                return;
            };
            let turned = Turned {
                version: element.version,
                nonce: element.version_nonce,
                scale,
                dark: stage.dark,
                opacity,
                pictures: pictures.len(),
                room,
                image: render_image(files::plain(pixels), opacity),
                frame: self.frame,
            };
            if let Some(old) = self.turned.insert(element.id.clone(), turned) {
                window.drop_image(old.image).ok();
            }
        }
        if let Some(turned) = self.turned.get_mut(&element.id) {
            turned.frame = self.frame;
            let bounds = stage.box_at(turned.room);
            window
                .paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    turned.image.clone(),
                    0,
                    false,
                )
                .ok();
        }
    }

    /// What is over the board: selections, handles and what is being written.
    fn over(&self, editor: &Editor, stage: &Stage, window: &mut Window) {
        let board = &editor.board;
        let pen = Pen {
            stage,
            color: paint_of(selection(stage.dark)),
        };
        for id in &editor.suggested {
            if let Some(element) = board.get(id) {
                pen.highlight(board, element, window);
            }
        }
        pen.writing(editor, window);
        pen.selection(editor, window);
        if let Some(line) = editor.line_handles() {
            pen.line(&line, window);
        }
        if let Some(bounds) = editor.selecting {
            let fill = Color {
                r: 0.,
                g: 0.,
                b: 200. / 255.,
                a: if stage.dark { 0.12 } else { 0.04 },
            };
            let fill = paint_of(if stage.dark { fill.in_dark() } else { fill });
            let bounds = stage.box_at(bounds);
            window.paint_quad(quad(
                bounds,
                px(0.),
                fill,
                px(1.),
                pen.color,
                BorderStyle::Solid,
            ));
        }
    }
}

/// How a picture is put on the screen.
#[derive(Clone, Copy)]
struct Pasted {
    bounds: Bounds,
    /// The part shown, of 1.
    crop: Option<Bounds>,
    flipped: [bool; 2],
    radius: f64,
    opacity: f64,
}

/// The part of a picture a crop shows, of 1.
fn share(crop: &Crop, picture: &Picture) -> Bounds {
    Bounds::new(
        crop.x / picture.width,
        crop.y / picture.height,
        (crop.x + crop.width) / picture.width,
        (crop.y + crop.height) / picture.height,
    )
}

/// The parts of an area around a hole in it.
fn around(area: gpui::Bounds<Pixels>, hole: gpui::Bounds<Pixels>) -> Vec<gpui::Bounds<Pixels>> {
    let hole = hole.intersect(&area);
    if hole.size.width <= px(0.) || hole.size.height <= px(0.) {
        return vec![area];
    }
    let between = |left, top, right, bottom| {
        gpui::Bounds::from_corners(point(left, top), point(right, bottom))
    };
    [
        between(area.left(), area.top(), area.right(), hole.top()),
        between(area.left(), hole.bottom(), area.right(), area.bottom()),
        between(area.left(), hole.top(), hole.left(), hole.bottom()),
        between(hole.right(), hole.top(), area.right(), hole.bottom()),
    ]
    .into_iter()
    .filter(|part| part.size.width > px(0.) && part.size.height > px(0.))
    .collect()
}

/// Draws what is over the board, in the window's own pixels.
struct Pen<'a> {
    stage: &'a Stage,
    color: Hsla,
}

impl Pen<'_> {
    fn stroke(
        &self,
        points: impl IntoIterator<Item = Point>,
        width: f64,
        color: Hsla,
        dash: Option<[f32; 2]>,
        window: &mut Window,
    ) {
        let mut path = PathBuilder::stroke(px(width as f32));
        if let Some(dash) = dash {
            path = path.dash_array(&dash.map(px));
        }
        for (at, point) in points.into_iter().enumerate() {
            if at == 0 {
                path.move_to(dot(point));
            } else {
                path.line_to(dot(point));
            }
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    /// The outline of a box on the board, some way around it on screen.
    fn outline(
        &self,
        bounds: Bounds,
        angle: f64,
        margin: f64,
        color: Hsla,
        dash: Option<[f32; 2]>,
        window: &mut Window,
    ) {
        let center = self.stage.at(bounds.center());
        let shown = Bounds::between(
            self.stage.at([bounds.left, bounds.top]),
            self.stage.at([bounds.right, bounds.bottom]),
        )
        .grow(margin);
        if angle == 0. && dash.is_none() {
            let clear = gpui::transparent_black();
            window.paint_quad(quad(
                in_window(shown),
                px(0.),
                clear,
                px(1.),
                color,
                BorderStyle::Solid,
            ));
            return;
        }
        // On whole pixels a line is one pixel wide.
        let whole = |at: f64| if angle == 0. { at.floor() + 0.5 } else { at };
        let corners = shown.corners().map(|corner| rotate(corner, center, angle));
        self.stroke(
            corners.map(|corner| corner.map(whole)),
            1.,
            color,
            dash,
            window,
        );
    }

    /// What an arrow would hold on to.
    fn highlight(&self, board: &Board, element: &Element, window: &mut Window) {
        let zoom = self.stage.view.zoom;
        let width = 10. / zoom.min(1.);
        let margin = width / 2. + 4.;
        let extent = board.extent(element);
        let center = extent.center();
        let (w, h) = (extent.width(), extent.height());
        let color = Color {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.05,
        };
        let color = if self.stage.dark {
            Color {
                a: 0.12,
                ..Color::WHITE
            }
        } else {
            color
        };
        let points: Vec<Point> = match element.kind {
            Kind::Diamond => {
                let side = w.hypot(h);
                let (w, h) = (w / 2. + margin * side / h, h / 2. + margin * side / w);
                let [x, y] = center;
                vec![[x, y - h], [x + w, y], [x, y + h], [x - w, y]]
            }
            Kind::Ellipse => (0..72)
                .map(|step| {
                    let (sin, cos) = (f64::from(step) * std::f64::consts::TAU / 72.).sin_cos();
                    [
                        center[0] + (w / 2. + margin) * cos,
                        center[1] + (h / 2. + margin) * sin,
                    ]
                })
                .collect(),
            _ => {
                let radius = corner_radius(w.min(h), element);
                let turned = [[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]];
                extent
                    .grow(margin)
                    .corners()
                    .into_iter()
                    .zip(turned)
                    .enumerate()
                    .flat_map(|(corner, ([x, y], [right, down]))| {
                        let middle = [x + right * radius, y + down * radius];
                        (0..=8).map(move |step| {
                            let turn = 2. + corner as f64 + f64::from(step) / 8.;
                            let (sin, cos) = (turn * std::f64::consts::FRAC_PI_2).sin_cos();
                            add(middle, [radius * cos, radius * sin])
                        })
                    })
                    .collect()
            }
        };
        let points = points
            .into_iter()
            .map(|point| self.stage.at(rotate(point, center, element.angle)));
        self.stroke(points, width * zoom, paint_of(color), None, window);
    }

    fn selection(&self, editor: &Editor, window: &mut Window) {
        if editor.line.is_some() || editor.writing.is_some() || editor.is_laying() {
            return;
        }
        let board = &editor.board;
        let selected = editor.selection();
        let frame = editor.frame();
        if frame.is_some() || selected.iter().any(|element| element.locked) {
            for element in &selected {
                // Of a group, only the group's own box is shown.
                if arrange::group_of(element, editor.group.as_deref()).is_some() {
                    continue;
                }
                let margin = if element.is_image() { 0. } else { 4. };
                let extent = board.extent(element);
                self.outline(extent, element.angle, margin, self.color, None, window);
            }
            let groups = arrange::selected_groups(board, &editor.selected, editor.group.as_deref());
            let black = paint_of(self.stage.shown(Color::hex(0)));
            for group in groups.iter().chain(&editor.group) {
                let bounds = board.bounds_of(board.live().filter(|element| is_in(element, group)));
                self.outline(bounds, 0., 4., black, Some([8., 4.]), window);
            }
        }
        let Some(frame) = frame else { return };
        if selected.len() > 1 {
            if editor.is_turning() {
                return;
            }
            self.outline(frame.bounds, 0., 4., self.color, Some([2., 2.]), window);
        }
        if selected.iter().all(|element| element.locked) || editor.is_moving() {
            return;
        }
        let white = paint_of(self.stage.shown(Color::WHITE));
        for (handle, at) in frame.handles(self.stage.view.zoom) {
            let [x, y] = self.stage.at(at).map(f64::round);
            let bounds = in_window(Bounds::new(x - HANDLE, y - HANDLE, x + HANDLE, y + HANDLE));
            let radius = if handle == Handle::Turn { HANDLE } else { 2. };
            if handle != Handle::Turn && frame.angle != 0. {
                let square = Bounds::new(x - HANDLE, y - HANDLE, x + HANDLE, y + HANDLE)
                    .corners()
                    .map(|corner| rotate(corner, [x, y], frame.angle));
                self.fill(square, white, window);
                self.stroke(square, 1., self.color, None, window);
                continue;
            }
            window.paint_quad(quad(
                bounds,
                px(radius as f32),
                white,
                px(1.),
                self.color,
                BorderStyle::Solid,
            ));
        }
    }

    fn fill(&self, points: impl IntoIterator<Item = Point>, color: Hsla, window: &mut Window) {
        let mut path = PathBuilder::fill();
        let points: Vec<_> = points.into_iter().map(dot).collect();
        path.add_polygon(&points, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn circle(&self, at: Point, radius: f64, fill: Color, window: &mut Window) {
        let [x, y] = self.stage.at(at);
        window.paint_quad(quad(
            in_window(Bounds::new(x - radius, y - radius, x + radius, y + radius)),
            px(radius as f32),
            paint_of(self.stage.shown(fill)),
            Edges::all(px(1.)),
            paint_of(self.stage.shown(Color::hex(0x5e5ad8))),
            BorderStyle::Solid,
        ));
    }

    fn line(&self, line: &crate::editor::LineHandles, window: &mut Window) {
        let radius = if line.editing { 10. } else { 5. };
        for (_, at) in &line.middles {
            self.circle(*at, radius / 2., Color::hex(0xb197fc).faded(0.7), window);
        }
        for (at, selected) in &line.points {
            let fill = if *selected {
                Color::hex(0x8683e2)
            } else {
                Color::WHITE
            };
            self.circle(*at, radius, fill.faded(0.9), window);
        }
    }

    /// The caret and selection of the text being written.
    fn writing(&self, editor: &Editor, window: &mut Window) {
        let Some(writing) = &editor.writing else {
            return;
        };
        let Some(element) = editor.board.get(&writing.id) else {
            return;
        };
        let Some(rows) = editor.rows() else { return };
        let board = &editor.board;
        if element
            .text()
            .is_some_and(|text| !text.auto_resize && text.container_id.is_none())
        {
            self.outline(
                board.extent(element),
                element.angle,
                4.,
                self.color,
                None,
                window,
            );
        }
        let matrix = Matrix::of(self.stage, board, element);
        for bounds in rows.boxes(writing.selection()) {
            let corners = bounds.corners().map(|corner| matrix.place(corner));
            self.fill(corners, self.stage.highlight, window);
        }
        let color = self.stage.shown(color::parse(&element.stroke_color));
        if let Some(marked) = &writing.marked {
            for bounds in rows.boxes(marked.clone()) {
                let ends = [[bounds.left, bounds.bottom], [bounds.right, bounds.bottom]];
                self.stroke(
                    ends.map(|end| matrix.place(end)),
                    1.,
                    paint_of(color),
                    None,
                    window,
                );
            }
        }
        if self.stage.caret && writing.selection().is_empty() {
            let [x, y] = rows.caret(writing.head);
            let ends = [[x, y], [x, y + rows.height()]].map(|end| matrix.place(end));
            self.stroke(ends, 1.5, paint_of(color), None, window);
        }
    }
}
