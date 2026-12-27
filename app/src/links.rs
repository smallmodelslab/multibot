//! The app's links, which another app, a browser or the system opens here:
//! `multibot://app/v1/prompt?id=<thread>&text=<words>` goes to a thread, with
//! what it says in the box for the user to send.

use gpui::{App, BorrowAppContext as _, Global, SharedString};
use serde_json::json;
use url::Url;

use crate::{
    kept::kept,
    nav::{go, open_thread},
    store, talk,
    toast::{self, main_window},
};

/// The second is from when the app was Multibots.
const SCHEMES: [&str; 2] = ["multibot", "multibots"];
const LONGEST: usize = 20_000;

/// The newest link, until the threads are known.
#[derive(Default)]
struct Waiting(Option<Url>);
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
    cx.set_global(Waiting(Some(link)));
    deliver(cx);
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
    if cx.global::<Waiting>().0.is_none() || store::threads(cx).is_none() {
        return;
    }
    let Some(link) = cx.update_global(|waiting: &mut Waiting, _| waiting.0.take()) else {
        return;
    };
    if link.host_str() != Some("app") || link.path().trim_end_matches('/') != "/v1/prompt" {
        return toast::failed("This release of Multibot doesn't know that link.", cx);
    }
    let said = |name: &str| {
        link.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let to = match said("id") {
        Some(id) => talk::talk(&id, cx),
        None => talk::current(cx),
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
    if kept(cx).written.contains_key(&*to.id) {
        return toast::failed(
            format!(
                "You have an unsent message in {}, so the link's text wasn't added.",
                to.name
            ),
            cx,
        );
    }
    let words = SharedString::from(words.to_owned());
    go(cx, |nav| nav.words = Some(words));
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
