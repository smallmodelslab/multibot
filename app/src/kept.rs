//! What this window keeps across launches, in one small file: where the user
//! was, how wide the sidebar is, and what they wrote and haven't sent.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};
use multibot_client::connect::data_folder;
use multibot_live::Device;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{attention::Seen, updates::Channel};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Kept {
    pub sidebar_width: f32,
    pub sidebar_hidden: bool,
    pub thread: Option<String>,
    /// The one opened to start, which the servers don't have yet.
    pub starting: Option<String>,
    pub details: bool,
    /// Threads that open on their whiteboard.
    pub boards: HashSet<String>,
    /// What is written in a thread's composer, by the thread's id.
    pub written: HashMap<String, String>,
    /// How far each thread was seen, by its id.
    pub seen: HashMap<String, Seen>,
    pub flags: HashMap<String, bool>,
    pub channel: Option<Channel>,
    /// The one the user picked, none for the system's own.
    pub microphone: Option<Device>,
    /// The window's place and size: x, y, width and height.
    pub window: Option<[f32; 4]>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            sidebar_width: 280.,
            sidebar_hidden: false,
            thread: None,
            starting: None,
            details: false,
            boards: HashSet::new(),
            written: HashMap::new(),
            seen: HashMap::new(),
            flags: HashMap::new(),
            channel: None,
            microphone: None,
            window: None,
        }
    }
}

struct Keeper {
    kept: Kept,
    saving: Option<Task<()>>,
    // A draft checkpoint can overtake a delayed preferences write.
    // Only the latest queued snapshot may reach disk after it.
    pending: Arc<Mutex<Option<Kept>>>,
}
impl Global for Keeper {}

fn file() -> PathBuf {
    data_folder().join("window.json")
}

fn save(path: &Path, kept: &Kept) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension("json.part");
    fs::write(&partial, serde_json::to_vec(kept)?)?;
    fs::rename(partial, path)
}

fn report(result: std::io::Result<()>) {
    if let Err(error) = result {
        client_log::error(
            "window",
            "What the window keeps couldn't be saved.",
            json!({ "error": error.to_string() }),
        );
    }
}

pub fn init(cx: &mut App) {
    let kept = match fs::read(file()) {
        Ok(saved) => serde_json::from_slice(&saved).unwrap_or_else(|error| {
            client_log::error(
                "window",
                "What the window kept couldn't be read.",
                json!({ "error": error.to_string() }),
            );
            Kept::default()
        }),
        Err(_) => Kept::default(),
    };
    cx.set_global(Keeper {
        kept,
        saving: None,
        pending: Arc::default(),
    });
    cx.on_app_quit(|cx| {
        flush(cx);
        async {}
    })
    .detach();
}

pub fn kept(cx: &App) -> &Kept {
    &cx.global::<Keeper>().kept
}

pub fn flush(cx: &App) {
    let keeper = cx.global::<Keeper>();
    let mut pending = keeper.pending.lock().unwrap();
    *pending = None;
    report(save(&file(), &keeper.kept));
}

/// Changes what is kept, saved a moment later with what else changes until
/// then.
pub fn keep(cx: &mut App, change: impl FnOnce(&mut Kept)) {
    cx.update_global(|keeper: &mut Keeper, cx| {
        change(&mut keeper.kept);
        if keeper.saving.is_some() {
            return;
        }
        keeper.saving = Some(cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let pending = cx.update(|cx| {
                cx.update_global(|keeper: &mut Keeper, _| {
                    // Dropping our own task here cancels the write at the
                    // next await, leaving only a clean quit to save the mode.
                    if let Some(task) = keeper.saving.take() {
                        task.detach();
                    }
                    *keeper.pending.lock().unwrap() = Some(keeper.kept.clone());
                    keeper.pending.clone()
                })
            });
            cx.background_spawn(async move {
                let mut pending = pending.lock().unwrap();
                if let Some(kept) = pending.take() {
                    report(save(&file(), &kept));
                }
            })
            .await;
        }));
    });
}
