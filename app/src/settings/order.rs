//! The order each of Multibot's abilities tries its models in.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, DragMoveEvent, Empty, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::h_flex;
use multibot_client::protocol::{Account, ModelPlace, OwnModel, RuntimeState};
use serde_json::{Value, json};

use super::{
    models::{host_of, other_voice},
    parts::info,
};
use crate::{
    store,
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, IconName, boxed, headed, icon_button, moving, muted},
};

const ROW: f32 = 30.;
const CHATGPT: &str = "chatgpt";

/// Speech and transcription are two views of the one order of voices.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Chat,
    Transcription,
    Speech,
    Images,
    Videos,
}

impl List {
    const ALL: [Self; 5] = [
        Self::Chat,
        Self::Transcription,
        Self::Speech,
        Self::Images,
        Self::Videos,
    ];

    /// The list of the runtime's it is, or is a part of.
    fn of(self) -> &'static str {
        match self {
            Self::Chat => "bots",
            Self::Transcription | Self::Speech => "voice",
            Self::Images => "images",
            Self::Videos => "videos",
        }
    }

    /// The kind of voice model it has.
    fn voice(self) -> Option<&'static str> {
        match self {
            Self::Transcription => Some("transcription"),
            Self::Speech => Some("speech"),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Transcription => "Transcription",
            Self::Speech => "Speech",
            Self::Images => "Images",
            Self::Videos => "Videos",
        }
    }

    /// What to set up while nothing in it can run.
    fn missing(self) -> &'static str {
        match self {
            Self::Chat => "Sign in to ChatGPT or Grok, or add a chat model.",
            Self::Transcription | Self::Speech => {
                "Sign in to ChatGPT, or add a transcription and a speech model."
            }
            Self::Images => "Sign in to ChatGPT or add an image model.",
            Self::Videos => "Add a video model. ChatGPT makes no videos.",
        }
    }
}

/// One of a list, and why it is skipped if it can't run.
struct Source {
    id: String,
    name: String,
    detail: String,
    skipped: bool,
}

fn moved(order: &[String], id: &str, to: usize) -> Vec<String> {
    let mut rest: Vec<String> = order.iter().filter(|each| *each != id).cloned().collect();
    rest.insert(to.min(rest.len()), id.to_owned());
    rest
}

/// ChatGPT's voice comes before the user's models or after them, never
/// between: moved up it goes first and moved down last, and a model moved past
/// it puts it on the other side.
fn voices_arranged(before: &[String], after: Vec<String>, id: &str) -> Vec<String> {
    let at = |order: &[String]| order.iter().position(|each| each == CHATGPT);
    let (Some(was), Some(is)) = (at(before), at(&after)) else {
        return after;
    };
    let first = if id == CHATGPT {
        is < was
    } else if was == 0 {
        is == 0
    } else {
        is + 1 != after.len()
    };
    with_chatgpt(first, after.into_iter().filter(|each| each != CHATGPT))
}

fn with_chatgpt(first: bool, own: impl Iterator<Item = String>) -> Vec<String> {
    let chatgpt = |there: bool| there.then(|| CHATGPT.to_owned());
    chatgpt(first)
        .into_iter()
        .chain(own)
        .chain(chatgpt(!first))
        .collect()
}

fn from_account(id: &str, name: &str, account: &Account, detail: &str) -> Source {
    Source {
        id: id.into(),
        name: name.into(),
        detail: if account.signed_in {
            detail.into()
        } else {
            "Not signed in, skipped".into()
        },
        skipped: !account.signed_in,
    }
}

fn from_own(model: &OwnModel, missing: Option<String>) -> Source {
    Source {
        id: model.id.clone(),
        name: model.model.clone(),
        skipped: missing.is_some(),
        detail: missing.unwrap_or_else(|| host_of(&model.address)),
    }
}

/// One being dragged, and the order it was in and is in now.
struct Moving {
    list: List,
    id: String,
    start: Vec<String>,
    order: Vec<String>,
}

#[derive(Clone)]
struct Dragged {
    list: List,
    id: String,
}

pub struct Order {
    /// Orders shown while they are saved, by the runtime's list, each with
    /// which save it is of.
    pending: HashMap<&'static str, (usize, Vec<String>)>,
    saves: usize,
    moving: Option<Moving>,
    _subscription: Subscription,
}

impl Order {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            pending: HashMap::new(),
            saves: 0,
            moving: None,
            _subscription: cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
        }
    }

    fn places<'a>(&self, list: List, state: &'a RuntimeState) -> Vec<&'a ModelPlace> {
        let models = &state.own_models;
        let saved = match list.of() {
            "bots" => &models.bots,
            "voice" => &models.voice,
            "images" => &models.images,
            _ => &models.videos,
        };
        match self.pending.get(list.of()) {
            Some((_, order)) => order
                .iter()
                .filter_map(|id| saved.iter().find(|place| place.id() == id))
                .collect(),
            None => saved.iter().collect(),
        }
    }

    fn sources(&self, list: List, state: &RuntimeState) -> Vec<Source> {
        let places = self.places(list, state);
        let Some(kind) = list.voice() else {
            return places
                .into_iter()
                .map(|place| match place {
                    ModelPlace::Own(model) => from_own(model, None),
                    ModelPlace::BuiltIn(id) => {
                        let (name, account) = if id == CHATGPT {
                            ("ChatGPT", &state.chatgpt)
                        } else {
                            ("Grok", &state.grok)
                        };
                        let email = account.email.as_deref().unwrap_or("Signed in");
                        from_account(id, name, account, email)
                    }
                })
                .collect();
        };
        let first = places.first().is_some_and(|place| place.id() == CHATGPT);
        let own: Vec<&OwnModel> = places
            .into_iter()
            .filter_map(|place| match place {
                ModelPlace::Own(model) => Some(model),
                ModelPlace::BuiltIn(_) => None,
            })
            .collect();
        let lacking =
            other_voice(kind).filter(|other| !own.iter().any(|model| model.kind == *other));
        let mut sources: Vec<Source> = own
            .into_iter()
            .filter(|model| model.kind == kind)
            .map(|model| {
                from_own(
                    model,
                    lacking.map(|other| format!("Needs a {other} model too")),
                )
            })
            .collect();
        let chatgpt = from_account(CHATGPT, "ChatGPT", &state.chatgpt, "ChatGPT's voice");
        sources.insert(if first { 0 } else { sources.len() }, chatgpt);
        sources
    }

    fn arranged(list: List, before: &[String], id: &str, to: usize) -> Vec<String> {
        let after = moved(before, id, to);
        if list.voice().is_some() {
            voices_arranged(before, after, id)
        } else {
            after
        }
    }

    fn save(&mut self, list: List, order: Vec<String>, cx: &mut Context<Self>) {
        let order = match (list.voice(), store::state(cx)) {
            // The models of the other kind keep their places.
            (Some(kind), Some(state)) => {
                let first = order.first().is_some_and(|id| id == CHATGPT);
                let mut reordered = order.into_iter().filter(|id| id != CHATGPT);
                let own: Vec<String> = self
                    .places(list, &state)
                    .into_iter()
                    .filter_map(|place| match place {
                        ModelPlace::Own(model) if model.kind == kind => reordered.next(),
                        ModelPlace::Own(model) => Some(model.id.clone()),
                        ModelPlace::BuiltIn(_) => None,
                    })
                    .collect();
                with_chatgpt(first, own.into_iter())
            }
            _ => order,
        };
        self.saves += 1;
        let save = self.saves;
        let saved = store::ask::<Value>("orderModels", json!([list.of(), order]), cx);
        self.pending.insert(list.of(), (save, order));
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            this.update(cx, |this, cx| {
                if this
                    .pending
                    .get(list.of())
                    .is_some_and(|(of, _)| *of == save)
                {
                    this.pending.remove(list.of());
                }
                if let Err(error) = saved {
                    toast::error(&error, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn drag(&mut self, list: List, event: &DragMoveEvent<Dragged>, cx: &mut Context<Self>) {
        let dragged = event.drag(cx).clone();
        if dragged.list != list {
            return;
        }
        let Some(state) = store::state(cx) else {
            return;
        };
        if self.moving.is_none() {
            let start: Vec<String> = self
                .sources(list, &state)
                .into_iter()
                .map(|source| source.id)
                .collect();
            self.moving = Some(Moving {
                list,
                id: dragged.id,
                order: start.clone(),
                start,
            });
        }
        let Some(moving) = &mut self.moving else {
            return;
        };
        let down = f32::from(event.event.position.y - event.bounds.top()) / ROW;
        let to = (down.max(0.) as usize).min(moving.start.len() - 1);
        let order = Self::arranged(list, &moving.start, &moving.id, to);
        if order != moving.order {
            moving.order = order;
            cx.notify();
        }
    }

    fn drop(&mut self, cx: &mut Context<Self>) {
        if let Some(moving) = self.moving.take()
            && moving.order != moving.start
        {
            self.save(moving.list, moving.order, cx);
        }
        cx.notify();
    }

    /// The sources in the order they are tried: each dragged into its place, or
    /// moved with the arrow keys from its handle.
    fn list(
        &self,
        list: List,
        sources: Vec<Source>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.palette();
        let moving_now = self.moving.as_ref().filter(|moving| moving.list == list);
        let order: Vec<String> = match moving_now {
            Some(moving) => moving.order.clone(),
            None => sources.iter().map(|source| source.id.clone()).collect(),
        };
        let alone = sources.len() < 2;
        let rows: Vec<AnyElement> = sources
            .into_iter()
            .map(|source| {
                let at = order.iter().position(|id| *id == source.id).unwrap_or(0);
                let id = SharedString::from(format!("{}-{}", list.name(), source.id));
                let top = moving(id.clone(), at as f32 * ROW, 200, window, cx);
                let held = moving_now.is_some_and(|moving| moving.id == source.id);
                let dragged = Dragged {
                    list,
                    id: source.id.clone(),
                };
                let focus = window
                    .use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| {
                        cx.focus_handle()
                    })
                    .read(cx)
                    .clone();
                let grip = icon_button(
                    SharedString::from(format!("{id}-grip")),
                    IconName::GripVertical,
                    "Drag, or press the arrow keys, to change the order",
                )
                .accessibility_label(format!("Move {}", source.name))
                .text_color(colors.text_muted)
                .track_focus(&focus)
                .held(alone.then_some("Add another model to change the order"));
                let (order, moved_id) = (order.clone(), source.id);
                h_flex()
                    .id(id)
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .right_0()
                    .h(px(ROW))
                    .gap(px(8.))
                    .pr(px(8.))
                    .rounded(px(8.))
                    .when(held, |row| row.bg(colors.hover))
                    .when(!alone, |row| {
                        row.cursor_grab()
                            .on_drag(dragged, |_, _, _, cx| cx.new(|_| Empty))
                            // The arrow keys move the one pressed last.
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                focus.focus(window, cx);
                                window.prevent_default();
                            })
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, _, cx| {
                                    let to = match event.keystroke.key.as_str() {
                                        "up" => at.checked_sub(1),
                                        "down" => Some(at + 1).filter(|to| *to < order.len()),
                                        _ => return,
                                    };
                                    cx.stop_propagation();
                                    if let Some(to) = to {
                                        let order = Self::arranged(list, &order, &moved_id, to);
                                        this.save(list, order, cx);
                                    }
                                },
                            ))
                    })
                    .child(grip)
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(gpui::relative(0.55))
                            .truncate()
                            .when(source.skipped, |name| name.text_color(colors.text_muted))
                            .child(SharedString::from(source.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(colors.text_muted)
                            .child(SharedString::from(source.detail)),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .id(list.name())
            .relative()
            .h(px(rows.len() as f32 * ROW))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                    this.drag(list, event, cx);
                }),
            )
            .on_drop(cx.listener(|this, _: &Dragged, _, cx| this.drop(cx)))
            .children(rows)
            .into_any_element()
    }
}

fn lines(name: &'static str, what: AnyElement, cx: &App) -> AnyElement {
    h_flex()
        .items_start()
        .gap(px(12.))
        .px(px(12.))
        .py(px(5.))
        .child(
            div()
                .w(px(104.))
                .flex_shrink_0()
                .h(px(ROW))
                .line_height(px(ROW))
                .text_color(cx.palette().text_secondary)
                .child(name),
        )
        .child(div().flex_1().min_w_0().child(what))
        .into_any_element()
}

impl Render for Order {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        // One let go of elsewhere goes back to its place.
        if self.moving.is_some() && !cx.has_active_drag() {
            self.moving = None;
        }
        let rows: Vec<AnyElement> = List::ALL
            .into_iter()
            .map(|list| {
                let sources = self.sources(list, &state);
                let what = if sources.iter().all(|source| source.skipped) {
                    let missing = muted(list.missing(), cx);
                    missing.line_height(px(ROW)).into_any_element()
                } else {
                    self.list(list, sources, window, cx)
                };
                lines(list.name(), what, cx)
            })
            .collect();
        headed(
            "Order",
            info(
                "about-order",
                "Each uses the first one that's set up. Chat, images and videos move to the next when one fails. A voice chat stays on ChatGPT's voice or on your models, whichever it starts on, so ChatGPT moves in both lists.",
                cx,
            ),
        )
        .child(boxed().children(rows))
        .into_any_element()
    }
}
