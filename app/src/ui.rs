//! What every part of the window is made of.

use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Div, ElementId, Empty, FocusHandle, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, Overflow, ParentElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px,
};
use gpui_base::motion::{Transition, transition};
use gpui_component::{
    Icon, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariant, ButtonVariants as _},
    h_flex,
    text::{TextView, TextViewStyle},
    v_flex,
};
pub use gpui_kit_assets::IconName;

use crate::theme::{ActivePalette as _, MEDIUM, SEMIBOLD};

/// How things move: up to speed at once, then a long, smooth stop.
pub fn ease(t: f32) -> f32 {
    gpui_component::animation::cubic_bezier(0.32, 0.72, 0., 1.)(t)
}

/// A value on its way to `target`, there at once with less motion.
pub fn moving(
    id: impl Into<ElementId>,
    target: f32,
    ms: u64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let id: ElementId = id.into();
    transition(
        id,
        target,
        Transition::new(Duration::from_millis(ms)).ease(ease),
        window,
        cx,
    )
}

pub fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(16.))
}

/// An icon before the words of an entry in a menu.
pub fn menu_icon(name: IconName) -> Icon {
    icon(name).mr(px(4.))
}

/// The bot's words and documents, whose wide tables scroll sideways.
pub fn prose_style(cx: &App) -> TextViewStyle {
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::default()
        .inline_code(HighlightStyle {
            background_color: Some(cx.palette().hover),
            ..HighlightStyle::default()
        })
        .table(table)
        .code_block(StyleRefinement::default().px(px(12.)).py(px(10.)))
}

/// Text in that style. The language of its code goes unsaid, which would take a
/// line of its own over it.
pub fn prose(text: TextView, cx: &App) -> TextView {
    text.style(prose_style(cx))
        .code_block_actions(|_, _, _| Empty)
}

/// What goes by under the top of its view, or its foot, fades out there: hidden
/// up to `full` of the way.
pub fn fade(foot: bool, color: Hsla, height: f32, full: f32) -> Div {
    let fade = div()
        .absolute()
        .left_0()
        // Clear of the scrollbar.
        .right(px(12.))
        .h(px(height))
        .bg(linear_gradient(
            if foot { 0. } else { 180. },
            linear_color_stop(color, full),
            linear_color_stop(color.opacity(0.), 1.),
        ));
    if foot { fade.bottom_0() } else { fade.top_0() }
}

/// A round button of an icon alone, which its hint names.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .icon(icon(name))
        .size(px(26.))
        .rounded(px(13.))
        .accessibility_label(label.clone())
        .tooltip(label)
}

/// A button something keeps from being used stays where it is, and its hint
/// says why. Called last.
pub trait Held: Sized {
    fn held(self, why: Option<impl Into<SharedString>>) -> Self;
}

impl Held for Button {
    fn held(self, why: Option<impl Into<SharedString>>) -> Self {
        match why {
            Some(why) => self
                .tooltip(why)
                .opacity(0.4)
                .on_click(|_, _, cx| cx.stop_propagation()),
            None => self,
        }
    }
}

/// A button that does what a form or card is for.
pub fn main_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).primary().small().label(label)
}

/// One beside it, or on its own in a panel.
pub fn quiet_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().label(label)
}

/// One that takes something away: red text alone.
pub fn red_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .label(label)
        .text_color(cx.palette().red)
}

/// One of a row of parts or kinds to pick from, the one shown filled.
pub fn pill(label: &'static str, shown: bool, cx: &App) -> Button {
    let colors = cx.palette();
    Button::new(label)
        .ghost()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(14.))
        .selected(shown)
        .text_color(if shown {
            colors.text
        } else {
            colors.text_secondary
        })
        .label(label)
}

/// A titled part of a panel or page.
pub fn section(title: impl Into<SharedString>) -> Div {
    headed(title, div())
}

/// One with what acts on all of it at its title's end.
pub fn headed(title: impl Into<SharedString>, end: impl IntoElement) -> Div {
    v_flex().gap(px(8.)).child(
        h_flex()
            .h(px(18.))
            .justify_between()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(SEMIBOLD)
                    .child(title.into()),
            )
            .child(end),
    )
}

/// A row of a box that opens what it names, all of it lit under the pointer.
/// What is at its end works on its own.
pub fn opening(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    note: Option<AnyElement>,
    end: Option<AnyElement>,
    open: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let title = title.into();
    let colors = cx.palette();
    div()
        .relative()
        .child(
            Button::new(id)
                .ghost()
                .w_full()
                .h(px(if note.is_some() { 52. } else { 38. }))
                .px(px(12.))
                .rounded(px(9.))
                .accessibility_label(title.clone())
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .when(end.is_some(), |text| text.pr(px(44.)))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(strong(title).w_full().truncate().text_left())
                        .children(note.map(|note| {
                            div()
                                .w_full()
                                .text_left()
                                .text_size(px(12.))
                                .text_color(colors.text_muted)
                                .child(note)
                        })),
                )
                .on_click(move |_, window, cx| open(window, cx)),
        )
        .children(end.map(|end| {
            h_flex()
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(12.))
                .child(div().id("end").occlude().child(end))
        }))
        .into_any_element()
}

/// Rows that belong together, in one box that stands off the page, with a line
/// between each.
#[derive(IntoElement)]
pub struct Boxed {
    rows: Vec<AnyElement>,
}

pub fn boxed() -> Boxed {
    Boxed { rows: Vec::new() }
}

impl ParentElement for Boxed {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl RenderOnce for Boxed {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.palette();
        let border = colors.border;
        v_flex()
            .bg(colors.tint(0.045))
            .border_1()
            .border_color(border)
            .rounded(px(10.))
            .overflow_hidden()
            .children(self.rows.into_iter().enumerate().map(|(index, row)| {
                div()
                    .when(index > 0, |row| row.border_t_1().border_color(border))
                    .child(row)
            }))
    }
}

/// A row of a box: what it is of, a note under it, and its control at the end.
#[derive(IntoElement)]
pub struct Row {
    icon: Option<AnyElement>,
    title: AnyElement,
    note: Option<SharedString>,
    end: Vec<AnyElement>,
}

pub fn row(title: impl IntoElement) -> Row {
    Row {
        icon: None,
        title: title.into_any_element(),
        note: None,
        end: Vec::new(),
    }
}

impl Row {
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }
}

impl ParentElement for Row {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.end.extend(elements);
    }
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.palette();
        h_flex()
            .gap(px(12.))
            .px(px(12.))
            .py(px(9.))
            .children(
                self.icon
                    .map(|icon| div().text_color(colors.text_secondary).child(icon)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(self.title)
                    .children(self.note.map(|note| {
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text_muted)
                            .child(note)
                    })),
            )
            .children(self.end)
    }
}

/// What a page or list says where it has nothing yet, or something failed.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(cx.palette().text_muted).child(text.into())
}

/// Why something couldn't be loaded, and the way to try again.
pub fn failure(
    id: impl Into<ElementId>,
    message: impl Into<SharedString>,
    retry: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    v_flex()
        .gap(px(8.))
        .items_start()
        .child(div().text_color(cx.palette().red).child(message.into()))
        .child(quiet_button(id, "Try again").on_click(move |_, window, cx| retry(window, cx)))
}

/// Floats over the page: its fill, outline and shadow.
pub trait Floating: Styled + Sized {
    fn floating(self, radius: Pixels, cx: &App) -> Self {
        let colors = cx.palette();
        self.bg(colors.float)
            .border_1()
            .border_color(colors.border)
            .rounded(radius)
            .shadow_lg()
    }
}
impl<T: Styled> Floating for T {}

/// Asks the user to go on with something, `action` saying what, in red where
/// it takes something away. Settles once they answer.
pub fn confirm(
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    action: impl Into<SharedString>,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
) -> oneshot::Receiver<bool> {
    let (title, action) = (title.into(), action.into());
    let (answer, answered) = oneshot::channel();
    let answer = std::rc::Rc::new(std::cell::Cell::new(Some(answer)));
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let say = |yes: bool| {
            let answer = answer.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                if let Some(answer) = answer.take() {
                    answer.send(yes).ok();
                }
                true
            }
        };
        dialog
            .confirm()
            .title(heading(title.clone()))
            .when_some(detail.clone(), |dialog, detail| dialog.description(detail))
            .ok_text(action.clone())
            .ok_variant(if danger {
                ButtonVariant::Custom(ButtonCustomVariant::new(cx).foreground(cx.palette().red))
            } else {
                ButtonVariant::Primary
            })
            .on_ok(say(true))
            .on_cancel(say(false))
    });
    answered
}

/// What a dialog is about, over what it holds.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        // In line with the button that closes it.
        .mt(px(-7.))
        .pb(px(4.))
        .text_size(px(15.))
        .font_weight(SEMIBOLD)
        .child(text.into())
}

/// The words of a row or button that stand out.
pub fn strong(text: impl Into<SharedString>) -> Div {
    div().font_weight(MEDIUM).child(text.into())
}

/// Puts the focus somewhere once this frame has drawn it.
pub fn focus_soon(handle: FocusHandle, window: &mut Window) {
    window.on_next_frame(move |window, cx| handle.focus(window, cx));
}
