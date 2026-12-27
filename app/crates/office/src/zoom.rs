//! Moving around in a view and zooming it: by wheel, by pinch, by key, and by
//! the buttons that float over it.

use gpui::{
    App, Bounds, Context, Div, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, PinchEvent, Pixels, Point, ScrollEvent, ScrollHandle, Size,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point, px,
};
use gpui_component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
};

const STEP: f32 = 1.2;
/// The corners of the viewer, whose bottom a view fills.
pub const CORNER: Pixels = px(13.);
/// The room under what is scrolled that has the buttons, for its end to clear them.
pub const UNDER: Pixels = px(56.);

pub trait Zoomed: Sized + 'static {
    /// What the button between the others goes back to.
    const HOME: &'static str;

    fn scale(&self) -> f32;
    fn scroll(&self) -> &ScrollHandle;
    /// The room there was when last painted.
    fn room(&mut self) -> &mut Size<Pixels>;
    /// Zooms, keeping what is at `at`, from the view's corner, where it is.
    fn zoom_by(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>);
    fn zoom_home(&mut self, cx: &mut Context<Self>);
    /// What there is to do once there is more or less room.
    fn on_room(&mut self, _: &mut Context<Self>) {}
}

/// Keeps `room` as large as what this fills.
pub fn watch<V: Zoomed>(cx: &mut Context<V>) -> impl IntoElement + use<V> {
    let this = cx.entity().downgrade();
    canvas(
        move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |view, cx| {
                if *view.room() != bounds.size {
                    *view.room() = bounds.size;
                    let view = cx.entity();
                    window.defer(cx, move |_, cx| {
                        view.update(cx, |view, cx| {
                            view.on_room(cx);
                            cx.notify();
                        });
                    });
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// What `content` of a size is scrolled and zoomed in.
pub fn scroller<V: Zoomed>(
    view: &V,
    size: Size<Pixels>,
    content: Div,
    cx: &mut Context<V>,
) -> impl IntoElement + use<V> {
    let content = div()
        .w(size.width)
        .h(size.height)
        .on_scroll(cx.listener(on_wheel))
        .on_pinch(cx.listener(|view: &mut V, event: &PinchEvent, _, cx| {
            let at = event.position - view.scroll().bounds().origin;
            view.zoom_by(1. + event.delta, Some(at), cx);
            cx.stop_propagation();
        }))
        .child(content);
    div()
        .id("scroller")
        .size_full()
        .overflow_scroll()
        .track_scroll(view.scroll())
        .child(content)
}

fn on_wheel<V: Zoomed>(
    view: &mut V,
    event: &ScrollEvent,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    // A trackpad's pinch arrives like this on Windows and Linux.
    if !event.modifiers.secondary(cx) && !event.modifiers.control {
        return;
    }
    let turned = f32::from(event.delta.pixel_delta(window.line_height()).y);
    // A mouse's notch counts for no more than a step.
    let factor = (turned.clamp(-18., 18.) / 100.).exp();
    let at = event.position - view.scroll().bounds().origin;
    view.zoom_by(factor, Some(at), cx);
    cx.stop_propagation();
}

pub fn on_key<V: Zoomed>(view: &mut V, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<V>) {
    let stroke = &event.keystroke;
    let page = view.room().height * 0.9;
    let line = px(48.);
    let scroll = view.scroll();
    let to = |x: Pixels, y: Pixels| scroll.set_offset(point(x.min(px(0.)), y.min(px(0.))));
    let Point { x, y } = scroll.offset();
    if stroke.modifiers.secondary(cx) && !stroke.modifiers.alt {
        match stroke.key.as_str() {
            "=" | "+" => view.zoom_by(STEP, None, cx),
            "-" | "_" => view.zoom_by(1. / STEP, None, cx),
            "0" => view.zoom_home(cx),
            _ => return,
        }
    } else if stroke.modifiers.modified() && stroke.key != "space" {
        return;
    } else {
        match stroke.key.as_str() {
            "down" => to(x, y - line),
            "up" => to(x, y + line),
            "right" => to(x - line, y),
            "left" => to(x + line, y),
            "pagedown" => to(x, y - page),
            "pageup" => to(x, y + page),
            "space" if stroke.modifiers.shift => to(x, y + page),
            "space" => to(x, y - page),
            "home" => to(x, px(0.)),
            "end" => to(x, -scroll.max_offset().y),
            _ => return,
        }
    }
    cx.stop_propagation();
    cx.notify();
}

/// What buttons float in.
fn pill(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(16.))
        .bg(cx.theme().popover)
        .border_1()
        .border_color(cx.theme().border)
        .shadow_md()
        .occlude()
}

/// The buttons, over the bottom of what they are of, with the view's own beside.
pub fn controls<V: Zoomed>(
    view: &V,
    beside: Vec<Button>,
    cx: &mut Context<V>,
) -> impl IntoElement + use<V> {
    let icon = |path: &str| {
        Icon::empty().data(
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" \
                 stroke=\"black\" stroke-width=\"2\" stroke-linecap=\"round\">{path}</svg>"
            )
            .as_bytes(),
        )
    };
    let button = |id: &'static str, label: &'static str, path: &str, factor: f32| {
        Button::new(id)
            .ghost()
            .small()
            .rounded(CORNER)
            .icon(icon(path))
            .accessibility_label(label)
            .on_click(cx.listener(move |view: &mut V, _, _, cx| view.zoom_by(factor, None, cx)))
    };
    let keys = if cfg!(target_os = "macos") {
        "⌘0"
    } else {
        "Ctrl+0"
    };
    let home = Button::new("zoom-home")
        .ghost()
        .small()
        .rounded(CORNER)
        .label(format!("{}%", (view.scale() * 100.).round()))
        .tooltip(format!("{}  {keys}", V::HOME))
        .on_click(cx.listener(|view: &mut V, _, _, cx| view.zoom_home(cx)));
    let zoom = pill(cx)
        .flex_none()
        .child(button(
            "zoom-out",
            "Zoom out",
            "<path d=\"M5 12h14\"/>",
            1. / STEP,
        ))
        .child(div().min_w(px(50.)).flex().justify_center().child(home))
        .child(button(
            "zoom-in",
            "Zoom in",
            "<path d=\"M5 12h14M12 5v14\"/>",
            STEP,
        ));
    let beside = (!beside.is_empty()).then(|| {
        pill(cx)
            .id("beside")
            .min_w_0()
            .overflow_x_scroll()
            .children(
                beside
                    .into_iter()
                    .map(|button| button.rounded(CORNER).flex_none()),
            )
    });
    div()
        .absolute()
        .bottom(px(14.))
        .left(px(18.))
        .right(px(18.))
        .flex()
        .gap(px(8.))
        .children(beside)
        .child(div().flex_1())
        .child(zoom)
}
