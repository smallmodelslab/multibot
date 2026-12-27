//! What the bot wrote for the user: text for them to copy, and a message to
//! someone through one of their apps, to change and send, or discard.

use std::{collections::HashMap, sync::LazyLock};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::SelectableText;
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::{Millis, UPLOAD_BYTES, UPLOAD_COUNT, feature_command};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CardView, Look, Place, frame};
use crate::{
    files,
    sending::{From, Picked},
    store::{self, Key},
    theme::ActivePalette as _,
    time::time_of,
    toast,
    ui::{Held as _, IconName, icon, main_button, quiet_button},
    words::bytes,
};

/// As wide as a message is comfortable to write in.
const WIDTH: f32 = 456.;

/// What the user wrote over the bot's words and has yet to send or copy, by
/// the card's id, while the app is open.
#[derive(Default)]
struct Written {
    copies: HashMap<String, SharedString>,
    messages: HashMap<String, Typed>,
}
impl Global for Written {}

fn field(lit: bool, plain: bool, cx: &App) -> gpui::Div {
    let colors = cx.palette();
    v_flex()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(10.))
        .bg(colors.field)
        .border_1()
        .border_color(match (plain, lit) {
            (true, _) => colors.field.opacity(0.),
            (_, true) => colors.border_strong,
            _ => colors.field_border,
        })
}

/// Text to write in such a field, in line with what else is in it.
fn writes(state: &Entity<TextareaState>, label: impl Into<SharedString>) -> Textarea {
    Textarea::new(state)
        .appearance(false)
        .aria_label(label)
        .mx(px(-10.))
        .text_size(px(14.))
        .line_height(px(20.))
}

/// A line of what is in it, its name as wide as those over and under it.
fn line(name: &str, wide: Pixels, cx: &App) -> gpui::Div {
    h_flex()
        .items_start()
        .gap(px(8.))
        .text_size(px(12.5))
        .line_height(px(22.))
        .child(
            div()
                .flex_shrink_0()
                .min_w(wide)
                .text_color(cx.palette().text_muted)
                .child(name.to_owned()),
        )
}

/// A line that can't be changed.
fn told(name: &str, value: &str, wide: Pixels, cx: &App) -> gpui::Div {
    line(name, wide, cx).child(div().flex_1().min_w_0().child(SelectableText::new(
        SharedString::from(format!("{name}-value")),
        value.to_owned(),
    )))
}

#[derive(Deserialize)]
pub(super) struct Copied {
    title: String,
    destination: Option<String>,
    body: String,
}

/// Text to copy, which goes nowhere by itself.
pub(super) struct Copying {
    body: Entity<TextareaState>,
    editing: bool,
    copied: bool,
    _typing: Subscription,
}

impl Look for Copying {
    const FEATURE: &'static str = "drafts";
    type Data = Copied;

    fn new(
        data: &Copied,
        of: &Place,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> Self {
        let written = &cx.default_global::<Written>().copies;
        let text = written
            .get(&of.card.id)
            .cloned()
            .unwrap_or_else(|| data.body.clone().into());
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 16)
                .default_value(text)
        });
        let typing = cx.subscribe(&body, |this, body, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = body.read(cx).value();
                let id = this.of.card.id.clone();
                cx.default_global::<Written>().copies.insert(id, text);
                this.look.copied = false;
            }
            cx.notify();
        });
        Self {
            body,
            editing: false,
            copied: false,
            _typing: typing,
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let Copying {
            body,
            editing,
            copied,
            ..
        } = &this.look;
        let text = body.read(cx).value();
        let lit = body.focus_handle(cx).is_focused(window);
        let head = h_flex()
            .gap(px(8.))
            .pb(px(4.))
            .text_size(px(14.))
            .text_color(cx.palette().text)
            .child(icon(IconName::File))
            .child(this.data.title.clone());
        let words = if *editing {
            writes(body, this.data.title.clone()).into_any_element()
        } else {
            // Where it is to write in.
            let words = SelectableText::new("body", text);
            div().py(px(8.)).child(words).into_any_element()
        };
        frame()
            .width(WIDTH)
            .head(head)
            .child(
                field(lit, !editing, cx)
                    .gap(px(2.))
                    .children(
                        this.data
                            .destination
                            .as_ref()
                            .map(|to| told("For", to, px(0.), cx)),
                    )
                    .child(words),
            )
            .action(
                quiet_button("edit", if *editing { "Done" } else { "Edit" }).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.look.editing = !this.look.editing;
                        if this.look.editing {
                            let body = this.look.body.clone();
                            body.update(cx, |body, cx| body.focus(window, cx));
                        }
                        cx.notify();
                    },
                )),
            )
            .action(
                main_button("copy", if *copied { "Copied" } else { "Copy" }).on_click(cx.listener(
                    |this, _, _, cx| {
                        let text = this.look.body.read(cx).value().to_string();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.look.copied = true;
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }
}

#[derive(Deserialize)]
pub(super) struct Letter {
    /// Where it goes out, as the user knows it, such as "Gmail".
    app: String,
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    #[serde(default)]
    bcc: Vec<String>,
    #[serde(default)]
    subject: String,
    body: String,
    /// What else there is to know of it before it is sent, by its name.
    #[serde(default)]
    more: Vec<(String, String)>,
    /// What of it can't be changed, as whom a reply goes to.
    #[serde(default)]
    fixed: Vec<String>,
    files: Vec<Carried>,
    error: Option<String>,
    outcome: Option<String>,
}

/// A file that goes with it, and what became of it since the draft was made.
#[derive(Clone, Deserialize)]
struct Carried {
    path: String,
    name: String,
    size: u64,
    changed: Option<String>,
}

impl Letter {
    fn can(&self, part: &str) -> bool {
        !self.fixed.iter().any(|fixed| fixed == part)
    }

    /// How wide the names of its lines are: that of the subject, where it has
    /// one.
    fn names(&self) -> Pixels {
        if self.subject.is_empty() && !self.can("subject") {
            px(0.)
        } else {
            px(43.)
        }
    }
}

#[derive(Clone, Default)]
struct Typed {
    /// The card as it was then.
    at: Millis,
    to: SharedString,
    cc: SharedString,
    bcc: SharedString,
    subject: SharedString,
    body: SharedString,
    /// The paths of those of its files the user keeps.
    files: Vec<String>,
    added: Vec<Picked>,
}

impl Typed {
    fn of(letter: &Letter, at: Millis) -> Self {
        Self {
            at,
            to: letter.to.join(", ").into(),
            cc: letter.cc.join(", ").into(),
            bcc: letter.bcc.join(", ").into(),
            subject: letter.subject.clone().into(),
            body: letter.body.clone().into(),
            files: letter.files.iter().map(|file| file.path.clone()).collect(),
            added: Vec::new(),
        }
    }
}

/// Addresses with commas between; a name in quotes keeps its own, and those
/// the user left as they were are as they came.
fn addresses(text: &str, came: &[String]) -> Vec<String> {
    static EACH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:"[^"]*"|[^,;])+"#).unwrap());
    if text == came.join(", ") {
        return came.to_vec();
    }
    EACH.find_iter(text)
        .map(|each| each.as_str().trim().to_owned())
        .filter(|each| !each.is_empty())
        .collect()
}

pub(super) struct Outgoing {
    to: Entity<InputState>,
    cc: Entity<InputState>,
    bcc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    typed: Typed,
    /// Whether Cc and Bcc show.
    copies: bool,
    /// Its files are read before it goes to its server.
    reading: bool,
    _typing: Vec<Subscription>,
}

/// What takes a file out, and its place among those like it.
type Remove = (fn(&mut CardView<Outgoing>, usize), usize);

impl CardView<Outgoing> {
    fn keep(&mut self, cx: &mut Context<Self>) {
        let look = &mut self.look;
        look.typed.to = look.to.read(cx).value();
        look.typed.cc = look.cc.read(cx).value();
        look.typed.bcc = look.bcc.read(cx).value();
        look.typed.subject = look.subject.read(cx).value();
        look.typed.body = look.body.read(cx).value();
        let (id, typed) = (self.of.card.id.clone(), look.typed.clone());
        cx.default_global::<Written>().messages.insert(id, typed);
        cx.notify();
    }

    /// The files it came with that the user keeps.
    fn kept(&self) -> impl Iterator<Item = &Carried> {
        let files = &self.look.typed.files;
        self.data
            .files
            .iter()
            .filter(move |file| files.contains(&file.path))
    }

    /// What it lacks to be sent.
    fn missing(&self) -> Option<SharedString> {
        let Typed {
            to,
            subject,
            body,
            added,
            ..
        } = &self.look.typed;
        let gone = self
            .kept()
            .find(|file| file.changed.as_deref() == Some("gone"));
        if self.data.can("to") && addresses(to, &[]).is_empty() {
            return Some("Say who it goes to first.".into());
        }
        if let Some(gone) = gone {
            let name = &gone.name;
            return Some(format!("{name} was deleted. Remove it to send the message.").into());
        }
        let empty = body.trim().is_empty()
            && subject.is_empty()
            && added.is_empty()
            && self.kept().next().is_none();
        (empty && self.data.can("body")).then(|| "Write the message first.".into())
    }

    /// Whether it is on its way, as it was when the user answered.
    fn answering(&self) -> bool {
        self.deciding.is_some() || self.look.reading
    }

    fn answer(&mut self, choice: &'static str, cx: &mut Context<Self>) {
        if self.answering() {
            return;
        }
        let (typed, came) = (&self.look.typed, &self.data);
        let mut edit = json!({
            "to": addresses(&typed.to, &came.to),
            "cc": addresses(&typed.cc, &came.cc),
            "bcc": addresses(&typed.bcc, &came.bcc),
            "subject": &*typed.subject,
            "body": &*typed.body,
            "files": typed.files,
        });
        let added = if choice == "send" {
            typed.added.clone()
        } else {
            Vec::new()
        };
        self.look.reading = true;
        cx.notify();
        let read = cx.background_spawn(async move {
            added
                .into_iter()
                .map(|file| {
                    let data = match &file.from {
                        From::Path(path) => std::fs::read(path)?,
                        From::Memory(image) => image.bytes.clone(),
                    };
                    anyhow::Ok(json!({
                        "name": &*file.name,
                        "type": &*file.kind,
                        "data": BASE64_STANDARD.encode(data),
                    }))
                })
                .collect::<anyhow::Result<Vec<Value>>>()
        });
        cx.spawn(async move |this, cx| {
            let added = read.await;
            this.update(cx, |this, cx| {
                this.look.reading = false;
                cx.notify();
                match added {
                    Ok(added) => {
                        edit["added"] = added.into();
                        this.decide(choice, Some(edit), cx);
                    }
                    Err(error) => toast::error(&error, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |this, cx| {
                let picked = paths.iter().map(|path| Picked::path(path)).collect();
                let picked: Vec<Picked> = match picked {
                    Ok(picked) => picked,
                    Err(error) => return toast::error(&error, cx),
                };
                let count = this.kept().count() + this.look.typed.added.len() + picked.len();
                if let Some(large) = picked.iter().find(|file| file.size > UPLOAD_BYTES) {
                    let most = bytes(UPLOAD_BYTES);
                    return toast::failed(format!("{} is larger than {most}.", large.name), cx);
                }
                if count > UPLOAD_COUNT {
                    let most = format!("A message carries at most {UPLOAD_COUNT} files.");
                    return toast::failed(most, cx);
                }
                this.look.typed.added.extend(picked);
                this.keep(cx);
            })
            .ok();
        })
        .detach();
    }

    /// One of the lines over the message.
    fn line(
        &self,
        part: &'static str,
        name: &'static str,
        state: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let value = state.read(cx).value();
        let wide = self.data.names();
        if self.data.can(part) {
            Some(
                line(name, wide, cx).items_center().child(
                    Input::new(state)
                        .appearance(false)
                        .xsmall()
                        .flex_1()
                        .p_0()
                        .h(px(22.))
                        .text_size(px(12.5))
                        .aria_label(name)
                        .disabled(self.answering()),
                ),
            )
        } else {
            (!value.is_empty()).then(|| told(name, &value, wide, cx))
        }
    }

    /// A file that goes with it, which opens on a click.
    fn file(
        &self,
        index: usize,
        name: &str,
        size: u64,
        opens: Option<&Carried>,
        remove: Option<Remove>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.palette();
        let changed = opens
            .filter(|_| self.waiting())
            .and_then(|file| file.changed.as_deref());
        let says = match changed {
            Some("changed") => "Changed".into(),
            Some("gone") => "Deleted".into(),
            _ => bytes(size),
        };
        let path = opens
            .filter(|_| changed != Some("gone"))
            .map(|file| (self.thread().clone(), file.path.clone()));
        let group = SharedString::from(format!("carried-{index}"));
        let removes = remove.is_some();
        div()
            .group(group.clone())
            .relative()
            .my(px(3.))
            // On the card itself, only its hover shows its edges.
            .when(!removes, |file| file.mx(px(-8.)))
            .child(
                h_flex()
                    .id(("file", index))
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .bg(colors.bubble)
                    .text_size(px(12.5))
                    .child(
                        icon(IconName::Paperclip)
                            .size(px(14.))
                            .flex_shrink_0()
                            .text_color(colors.text_secondary),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(name.to_owned()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if changed.is_some() {
                                colors.amber
                            } else {
                                colors.text_muted
                            })
                            // The button that takes it out is in its place.
                            .when(removes, |size| {
                                size.group_hover(group.clone(), |size| size.invisible())
                            })
                            .child(says),
                    )
                    .when_some(path, |file, (thread, path)| {
                        file.cursor_pointer()
                            .hover(|file| file.bg(colors.hover))
                            .on_click(move |_, _, cx| {
                                files::open_with_system(&thread, &path, cx);
                            })
                    }),
            )
            .children(remove.map(|(remove, at)| {
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .invisible()
                    .group_hover(group, |x| x.visible())
                    .child(
                        Button::new(("remove", index))
                            .ghost()
                            .icon(icon(IconName::X).size(px(12.)))
                            .size(px(22.))
                            .rounded(px(11.))
                            .tooltip("Remove")
                            .disabled(self.answering())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                remove(this, at);
                                this.keep(cx);
                            })),
                    )
            }))
    }

    /// Whether the bot's messages wait for the user, and the choice to have it
    /// send what they ask for at once.
    fn approval(&self, off: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (thread, name, hold) = (self.thread().clone(), self.name().clone(), self.hold(cx));
        Button::new("approval")
            .ghost()
            .xsmall()
            .mr(px(-6.))
            .text_color(cx.palette().text_muted)
            .child(
                h_flex()
                    .gap(px(3.))
                    .child(if off {
                        "Drafts are off"
                    } else {
                        "Needs approval"
                    })
                    .child(icon(IconName::ChevronDown).size(px(12.))),
            )
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let thread = thread.clone();
                let label = if off {
                    format!("Turn drafts on for {name}")
                } else {
                    format!("Disable drafts for {name}")
                };
                menu.item(
                    PopupMenuItem::new(label)
                        .disabled(hold.is_some())
                        .on_click(move |_, _, cx| set_off(&thread, !off, cx)),
                )
            })
    }
}

fn off_key(thread: &SharedString) -> Key {
    Key::feature("drafts", "off", Some(thread.clone()), Value::Null)
}

fn set_off(thread: &SharedString, off: bool, cx: &mut App) {
    let key = off_key(thread);
    store::patch::<bool>(&key, cx, |now| *now = off);
    let input = json!({ "off": off });
    let asks = feature_command("drafts", "setOff", Some(thread), input);
    store::send(asks, Some(key), cx);
}

impl Look for Outgoing {
    const FEATURE: &'static str = "drafts";
    type Data = Letter;

    fn new(
        data: &Letter,
        of: &Place,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> Self {
        let kept = cx.default_global::<Written>().messages.get(&of.card.id);
        let typed = kept
            .filter(|kept| kept.at == of.card.at)
            .cloned()
            .unwrap_or_else(|| Typed::of(data, of.card.at));
        let one = |value: &SharedString, window: &mut Window, cx: &mut Context<CardView<Self>>| {
            let value = value.clone();
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let [to, cc, bcc, subject] =
            [&typed.to, &typed.cc, &typed.bcc, &typed.subject].map(|value| one(value, window, cx));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 16)
                .placeholder("Write a message")
                .default_value(typed.body.clone())
        });
        let mut typing: Vec<_> = [&to, &cc, &bcc, &subject]
            .into_iter()
            .map(|field| {
                cx.subscribe(field, |this, _, event, cx| match event {
                    InputEvent::Change => this.keep(cx),
                    _ => cx.notify(),
                })
            })
            .collect();
        typing.push(cx.subscribe(&body, |this, _, event, cx| match event {
            InputEvent::Change => this.keep(cx),
            _ => cx.notify(),
        }));
        Self {
            copies: !typed.cc.is_empty() || !typed.bcc.is_empty(),
            to,
            cc,
            bcc,
            subject,
            body,
            typed,
            reading: false,
            _typing: typing,
        }
    }

    /// A try that failed, or stopped at a file that changed, brings the card
    /// back with what the user wrote in it.
    fn changed(this: &mut CardView<Self>, window: &mut Window, cx: &mut Context<CardView<Self>>) {
        if this.look.typed.at == this.of.card.at {
            return;
        }
        let id = &this.of.card.id;
        cx.default_global::<Written>().messages.remove(id);
        this.look = Self::new(&this.data, &this.of, window, cx);
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let off = store::read::<bool>(&off_key(this.thread()), cx).is_some_and(|off| *off);
        let data = &this.data;
        let head = |says: String, approval: Option<AnyElement>| {
            h_flex()
                .min_h(px(24.))
                .justify_between()
                .child(says)
                .children(approval)
        };
        let more: Vec<_> = data
            .more
            .iter()
            .map(|(name, value)| told(name, value, data.names(), cx))
            .collect();
        if !this.waiting() {
            let outcome = data.outcome.as_deref().unwrap_or("sent");
            let says = match outcome {
                "discarded" => "Discarded".into(),
                "replaced" => "Written again".into(),
                _ => format!("Sent {}", time_of(this.of.card.at)),
            };
            let approval = off.then(|| this.approval(off, cx).into_any_element());
            let list = |name: &str, all: &[String], cx: &App| {
                (!all.is_empty()).then(|| told(name, &all.join(", "), data.names(), cx))
            };
            let subject = [data.subject.clone()];
            let subject = if data.subject.is_empty() {
                &[]
            } else {
                &subject[..]
            };
            return frame()
                .width(WIDTH)
                .head(head(format!("{} · {says}", data.app), approval))
                .muted(outcome != "sent")
                .child(
                    v_flex()
                        .children(list("To", &data.to, cx))
                        .children(list("Cc", &data.cc, cx))
                        .children(list("Bcc", &data.bcc, cx))
                        .children(list("Subject", subject, cx))
                        .children(more)
                        .when(!data.body.is_empty(), |letter| {
                            letter.child(
                                div()
                                    .py(px(4.))
                                    .child(SelectableText::new("body", data.body.clone())),
                            )
                        })
                        .children(data.files.iter().enumerate().map(|(index, file)| {
                            this.file(index, &file.name, file.size, Some(file), None, cx)
                        })),
                )
                .into_any_element();
        }
        let look = &this.look;
        let deciding = this.answering();
        let lit = [&look.to, &look.cc, &look.bcc, &look.subject]
            .iter()
            .any(|field| field.focus_handle(cx).is_focused(window))
            || look.body.focus_handle(cx).is_focused(window);
        let more_copies = !look.copies && (data.can("cc") || data.can("bcc"));
        let to = this.line("to", "To", &look.to, cx).map(|to| {
            to.when(more_copies, |to| {
                to.child(
                    Button::new("copies")
                        .ghost()
                        .xsmall()
                        .label("Cc Bcc")
                        .text_color(cx.palette().text_muted)
                        .disabled(deciding)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.look.copies = true;
                            cx.notify();
                        })),
                )
            })
        });
        let (cc, bcc) = if look.copies {
            (
                this.line("cc", "Cc", &look.cc, cx),
                this.line("bcc", "Bcc", &look.bcc, cx),
            )
        } else {
            (None, None)
        };
        let subject = this.line("subject", "Subject", &look.subject, cx);
        let words = if data.can("body") {
            Some(
                writes(&look.body, "Message")
                    .disabled(deciding)
                    .into_any_element(),
            )
        } else {
            (!data.body.is_empty()).then(|| {
                div()
                    .py(px(4.))
                    .child(SelectableText::new("body", data.body.clone()))
                    .into_any_element()
            })
        };
        let carried: Vec<_> = this
            .kept()
            .enumerate()
            .map(|(index, file)| {
                let remove: fn(&mut CardView<Self>, usize) = |this, at| {
                    this.look.typed.files.remove(at);
                };
                let at = look
                    .typed
                    .files
                    .iter()
                    .position(|path| *path == file.path)
                    .unwrap_or_default();
                this.file(
                    index,
                    &file.name,
                    file.size,
                    Some(file),
                    Some((remove, at)),
                    cx,
                )
                .into_any_element()
            })
            .collect();
        let added: Vec<_> = look
            .typed
            .added
            .iter()
            .enumerate()
            .map(|(at, file)| {
                let remove: fn(&mut CardView<Self>, usize) = |this, at| {
                    this.look.typed.added.remove(at);
                };
                let index = carried.len() + at;
                this.file(index, &file.name, file.size, None, Some((remove, at)), cx)
                    .into_any_element()
            })
            .collect();
        let changed: Vec<_> = this
            .kept()
            .filter(|file| file.changed.as_deref() == Some("changed"))
            .map(|file| file.name.as_str())
            .collect();
        let error = data.error.clone().or_else(|| {
            (!changed.is_empty()).then(|| {
                format!(
                    "{} changed after this was written. Look at it, then send.",
                    changed.join(", ")
                )
            })
        });
        let sending = this.deciding == Some("send");
        let approval = this.approval(off, cx).into_any_element();
        frame()
            .width(WIDTH)
            .head(head(data.app.clone(), Some(approval)))
            .child(
                field(lit, false, cx)
                    .children(to)
                    .children(cc)
                    .children(bcc)
                    .children(subject)
                    .children(more)
                    .children(words)
                    .children(carried)
                    .children(added),
            )
            .error(error)
            .when(data.can("files"), |frame| {
                frame.aside(
                    Button::new("attach")
                        .ghost()
                        .small()
                        .ml(px(-8.))
                        .icon(icon(IconName::Paperclip).size(px(14.)))
                        .label("Attach")
                        .disabled(deciding)
                        .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
                )
            })
            .action(
                this.button("discard", "Discard", cx, |this, _, cx| {
                    this.answer("discard", cx);
                })
                .disabled(deciding)
                .held(this.hold(cx)),
            )
            .action(
                this.main_button(
                    "send",
                    if sending { "Sending…" } else { "Send" },
                    cx,
                    |this, _, cx| this.answer("send", cx),
                )
                .disabled(deciding)
                .held(this.hold(cx).or_else(|| this.missing())),
            )
            .into_any_element()
    }
}
