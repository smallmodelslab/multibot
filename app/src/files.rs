//! The files in the threads' folders on this computer: a server's own, or a
//! copy read from the server that has it.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{ErrorKind, Write as _},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use gpui::{
    App, AppContext as _, Entity, Global, ImageSource, PathPromptOptions, SharedString, Task,
};
use multibot_client::{
    connect::data_folder,
    protocol::{command, feature_command},
};
use serde::Deserialize;
use serde_json::json;

use crate::{store, team, toast};

#[derive(Clone, Debug)]
pub enum Copy {
    Coming,
    Here(Arc<Path>),
    Failed,
}

/// A file as it was last written: its thread, path and when.
pub type Written = (SharedString, String, u64);

pub fn written(thread: &SharedString, path: &str, cx: &mut App) -> Written {
    let detail = store::thread(thread, cx);
    let file = detail
        .iter()
        .flat_map(|detail| &detail.files)
        .find(|file| file.path == path);
    let at = file.map_or(0, |file| file.modified_at.to_bits());
    (thread.clone(), path.to_owned(), at)
}

/// Those asked for while the app is open.
#[derive(Default)]
pub struct Copies(HashMap<Written, Copy>);

struct Handle(Entity<Copies>);
impl Global for Handle {}

pub fn init(cx: &mut App) {
    let copies = cx.new(|_| Copies::default());
    cx.set_global(Handle(copies.clone()));
    // What couldn't be brought is asked for again once other servers, or team
    // bots, can be reached.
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

fn reachable(cx: &mut App) -> HashSet<String> {
    let teams = team::teams(cx);
    let here = teams.iter().flat_map(|teams| &**teams);
    let here = here.filter(|team| !team.away);
    let state = store::state(cx).filter(|_| store::status(cx) == store::Status::Connected);
    let hosts = state.iter().flat_map(|state| &state.hosts);
    hosts
        .filter(|host| host.online)
        .map(|host| host.id.clone())
        .chain(here.map(|team| team.chat.id.clone()))
        .collect()
}

fn folder() -> PathBuf {
    data_folder().join("opened")
}

/// A file on its way here, which goes again unless it gets the name it is for.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        fs::remove_file(&self.0).ok();
    }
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
        let partial = Partial(to.with_extension(format!("{}.part", uuid::Uuid::new_v4())));
        if team::is_chat(&thread) {
            let read = command("file.read", json!({ "threadId": &*thread, "path": path }));
            let data: String = cx.update(|cx| store::call(read, cx)).await?;
            let written = cx.background_spawn(async move {
                fs::write(&partial.0, BASE64_STANDARD.decode(data)?)?;
                anyhow::Ok(fs::rename(&partial.0, &to).map(|()| to)?)
            });
            return written.await;
        }
        let mut file = fs::File::create(&partial.0)?;
        let (mut at, mut expected) = (0, None);
        loop {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Part {
                data: String,
                size: u64,
                modified_at: Option<f64>,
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
            let version = (part.size, part.modified_at);
            let size = part.size;
            if version != *expected.get_or_insert(version) || at > size || came == 0 && at < size {
                bail!("{path} changed while it was read. Try again.");
            }
            if at == size {
                break;
            }
        }
        drop(file);
        fs::rename(&partial.0, &to)?;
        Ok(to)
    })
}

/// A file to show, brought here the first time it is asked for.
pub fn copy(thread: &SharedString, path: &str, cx: &mut App) -> Copy {
    let key = written(thread, path, cx);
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
                // GPUI keeps a picture by its path alone.
                if let Copy::Here(path) = &copy {
                    ImageSource::from(path.clone()).remove_asset(cx);
                }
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

/// A new file in a folder under a name, or that with a number where there is
/// one already.
fn numbered(folder: &Path, name: &str) -> Result<PathBuf> {
    let (stem, kind) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let mut to = folder.join(name);
    let mut number = 1;
    loop {
        match fs::File::create_new(&to) {
            Ok(_) => return Ok(to),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                number += 1;
                to = folder.join(format!("{stem} ({number}){kind}"));
            }
            Err(error) => return Err(error.into()),
        }
    }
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
            if folder.is_none() && single.is_none() {
                return Ok(());
            }
            for (name, brought) in brought {
                let from = brought.await?;
                let to = match (&folder, &single) {
                    (Some(folder), _) => numbered(folder, &name)?,
                    (_, Some(path)) => path.clone(),
                    _ => return Ok(()),
                };
                fs::copy(from, to)?;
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
