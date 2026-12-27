//! Where the user writes to a thread: a pill, one line high until more is
//! written, with what goes along before the text, and after it the microphone
//! and one filled button: a voice chat until something is written, then send.

use std::{collections::HashMap, sync::Arc};

use gpui::{
    App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter,
    ExternalPaths, Global, InteractiveElement as _, IntoElement, KeyUpEvent, ModifiersChangedEvent,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, WeakEntity, Window, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use multibot_client::protocol::Message;

use crate::{
    comments,
    kept::{keep, kept},
    nav::Words,
    sending::{self, From, Outgoing, Picked, take_unedited, take_unsent},
    shortcuts::Dictate,
    speaking::{Speaking, WRITING_DOWN},
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, IconName, icon, icon_button, quiet_button},
    words::{bytes, excerpt, excerpt_of},
};

#[derive(Clone, Debug)]
pub enum ComposerEvent {
    Send(Outgoing),
    Aim,
    Stop,
    Changed,
}

/// What the user has with the words of a thread they left, until they are back
/// or the app closes.
#[derive(Default)]
struct Aside {
    restored: bool,
    replied: Option<Arc<Message>>,
    /// The message they are editing, and its words now.
    edit: Option<(Arc<Message>, String)>,
    files: Vec<Picked>,
}

#[derive(Default)]
struct Asides {
    saved: HashMap<SharedString, Aside>,
    restored: HashMap<SharedString, WeakEntity<Composer>>,
}
impl Global for Asides {}

/// The words are already kept in window.json. Keep the rest of a recovered
/// upload until it is sent or cleared, even across another restart.
pub fn restored(cx: &App) -> Vec<(SharedString, Outgoing)> {
    let Some(asides) = cx.try_global::<Asides>() else {
        return Vec::new();
    };
    let mut drafts = Vec::new();
    let mut add = |id: &SharedString, files: &[Picked], reply: &Option<Arc<Message>>| {
        let comments = comments::of(id, cx);
        if !files.is_empty() || reply.is_some() || !comments.is_empty() {
            drafts.push((
                id.clone(),
                Outgoing {
                    files: files.to_vec(),
                    replied: reply.clone(),
                    comments: comments.to_vec(),
                    ..Outgoing::default()
                },
            ));
        }
    };
    for (id, aside) in &asides.saved {
        if aside.restored {
            add(id, &aside.files, &aside.replied);
        }
    }
    for (id, weak) in &asides.restored {
        if let Some(composer) = weak.upgrade() {
            let view = composer.read(cx);
            add(id, &view.files, &view.replied);
        }
    }
    drafts
}

pub fn reopen(id: SharedString, draft: Outgoing, cx: &mut App) {
    comments::change(&id, cx, |all| *all = draft.comments);
    cx.default_global::<Asides>().saved.insert(
        id,
        Aside {
            restored: true,
            replied: draft.replied,
            files: draft.files,
            edit: None,
        },
    );
}

/// Adds to what is written in a thread the user left, or to an edit there.
pub fn write_later(thread: &str, edited: Option<&str>, words: &str, cx: &mut App) {
    let add = |written: &mut String| {
        if !written.is_empty() && !written.ends_with(char::is_whitespace) {
            written.push(' ');
        }
        written.push_str(words);
    };
    match edited {
        None => keep(cx, |kept| {
            add(kept.written.entry(thread.to_owned()).or_default());
        }),
        Some(id) => {
            let aside = cx.default_global::<Asides>().saved.get_mut(thread);
            let edit = aside.and_then(|aside| aside.edit.as_mut());
            if let Some((_, text)) = edit.filter(|(message, _)| message.id == id) {
                add(text);
            }
        }
    }
}

/// What the user was writing in a thread.
fn written(thread: &str, cx: &App) -> String {
    kept(cx).written.get(thread).cloned().unwrap_or_default()
}

pub struct Composer {
    pub thread: SharedString,
    pub field: Entity<TextareaState>,
    /// What the message being written replies to.
    replied: Option<Arc<Message>>,
    /// The message of the user's whose words the field has, until they are done
    /// with it and go on with the one they were writing.
    pub editing: Option<Arc<Message>>,
    files: Vec<Picked>,
    /// Who it is to.
    pub name: SharedString,
    /// What the empty field says.
    hinted: SharedString,
    pub working: bool,
    /// The servers don't have the thread yet.
    pub starts: bool,
    pub board: bool,
    pub speaking: Speaking,
    /// Why nothing can be sent.
    pub hold: Option<SharedString>,
    pub grid_hold: Option<SharedString>,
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
        let aside = cx.default_global::<Asides>().saved.remove(&thread);
        let Aside {
            restored,
            replied,
            edit,
            files,
        } = aside.unwrap_or_default();
        if restored {
            let view = cx.weak_entity();
            cx.default_global::<Asides>()
                .restored
                .insert(thread.clone(), view);
        }
        let (editing, written) = match edit {
            Some((message, text)) => (Some(message), text),
            None => (None, written(&thread, cx)),
        };
        let placeholder = SharedString::from(format!("Message {name}"));
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 10)
                .submit_on_enter(true)
                .placeholder(placeholder.clone())
                .default_value(written)
        });
        let changes = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.keep(cx);
                cx.emit(ComposerEvent::Changed);
                cx.notify();
            }
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::Blur => this.drop_dictation(cx),
            _ => cx.notify(),
        });
        field.update(cx, |field, cx| {
            let end = field.value().len();
            field.set_selected_range(end..end, cx);
            field.focus(window, cx);
        });
        let commented = cx.observe(&comments::comments(cx), |_, _, cx| {
            cx.emit(ComposerEvent::Changed);
            cx.notify();
        });
        cx.on_release(|this, cx| {
            this.leave(cx);
            this.put_aside(cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, _, cx| this.drop_dictation(cx))
            .detach();
        let board = kept(cx).boards.contains(thread.as_ref());
        let mut this = Self {
            thread,
            field,
            replied,
            editing,
            files,
            hinted: placeholder,
            name,
            working: false,
            starts: false,
            board,
            speaking: Speaking::default(),
            hold: None,
            grid_hold: None,
            _subscriptions: [changes, commented],
        };
        this.go_on(window, cx);
        this
    }

    /// Says again what the field is for.
    pub fn rehint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = self.hint(cx);
        if self.hinted != hint {
            self.hinted = hint.clone().into();
            self.field
                .update(cx, |field, cx| field.set_placeholder(hint, window, cx));
        }
        cx.notify();
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.field.read(cx).value()
    }

    pub fn target(&self, cx: &App) -> Option<[f64; 2]> {
        if !self.board || self.editing.is_some() {
            return None;
        }
        kept(cx).board_points.get(self.thread.as_ref()).copied()
    }

    pub fn pin_hold(&self) -> Option<SharedString> {
        self.editing
            .as_ref()
            .map(|_| "Finish editing the message to pin a new prompt".into())
            .or_else(|| self.grid_hold.clone())
    }

    fn set_target(&self, target: Option<[f64; 2]>, cx: &mut Context<Self>) {
        if kept(cx).board_points.get(self.thread.as_ref()).copied() == target {
            return;
        }
        keep(cx, |kept| match target {
            Some(at) => {
                kept.board_points.insert(self.thread.to_string(), at);
            }
            None => {
                kept.board_points.remove(self.thread.as_ref());
            }
        });
        cx.emit(ComposerEvent::Changed);
        cx.notify();
    }

    pub fn unpin(&self, cx: &mut Context<Self>) -> bool {
        if self.target(cx).is_none() {
            return false;
        }
        self.set_target(None, cx);
        true
    }

    pub fn place_prompt(
        &mut self,
        prompt: &multibot_whiteboard::Prompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.board || self.pin_hold().is_some() {
            return;
        }
        self.set_target(Some(prompt.at), cx);
        self.field.update(cx, |field, cx| field.focus(window, cx));
        if prompt.send {
            if let Some(why) = &self.hold {
                toast::failed(why.clone(), cx);
            } else if self.writing_down(cx) {
                toast::failed(WRITING_DOWN, cx);
            } else if self.can_send(cx) {
                self.send(window, cx);
            }
        }
    }

    /// Whether the user is writing something.
    pub fn busy(&self, cx: &App) -> bool {
        !self.text(cx).trim().is_empty() || !self.files.is_empty()
    }

    /// Keeps what is written, for when the user comes back to the thread.
    fn keep(&self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let text = self.text(cx).to_string();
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

    fn put_aside(&mut self, cx: &mut App) {
        let text = self.text(cx).to_string();
        let aside = Aside {
            restored: cx
                .default_global::<Asides>()
                .restored
                .remove(&self.thread)
                .is_some(),
            replied: self.replied.take(),
            edit: self.editing.take().map(|message| (message, text)),
            files: std::mem::take(&mut self.files),
        };
        if !aside.restored
            && aside.replied.is_none()
            && aside.edit.is_none()
            && aside.files.is_empty()
        {
            return;
        }
        let asides = &mut cx.default_global::<Asides>().saved;
        asides.insert(self.thread.clone(), aside);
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

    /// Writes what something else gives, never over what the user has there.
    pub fn offer(&mut self, words: Words, window: &mut Window, cx: &mut Context<Self>) {
        let name = &self.name;
        match words {
            _ if self.editing.is_some() => toast::failed(
                format!("You are editing a message in {name}. Send or cancel it first."),
                cx,
            ),
            Words::Message(_) if self.busy(cx) => {
                toast::failed(
                    format!("You have an unsent message in {name}. Send or clear it first."),
                    cx,
                );
            }
            Words::Message(words) => self.write(words, window, cx),
            Words::Start(start) => {
                let had = self.text(cx);
                let all = match had.trim() {
                    "" => start.to_string(),
                    had => format!("{start}\n\n{had}"),
                };
                self.write(all, window, cx);
                let end = start.len();
                self.field
                    .update(cx, |field, cx| field.set_selected_range(end..end, cx));
            }
        }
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
        self.stop_editing(window, cx);
        self.replied = Some(message);
        self.field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    /// Lets go of an edit, with what they are saying in it.
    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.unedited(window, cx);
        }
    }

    /// Back to the message the user was writing, and what waited for that.
    fn unedited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write(written(&self.thread, cx), window, cx);
        self.go_on(window, cx);
        self.take_back(window, cx);
    }

    pub fn edit(
        &mut self,
        message: Arc<Message>,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What they are saying goes to what they are writing, or with the edit
        // they leave for this one.
        if self.editing.is_none() {
            self.leave(cx);
        }
        self.editing = Some(message);
        self.go_on(window, cx);
        self.write(words.to_owned(), window, cx);
    }

    pub fn add_files(&mut self, picked: Vec<Picked>, cx: &mut Context<Self>) {
        let mut refused = Vec::new();
        for file in picked {
            match file.refused(&self.files, &self.thread) {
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

    /// Unsent messages keep their own mode, quote, comments and files.
    fn restore(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        let busy = !self.text(cx).is_empty()
            || !self.files.is_empty()
            || self.target(cx).is_some()
            || self.replied.is_some()
            || !comments::of(&self.thread, cx).is_empty();
        if self.editing.is_some() || busy && !manual || self.writing_down(cx) {
            return;
        }
        let instead = busy.then(|| Outgoing {
            recovered: false,
            board: self.board,
            board_at: self.target(cx),
            text: self.text(cx).to_string(),
            files: self.files.clone(),
            comments: comments::of(&self.thread, cx).to_vec(),
            replied: self.replied.clone(),
        });
        if let Some(back) = take_unsent(&self.thread, self.board, manual, instead, cx) {
            let view = cx.weak_entity();
            cx.default_global::<Asides>()
                .restored
                .insert(self.thread.clone(), view);
            self.write(back.text, window, cx);
            if back.board {
                self.set_target(back.board_at, cx);
            }
            self.files = back.files;
            self.replied = back.replied;
            comments::change(&self.thread, cx, |all| *all = back.comments);
            // Read this composer once its update is over. Its text, files
            // and quote must move out of the queue together, even on a swap.
            cx.defer(|cx| crate::kept::checkpoint(cx));
        }
    }

    pub fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        self.restore(false, window, cx);
        cx.notify();
        // An edit waits until they aren't writing.
        if !self.busy(cx)
            && self.target(cx).is_none()
            && self.replied.is_none()
            && let Some((message, text)) = take_unedited(&self.thread, cx)
        {
            self.edit(message, &text, window, cx);
        }
    }

    fn send_hold(&self, cx: &App) -> Option<SharedString> {
        self.hold.clone().or_else(|| {
            self.grid_hold
                .as_ref()
                .filter(|_| {
                    self.target(cx).is_some()
                        || self
                            .editing
                            .as_ref()
                            .is_some_and(|message| message.board_at.is_some())
                })
                .cloned()
        })
    }

    fn can_send(&self, cx: &App) -> bool {
        self.send_hold(cx).is_none()
            && !self.writing_down(cx)
            && (!self.text(cx).trim().is_empty()
                || self.editing.is_none()
                    && (!self.files.is_empty() || !comments::of(&self.thread, cx).is_empty()))
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        // The last of what they said is written down before it can go.
        self.stop_dictating(cx);
        if self.writing_down(cx) {
            return;
        }
        let text = self.text(cx).trim().to_owned();
        if let Some(message) = self.editing.take() {
            sending::edit(self.thread.clone(), message, text, cx);
            return self.unedited(window, cx);
        }
        let recovered = cx
            .default_global::<Asides>()
            .restored
            .remove(&self.thread)
            .is_some();
        let outgoing = Outgoing {
            recovered,
            board: self.board,
            board_at: self.target(cx),
            text,
            files: std::mem::take(&mut self.files),
            comments: comments::change(&self.thread, cx, std::mem::take),
            replied: self.replied.take(),
        };
        // Chat uses this field too, but only a board prompt consumes the pin.
        if outgoing.board_at.is_some() {
            self.set_target(None, cx);
        }
        self.write("", window, cx);
        cx.emit(ComposerEvent::Send(outgoing));
        self.take_back(window, cx);
    }

    fn chip(
        &self,
        id: SharedString,
        name: SharedString,
        detail: SharedString,
        file: Option<&Picked>,
        cx: &mut Context<Self>,
        remove: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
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
                    .icon(icon(IconName::X).size(px(12.)))
                    .size(px(18.))
                    .rounded(px(9.))
                    .tooltip("Remove")
                    .on_click(cx.listener(move |this, _, window, cx| remove(this, window, cx))),
            )
            .into_any_element()
    }

    fn chips(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut chips = Vec::new();
        if let Some(at) = self.target(cx) {
            chips.push(
                h_flex()
                    .px(px(6.))
                    .gap(px(5.))
                    .text_color(cx.palette().link)
                    .text_size(px(13.))
                    .child(icon(IconName::MapPin))
                    .child(multibot_whiteboard::address(at))
                    .child(
                        icon_button("unpin", IconName::X, "Remove location")
                            .size(px(20.))
                            .rounded_full()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.unpin(cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        if sending::sending(cx)
            .read(cx)
            .unsent(&self.thread, self.board)
        {
            let why = if self.editing.is_some() {
                Some("Finish editing this message first.")
            } else if self.writing_down(cx) {
                Some("Wait for dictation to finish.")
            } else {
                None
            };
            chips.push(
                quiet_button("restore-unsent", "Restore unsent message")
                    .on_click(cx.listener(|this, _, window, cx| this.restore(true, window, cx)))
                    .held(why.map(SharedString::from))
                    .into_any_element(),
            );
        }
        if let Some(message) = self.editing.as_ref().or(self.replied.as_ref()) {
            let name = if self.editing.is_some() {
                "Editing".into()
            } else if message.mine() {
                "Replying to yourself".into()
            } else {
                let from = message.from.as_ref().map(|from| from.name.clone());
                let name = from.unwrap_or_else(|| self.name.to_string());
                format!("Replying to {name}").into()
            };
            let detail = excerpt_of(message);
            chips.push(self.chip(
                "draft".into(),
                name,
                detail.into(),
                None,
                cx,
                |this, window, cx| {
                    if this.editing.is_some() {
                        this.stop_editing(window, cx);
                    } else {
                        this.replied = None;
                    }
                    cx.notify();
                },
            ));
        }
        for (index, comment) in comments::of(&self.thread, cx).to_vec().iter().enumerate() {
            chips.push(self.chip(
                format!("comment-{index}").into(),
                comment.on.clone().into(),
                excerpt(&comment.text).into(),
                None,
                cx,
                move |this, _, cx| {
                    comments::change(&this.thread, cx, |all| all.remove(index));
                },
            ));
        }
        for (index, file) in self.files.iter().enumerate() {
            chips.push(self.chip(
                format!("file-{index}").into(),
                file.name.clone(),
                bytes(file.size).into(),
                Some(file),
                cx,
                move |this, _, cx| {
                    this.files.remove(index);
                    cx.emit(ComposerEvent::Changed);
                    cx.notify();
                },
            ));
        }
        chips
    }

    fn pin_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let why = self.pin_hold();
        div()
            .id("drag-prompt")
            .when(why.is_none(), |grip| {
                grip.cursor_grab().on_drag(
                    multibot_whiteboard::DragPrompt(self.thread.clone()),
                    |_, _, _, cx| cx.new(|_| gpui::Empty),
                )
            })
            .child(
                icon_button(
                    "place-prompt",
                    IconName::MapPin,
                    if self.can_send(cx) {
                        "Pick a spot or drag this draft onto the board to send it"
                    } else {
                        "Pick a spot or drag the pin onto the board to write there"
                    },
                )
                .size(px(30.))
                .rounded_full()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Aim)))
                .held(why),
            )
    }

    /// What ends the pill, the last of them filled: stop while the bot is at
    /// work, send once something is written, or else what a voice chat takes.
    fn actions(&self, cx: &mut Context<Self>) -> impl Iterator<Item = Button> + use<> {
        let quiet = !self.working
            && self.editing.is_none()
            && self.send_hold(cx).is_none()
            && !self.writing_down(cx)
            && !self.can_send(cx);
        let hang_up = self.chat().is_some().then(|| self.hang_up(cx));
        let start = if quiet { self.start_chat(cx) } else { None };
        let buttons = match (hang_up, start) {
            (Some(hang_up), _) if quiet => vec![hang_up.danger()],
            (None, Some(start)) => vec![start.primary()],
            (hang_up, _) => {
                let red = cx.palette().red;
                let hang_up = hang_up.map(|button| button.text_color(red));
                hang_up.into_iter().chain([self.stop_or_send(cx)]).collect()
            }
        };
        let round = |button: Button| button.size(px(30.)).rounded(px(15.));
        buttons.into_iter().map(round)
    }

    fn stop_or_send(&self, cx: &mut Context<Self>) -> Button {
        let can_send = self.can_send(cx);
        if self.working && !can_send && !self.writing_down(cx) {
            return Button::new("stop")
                .primary()
                .icon(icon(IconName::Square).size(px(12.)))
                .tooltip(format!("Stop {}", self.name))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Stop)));
        }
        let hold = || match self.send_hold(cx) {
            Some(hold) => hold,
            None if self.writing_down(cx) => WRITING_DOWN.into(),
            None => "Write something first".into(),
        };
        Button::new("send")
            .primary()
            .icon(icon(IconName::ArrowUp))
            .tooltip("Send")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            .held((!can_send).then(hold))
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chips = self.chips(cx);
        let this = cx.entity().downgrade();
        let colors = cx.palette();
        v_flex()
            .id("composer")
            .on_action(cx.listener(|this, _: &Dictate, window, cx| {
                this.press_dictation(window, cx);
            }))
            // macOS says nothing of a key let go while Command is down, so
            // letting go of either ends it.
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == "d" {
                    this.release_dictation(cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                if !event.modifiers.secondary(cx) {
                    this.release_dictation(cx);
                }
            }))
            .w_full()
            .when(self.board, |field| field.max_w(px(712.)))
            .when(!self.board, |field| field.max_w(px(760.)).px(px(24.)))
            .mx_auto()
            .pb(px(10.))
            .child(
                v_flex()
                    .when(self.board, |field| field.occlude())
                    .p(px(6.))
                    .gap(px(8.))
                    .rounded(px(22.))
                    .bg(colors.field)
                    .border_1()
                    .border_color(colors.field_border)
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
                            .gap(px(2.))
                            .child(
                                icon_button("attach", IconName::Plus, "Attach files")
                                    .size(px(30.))
                                    .rounded(px(15.))
                                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
                            )
                            .when(self.board && !self.starts, |row| {
                                row.child(self.pin_button(cx))
                            })
                            .child(
                                Textarea::new(&self.field)
                                    .appearance(false)
                                    .aria_label(self.hint(cx))
                                    .flex_1()
                                    .min_w_0()
                                    .xsmall()
                                    .py(px(5.))
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .on_paste(move |item, _, cx| {
                                        this.update(cx, |this, cx| this.paste(item, cx))
                                            .unwrap_or(false)
                                    }),
                            )
                            .child(self.microphone(cx))
                            .children(self.actions(cx)),
                    ),
            )
    }
}
