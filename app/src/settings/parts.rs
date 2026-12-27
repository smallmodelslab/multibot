//! What the settings' cards are made of.

use anyhow::Result;
use gpui::{
    Anchor, AnyElement, AnyView, App, AppContext as _, Context, Div, ElementId, Entity,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use gpui_base::MotionReveal;
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use multibot_client::protocol::RuntimeState;

use crate::{
    theme::{ActivePalette as _, SEMIBOLD},
    ui::{Held as _, IconName, focus_soon, icon, moving, muted, strong},
};

/// Something a setting has the runtime do: under way, or why it failed.
#[derive(Default)]
pub struct Doing {
    pub busy: bool,
    pub problem: Option<SharedString>,
    /// Which it is of those begun, so one let go of settles unseen.
    turn: usize,
}

impl Doing {
    fn begin(&mut self) -> usize {
        self.clear();
        self.busy = true;
        self.turn
    }

    /// Lets go of what is under way, and of what went wrong before.
    pub fn clear(&mut self) {
        self.turn += 1;
        self.busy = false;
        self.problem = None;
    }
}

/// Shows what the runtime was asked as under way until it settles, with why
/// where it fails.
pub fn follow<V: 'static, T: 'static>(
    view: &mut V,
    doing: fn(&mut V) -> &mut Doing,
    asked: Task<Result<T>>,
    window: &Window,
    cx: &mut Context<V>,
    done: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) {
    let turn = doing(view).begin();
    cx.notify();
    cx.spawn_in(window, async move |view, cx| {
        let settled = asked.await;
        view.update_in(cx, |view, window, cx| {
            let now = doing(view);
            if now.turn != turn {
                return;
            }
            now.busy = false;
            match settled {
                Ok(value) => done(view, value, window, cx),
                Err(error) => now.problem = Some(error.to_string().into()),
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Why what a feature keeps can't be had or changed now: a server that has the
/// feature keeps it.
pub fn feature_hold(feature: &str, state: &RuntimeState) -> Option<SharedString> {
    let mut servers = state
        .hosts
        .iter()
        .filter(|host| host.online && host.server)
        .peekable();
    let Some(first) = servers.peek().map(|host| host.name.clone()) else {
        return Some("None of your servers is online.".into());
    };
    (!servers.any(|host| host.can(feature)))
        .then(|| format!("Update Multibot on {first} first.").into())
}

/// A card's title, with what acts on all of the card at its end.
pub fn headed(title: impl Into<SharedString>, end: impl IntoElement) -> Div {
    v_flex().gap_1().child(
        h_flex()
            .h(px(26.))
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

/// What a row is of, over why that failed, or else how it stands.
pub fn stands(
    name: impl Into<SharedString>,
    note: impl Into<SharedString>,
    problem: Option<&SharedString>,
    cx: &App,
) -> Div {
    let note = note.into();
    let colors = cx.palette();
    let under = match problem {
        Some(problem) => Some((problem.clone(), colors.red)),
        None => (!note.is_empty()).then_some((note, colors.text_muted)),
    };
    v_flex()
        .child(strong(name))
        .children(under.map(|(text, color)| div().text_size(px(12.)).text_color(color).child(text)))
}

pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    hold: Option<SharedString>,
    turn: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    let switch = Switch::new(id)
        .small()
        .checked(on)
        .accessibility_label(label)
        .on_click(move |on, window, cx| turn(*on, window, cx));
    match hold {
        Some(why) => switch.disabled(true).tooltip(why),
        None => switch,
    }
}

/// A menu of what something can be, on a button at the end of a row that says
/// what it is.
pub fn pick<T: Clone + PartialEq + 'static>(
    button: Button,
    label: &str,
    options: Vec<(T, SharedString)>,
    chosen: &T,
    hold: Option<SharedString>,
    picked: impl Fn(T, &mut Window, &mut App) + 'static,
) -> AnyElement {
    pick_from(
        Anchor::TopRight,
        button,
        label,
        options,
        chosen,
        hold,
        picked,
    )
}

/// One that opens from a corner of its button.
pub fn pick_from<T: Clone + PartialEq + 'static>(
    corner: Anchor,
    button: Button,
    label: &str,
    options: Vec<(T, SharedString)>,
    chosen: &T,
    hold: Option<SharedString>,
    picked: impl Fn(T, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let name = options
        .iter()
        .find(|(value, _)| value == chosen)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let button = button
        .small()
        .flex_shrink_0()
        .accessibility_label(format!("{label}: {name}"))
        .label(name)
        .dropdown_caret(true);
    if hold.is_some() {
        return button.held(hold).into_any_element();
    }
    let chosen = chosen.clone();
    let picked = std::rc::Rc::new(picked);
    button
        .dropdown_menu_with_anchor(corner, move |menu, _, _| {
            let long = options.len() > 9;
            let menu = menu.min_w(px(140.));
            let menu = if long {
                menu.max_h(px(320.)).scrollable(true)
            } else {
                menu
            };
            options.iter().fold(menu, |menu, (value, name)| {
                let (value, picked) = (value.clone(), picked.clone());
                menu.item(
                    PopupMenuItem::new(name.clone())
                        .checked(value == chosen)
                        .on_click(move |_, window, cx| picked(value.clone(), window, cx)),
                )
            })
        })
        .into_any_element()
}

pub fn copy(
    id: impl Into<ElementId>,
    label: &'static str,
    text: impl Into<SharedString>,
) -> Clipboard {
    Clipboard::new(id)
        .small()
        .value(text)
        .accessibility_label(label)
}

/// A form's field, empty until something is written.
pub fn written<V>(
    text: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let (text, placeholder) = (text.into(), placeholder.into());
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(text)
    })
}

/// One that shows dots.
pub fn hidden<V>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(true)
    })
}

pub fn input(field: &Entity<InputState>, label: impl Into<SharedString>, busy: bool) -> Input {
    Input::new(field)
        .aria_label(label)
        .disabled(busy)
        .h(px(30.))
        .text_size(px(13.))
}

/// A form's field or menu, beside what it is called.
pub fn labeled(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .gap_3()
        .child(
            div()
                .w(px(132.))
                .flex_shrink_0()
                .text_color(cx.palette().text_secondary)
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// A form in a card: its fields, why it failed, and its buttons.
pub fn form(
    fields: impl IntoIterator<Item = AnyElement>,
    problem: Option<&SharedString>,
    buttons: impl IntoElement,
    cx: &App,
) -> Div {
    v_flex()
        .px_3()
        .py(px(10.))
        .gap_2()
        .children(fields)
        .children(problem.map(|problem| div().text_color(cx.palette().red).child(problem.clone())))
        .child(h_flex().pt_1().gap(px(6.)).justify_end().child(buttons))
}

/// The form open in a card, by what it is of, and the one that closes as it
/// opens.
#[derive(Default)]
pub struct Forms {
    open: Option<(SharedString, AnyView)>,
    closing: Option<(SharedString, AnyView)>,
}

impl Forms {
    pub fn open(&mut self, of: impl Into<SharedString>, form: impl Into<AnyView>) {
        self.close();
        self.open = Some((of.into(), form.into()));
    }

    pub fn close(&mut self) {
        if let Some(open) = self.open.take() {
            self.closing = Some(open);
        }
    }

    pub fn is_open(&self, of: &str) -> bool {
        self.open.as_ref().is_some_and(|(open, _)| **open == *of)
    }

    /// How far open the form of something is, and the form while it is at all.
    pub fn of(&mut self, of: &str, window: &mut Window, cx: &mut App) -> (f32, Option<AnyElement>) {
        let id = SharedString::from(format!("form-{of}"));
        let open = f32::from(u8::from(self.is_open(of)));
        let shown = moving(id.clone(), open, 240, window, cx);
        if shown <= 0. {
            self.closing.take_if(|(closing, _)| **closing == *of);
            return (0., None);
        }
        let form = [&self.open, &self.closing]
            .into_iter()
            .flatten()
            .find(|(each, _)| **each == *of)
            .map(|(_, form)| unfold(id, shown, form.clone()));
        (shown, form)
    }
}

/// Shows as much of something, from its top, as it is open, with room for the
/// ring around a field at its edge.
pub fn unfold(id: impl Into<SharedString>, open: f32, what: impl IntoElement) -> AnyElement {
    let id = ElementId::from(SharedString::from(format!("{}-unfold", id.into())));
    let what = div().p(px(3.)).opacity(open).child(what);
    div()
        .m(px(-3. * open))
        .child(MotionReveal::new(id, open, what.into_any_element()))
        .into_any_element()
}

/// Something that opens under a row and closes again.
pub fn under(
    id: &'static str,
    open: bool,
    what: impl FnOnce(&mut App) -> AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let shown = moving(id, f32::from(u8::from(open)), 240, window, cx);
    (shown > 0.).then(|| {
        let what = what(cx);
        unfold(id, shown, what)
    })
}

/// Puts the user in a field that is just being shown.
pub fn start_in(field: &Entity<InputState>, window: &mut Window, cx: &App) {
    focus_soon(field.focus_handle(cx), window);
}

/// Spells what is written as it will be kept, with the caret where it was.
pub fn respell(
    field: &Entity<InputState>,
    spell: impl FnOnce(&str) -> String,
    window: &mut Window,
    cx: &mut App,
) {
    field.update(cx, |field, cx| {
        let value = field.value();
        let spelled = spell(&value);
        if spelled != value {
            let at = field.cursor();
            field.set_value(spelled, window, cx);
            field.set_selected_range(at..at, cx);
        }
    });
}

/// Has Escape close a form from any of its fields.
pub fn on_escape(form: Div, close: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    form.on_key_down(move |event, window, cx| {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            close(window, cx);
        }
    })
}

/// Turns while something is under way.
pub fn spinner(cx: &App) -> Spinner {
    Spinner::new().small().color(cx.palette().text_muted)
}

/// What a card is for, for who wonders.
pub fn info(id: &'static str, text: &'static str, cx: &App) -> Stateful<Div> {
    let button = Button::new(id)
        .ghost()
        .icon(icon(IconName::Info))
        .size(px(26.))
        .rounded(px(13.))
        .accessibility_label(text)
        .text_color(cx.palette().text_muted);
    // A button's own hint is one line, however long.
    div()
        .id(SharedString::from(format!("{id}-hint")))
        .child(button)
        .tooltip(move |window, cx| Tooltip::new(text).max_w(px(320.)).build(window, cx))
}

/// What a card says in place of its rows.
pub fn nothing(text: impl Into<SharedString>, cx: &App) -> Div {
    muted(text, cx).px_3().py(px(9.))
}
