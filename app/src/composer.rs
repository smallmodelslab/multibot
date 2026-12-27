//! Where the user writes to a thread: a pill, one line high until more is
//! written, with what goes along before the text and send after it.

use std::sync::Arc;

use gpui::{
    AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, ExternalPaths,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Subscription, Window, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use multibot_client::protocol::Message;

use crate::{
    comments,
    kept::{keep, kept},
    sending::{From, Outgoing, Picked, take_unsent},
    theme::{ActivePalette as _, bot_focus},
    toast,
    ui::{Held as _, IconName, icon, icon_button, moving},
    words::{bytes, excerpt, excerpt_of},
};

/// What the next message replies to, or the one of the user's it edits.
#[derive(Clone, Debug)]
pub enum Draft {
    Reply(Arc<Message>),
    Edit(Arc<Message>),
}

#[derive(Clone, Debug)]
pub enum ComposerEvent {
    Send(Outgoing),
    Edit { message: Arc<Message>, text: String },
    Stop,
    Changed,
}

pub struct Composer {
    thread: SharedString,
    pub field: Entity<TextareaState>,
    pub draft: Option<Draft>,
    files: Vec<Picked>,
    /// Who it is to.
    pub name: SharedString,
    pub hue: f32,
    pub working: bool,
    /// Why nothing can be sent.
    pub hold: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    pub fn new(
        thread: SharedString,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let written = kept(cx).written.get(&*thread).cloned().unwrap_or_default();
        let placeholder = format!("Message {name}");
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 10)
                .submit_on_enter(true)
                .placeholder(placeholder)
                .default_value(written)
        });
        let changes = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.keep(cx);
                cx.emit(ComposerEvent::Changed);
                cx.notify();
            }
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            _ => cx.notify(),
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        let commented = cx.observe(&comments::comments(cx), |_, _, cx| {
            cx.emit(ComposerEvent::Changed);
            cx.notify();
        });
        Self {
            thread,
            field,
            draft: None,
            files: Vec::new(),
            name,
            hue: 215.,
            working: false,
            hold: None,
            _subscriptions: [changes, commented],
        }
    }

    pub fn set_name(&mut self, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.name != name {
            self.field.update(cx, |field, cx| {
                field.set_placeholder(format!("Message {name}"), window, cx);
            });
            self.name = name;
        }
    }

    pub fn text(&self, cx: &gpui::App) -> SharedString {
        self.field.read(cx).value()
    }

    /// Whether the user is writing something.
    pub fn busy(&self, cx: &gpui::App) -> bool {
        !self.text(cx).trim().is_empty() || !self.files.is_empty()
    }

    /// Keeps what is written, for when the user comes back to the thread.
    fn keep(&self, cx: &mut Context<Self>) {
        let text = match self.draft {
            Some(Draft::Edit(_)) => String::new(),
            _ => self.text(cx).to_string(),
        };
        let thread = self.thread.to_string();
        if kept(cx).written.get(&thread).map_or("", |had| had) == text {
            return;
        }
        keep(cx, |kept| {
            if text.is_empty() {
                kept.written.remove(&thread);
            } else {
                kept.written.insert(thread, text);
            }
        });
    }

    pub fn write(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        self.field.update(cx, |field, cx| {
            let end = text.len();
            field.set_value(text, window, cx);
            field.set_selected_range(end..end, cx);
            field.focus(window, cx);
        });
        self.keep(cx);
        cx.emit(ComposerEvent::Changed);
        cx.notify();
    }

    /// Adds to what is written, apart from what is there.
    pub fn add(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let had = self.text(cx);
        let had = had.trim_end();
        let all = if had.is_empty() {
            text.to_owned()
        } else {
            format!("{had}\n\n{text}")
        };
        self.write(all, window, cx);
    }

    /// Puts words where the caret is, over what is selected, as dictation does.
    pub fn insert(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.text(cx);
        let range = self.field.read(cx).selected_range();
        let spaced = |edge: Option<char>| edge.is_some_and(|edge| !edge.is_whitespace());
        let before = if spaced(all[..range.start].chars().next_back()) {
            " "
        } else {
            ""
        };
        let after = if spaced(all[range.end..].chars().next()) {
            " "
        } else {
            ""
        };
        let put = format!("{before}{words}{after}");
        self.field
            .update(cx, |field, cx| field.replace(put, window, cx));
    }

    pub fn reply(&mut self, message: Arc<Message>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.draft, Some(Draft::Edit(_))) {
            self.write("", window, cx);
        }
        self.draft = Some(Draft::Reply(message));
        self.field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    pub fn edit(
        &mut self,
        message: Arc<Message>,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft = Some(Draft::Edit(message));
        self.write(words.to_owned(), window, cx);
    }

    pub fn add_files(&mut self, picked: Vec<Picked>, cx: &mut Context<Self>) {
        let mut refused = Vec::new();
        for file in picked {
            match file.refused(&self.files) {
                Some(why) if refused.contains(&why) => {}
                Some(why) => refused.push(why),
                None => self.files.push(file),
            }
        }
        for why in refused {
            toast::failed(why, cx);
        }
        cx.emit(ComposerEvent::Changed);
        cx.notify();
    }

    pub fn drop_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let mut picked = Vec::new();
        for path in paths.paths() {
            match Picked::path(path) {
                Ok(file) => picked.push(file),
                Err(error) => toast::error(&error, cx),
            }
        }
        self.add_files(picked, cx);
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| {
                    this.drop_paths(&ExternalPaths(paths.into()), cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Takes the files or picture of a paste; text is the field's own.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut picked = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => picked.push(Picked::image(image.clone())),
                ClipboardEntry::ExternalPaths(paths) => {
                    self.drop_paths(paths, cx);
                    return true;
                }
                ClipboardEntry::String(_) => return false,
            }
        }
        let took = !picked.is_empty();
        if took {
            self.add_files(picked, cx);
        }
        took
    }

    /// Takes back what didn't reach the thread, before what was written since.
    pub fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.draft, Some(Draft::Edit(_))) {
            return;
        }
        while let Some(back) = take_unsent(&self.thread, cx) {
            let since = self.text(cx);
            let text = [back.text.as_str(), since.as_ref()]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            self.write(text, window, cx);
            self.files.splice(0..0, back.files);
            comments::change(&self.thread, cx, |all| {
                all.splice(0..0, back.comments);
            });
            if let (None, Some(replied)) = (&self.draft, back.replied) {
                self.draft = Some(Draft::Reply(replied));
            }
        }
    }

    fn can_send(&self, cx: &gpui::App) -> bool {
        let editing = matches!(self.draft, Some(Draft::Edit(_)));
        self.hold.is_none()
            && (!self.text(cx).trim().is_empty()
                || !editing
                    && (!self.files.is_empty() || !comments::of(&self.thread, cx).is_empty()))
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let text = self.text(cx).trim().to_owned();
        let event = match self.draft.take() {
            Some(Draft::Edit(message)) => ComposerEvent::Edit { message, text },
            draft => ComposerEvent::Send(Outgoing {
                text,
                files: std::mem::take(&mut self.files),
                comments: comments::change(&self.thread, cx, std::mem::take),
                replied: match draft {
                    Some(Draft::Reply(message)) => Some(message),
                    _ => None,
                },
            }),
        };
        self.write("", window, cx);
        cx.emit(event);
    }

    fn chip(
        &self,
        id: SharedString,
        name: SharedString,
        detail: SharedString,
        file: Option<&Picked>,
        cx: &mut Context<Self>,
        remove: fn(&mut Self, usize, &mut Window, &mut Context<Self>),
        index: usize,
    ) -> gpui::AnyElement {
        let colors = cx.palette();
        let picture = file.filter(|file| file.is_image()).map(|file| {
            let picture = match &file.from {
                From::Path(path) => img(path.clone()),
                From::Memory(image) => img(image.clone()),
            };
            picture.size(px(18.)).rounded(px(3.))
        });
        h_flex()
            .group("chip")
            .max_w_full()
            .gap(px(6.))
            .pl(px(8.))
            .pr(px(4.))
            .py(px(3.))
            .rounded(px(8.))
            .bg(colors.bubble)
            .text_size(px(12.))
            .children(picture)
            .child(div().max_w(px(200.)).truncate().flex_shrink_0().child(name))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.text_muted)
                    .child(detail),
            )
            .child(
                Button::new(id)
                    .ghost()
                    .icon(icon(IconName::X).size_3())
                    .size(px(18.))
                    .rounded(px(9.))
                    .tooltip("Remove")
                    .on_click(
                        cx.listener(move |this, _, window, cx| remove(this, index, window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn chips(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut chips = Vec::new();
        if let Some(draft) = &self.draft {
            let (name, message) = match draft {
                Draft::Reply(message) if message.mine() => ("Replying to yourself".into(), message),
                Draft::Reply(message) => {
                    let from = message.from.as_ref().map(|from| from.name.clone());
                    let name = from.unwrap_or_else(|| self.name.to_string());
                    (format!("Replying to {name}").into(), message)
                }
                Draft::Edit(message) => ("Editing".into(), message),
            };
            let detail = excerpt_of(message);
            chips.push(self.chip(
                "draft".into(),
                name,
                detail.into(),
                None,
                cx,
                |this, _, window, cx| {
                    if let Some(Draft::Edit(_)) = this.draft.take() {
                        this.write("", window, cx);
                    }
                    cx.notify();
                },
                0,
            ));
        }
        for (index, comment) in comments::of(&self.thread, cx).to_vec().iter().enumerate() {
            chips.push(self.chip(
                format!("comment-{index}").into(),
                comment.on.clone().into(),
                excerpt(&comment.text).into(),
                None,
                cx,
                |this, index, _, cx| {
                    comments::change(&this.thread, cx, |all| all.remove(index));
                },
                index,
            ));
        }
        for (index, file) in self.files.iter().enumerate() {
            chips.push(self.chip(
                format!("file-{index}").into(),
                file.name.clone(),
                bytes(file.size).into(),
                Some(file),
                cx,
                |this, index, _, cx| {
                    this.files.remove(index);
                    cx.emit(ComposerEvent::Changed);
                    cx.notify();
                },
                index,
            ));
        }
        chips
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui::Focusable as _;
        let focused = self.field.focus_handle(cx).is_focused(window);
        let lit = moving(
            "composer-focus",
            f32::from(u8::from(focused)),
            200,
            window,
            cx,
        );
        let chips = self.chips(cx);
        let can_send = self.can_send(cx);
        let this = cx.entity().downgrade();
        let colors = cx.palette();
        let outline = colors
            .field_border
            .blend(bot_focus(self.hue, cx).opacity(lit));
        let round = ButtonCustomVariant::new(cx)
            .color(colors.accent)
            .foreground(colors.accent_text)
            .hover(colors.accent.opacity(0.85))
            .active(colors.accent.opacity(0.75));
        let stops = self.working && !can_send;
        let tool = |button: Button| button.size(px(30.)).rounded(px(15.)).bg(colors.bubble);
        v_flex()
            .id("composer")
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .px_6()
            .pb(px(10.))
            .child(
                v_flex()
                    .p(px(6.))
                    .gap_2()
                    .rounded(px(22.))
                    .bg(colors.field)
                    .border_1()
                    .border_color(outline)
                    .shadow_sm()
                    .drag_over::<ExternalPaths>({
                        let focus = colors.focus;
                        move |style, _, _, _| style.border_color(focus)
                    })
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.drop_paths(paths, cx);
                    }))
                    .when(!chips.is_empty(), |pill| {
                        pill.child(h_flex().flex_wrap().gap(px(6.)).children(chips))
                    })
                    .child(
                        h_flex()
                            .items_end()
                            .gap(px(6.))
                            .child(
                                tool(icon_button("attach", IconName::Plus, "Attach files"))
                                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
                            )
                            .child(
                                Textarea::new(&self.field)
                                    .appearance(false)
                                    .aria_label(format!("Message {}", self.name))
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(4.))
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .on_paste(move |item, _, cx| {
                                        this.update(cx, |this, cx| this.paste(item, cx))
                                            .unwrap_or(false)
                                    }),
                            )
                            .child(if stops {
                                Button::new("stop")
                                    .custom(round)
                                    .icon(icon(IconName::Square).size_3())
                                    .size(px(30.))
                                    .rounded(px(15.))
                                    .tooltip(format!("Stop {}", self.name))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ComposerEvent::Stop);
                                    }))
                            } else {
                                Button::new("send")
                                    .custom(round)
                                    .icon(icon(IconName::ArrowUp))
                                    .size(px(30.))
                                    .rounded(px(15.))
                                    .tooltip("Send")
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.send(window, cx)),
                                    )
                                    .held(if can_send {
                                        None
                                    } else {
                                        Some(
                                            self.hold
                                                .clone()
                                                .unwrap_or_else(|| "Write something first".into()),
                                        )
                                    })
                            }),
                    ),
            )
    }
}
