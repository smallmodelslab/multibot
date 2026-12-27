//! The app's links, which another app, a browser or the system opens here:
//! `multibot://app/v1/prompt?id=<thread>&text=<words>` goes to a thread, with
//! what it says in the box for the user to send.

use gpui::{App, Global, SharedString};
use serde_json::json;
use url::Url;

use crate::{
    nav::{Words, go, nav, open_thread},
    store, talk, team,
    toast::{self, main_window},
};

/// The second is from when the app was Multibots.
const SCHEMES: [&str; 2] = ["multibot", "multibots"];
const LONGEST: usize = 20_000;

/// The newest link, until the threads are known.
#[derive(Default)]
struct Waiting(Option<(Url, Option<SharedString>)>);
impl Global for Waiting {}

pub fn is_link(text: &str) -> bool {
    SCHEMES.iter().any(|scheme| {
        text.strip_prefix(scheme)
            .is_some_and(|rest| rest.starts_with("://"))
    })
}

pub fn init(cx: &mut App) {
    cx.set_global(Waiting::default());
    cx.observe(&store::store(cx), |_, cx| deliver(cx)).detach();
}

/// Does what a link asks, in the window once it shows the threads.
pub fn open(link: &str, cx: &mut App) {
    let Ok(link) = Url::parse(link) else {
        return;
    };
    let last = nav(cx).read(cx).thread.clone();
    cx.set_global(Waiting(Some((link, last))));
    deliver(cx);
}

/// The same for a thread, as a page of the site's (`site/open`) that opens it
/// here, for where the app's own can't be clicked.
pub fn web_link(thread: &str) -> String {
    format!("https://multibots.ca/open/#id={thread}")
}

/// Brings the window to the front, opened again once it was closed.
pub fn show(cx: &mut App) {
    let Some(window) = main_window(cx) else {
        return;
    };
    cx.activate(true);
    cx.defer(move |cx| {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_err()
        {
            crate::open(cx);
        }
    });
}

fn deliver(cx: &mut App) {
    let Some((link, last)) = cx.global::<Waiting>().0.clone() else {
        return;
    };
    let said = |name: &str| {
        link.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let to = said("id");
    if store::threads(cx).is_none() {
        return;
    }
    if to.as_deref().or(last.as_deref()).is_some_and(team::is_chat) && team::teams(cx).is_none() {
        if store::failure(&team::key(), cx).is_some() {
            cx.set_global(Waiting::default());
            toast::failed(
                "Couldn't load your team chats. Open the link again when they're available.",
                cx,
            );
        }
        return;
    }
    cx.set_global(Waiting::default());
    if link.host_str() != Some("app") || link.path().trim_end_matches('/') != "/v1/prompt" {
        return toast::failed("This release of Multibot doesn't know that link.", cx);
    }
    let to = match to {
        Some(id) => talk::talk(&id, cx),
        None if last == nav(cx).read(cx).thread => talk::current(cx),
        None => last.as_deref().and_then(|id| talk::talk(id, cx)),
    };
    let Some(to) = to else {
        return toast::failed("That link's thread isn't one of yours, or was deleted.", cx);
    };
    open_thread(to.id.clone(), cx);
    let words: String = said("text")
        .unwrap_or_default()
        .chars()
        .take(LONGEST)
        .collect();
    let words = words.trim();
    if words.is_empty() {
        return;
    }
    let words = SharedString::from(words.to_owned());
    go(cx, |nav| nav.words = Some(Words::Message(words)));
}

/// Opens an address in the browser, or an email's in the mail app, and nothing
/// else: a bot may have written it.
pub fn browse(address: &str, cx: &App) {
    if ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| address.starts_with(scheme))
    {
        cx.open_url(address);
    }
}

/// Has the system open the links here. A Mac goes by the app's bundle, and an
/// installed Linux package by its desktop entry; an AppImage, which nothing
/// installs, has one of its own made.
pub fn register(cx: &App) {
    if !crate::updates::RELEASED {
        return;
    }
    cx.background_executor()
        .spawn(async {
            if let Err(error) = take() {
                client_log::error(
                    "links",
                    "The app's links can't open it.",
                    json!({ "error": format!("{error:#}") }),
                );
            }
        })
        .detach();
}

#[cfg(windows)]
fn take() -> anyhow::Result<()> {
    let app = std::env::current_exe()?;
    let app = app.display();
    for scheme in SCHEMES {
        let class = windows_registry::CURRENT_USER.create(format!(r"Software\Classes\{scheme}"))?;
        class.set_string("", "URL:Multibot")?;
        class.set_string("URL Protocol", "")?;
        class
            .create(r"shell\open\command")?
            .set_string("", format!("\"{app}\" \"%1\""))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn take() -> anyhow::Result<()> {
    use anyhow::Context as _;

    let Some(app) = std::env::var_os("APPIMAGE") else {
        return Ok(());
    };
    // As the desktop entry format writes a program's path: quoted, where four
    // characters take a backslash, then as a string, where each backslash is
    // two.
    let program: String = app
        .to_str()
        .context("The AppImage's path can't be written.")?
        .chars()
        .map(|letter| match letter {
            '%' => "%%".to_owned(),
            '\\' => r"\\\\".to_owned(),
            '"' | '`' | '$' => format!(r"\\{letter}"),
            _ => letter.to_string(),
        })
        .collect();
    let types = SCHEMES.map(|scheme| format!("x-scheme-handler/{scheme}"));
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Multibot\nExec=\"{program}\" %u\nMimeType={};\nNoDisplay=true\n",
        types.join(";")
    );
    let folder = dirs::data_dir()
        .context("There is no folder for the user's data.")?
        .join("applications");
    let name = "multibot-links.desktop";
    let file = folder.join(name);
    if std::fs::read_to_string(&file).is_ok_and(|had| had == entry) {
        return Ok(());
    }
    std::fs::create_dir_all(&folder)?;
    std::fs::write(&file, entry)?;
    let taken = std::process::Command::new("xdg-mime")
        .args(["default", name])
        .args(&types)
        .status();
    if !taken.as_ref().is_ok_and(std::process::ExitStatus::success) {
        // Tried again at the next start.
        std::fs::remove_file(file).ok();
        anyhow::bail!("xdg-mime didn't take them: {taken:?}");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn take() -> anyhow::Result<()> {
    Ok(())
}
