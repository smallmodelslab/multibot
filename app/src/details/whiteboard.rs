//! The whiteboard a thread's bot and the user both draw on, kept by the
//! thread's server: a picture of it, which opens it over the whole window to
//! draw on.

use std::{
    collections::{HashMap, HashSet},
    io::{self, Cursor, Read as _},
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, Global, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task, Window,
    div, img, prelude::FluentBuilder as _, px, transparent_black, white,
};
use gpui_component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex, v_flex,
};
use multibot_client::protocol::command;
use multibot_whiteboard::{BoardFile, Element, Whiteboard, files_used, merge_elements, render_png};
use serde::Deserialize;
use serde_json::{Value, json};

use super::WIDTH;
use crate::{
    store::{self, Key},
    theme::ActivePalette as _,
    toast,
    ui::{Held as _, IconName, icon, main_button},
    window::STRIP,
};

/// How long a change waits to be sent again.
const RETRY: Duration = Duration::from_secs(5);
/// How long after a change the picture is drawn again.
const REDRAW: Duration = Duration::from_millis(300);
const TALL: f32 = 182.;

/// The space kept around the open board below the window's top strip.
const SIDE: f32 = 40.;
const BOTTOM: f32 = 24.;

/// A board as its server keeps it, with the ids of its images' files.
#[derive(Deserialize)]
struct Kept {
    elements: Vec<Element>,
    files: Vec<String>,
}

/// An image's file as the servers give it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeptFile {
    id: String,
    mime_type: String,
    url: String,
}

impl From<KeptFile> for BoardFile {
    fn from(file: KeptFile) -> Self {
        Self {
            id: file.id,
            mime_type: file.mime_type,
            data_url: file.url,
        }
    }
}

/// What this window changed on a board, kept until its server takes it and
/// sent again a moment after it fails, as when it is out of reach for a while.
#[derive(Default)]
struct Outbox {
    elements: HashMap<String, Element>,
    files: HashMap<String, BoardFile>,
    failing: bool,
    retry: Option<Task<()>>,
}

/// Every board's, by its thread, with the images' files read before, each only
/// once.
#[derive(Default)]
struct Boards {
    outboxes: HashMap<SharedString, Outbox>,
    files: HashMap<(SharedString, String), BoardFile>,
}

impl Global for Boards {}

fn save(thread: &SharedString, elements: Vec<Element>, files: Vec<BoardFile>, cx: &mut App) {
    let boards = cx.default_global::<Boards>();
    let outbox = boards.outboxes.entry(thread.clone()).or_default();
    for element in elements {
        outbox.elements.insert(element.id.clone(), element);
    }
    for file in files {
        let known = (thread.clone(), file.id.clone());
        boards.files.insert(known, file.clone());
        outbox.files.insert(file.id.clone(), file);
    }
    deliver(thread, cx);
}

fn deliver(thread: &SharedString, cx: &mut App) {
    let boards = cx.default_global::<Boards>();
    let Some(outbox) = boards
        .outboxes
        .get(thread)
        .filter(|outbox| outbox.retry.is_none())
    else {
        return;
    };
    let elements: Vec<_> = outbox.elements.values().cloned().collect();
    let files: Vec<_> = outbox.files.values().cloned().collect();
    let of = &**thread;
    let mut sent = Vec::new();
    for file in files {
        let set = json!({ "threadId": of, "file": file });
        let added = store::call::<Value>(command("whiteboard.addFile", set), cx);
        sent.push((added, vec![], Some(file.id)));
    }
    if !elements.is_empty() {
        let set = json!({ "threadId": of, "elements": elements });
        let saved = store::call::<Value>(command("whiteboard.save", set), cx);
        sent.push((saved, elements, None));
    }
    // All at once, so all of it leaves before a closing window goes.
    for (sent, elements, file) in sent {
        let thread = thread.clone();
        cx.spawn(async move |cx| {
            let sent = sent.await;
            cx.update(|cx| match sent {
                Ok(_) => took(&thread, &elements, file, cx),
                Err(error) => failed(thread, &error, cx),
            });
        })
        .detach();
    }
}

/// Lets go of what a server took, but for what was changed again meanwhile.
fn took(thread: &SharedString, elements: &[Element], file: Option<String>, cx: &mut App) {
    let boards = cx.default_global::<Boards>();
    let Some(outbox) = boards.outboxes.get_mut(thread) else {
        return;
    };
    for element in elements {
        if outbox.elements.get(&element.id) == Some(element) {
            outbox.elements.remove(&element.id);
        }
    }
    if let Some(file) = file {
        outbox.files.remove(&file);
    }
    if outbox.elements.is_empty() && outbox.files.is_empty() {
        boards.outboxes.remove(thread);
    }
}

fn failed(thread: SharedString, error: &anyhow::Error, cx: &mut App) {
    let again = cx.spawn({
        let thread = thread.clone();
        async move |cx| {
            cx.background_executor().timer(RETRY).await;
            cx.update(|cx| {
                let boards = cx.default_global::<Boards>();
                if let Some(outbox) = boards.outboxes.get_mut(&thread)
                    && let Some(this) = outbox.retry.take()
                {
                    this.detach();
                }
                deliver(&thread, cx);
            });
        }
    });
    let boards = cx.default_global::<Boards>();
    let Some(outbox) = boards.outboxes.get_mut(&thread) else {
        return;
    };
    if outbox.retry.is_some() {
        return;
    }
    outbox.retry = Some(again);
    if !std::mem::replace(&mut outbox.failing, true) {
        toast::error(error, cx);
    }
}

/// A thread's board as its server keeps it, with what this window changed that
/// it has yet to take.
struct Board {
    thread: SharedString,
    kept: Option<Arc<Kept>>,
    elements: Vec<Element>,
    /// Its images' files being read.
    reading: HashSet<String>,
    _subscription: Subscription,
}

impl Board {
    fn new(thread: SharedString, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            thread,
            kept: None,
            elements: Vec::new(),
            reading: HashSet::new(),
            _subscription: cx.observe(&store::store(cx), |this, _, cx| this.take(cx)),
        };
        this.take(cx);
        this
    }

    fn take(&mut self, cx: &mut Context<Self>) {
        let Some(kept) = store::read::<Kept>(&Key::Whiteboard(self.thread.clone()), cx) else {
            return;
        };
        if self
            .kept
            .as_ref()
            .is_some_and(|had| Arc::ptr_eq(had, &kept))
        {
            return;
        }
        let boards = cx.default_global::<Boards>();
        let unsent = boards.outboxes.get(&self.thread);
        let unsent = unsent.map(|outbox| outbox.elements.values().cloned());
        self.elements = merge_elements(&kept.elements, unsent.into_iter().flatten());
        for id in &kept.files {
            let known = (self.thread.clone(), id.clone());
            if cx.default_global::<Boards>().files.contains_key(&known)
                || !self.reading.insert(id.clone())
            {
                continue;
            }
            let ask = json!({ "threadId": &*self.thread, "id": id });
            let read = store::call::<KeptFile>(command("whiteboard.file", ask), cx);
            cx.spawn(async move |this, cx| {
                let read = read.await;
                this.update(cx, |this, cx| {
                    this.reading.remove(&known.1);
                    // It may be gone since it was listed.
                    if let Ok(file) = read {
                        cx.default_global::<Boards>()
                            .files
                            .insert(known, file.into());
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        self.kept = Some(kept);
        cx.notify();
    }

    /// Its images' files read so far.
    fn files(&self, cx: &App) -> Vec<BoardFile> {
        let Some(boards) = cx.try_global::<Boards>() else {
            return Vec::new();
        };
        files_used(&self.elements)
            .into_iter()
            .filter_map(|id| boards.files.get(&(self.thread.clone(), id)).cloned())
            .collect()
    }
}

/// A board as small as its picture is shown, for screens of twice the pixels.
fn picture(elements: &[Element], files: &[BoardFile]) -> Result<Vec<u8>> {
    let drawn = image::load_from_memory(&render_png(elements, files)?)?;
    let (wide, tall) = ((2. * WIDTH) as u32, (2. * TALL) as u32);
    let mut small = Cursor::new(Vec::new());
    drawn
        .resize(wide, tall, image::imageops::FilterType::Triangle)
        .write_to(&mut small, image::ImageFormat::Png)?;
    Ok(small.into_inner())
}

/// Its picture in the thread's details, which opens it.
pub struct Preview {
    board: Entity<Board>,
    picture: Option<Arc<Image>>,
    drawing: Option<Task<()>>,
    _subscription: Subscription,
}

impl Preview {
    pub fn new(thread: SharedString, cx: &mut Context<Self>) -> Self {
        let board = cx.new(|cx| Board::new(thread, cx));
        let mut this = Self {
            _subscription: cx.observe(&board, |this, _, cx| this.draw(cx)),
            board,
            picture: None,
            drawing: None,
        };
        this.draw(cx);
        this
    }

    fn draw(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let board = self.board.read(cx);
        if board.elements.iter().all(|element| element.is_deleted) {
            self.picture = None;
            self.drawing = None;
            return;
        }
        let (elements, files) = (board.elements.clone(), board.files(cx));
        let wait = self.picture.as_ref().map_or(Duration::ZERO, |_| REDRAW);
        self.drawing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let drawn = cx.background_spawn(async move { picture(&elements, &files) });
            let drawn = drawn.await;
            this.update(cx, |this, cx| {
                match drawn {
                    Ok(picture) => {
                        let picture = Arc::new(Image::from_bytes(ImageFormat::Png, picture));
                        if let Some(before) = this.picture.replace(picture) {
                            before.remove_asset(cx);
                        }
                    }
                    Err(error) => client_log::error(
                        "whiteboard",
                        "A whiteboard's picture couldn't be drawn.",
                        json!({ "error": format!("{error:#}") }),
                    ),
                }
                this.drawing = None;
                cx.notify();
            })
            .ok();
        }));
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let board = self.board.read(cx);
        let hold = board.kept.is_none().then(|| {
            store::failure(&Key::Whiteboard(board.thread.clone()), cx)
                .unwrap_or_else(|| "The whiteboard is loading".into())
        });
        let empty = self.picture.is_none();
        Button::new("whiteboard")
            .ghost()
            .w_full()
            .h(px(TALL))
            .px_0()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(if empty { colors.tint(0.05) } else { white() })
            .border_1()
            .border_color(colors.border)
            .accessibility_label("Open the whiteboard")
            .map(|button| match &self.picture {
                Some(picture) => button.child(
                    img(picture.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
                None if self.drawing.is_some() => button,
                None => button.child(
                    icon(IconName::Pencil)
                        .size(px(20.))
                        .text_color(colors.text_muted),
                ),
            })
            .on_click(cx.listener(|this, _, window, cx| open(this.board.clone(), window, cx)))
            .held(hold)
    }
}

/// The board over the window, following what the bot draws meanwhile.
struct Stage {
    view: Entity<Whiteboard>,
    _subscription: Subscription,
}

fn open(board: Entity<Board>, window: &mut Window, cx: &mut App) {
    let stage = cx.new(|cx| {
        let shown = board.read(cx);
        let (elements, files) = (shown.elements.clone(), shown.files(cx));
        let thread = shown.thread.clone();
        let changed = move |elements: Vec<Element>, files: Vec<BoardFile>, cx: &mut App| {
            save(&thread, elements, files, cx);
        };
        let view = cx.new(|cx| Whiteboard::new(elements, files, changed, window, cx));
        let following = cx.observe(&board, |this: &mut Stage, board, cx| {
            let board = board.read(cx);
            let (elements, files) = (board.elements.clone(), board.files(cx));
            this.view
                .update(cx, |view, cx| view.receive(elements, files, cx));
        });
        Stage {
            view,
            _subscription: following,
        }
    });
    let focus = stage.read(cx).view.focus_handle(cx);
    window.open_dialog(cx, move |dialog, window, _| {
        let size = window.viewport_size();
        let stage = stage.clone();
        dialog
            .p_0()
            .bg(transparent_black())
            .border_0()
            .rounded(px(12.))
            .shadow(Vec::new())
            .close_button(false)
            .entrance(DialogEntrance::FadeSlide)
            .w(size.width - px(2. * SIDE))
            .h(size.height - STRIP - px(BOTTOM))
            .margin_top(STRIP)
            .on_ok(|_, _, _| false)
            .content(move |content, _, _| content.size_full().child(stage.clone()))
    });
    // Its keys work at once.
    focus.focus(window, cx);
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        v_flex()
            .size_full()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(px(12.))
                    .shadow_lg()
                    .child(self.view.clone()),
            )
            .child(
                // The room around the button is the backdrop's.
                h_flex()
                    .id("beside")
                    .pt(px(20.))
                    .justify_center()
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .child(
                        div()
                            .id("bar")
                            .p(px(6.))
                            .rounded(px(14.))
                            .bg(colors.float)
                            .shadow_md()
                            .occlude()
                            .child(
                                main_button("done", "Done")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            ),
                    ),
            )
    }
}

/// Draws a board given on stdin, `{ elements, files }`, as a PNG in base64 on
/// stdout: how a bot sees its board with no window open.
pub fn render() -> Result<()> {
    #[derive(Deserialize)]
    struct Scene {
        elements: Vec<Element>,
        files: Vec<KeptFile>,
    }
    let mut given = Vec::new();
    io::stdin().read_to_end(&mut given)?;
    let scene: Scene = serde_json::from_slice(&given)?;
    let files: Vec<_> = scene.files.into_iter().map(Into::into).collect();
    let png = render_png(&scene.elements, &files)?;
    println!("{}", BASE64_STANDARD.encode(png));
    Ok(())
}
