//! The files in the threads' folders on this computer: a server's own, or a
//! copy read from the server that has it.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{App, AppContext as _, Entity, Global, PathPromptOptions, SharedString, Task};
use multibot_client::{connect::data_folder, protocol::feature_command};
use serde::Deserialize;
use serde_json::json;

use crate::{store, toast};

#[derive(Clone, Debug)]
pub enum Copy {
    Coming,
    Here(Arc<Path>),
    Failed,
}

/// Those asked for while the app is open, by thread, path and size, which a
/// file written again changes.
#[derive(Default)]
pub struct Copies(HashMap<(SharedString, String, u64), Copy>);

struct Handle(Entity<Copies>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let copies = cx.new(|_| Copies::default());
    cx.set_global(Handle(copies.clone()));
    // What couldn't be brought is asked for again once other servers can be
    // reached.
    let mut reached = HashSet::new();
    cx.observe(&store::store(cx), move |_, cx| {
        let now = reachable(cx);
        if now == reached {
            return;
        }
        reached = now;
        copies.update(cx, |copies, cx| {
            copies.0.retain(|_, copy| !matches!(copy, Copy::Failed));
            cx.notify();
        });
    })
    .detach();
    // One an app still holds open, as Windows won't remove, stays.
    cx.background_spawn(async {
        fs::remove_dir_all(folder()).ok();
    })
    .detach();
}

/// For views to observe.
pub fn copies(cx: &App) -> Entity<Copies> {
    cx.global::<Handle>().0.clone()
}

fn reachable(cx: &App) -> HashSet<String> {
    let state = store::state(cx).filter(|_| store::status(cx) == store::Status::Connected);
    let hosts = state.iter().flat_map(|state| &state.hosts);
    hosts
        .filter(|host| host.online)
        .map(|host| host.id.clone())
        .collect()
}

fn folder() -> PathBuf {
    data_folder().join("opened")
}

/// Where a file is on this computer, brought here first where it isn't.
pub fn bring(thread: &SharedString, path: &str, cx: &App) -> Task<Result<PathBuf>> {
    let local = store::ask::<Option<PathBuf>>("localPath", json!([&**thread, path]), cx);
    let (thread, path) = (thread.clone(), path.to_owned());
    cx.spawn(async move |cx| {
        if let Some(local) = local.await?
            && local.is_file()
        {
            return Ok(local);
        }
        let inside = Path::new(&path);
        if inside
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            bail!("{path} isn't in the thread's folder.");
        }
        let to = folder().join(&*thread).join(inside);
        fs::create_dir_all(to.parent().context("That file has no folder.")?)?;
        // It may be on its way more than once, as when it is shown and opened.
        let partial = to.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
        let mut file = fs::File::create(&partial)?;
        let mut at = 0;
        loop {
            #[derive(Deserialize)]
            struct Part {
                data: String,
                size: u64,
            }
            let part: Part = cx
                .update(|cx| {
                    let input = json!({ "path": path, "from": at });
                    store::call(feature_command("library", "read", Some(&thread), input), cx)
                })
                .await?;
            let written = cx.background_spawn(async move {
                let bytes = BASE64_STANDARD.decode(part.data)?;
                file.write_all(&bytes)?;
                anyhow::Ok((file, bytes.len() as u64))
            });
            let came;
            (file, came) = written.await?;
            at += came;
            if at >= part.size {
                break;
            }
            if came == 0 {
                bail!("{path} was cut short.");
            }
        }
        drop(file);
        fs::rename(&partial, &to)?;
        Ok(to)
    })
}

/// A file to show, brought here the first time it is asked for.
pub fn copy(thread: &SharedString, path: &str, size: u64, cx: &mut App) -> Copy {
    let key = (thread.clone(), path.to_owned(), size);
    let copies = copies(cx);
    if let Some(copy) = copies.read(cx).0.get(&key) {
        return copy.clone();
    }
    let brought = bring(thread, path, cx);
    copies.update(cx, |copies, cx| {
        copies.0.insert(key.clone(), Copy::Coming);
        cx.spawn(async move |this, cx| {
            let copy = match brought.await {
                Ok(path) => Copy::Here(path.into()),
                Err(_) => Copy::Failed,
            };
            this.update(cx, |copies, cx| {
                copies.0.insert(key, copy);
                cx.notify();
            })
            .ok();
        })
        .detach();
    });
    Copy::Coming
}

/// Opens a file with the system's own app for it.
pub fn open_with_system(thread: &SharedString, path: &str, cx: &mut App) {
    let brought = bring(thread, path, cx);
    cx.spawn(async move |cx| {
        let brought = brought.await;
        cx.update(|cx| match brought {
            Ok(path) => cx.open_with_system(&path),
            Err(error) => toast::error(&error, cx),
        });
    })
    .detach();
}

/// Has the user pick where copies go: one file under a name, several in a
/// folder.
pub fn save(thread: &SharedString, paths: Vec<String>, cx: &mut App) {
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let downloads = dirs::download_dir().unwrap_or_default();
    let several = paths.len() > 1;
    let folder = several.then(|| {
        cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save here".into()),
        })
    });
    let single = (!several).then(|| {
        cx.prompt_for_new_path(&downloads, paths.first().map(|path| name(path)).as_deref())
    });
    let brought: Vec<_> = paths
        .iter()
        .map(|path| (name(path), bring(thread, path, cx)))
        .collect();
    cx.spawn(async move |cx| {
        let saved: Result<()> = async {
            let folder = match folder {
                Some(asked) => asked.await??.and_then(|picked| picked.into_iter().next()),
                None => None,
            };
            let single = match single {
                Some(asked) => asked.await??,
                None => None,
            };
            for (name, brought) in brought {
                let to = match (&folder, &single) {
                    (Some(folder), _) => folder.join(name),
                    (_, Some(path)) => path.clone(),
                    _ => return Ok(()),
                };
                fs::copy(brought.await?, to)?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = saved {
            cx.update(|cx| toast::error(&error, cx));
        }
    })
    .detach();
}
