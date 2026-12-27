//! The controls over the board: its tools, how things look, and its menus.

use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, App, Context, Div, ElementId, Focusable as _,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariant, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::kbd::Kbd;
use gpui_component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::popover::Popover;
use gpui_component::slider::Slider;
use gpui_component::tooltip::Tooltip;
use gpui_component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit_assets::IconName;

use crate::arrange::{Align, Order};
use crate::color::{self, BACKGROUNDS, PALETTE, STROKES};
use crate::commands::{CONTEXT, Command, Do, HELP, Picker};
use crate::editor::{LEAST_ZOOM, MOST_ZOOM, Tool};
use crate::icons;
use crate::paint::paint_of;
use crate::scene::{Arrowhead, Element, FillStyle, StrokeStyle, TextAlign, VerticalAlign};
use crate::style::{self, ArrowType, Change};
use crate::text;
use crate::view::Whiteboard;

/// The side of a button.
const SIDE: f32 = 28.;
/// Six buttons beside each other in the panel.
const ROW: f32 = SIDE * 6. + 10.;
const FADE: Duration = Duration::from_millis(120);

const TOOLS: [(Tool, IconName, &str); 11] = [
    (Tool::Hand, IconName::Hand, "Move around"),
    (Tool::Select, IconName::MousePointer2, "Select"),
    (Tool::Rectangle, IconName::Square, "Rectangle"),
    (Tool::Diamond, IconName::Diamond, "Diamond"),
    (Tool::Ellipse, IconName::Circle, "Ellipse"),
    (Tool::Arrow, IconName::ArrowRight, "Arrow"),
    (Tool::Line, IconName::Minus, "Line"),
    (Tool::Draw, IconName::Pencil, "Draw"),
    (Tool::Text, IconName::Type, "Text"),
    (Tool::Image, IconName::Image, "Image"),
    (Tool::Erase, IconName::Eraser, "Eraser"),
];

pub const FONTS: [(i64, &str); 4] = [
    (text::EXCALIFONT, "Hand-drawn"),
    (text::NUNITO, "Normal"),
    (text::COMIC_SHANNS, "Code"),
    (text::LILITA, "Heading"),
];

const HEADS: [(Option<Arrowhead>, &str); 12] = [
    (None, "None"),
    (Some(Arrowhead::Arrow), "Arrow"),
    (Some(Arrowhead::Bar), "Bar"),
    (Some(Arrowhead::Dot), "Dot"),
    (Some(Arrowhead::CircleOutline), "Circle"),
    (Some(Arrowhead::Triangle), "Triangle"),
    (Some(Arrowhead::TriangleOutline), "Outlined triangle"),
    (Some(Arrowhead::Diamond), "Diamond"),
    (Some(Arrowhead::DiamondOutline), "Outlined diamond"),
    (Some(Arrowhead::CrowfootOne), "One"),
    (Some(Arrowhead::CrowfootMany), "Many"),
    (Some(Arrowhead::CrowfootOneOrMany), "One or many"),
];

fn glyph(name: IconName) -> Icon {
    Icon::new(name).size(px(16.))
}

/// A button of an icon alone, which its hint names.
fn button(id: impl Into<ElementId>, shown: Icon, name: &'static str) -> Button {
    square(id)
        .icon(shown)
        .accessibility_label(name)
        .tooltip(name)
}

fn square(id: impl Into<ElementId>) -> Button {
    Button::new(id).ghost().size(px(SIDE)).p_0().rounded(px(7.))
}

const EMPTY: &str = "There is nothing on the board";

pub(super) fn unavailable(
    name: &'static str,
    why: impl Fn(&App) -> SharedString + Clone + 'static,
) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        let why = why.clone();
        div()
            .id(name)
            .w_full()
            .child(name)
            .tooltip(move |window, cx| Tooltip::new(why(cx)).build(window, cx))
    })
    .disabled(true)
}

/// An entry of a menu, whose hint says why where it can't be used.
fn entry(
    name: &'static str,
    icon: Option<IconName>,
    command: Command,
    why: Option<&'static str>,
) -> PopupMenuItem {
    let entry = match why {
        None => PopupMenuItem::new(name).action(Box::new(Do(command))),
        Some(why) => unavailable(name, move |_| why.into()),
    };
    match icon {
        Some(icon) => entry.icon(icon),
        None => entry,
    }
}

/// A button something keeps from being used stays where it is, and its hint
/// says why.
fn held(button: Button, why: Option<&'static str>) -> Button {
    match why {
        Some(why) => button
            .tooltip(why)
            .opacity(0.4)
            .on_click(|_, _, cx| cx.stop_propagation()),
        None => button,
    }
}

fn floating(cx: &App) -> Div {
    div()
        .occlude()
        .p(px(4.))
        .rounded(px(11.))
        .bg(cx.theme().popover)
        .border_1()
        .border_color(cx.theme().border)
        .shadow_md()
}

fn shown(color: &str, cx: &App) -> Hsla {
    let color = color::parse(color);
    paint_of(if cx.theme().is_dark() {
        color.in_dark()
    } else {
        color
    })
}

/// A colour as lines have it, a ring, or as areas do.
fn swatch(color: &str, ring: bool, side: f32, cx: &App) -> Div {
    let swatch = div()
        .flex_none()
        .size(px(side))
        .rounded(px(5.))
        .overflow_hidden();
    let paint = shown(color, cx);
    if color::is_transparent(color) {
        let faint = cx.theme().muted_foreground.opacity(0.35);
        swatch
            .border_1()
            .border_color(cx.theme().border)
            .child(icons::clear().size_full().text_color(faint))
    } else if ring {
        swatch.border(px(3.5)).border_color(paint)
    } else {
        swatch
            .bg(paint)
            .border_1()
            .border_color(cx.theme().foreground.opacity(0.12))
    }
}

fn name_of(color: &str) -> SharedString {
    color::place(color).map_or_else(|| color.to_owned().into(), |(at, _)| PALETTE[at].0.into())
}

/// The shade a colour is offered in: the one that is used, or a dark one for
/// lines and a light one for areas.
fn shade_for(picker: Picker, place: Option<(usize, usize)>) -> usize {
    let has_shades = |at: usize| PALETTE[at].2[0] != PALETTE[at].2[1];
    match place {
        Some((at, shade)) if has_shades(at) => shade,
        _ if picker == Picker::Stroke => 4,
        _ => 1,
    }
}

impl Whiteboard {
    pub(crate) fn controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let opacity = self.editor.style.opacity;
        let opacity = self
            .editor
            .shared(|one| Some(one.opacity), opacity)
            .unwrap_or(100.) as f32;
        if self.opacity.read(cx).value().start() != opacity {
            self.opacity
                .update(cx, |slider, cx| slider.set_value(opacity, window, cx));
        }
        let top = v_flex()
            .absolute()
            .top(px(12.))
            .left(px(12.))
            .right(px(12.))
            .gap(px(8.))
            .items_center()
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(self.main_menu(cx))
                    .child(self.toolbar(cx)),
            )
            .children(self.hint().map(|hint| {
                div()
                    .text_size(px(13.))
                    .text_color(cx.theme().muted_foreground)
                    .child(hint)
            }))
            .children(self.editor.is_out_of_view().then(|| {
                floating(cx).child(
                    Button::new("back")
                        .ghost()
                        .h(px(SIDE))
                        .rounded(px(7.))
                        .label("Back to the drawing")
                        .text_size(px(13.))
                        .on_click(self.does(Command::Fit { selected: false }, cx)),
                )
            }));
        let bottom = h_flex()
            .absolute()
            .bottom(px(12.))
            .left(px(12.))
            .right(px(12.))
            .gap(px(8.))
            .child(div().flex_1().child(self.footer(cx)))
            .child(
                h_flex()
                    .flex_1()
                    .justify_end()
                    .child(floating(cx).child(self.command(
                        "help",
                        glyph(IconName::CircleQuestionMark),
                        "Keyboard shortcuts",
                        Command::Help,
                        cx,
                    ))),
            );
        let panel = self.has_panel().then(|| self.panel(cx).into_any_element());
        [top.into_any_element(), bottom.into_any_element()]
            .into_iter()
            .chain(panel)
            .collect()
    }

    fn does(
        &self,
        command: Command,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| this.run(command, window, cx))
    }

    /// A button for what a key does too.
    fn command(
        &self,
        id: &'static str,
        shown: Icon,
        name: &'static str,
        command: Command,
        cx: &Context<Self>,
    ) -> Button {
        button(id, shown, name)
            .tooltip_with_action(name, &Do(command), Some(CONTEXT))
            .on_click(self.does(command, cx))
    }

    fn main_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let why = self.editor.board.live().next().is_none().then_some(EMPTY);
        floating(cx).child(button("menu", glyph(IconName::Menu), "Menu").dropdown_menu(
            move |menu: PopupMenu, _, _| {
                let save = Some(IconName::Download);
                menu.action_context(focus.clone())
                    .item(entry(
                        "Add Typst document…",
                        Some(IconName::FileText),
                        Command::Typst,
                        None,
                    ))
                    .item(entry("Save as image…", save, Command::SaveImage, why))
                    .item(entry("Clear the board…", None, Command::Clear, why).danger())
            },
        ))
    }

    fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let locked = self.editor.locked;
        floating(cx)
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(2.))
            .children(TOOLS.into_iter().map(|(tool, icon, name)| {
                self.command(name, glyph(icon), name, Command::Use(tool), cx)
                    .selected(self.editor.tool == tool)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.editor.tool != tool {
                            this.run(Command::Use(tool), window, cx);
                        }
                    }))
            }))
            .child(self.command(
                "typst",
                glyph(IconName::FileText),
                "Add Typst document",
                Command::Typst,
                cx,
            ))
            .child(
                self.command(
                    "keep",
                    glyph(if locked {
                        IconName::Lock
                    } else {
                        IconName::LockOpen
                    }),
                    "Keep the tool after drawing",
                    Command::KeepTool,
                    cx,
                )
                .selected(locked),
            )
    }

    fn footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let zoom = self.editor.view.zoom;
        let closer = Command::Zoom { closer: true };
        let away = Command::Zoom { closer: false };
        let undo = self.command("undo", glyph(IconName::Undo2), "Undo", Command::Undo, cx);
        let redo = self.command("redo", glyph(IconName::Redo2), "Redo", Command::Redo, cx);
        h_flex()
            .gap(px(8.))
            .child(
                floating(cx)
                    .flex()
                    .gap(px(2.))
                    .child(held(
                        self.command("away", glyph(IconName::Minus), "Zoom out", away, cx),
                        (zoom <= LEAST_ZOOM).then_some("The board gets no smaller"),
                    ))
                    .child(
                        Button::new("zoom")
                            .ghost()
                            .h(px(SIDE))
                            .w(px(52.))
                            .rounded(px(7.))
                            .label(self.zoom_text())
                            .text_size(px(12.))
                            .tooltip_with_action(
                                "Zoom to 100%",
                                &Do(Command::ZoomReset),
                                Some(CONTEXT),
                            )
                            .on_click(self.does(Command::ZoomReset, cx)),
                    )
                    .child(held(
                        self.command("closer", glyph(IconName::Plus), "Zoom in", closer, cx),
                        (zoom >= MOST_ZOOM).then_some("The board gets no larger"),
                    )),
            )
            .child(
                floating(cx)
                    .flex()
                    .gap(px(2.))
                    .child(held(
                        undo,
                        (!self.editor.can_undo()).then_some("Nothing to undo"),
                    ))
                    .child(held(
                        redo,
                        (!self.editor.can_redo()).then_some("Nothing to redo"),
                    )),
            )
    }

    /// What can be done now that cannot be seen.
    fn hint(&self) -> Option<&'static str> {
        if self.placing {
            return Some("Click to place a prompt, Escape to cancel");
        }
        let editor = &self.editor;
        if editor.is_laying() {
            return Some("Click to add a point, or the last point to finish");
        }
        if editor.is_resizing() {
            return Some("Shift keeps the proportions, Alt resizes from the middle");
        }
        if editor.is_turning() {
            return Some("Shift turns in steps of 15°");
        }
        if editor.writing.is_some() {
            return Some("Escape to finish");
        }
        if editor.line.is_some() {
            return Some("Drag a point, Alt-click to add one, Delete to remove, Escape to finish");
        }
        match editor.tool {
            Tool::Arrow | Tool::Line => Some("Drag for a straight line, click for several points"),
            Tool::Image if editor.image.is_some() => {
                Some("Click to place the image, or drag to set its size")
            }
            Tool::Erase if editor.is_dragging() => Some("Alt keeps what the pointer goes over"),
            Tool::Select if !editor.is_dragging() => {
                let [one] = editor.selection()[..] else {
                    return None;
                };
                if one.locked {
                    return None;
                }
                if one.typst().is_some() {
                    return Some("Enter to edit the Typst document");
                }
                match style::maker(one)? {
                    Tool::Text => Some("Enter to edit the text"),
                    Tool::Line | Tool::Arrow if editor.can_edit_line() => {
                        Some(if cfg!(target_os = "macos") {
                            "⌘ Enter to edit the points"
                        } else {
                            "Ctrl+Enter to edit the points"
                        })
                    }
                    Tool::Rectangle | Tool::Diamond | Tool::Ellipse => {
                        Some("Enter to write in the shape")
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // How things look.

    fn has_panel(&self) -> bool {
        let editor = &self.editor;
        editor.writing.is_some()
            || !editor.selected.is_empty()
            || !matches!(
                editor.tool,
                Tool::Hand | Tool::Select | Tool::Image | Tool::Erase
            )
    }

    /// Whether anything the panel is for has something.
    fn any(&self, has: fn(Tool) -> bool) -> bool {
        let targets = self.editor.targets();
        if targets.is_empty() {
            return has(self.editor.tool);
        }
        targets
            .iter()
            .any(|element| style::maker(element).is_some_and(has))
    }

    fn own<T: PartialEq>(
        &self,
        has: fn(Tool) -> bool,
        get: impl Fn(&Element) -> T,
        otherwise: T,
    ) -> Option<T> {
        let get = |one: &Element| style::maker(one).is_some_and(has).then(|| get(one));
        self.editor.shared(get, otherwise)
    }

    /// The colour a picker is for, unless there are several.
    fn color_of(&self, picker: Picker) -> Option<String> {
        let style = &self.editor.style;
        if picker == Picker::Stroke {
            self.own(
                style::has_stroke,
                |one| one.stroke_color.clone(),
                style.stroke.clone(),
            )
        } else {
            let own = |one: &Element| one.background_color.clone();
            self.own(style::has_background, own, style.background.clone())
        }
    }

    fn head_of(&self, picker: Picker) -> Option<Option<Arrowhead>> {
        let (start, style) = (picker == Picker::StartHead, &self.editor.style);
        let head = |line: &crate::scene::Linear| {
            if start {
                line.start_arrowhead
            } else {
                line.end_arrowhead
            }
        };
        let otherwise = if start {
            style.start_head
        } else {
            style.end_head
        };
        self.editor.shared(|one| one.arrow().map(head), otherwise)
    }

    fn choices<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        own: Option<T>,
        options: impl IntoIterator<Item = (T, Icon, &'static str)>,
        change: fn(T) -> Change,
        cx: &Context<Self>,
    ) -> Div {
        h_flex().children(
            options
                .into_iter()
                .enumerate()
                .map(|(at, (value, icon, name))| {
                    let is_own = own.as_ref() == Some(&value);
                    let change = change(value);
                    button((id, at), icon, name).selected(is_own).on_click(
                        cx.listener(move |this, _, _, cx| this.restyle(&change, true, cx)),
                    )
                }),
        )
    }

    fn colors(&self, picker: Picker, cx: &Context<Self>) -> Div {
        let ring = picker == Picker::Stroke;
        let (id, offered, name) = if ring {
            ("stroke", STROKES, "Stroke colour")
        } else {
            ("background", BACKGROUNDS, "Background colour")
        };
        let own = self.color_of(picker);
        let is_open = self.picker == Some(picker);
        // The rest of the colours open at the one that is used.
        let more = square((id, 5usize))
            .accessibility_label(name)
            .tooltip_with_action(name, &Do(Command::Pick(picker)), Some(CONTEXT))
            .children(own.as_deref().map(|own| swatch(own, ring, 18., cx)))
            .when(own.is_none(), |more| more.icon(glyph(IconName::Ellipsis)))
            .selected(is_open);
        h_flex()
            .w_full()
            .children(offered.into_iter().enumerate().map(|(at, color)| {
                let change = if ring {
                    Change::Stroke
                } else {
                    Change::Background
                };
                let change = change(color.into());
                square((id, at))
                    .accessibility_label(name_of(color))
                    .tooltip(name_of(color))
                    .child(swatch(color, ring, 18., cx))
                    .selected(own.as_deref() == Some(color))
                    .on_click(cx.listener(move |this, _, _, cx| this.restyle(&change, true, cx)))
            }))
            .child(div().ml_auto().child(self.popover(picker, id, more, cx)))
    }

    /// What a picker's button opens.
    fn popover(
        &self,
        picker: Picker,
        id: &'static str,
        button: Button,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let board = cx.entity();
        Popover::new((id, 100usize))
            .anchor(Anchor::LeftCenter)
            .offset(px(12.))
            .p(px(8.))
            .trigger(button)
            .open(self.picker == Some(picker))
            .on_open_change(cx.listener(move |this, open: &bool, window, cx| {
                if *open {
                    this.open_picker(picker, window, cx);
                } else if this.picker == Some(picker) {
                    this.close_picker(window, cx);
                }
            }))
            .content(move |_, _, cx| {
                board.update(cx, |board, cx| match picker {
                    Picker::Stroke | Picker::Background => board.palette(picker, cx),
                    Picker::StartHead | Picker::EndHead => board.heads(picker, cx),
                })
            })
    }

    fn palette(&self, picker: Picker, cx: &Context<Self>) -> Div {
        let own = self.color_of(picker);
        let place = own.as_deref().and_then(color::place);
        let shade = shade_for(picker, place);
        let pick = |id: (&'static str, usize), color: &'static str, name: SharedString| {
            square(id)
                .accessibility_label(name.clone())
                .tooltip(name)
                .child(swatch(color, false, 22., cx))
                .selected(own.as_deref() == Some(color))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick(picker, color, cx);
                    this.show_typed(window, cx);
                }))
        };
        let shades = place
            .map(|(at, _)| PALETTE[at].2)
            .filter(|shades| shades[0] != shades[1]);
        v_flex()
            .w(px(SIDE * 5. + 8.))
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .children(
                        PALETTE
                            .into_iter()
                            .enumerate()
                            .map(|(at, (name, key, shades))| {
                                let hint = format!("{name}  {}", key.to_uppercase());
                                pick(("color", at), shades[shade], hint.into())
                                    .selected(place.is_some_and(|(own, _)| own == at))
                            }),
                    ),
            )
            .children(shades.map(|shades| {
                h_flex()
                    .gap(px(2.))
                    .children(shades.into_iter().enumerate().map(|(at, color)| {
                        pick(("shade", at), color, format!("Shade {}", at + 1).into())
                    }))
            }))
            .child(
                Input::new(&self.typed)
                    .small()
                    .prefix(div().text_color(cx.theme().muted_foreground).child("#")),
            )
    }

    fn heads(&self, picker: Picker, cx: &Context<Self>) -> Div {
        let start = picker == Picker::StartHead;
        let change = if start {
            Change::StartHead
        } else {
            Change::EndHead
        };
        let options = HEADS.map(|(head, name)| (head, icons::head(head, start), name));
        self.choices("head", self.head_of(picker), options, change, cx)
            .flex_wrap()
            .w(px(SIDE * 4.))
    }

    pub(crate) fn open_picker(
        &mut self,
        picker: Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has: fn(Tool) -> bool = match picker {
            Picker::Stroke => style::has_stroke,
            Picker::Background => style::has_background,
            Picker::StartHead | Picker::EndHead => |tool| tool == Tool::Arrow,
        };
        if !self.has_panel() || !self.any(has) {
            return;
        }
        self.picker = Some(picker);
        self.show_typed(window, cx);
        cx.notify();
    }

    /// Puts the colour that is used where one is typed.
    fn show_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker @ (Picker::Stroke | Picker::Background)) = self.picker {
            let own = self.color_of(picker).unwrap_or_default();
            let own = own.trim_start_matches('#').to_owned();
            self.typed
                .update(cx, |typed, cx| typed.set_value(own, window, cx));
        }
    }

    pub(crate) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn pick(&mut self, picker: Picker, color: &str, cx: &mut Context<Self>) {
        let change = match picker {
            Picker::Stroke => Change::Stroke(color.into()),
            Picker::Background => Change::Background(color.into()),
            Picker::StartHead | Picker::EndHead => return,
        };
        self.restyle(&change, true, cx);
    }

    pub(crate) fn pick_typed(&mut self, typed: &str, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker
            && let Some(color) = color::typed(typed)
            && self.color_of(picker).as_ref() != Some(&color)
        {
            self.pick(picker, &color, cx);
        }
    }

    /// Letters pick a colour while its picker is open, and digits a shade.
    pub(crate) fn picker_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some() && event.keystroke.key == "escape" {
            self.close_picker(window, cx);
            cx.stop_propagation();
            return;
        }
        let Some(picker @ (Picker::Stroke | Picker::Background)) = self.picker else {
            return;
        };
        let typing = self
            .typed
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        if typing || event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let place = self.color_of(picker).as_deref().and_then(color::place);
        let shade = shade_for(picker, place);
        let color = if let Some((_, _, shades)) = PALETTE.iter().find(|(_, own, _)| *own == key) {
            shades[shade]
        } else if let Ok(shade @ 1..=5) = key.parse::<usize>()
            && let Some((at, _)) = place
        {
            PALETTE[at].2[shade - 1]
        } else {
            return;
        };
        self.pick(picker, color, cx);
        self.show_typed(window, cx);
        cx.stop_propagation();
    }

    fn panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let editor = &self.editor;
        let style = &editor.style;
        let selected = !editor.selected.is_empty() && editor.writing.is_none();
        let filled = self.any(style::has_background)
            && self
                .color_of(Picker::Background)
                .is_none_or(|own| !color::is_transparent(&own));
        let is_arrow: fn(Tool) -> bool = |tool| tool == Tool::Arrow;
        let is_text: fn(Tool) -> bool = |tool| tool == Tool::Text;

        let mut rows: Vec<Div> = Vec::new();
        if self.any(style::has_stroke) {
            rows.push(self.colors(Picker::Stroke, cx));
        }
        if self.any(style::has_background) {
            rows.push(self.colors(Picker::Background, cx));
        }
        if filled {
            let own = self.own(style::has_background, |one| one.fill_style, style.fill);
            let options = [
                (FillStyle::Hachure, "Hachure"),
                (FillStyle::CrossHatch, "Cross-hatch"),
                (FillStyle::Solid, "Solid"),
            ];
            let options = options.map(|(fill, name)| (fill, icons::fill(fill), name));
            rows.push(self.choices("fill", own, options, Change::Fill, cx));
        }
        if self.any(style::has_width) {
            let own = self.own(style::has_width, |one| one.stroke_width, style.width);
            let options = [(1., "Thin"), (2., "Bold"), (4., "Extra bold")];
            let options = options.map(|(width, name)| (width, icons::width(width), name));
            rows.push(self.choices("width", own, options, Change::Width, cx));
        }
        if self.any(style::has_dash) {
            let own = self.own(style::has_dash, |one| one.stroke_style, style.dash);
            let options = [
                (StrokeStyle::Solid, "Solid"),
                (StrokeStyle::Dashed, "Dashed"),
                (StrokeStyle::Dotted, "Dotted"),
            ];
            let options = options.map(|(dash, name)| (dash, icons::dash(dash), name));
            rows.push(self.choices("dash", own, options, Change::Dash, cx));
            let own = self.own(style::has_dash, |one| one.roughness, style.roughness);
            let options = [(0., "Architect"), (1., "Artist"), (2., "Cartoonist")];
            let options = options.map(|(rough, name)| (rough, icons::roughness(rough), name));
            rows.push(self.choices("roughness", own, options, Change::Roughness, cx));
        }
        if self.any(style::can_round) {
            let own = self.own(style::can_round, |one| one.roundness.is_some(), style.round);
            let options = [(false, "Sharp corners"), (true, "Round corners")];
            let options = options.map(|(round, name)| (round, icons::edges(round), name));
            rows.push(self.choices("edges", own, options, Change::Round, cx));
        }
        if self.any(is_arrow) {
            let own = editor.shared(ArrowType::of, style.arrow);
            let options = [
                (ArrowType::Sharp, "Sharp arrow"),
                (ArrowType::Round, "Curved arrow"),
                (ArrowType::Elbow, "Elbow arrow"),
            ];
            let options = options.map(|(kind, name)| (kind, icons::arrow(kind), name));
            rows.push(self.choices("arrow", own, options, Change::Arrow, cx));
            let ends = [
                (Picker::StartHead, "start", "Start of the arrow"),
                (Picker::EndHead, "end", "End of the arrow"),
            ];
            rows.push(h_flex().children(ends.map(|(picker, id, name)| {
                let head = self.head_of(picker).flatten();
                let head = icons::head(head, picker == Picker::StartHead);
                let is_open = self.picker == Some(picker);
                self.popover(picker, id, button(id, head, name).selected(is_open), cx)
            })));
        }
        if self.any(is_text) {
            self.text_rows(&mut rows, cx);
        }
        rows.push(self.opacity_row(cx));
        if selected {
            self.arranging_rows(&mut rows, cx);
        }

        let panel = floating(cx)
            .id("looks")
            .p(px(8.))
            .max_h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .w(px(ROW))
                    .gap_x(px(10.))
                    .gap_y(px(6.))
                    .children(rows),
            )
            .with_animation("looks", Animation::new(FADE), |panel, shown| {
                panel.opacity(shown)
            });
        v_flex()
            .absolute()
            .left(px(12.))
            .top(px(60.))
            .bottom(px(60.))
            .child(panel)
    }

    fn text_rows(&self, rows: &mut Vec<Div>, cx: &Context<Self>) {
        let editor = &self.editor;
        let style = &editor.style;
        let own = editor.shared(|one| Some(one.text()?.font_family), style.font);
        let fonts = FONTS.map(|(font, name)| (font, icons::face(font), name));
        rows.push(self.choices("font", own, fonts, Change::Font, cx));

        let own = editor.shared(|one| Some(one.text()?.font_size), style.font_size);
        let sizes = [
            (16., "S", "Small"),
            (20., "M", "Medium"),
            (28., "L", "Large"),
            (36., "XL", "Extra large"),
        ];
        rows.push(h_flex().children(sizes.map(|(size, letter, name)| {
            square(letter)
                .label(letter)
                .text_size(px(12.))
                .accessibility_label(name)
                .tooltip(name)
                .selected(own == Some(size))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.restyle(&Change::FontSize(size), true, cx);
                }))
        })));

        // The label of an arrow is always at its middle.
        let in_shape = |one: &Element| -> Option<bool> {
            match &one.text()?.container_id {
                Some(id) => editor
                    .board
                    .get(id)
                    .filter(|holder| !holder.is_arrow())
                    .map(|_| true),
                None => Some(false),
            }
        };
        let targets = editor.targets();
        if targets.is_empty() || targets.iter().any(|one| in_shape(one).is_some()) {
            let get = |one: &Element| in_shape(one).and_then(|_| Some(one.text()?.text_align));
            let own = editor.shared(get, style.align);
            let options = [
                (TextAlign::Left, glyph(IconName::TextAlignStart), "Left"),
                (
                    TextAlign::Center,
                    glyph(IconName::TextAlignCenter),
                    "Centre",
                ),
                (TextAlign::Right, glyph(IconName::TextAlignEnd), "Right"),
            ];
            rows.push(self.choices("align", own, options, Change::Align, cx));
        }
        if targets.iter().any(|one| in_shape(one) == Some(true)) {
            let get = |one: &Element| {
                in_shape(one)
                    .filter(|inside| *inside)
                    .and_then(|_| Some(one.text()?.vertical_align))
            };
            let own = editor.shared(get, VerticalAlign::Middle);
            let options = [
                (
                    VerticalAlign::Top,
                    glyph(IconName::AlignVerticalJustifyStart),
                    "Top",
                ),
                (
                    VerticalAlign::Middle,
                    glyph(IconName::AlignVerticalJustifyCenter),
                    "Middle",
                ),
                (
                    VerticalAlign::Bottom,
                    glyph(IconName::AlignVerticalJustifyEnd),
                    "Bottom",
                ),
            ];
            rows.push(self.choices("vertical", own, options, Change::Vertical, cx));
        }
    }

    fn opacity_row(&self, cx: &Context<Self>) -> Div {
        let icon = glyph(IconName::Blend).text_color(cx.theme().muted_foreground);
        h_flex()
            .w_full()
            .h(px(SIDE))
            .gap(px(8.))
            .px(px(6.))
            .child(
                div()
                    .id("opacity")
                    .child(icon)
                    .tooltip(|window, cx| Tooltip::new("Opacity").build(window, cx)),
            )
            .child(Slider::new(&self.opacity).accessibility_label("Opacity"))
    }

    fn arranging_rows(&self, rows: &mut Vec<Div>, cx: &Context<Self>) {
        let editor = &self.editor;
        let row =
            |commands: Vec<(&'static str, IconName, &'static str, Command)>| {
                h_flex().children(commands.into_iter().map(|(id, icon, name, command)| {
                    self.command(id, glyph(icon), name, command, cx)
                }))
            };
        rows.push(row(vec![
            (
                "back",
                IconName::ArrowDownToLine,
                "Send to back",
                Command::Order(Order::Back),
            ),
            (
                "backward",
                IconName::ArrowDown,
                "Send backward",
                Command::Order(Order::Backward),
            ),
            (
                "forward",
                IconName::ArrowUp,
                "Bring forward",
                Command::Order(Order::Forward),
            ),
            (
                "front",
                IconName::ArrowUpToLine,
                "Bring to front",
                Command::Order(Order::Front),
            ),
        ]));
        if editor.selected.len() > 1 {
            rows.push(row(vec![
                (
                    "left",
                    IconName::AlignStartVertical,
                    "Align left",
                    Command::Align(0, Align::Start),
                ),
                (
                    "center",
                    IconName::AlignCenterVertical,
                    "Centre across",
                    Command::Align(0, Align::Middle),
                ),
                (
                    "right",
                    IconName::AlignEndVertical,
                    "Align right",
                    Command::Align(0, Align::End),
                ),
                (
                    "top",
                    IconName::AlignStartHorizontal,
                    "Align top",
                    Command::Align(1, Align::Start),
                ),
                (
                    "middle",
                    IconName::AlignCenterHorizontal,
                    "Centre down",
                    Command::Align(1, Align::Middle),
                ),
                (
                    "bottom",
                    IconName::AlignEndHorizontal,
                    "Align bottom",
                    Command::Align(1, Align::End),
                ),
            ]));
        }
        if editor.selected.len() > 2 {
            rows.push(row(vec![
                (
                    "across",
                    IconName::AlignHorizontalDistributeCenter,
                    "Distribute across",
                    Command::Distribute(0),
                ),
                (
                    "down",
                    IconName::AlignVerticalDistributeCenter,
                    "Distribute down",
                    Command::Distribute(1),
                ),
            ]));
        }
        let mut last = vec![
            ("duplicate", IconName::Copy, "Duplicate", Command::Duplicate),
            ("delete", IconName::Trash, "Delete", Command::Delete),
        ];
        if editor.can_group() {
            last.push(("group", IconName::Group, "Group", Command::Group));
        }
        if editor.can_ungroup() {
            last.push(("ungroup", IconName::Ungroup, "Ungroup", Command::Ungroup));
        }
        if editor.can_edit_line() {
            last.push((
                "points",
                IconName::Spline,
                "Edit the points",
                Command::EditLine,
            ));
        }
        rows.push(row(last));
    }

    // Menus and dialogs.

    /// What a right click offers, for the selection or the empty board.
    pub(crate) fn menu_of(&self, menu: PopupMenu, has_any: bool) -> PopupMenu {
        let editor = &self.editor;
        let item = |name: &'static str, command: Command| entry(name, None, command, None);
        // All of it shows where the window has room, not the half of it menus
        // stay within on their own.
        let menu = menu.action_context(self.focus.clone()).max_h(px(560.));
        if !has_any {
            let why = editor.board.live().next().is_none().then_some(EMPTY);
            let has_locked = editor.board.live().any(|element| element.locked);
            return menu
                .item(item("Paste", Command::Paste))
                .item(entry("Copy as image", None, Command::CopyImage, why))
                .separator()
                .item(entry("Select everything", None, Command::SelectAll, why))
                .when(has_locked, |menu| {
                    menu.item(item("Unlock everything", Command::UnlockAll))
                });
        }
        let selected = editor.selection();
        let locked = selected.iter().all(|element| element.locked);
        let wraps = selected
            .iter()
            .any(|one| one.text().is_some_and(|text| !text.auto_resize));
        menu.item(item("Cut", Command::Cut))
            .item(item("Copy", Command::Copy))
            .item(item("Paste", Command::Paste))
            .item(item("Copy as image", Command::CopyImage))
            .separator()
            .when(editor.can_group(), |menu| {
                menu.item(item("Group", Command::Group))
            })
            .when(editor.can_ungroup(), |menu| {
                menu.item(item("Ungroup", Command::Ungroup))
            })
            .when(editor.bindable_pair().is_some(), |menu| {
                menu.item(item("Put the text in the shape", Command::BindText))
            })
            .when(editor.has_labels(), |menu| {
                menu.item(item("Take the text out", Command::UnbindText))
            })
            .when(editor.is_all_text(), |menu| {
                menu.item(item("Put a box around the text", Command::WrapText))
            })
            .when(wraps, |menu| {
                menu.item(item("Stop wrapping the text", Command::FitText))
            })
            .when(editor.can_edit_line(), |menu| {
                menu.item(item("Edit the points", Command::EditLine))
            })
            .separator()
            .item(item("Copy style", Command::CopyStyle))
            .item(entry(
                "Paste style",
                None,
                Command::PasteStyle,
                (!editor.can_paste_style()).then_some("Copy a style first"),
            ))
            .separator()
            .item(item("Bring to front", Command::Order(Order::Front)))
            .item(item("Bring forward", Command::Order(Order::Forward)))
            .item(item("Send backward", Command::Order(Order::Backward)))
            .item(item("Send to back", Command::Order(Order::Back)))
            .separator()
            .item(item("Flip left to right", Command::Flip { down: false }))
            .item(item("Flip upside down", Command::Flip { down: true }))
            .separator()
            .item(item("Duplicate", Command::Duplicate))
            .item(item(if locked { "Unlock" } else { "Lock" }, Command::Lock))
            .item(item("Delete", Command::Delete).danger())
    }

    pub(crate) fn ask_to_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.board.live().next().is_none() {
            return;
        }
        let board = cx.entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let board = board.clone();
            dialog
                .confirm()
                .title(heading("Clear the board for everyone?"))
                .ok_text("Clear")
                .ok_variant(ButtonVariant::Custom(
                    ButtonCustomVariant::new(cx).foreground(cx.theme().danger),
                ))
                .on_ok(move |_, _, cx| {
                    board.update(cx, |board, cx| {
                        board.editor.clear();
                        board.touched(cx);
                    });
                    true
                })
        });
    }
}

fn heading(text: &'static str) -> Div {
    div()
        .pb(px(4.))
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
}

/// Shows what the keys do.
pub fn show_help(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let os = cx.platform_info().os;
        let key = |keys: &str| {
            let shown = Keystroke::parse_with_os(keys, os)
                .map_or_else(|_| keys.to_owned(), |keys| Kbd::format(&keys));
            div()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(5.))
                .bg(cx.theme().muted)
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(shown)
        };
        let column = |rows: &[(&'static str, &[&str])]| {
            v_flex()
                .flex_1()
                .gap(px(6.))
                .text_size(px(13.))
                .children(rows.iter().map(|(name, keys)| {
                    h_flex().justify_between().gap(px(16.)).child(*name).child(
                        h_flex()
                            .gap(px(4.))
                            .children(keys.iter().map(|keys| key(keys))),
                    )
                }))
        };
        let (left, right) = HELP.split_at(HELP.len() / 2);
        dialog
            .title(heading("Keyboard shortcuts"))
            .w(px(680.))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(32.))
                    .child(column(left))
                    .child(column(right)),
            )
    });
}
