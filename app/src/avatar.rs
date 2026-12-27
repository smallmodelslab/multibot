//! The bot's face: a closed squircle in its colour, with what it wears, that
//! looks around, blinks, and moves as it works or asks something
//! (`src/features/avatars`, which draws it everywhere else).

use std::{
    f32::consts::PI,
    sync::LazyLock,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, ElementId, Hsla, IntoElement, PathBuilder, PathStyle, Pixels, Point, RenderOnce,
    StrokeOptions, Styled as _, Task, Window, canvas, hsla, point, px, rgb,
};
use multibot_client::protocol::{Accessories, Bot};

/// What it does, as its face shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    #[default]
    Resting,
    Working,
    Asking,
}

#[derive(IntoElement)]
pub struct Avatar {
    id: ElementId,
    hue: f32,
    accessories: Accessories,
    size: Pixels,
    mood: Mood,
    /// It looks down, at what the user writes.
    listening: bool,
    talking: bool,
}

impl Avatar {
    /// `id` names the place that shows it.
    pub fn new(id: impl Into<ElementId>, bot: &Bot, size: impl Into<Pixels>) -> Self {
        Self::of(id, bot.hue, bot.accessories.clone(), size)
    }

    pub fn of(
        id: impl Into<ElementId>,
        hue: f32,
        accessories: Accessories,
        size: impl Into<Pixels>,
    ) -> Self {
        Self {
            id: id.into(),
            hue,
            accessories,
            size: size.into(),
            mood: Mood::Resting,
            listening: false,
            talking: false,
        }
    }

    pub fn mood(mut self, mood: Mood) -> Self {
        self.mood = mood;
        self
    }

    pub fn listening(mut self, listening: bool) -> Self {
        self.listening = listening;
        self
    }

    pub fn talking(mut self, talking: bool) -> Self {
        self.talking = talking;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    gaze: (f32, f32),
    openness: f32,
    tilt: f32,
    lift: f32,
}

const CYCLE_MS: f32 = 6000.;
const FRAME: Duration = Duration::from_millis(33);
/// When its eyes go where, over a cycle.
const WAYPOINTS: [(f32, f32, f32); 10] = [
    (0., 0., 0.),
    (0.12, 0., 0.),
    (0.22, -1., -0.15),
    (0.38, -1., -0.15),
    (0.49, 0.9, 0.1),
    (0.64, 0.9, 0.1),
    (0.74, 0.15, 0.8),
    (0.84, 0.15, 0.8),
    (0.96, 0., 0.),
    (1., 0., 0.),
];

fn blink(elapsed: f32) -> f32 {
    if (0. ..=220.).contains(&elapsed) {
        (PI * elapsed / 220.).sin().powi(2)
    } else {
        0.
    }
}

fn pose(at: f32, mood: Mood, gaze: Option<(f32, f32)>, talking: bool) -> Pose {
    let t = at.rem_euclid(CYCLE_MS) / CYCLE_MS;
    let mut looks = (0., 0.);
    for pair in WAYPOINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.0 {
            let t = ((t - a.0) / (b.0 - a.0)).clamp(0., 1.);
            let part = t * t * (3. - 2. * t);
            looks = (a.1 + (b.1 - a.1) * part, a.2 + (b.2 - a.2) * part);
            break;
        }
    }
    let working = mood == Mood::Working;
    let blinks = blink(t * CYCLE_MS - 950.).max(blink(t * CYCLE_MS - 4040.));
    Pose {
        gaze: gaze.unwrap_or(if working { (looks.0 * 0.6, 0.4) } else { looks }),
        openness: (1. - blinks)
            * if working { 0.8 } else { 1. }
            * if talking {
                0.9 + (at / 110.).sin() * 0.1
            } else {
                1.
            },
        tilt: if mood == Mood::Asking {
            (t * PI * 2.).sin() * 4.
        } else {
            looks.0 * 1.4
        },
        lift: if working {
            (1. - (t * PI * 4.).cos()) * -1.5
        } else {
            0.
        },
    }
}

const STILL: Pose = Pose {
    gaze: (0., 0.),
    openness: 1.,
    tilt: 0.,
    lift: 0.,
};

/// How the face in one place moves on: again as soon as its pose changes, so
/// one that holds still draws nothing.
struct Face {
    phase: f32,
    next: Option<Task<()>>,
}

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let face = window.use_keyed_state(self.id.clone(), cx, |_, _| Face {
            phase: 0.,
            next: None,
        });
        let gaze = self.listening.then_some((0., 0.9));
        let moves = window.is_window_active() && !cx.reduce_motion();
        let now = STARTED.elapsed().as_secs_f32() * 1000. + face.read(cx).phase;
        let (mood, talking) = (self.mood, self.talking);
        let at = |ms: f32| pose(ms, mood, gaze, talking);
        let shown = if moves { at(now) } else { STILL };
        if moves && face.read(cx).next.is_none() {
            // The longest a pose holds is a sixth of a cycle.
            let frame = FRAME.as_secs_f32() * 1000.;
            let mut wait = frame;
            while wait < 1000. && at(now + wait) == shown {
                wait += frame;
            }
            face.update(cx, |face, cx| {
                face.next = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs_f32(wait / 1000.))
                        .await;
                    this.update(cx, |face: &mut Face, cx| {
                        face.next = None;
                        cx.notify();
                    })
                    .ok();
                }));
            });
        }
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                draw(bounds, self.hue, &self.accessories, shown, window);
            },
        )
        .size(self.size)
        .flex_shrink_0()
    }
}

/// The colour of a face, by its hue.
pub fn face_color(hue: f32) -> Hsla {
    hsla(hue.rem_euclid(360.) / 360., 0.815, 0.73, 1.)
}

/// Where a point of the artwork, which is 128 across, goes.
struct Place {
    bounds: Bounds<Pixels>,
    tilt: f32,
    lift: f32,
}

impl Place {
    fn unit(&self) -> f32 {
        f32::from(self.bounds.size.width) / 128.
    }

    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        let (sin, cos) = (self.tilt * PI / 180.).sin_cos();
        let (dx, dy) = (x - 64., y - 74.);
        let (x, y) = (
            64. + dx * cos - dy * sin,
            74. + dx * sin + dy * cos + self.lift,
        );
        self.bounds.origin + point(px(x * self.unit()), px(y * self.unit()))
    }
}

/// Strokes and fills of the artwork, in the ink's width given.
struct Pen<'a> {
    place: &'a Place,
    window: &'a mut Window,
    shift: (f32, f32),
    width: f32,
    ink: Hsla,
}

impl Pen<'_> {
    /// Draws an SVG path of absolute commands.
    fn path(&mut self, path: &str, fill: Option<Hsla>, stroke: Option<Hsla>) {
        if let Some(color) = fill {
            self.trace(path, PathBuilder::fill(), color);
        }
        if let Some(color) = stroke {
            let unit = self.place.unit();
            let options = StrokeOptions {
                line_width: self.width * unit,
                line_cap: gpui::LineCap::Round,
                line_join: gpui::LineJoin::Round,
                ..StrokeOptions::default()
            };
            let builder =
                PathBuilder::stroke(px(self.width * unit)).with_style(PathStyle::Stroke(options));
            self.trace(path, builder, color);
        }
    }

    fn trace(&mut self, path: &str, mut builder: PathBuilder, color: Hsla) {
        let place = self.place;
        let shift = self.shift;
        let at = |x: f32, y: f32| place.at(x + shift.0, y + shift.1);
        let mut from = (0., 0.);
        for (command, n) in commands(path) {
            match command {
                'M' | 'L' | 'H' | 'V' => {
                    for pair in n.chunks(if matches!(command, 'M' | 'L') { 2 } else { 1 }) {
                        from = match command {
                            'H' => (pair[0], from.1),
                            'V' => (from.0, pair[0]),
                            _ => (pair[0], pair[1]),
                        };
                        if command == 'M' {
                            builder.move_to(at(from.0, from.1));
                        } else {
                            builder.line_to(at(from.0, from.1));
                        }
                    }
                }
                'Q' => {
                    for c in n.chunks(4) {
                        builder.curve_to(at(c[2], c[3]), at(c[0], c[1]));
                        from = (c[2], c[3]);
                    }
                }
                'C' => {
                    for c in n.chunks(6) {
                        builder.cubic_bezier_to(at(c[4], c[5]), at(c[0], c[1]), at(c[2], c[3]));
                        from = (c[4], c[5]);
                    }
                }
                _ => builder.close(),
            }
        }
        if let Ok(path) = builder.build() {
            self.window.paint_path(path, color);
        }
    }

    fn ellipse(&mut self, (x, y): (f32, f32), (rx, ry): (f32, f32), fill: Option<Hsla>) {
        // How far a quarter of a circle's control points are, of its radius.
        let (kx, ky) = (rx * 0.5523, ry * 0.5523);
        let path = format!(
            "M{} {y}C{} {} {} {} {x} {}C{} {} {} {} {} {y}C{} {} {} {} {x} {}C{} {} {} {} {} {y}Z",
            x - rx,
            x - rx,
            y - ky,
            x - kx,
            y - ry,
            y - ry,
            x + kx,
            y - ry,
            x + rx,
            y - ky,
            x + rx,
            x + rx,
            y + ky,
            x + kx,
            y + ry,
            y + ry,
            x - kx,
            y + ry,
            x - rx,
            y + ky,
            x - rx,
        );
        self.path(&path, fill, Some(self.ink));
    }

    fn rect(&mut self, (x, y): (f32, f32), (w, h): (f32, f32), r: f32, fill: Option<Hsla>) {
        let r = r.min(w / 2.).min(h / 2.);
        let path = format!(
            "M{} {y}H{}Q{} {y} {} {}V{}Q{} {} {} {}H{}Q{x} {} {x} {}V{}Q{x} {y} {} {y}Z",
            x + r,
            x + w - r,
            x + w,
            x + w,
            y + r,
            y + h - r,
            x + w,
            y + h,
            x + w - r,
            y + h,
            x + r,
            y + h,
            y + h - r,
            y + r,
            x + r,
        );
        let stroke = fill.is_none().then_some(self.ink);
        self.path(&path, fill, stroke);
    }
}

/// An SVG path's commands with their numbers.
fn commands(path: &str) -> impl Iterator<Item = (char, Vec<f32>)> + '_ {
    let starts: Vec<_> = path
        .char_indices()
        .filter(|(_, each)| each.is_ascii_alphabetic())
        .collect();
    (0..starts.len()).map(move |index| {
        let (at, command) = starts[index];
        let end = starts.get(index + 1).map_or(path.len(), |(at, _)| *at);
        let numbers = path[at + 1..end]
            .split([' ', ','])
            .filter_map(|each| each.parse().ok())
            .collect();
        (command, numbers)
    })
}

const HEAD: &str =
    "M64 27C31 27 16 39 16 69C16 100 29 112 64 112C99 112 112 100 112 69C112 39 97 27 64 27Z";

fn draw(
    bounds: Bounds<Pixels>,
    hue: f32,
    accessories: &Accessories,
    pose: Pose,
    window: &mut Window,
) {
    let ink: Hsla = rgb(0x18212b).into();
    let white: Hsla = rgb(0xffffff).into();
    let accent = Some(face_color(hue + 150.));
    let place = Place {
        bounds,
        tilt: pose.tilt,
        lift: pose.lift,
    };
    let mut pen = Pen {
        place: &place,
        window,
        shift: (0., 0.),
        width: 5.,
        ink,
    };
    pen.path(HEAD, Some(face_color(hue)), Some(ink));

    let gaze = (pose.gaze.0 * 9., pose.gaze.1 * 5.);
    let height = (23. * pose.openness).max(1.4);
    pen.shift = gaze;
    for x in [41., 77.] {
        pen.rect((x, 68. - height / 2.), (10., height), 5., Some(ink));
    }

    pen.shift = (gaze.0 * 0.2, gaze.1 * 0.2);
    pen.width = 3.;
    match &*accessories.glasses {
        "round" => {
            pen.ellipse((46., 68.), (15., 15.), None);
            pen.ellipse((82., 68.), (15., 15.), None);
            pen.path(
                "M61 67Q64 64 67 67M31 65L22 61M97 65L106 61",
                None,
                Some(ink),
            );
        }
        "square" => {
            pen.rect((30., 55.), (31., 25.), 6., None);
            pen.rect((67., 55.), (31., 25.), 6., None);
            pen.path("M61 64H67M30 61L22 58M98 61L106 58", None, Some(ink));
        }
        "sunglasses" => {
            pen.path(
                "M29 56H61L58 77Q44 84 33 75ZM67 56H99L95 75Q83 84 70 77Z",
                Some(ink),
                Some(ink),
            );
            pen.path("M60 62H68M29 59L21 56M99 59L107 56", None, Some(ink));
            pen.path("M37 61L44 61M76 61L83 61", None, Some(white));
        }
        _ => {}
    }

    pen.shift = (0., 0.);
    pen.width = 2.5;
    match &*accessories.hat {
        "beanie" => {
            pen.path("M35 31Q35 9 64 9Q93 9 93 31Z", accent, Some(ink));
            pen.path("M32 28Q64 21 96 28L96 37Q64 30 32 37Z", accent, Some(ink));
            pen.ellipse((64., 7.), (5., 5.), accent);
        }
        "cap" => {
            pen.path("M35 31Q38 10 67 13Q87 15 90 32Z", accent, Some(ink));
            pen.path("M61 31Q91 26 107 34Q98 41 64 37Z", accent, Some(ink));
            pen.path("M66 14L65 29", None, Some(ink));
        }
        "top-hat" => {
            pen.path("M43 31L40 6Q64 1 88 6L85 31Z", accent, Some(ink));
            pen.path("M42 24L86 24L85 31L43 31Z", Some(white), Some(ink));
            pen.ellipse((64., 32.), (36., 6.), accent);
        }
        "party" => {
            pen.path("M39 32L62 3L86 32Z", accent, Some(ink));
            pen.path("M49 19L76 19M44 27L82 27", None, Some(white));
            pen.ellipse((62., 4.), (3., 3.), Some(rgb(0xf3c55b).into()));
        }
        _ => {}
    }
}
