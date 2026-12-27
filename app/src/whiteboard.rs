//! The thread's shared workspace. Changes from the pen, the keyboard and
//! the model all go through the same versioned board.

mod document;
mod outbox;

pub use outbox::{init, listed, saved};

use std::{
    collections::HashSet,
    io::{self, Read as _},
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, canvas,
};
use gpui_component::v_flex;
use multibot_client::protocol::command;
use multibot_whiteboard::{BoardFile, Element, Whiteboard, files_used, render_png};
use serde::Deserialize;
use serde_json::json;

use crate::{
    store::{self, Key},
    ui,
};

/// How long a change waits to be sent again.
const RETRY: Duration = Duration::from_secs(5);

pub const REPL: &str = "whiteboard:repl";
pub const GRID: &str = "whiteboard:grid";

/// A pin must survive both the local runtime and the server writing this thread.
pub fn grid_hold(writer: Option<&str>, cx: &App) -> Option<SharedString> {
    let state = store::state(cx);
    let hosts = state.as_ref().map_or(&[][..], |s| s.hosts.as_slice());
    let Some(local) = hosts.iter().find(|host| host.this) else {
        return Some("Wait for Multibot to connect before pinning a prompt.".into());
    };
    if !local.can(GRID) {
        return Some(store::runtime_hint(cx).unwrap_or_else(|| {
            "Update the Multibot runtime on this computer to pin a prompt.".into()
        }));
    }
    if hosts
        .iter()
        .any(|host| Some(host.id.as_str()) == writer && !host.can(GRID))
    {
        return Some("Update Multibot on the server for this thread to pin a prompt.".into());
    }
    None
}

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

/// A thread's board as its server keeps it, with what this window changed that
/// it has yet to take.
struct Board {
    thread: SharedString,
    kept: Option<Arc<Kept>>,
    /// Loaded files live only in this board's editor, not in a global cache.
    requested: HashSet<String>,
    arrived: Vec<BoardFile>,
    _subscription: Subscription,
}

impl Board {
    fn new(thread: SharedString, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            thread,
            kept: None,
            requested: HashSet::new(),
            arrived: Vec::new(),
            _subscription: cx.observe(&store::store(cx), |this, _, cx| this.take(cx)),
        };
        this.take(cx);
        this
    }

    fn take(&mut self, cx: &mut Context<Self>) {
        let Some(kept) = store::read::<Kept>(&Key::Whiteboard(self.thread.clone()), cx) else {
            if store::failure(&Key::Whiteboard(self.thread.clone()), cx).is_some() {
                cx.notify();
            }
            return;
        };
        if self
            .kept
            .as_ref()
            .is_some_and(|had| Arc::ptr_eq(had, &kept))
        {
            return;
        }
        let used = files_used(&kept.elements);
        for id in &kept.files {
            if !used.contains(id) || !self.requested.insert(id.clone()) {
                continue;
            }
            let id = id.clone();
            let ask = command(
                "whiteboard.file",
                json!({ "threadId": &*self.thread, "id": id }),
            );
            cx.spawn(async move |this, cx| {
                loop {
                    let read = cx
                        .update(|cx| store::call::<KeptFile>(ask.clone(), cx))
                        .await;
                    if let Ok(file) = read {
                        this.update(cx, |this, cx| {
                            this.arrived.push(file.into());
                            cx.notify();
                        })
                        .ok();
                        break;
                    }
                    // An image may still be arriving from a paired computer.
                    cx.background_executor().timer(RETRY).await;
                    let needed = this.update(cx, |this, _| {
                        let needed = this.kept.as_ref().is_some_and(|kept| {
                            kept.files.contains(&id) && files_used(&kept.elements).contains(&id)
                        });
                        if !needed {
                            this.requested.remove(&id);
                        }
                        needed
                    });
                    if !matches!(needed, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        self.kept = Some(kept);
        cx.notify();
    }

    fn shown(&mut self, cx: &App) -> (Vec<Element>, Vec<BoardFile>) {
        let kept = self.kept.as_ref().map_or(&[][..], |kept| &kept.elements);
        let (elements, mut files) = outbox::shown(&self.thread, kept, cx);
        files.append(&mut self.arrived);
        (elements, files)
    }
}

/// Keep the viewport and undo history when switching back to chat.
pub struct Stage {
    board: Entity<Board>,
    pub view: Entity<Whiteboard>,
    _subscriptions: [Subscription; 3],
}

impl Stage {
    pub fn new(
        thread: SharedString,
        composer: Entity<crate::composer::Composer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let board = cx.new(|cx| Board::new(thread.clone(), cx));
        let (elements, files) = board.update(cx, |board, cx| board.shown(cx));
        let drawn = board.clone();
        let owner = thread.clone();
        let changed = move |elements: Vec<Element>, files: Vec<BoardFile>, cx: &mut App| {
            outbox::save(&thread, elements, files, cx);
            drawn.update(cx, |_, cx| cx.notify());
        };
        let field = composer.clone();
        let view = cx.new(|cx| {
            Whiteboard::new(elements, files, changed, window, cx)
                .with_title_bar(crate::window::STRIP)
                .with_prompts(owner, move |cx| field.read(cx).pin_hold())
        });
        outbox::follow(&view, cx);
        let documents = cx.subscribe_in(&view, window, |_, view, opened, window, cx| {
            document::edit(view.clone(), opened, window, cx);
        });
        let prompts = cx.subscribe_in(
            &view,
            window,
            move |_, _, prompt: &multibot_whiteboard::Prompt, window, cx| {
                composer.update(cx, |composer, cx| composer.place_prompt(prompt, window, cx));
            },
        );
        let following = cx.observe(&board, |this: &mut Stage, board, cx| {
            let (elements, files) = board.update(cx, |board, cx| board.shown(cx));
            this.view
                .update(cx, |view, cx| view.receive(elements, files, cx));
            cx.notify();
        });
        Self {
            board,
            view,
            _subscriptions: [following, documents, prompts],
        }
    }

    pub fn flush(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.finish(cx));
    }

    pub fn measure_prompt(&self, pinned: bool) -> impl IntoElement + use<> {
        let view = self.view.clone();
        canvas(
            move |bounds, _, cx| {
                let height = if pinned {
                    gpui::px(0.)
                } else {
                    bounds.size.height
                };
                view.update(cx, |view, cx| view.set_bottom_inset(height, cx));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let board = self.board.read(cx);
        let page = v_flex().size_full().justify_center().items_center();
        if board.kept.is_none() {
            let key = Key::Whiteboard(board.thread.clone());
            return match store::failure(&key, cx) {
                Some(error) => page.child(ui::failure(
                    "board-retry",
                    error,
                    move |_, cx| store::refresh(&key, cx),
                    cx,
                )),
                None => page.child(ui::muted("Opening board…", cx)),
            };
        }
        page.child(self.view.clone())
    }
}

/// Draws a board given on stdin, `{ elements, files }`, as a PNG in base64 on
/// stdout: how a bot sees its board with no window open.
pub fn render() -> Result<()> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Request {
        Document {
            typst: String,
        },
        Scene {
            elements: Vec<Element>,
            files: Vec<KeptFile>,
        },
    }
    let mut given = Vec::new();
    io::stdin().read_to_end(&mut given)?;
    match serde_json::from_slice(&given)? {
        Request::Document { typst } => {
            let page = crate::typeset::render(&typst)?;
            serde_json::to_writer(io::stdout().lock(), &page)?;
            println!();
        }
        Request::Scene { elements, files } => {
            let files: Vec<_> = files.into_iter().map(Into::into).collect();
            let png = render_png(&elements, &files)?;
            println!("{}", BASE64_STANDARD.encode(png));
        }
    }
    Ok(())
}
