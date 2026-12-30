#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attention;
mod avatar;
#[cfg(feature = "capture")]
mod capture;
mod cards;
mod comments;
mod composer;
mod conversation;
mod details;
mod files;
mod flags;
mod icons;
mod kept;
mod library;
mod links;
#[cfg(target_os = "macos")]
mod menus;
mod nav;
mod notifications;
mod pages;
mod plugins;
mod routines;
mod screens;
mod search;
mod sending;
mod settings;
mod shortcuts;
mod sidebar;
mod speaking;
mod starting;
mod store;
mod talk;
mod team;
mod theme;
mod time;
mod toast;
mod typeset;
mod ui;
mod updates;
mod whiteboard;
mod window;
mod words;

use std::borrow::Cow;

use futures::{StreamExt as _, channel::mpsc, stream::select};
use gpui::{
    App, AppContext as _, AssetSource, Bounds, SharedString, Styled as _, Task, WindowBounds,
    WindowHandle, WindowOptions, point, px, size,
};
use gpui_component::{Root, TitleBar};
use gpui_kit_assets::AllAssets;
use multibot_client::{
    connect::data_folder,
    io,
    single::{Claim, claim},
};
use serde_json::json;

use crate::{
    kept::kept,
    shortcuts::{CheckForUpdates, Quit, ReportProblem, RestartToUpdate},
    toast::MainWindow,
    window::MainView,
};

/// Where the user tells of a problem.
pub const REPORT: &str = "https://logs.wrkrsh.com/report/multibots";

/// The icons, and what else the window draws.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

/// Opens the window; one that isn't `shown` is only drawn for a picture.
fn open_window(shown: bool, cx: &mut App) -> Task<anyhow::Result<WindowHandle<Root>>> {
    let bounds = kept(cx)
        .window
        .map(|[x, y, width, height]| Bounds::new(point(px(x), px(y)), size(px(width), px(height))));
    let bounds = bounds.unwrap_or_else(|| Bounds::centered(None, size(px(1320.), px(860.)), cx));
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some("Multibot".into());
    titlebar.traffic_light_position = Some(point(px(16.), px(17.)));
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(900.), px(560.))),
            app_id: Some("com.multibots".into()),
            titlebar: Some(titlebar),
            show: shown,
            focus: shown,
            ..TitleBar::window_options()
        },
        |window, cx| {
            theme::set(window.appearance(), cx);
            let view = cx.new(|cx| MainView::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx).text_size(theme::TEXT))
        },
    );
    cx.spawn(async move |cx| {
        let window = opening.await?;
        cx.update(|cx| cx.set_global(MainWindow(Some(window))));
        Ok(window)
    })
}

#[cfg(feature = "capture")]
fn open_hidden(cx: &mut App) -> Task<anyhow::Result<WindowHandle<Root>>> {
    open_window(false, cx)
}

pub fn open(cx: &mut App) {
    cx.set_global(MainWindow(None));
    let opening = open_window(true, cx);
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok(_) => cx.activate(true),
            Err(error) => {
                client_log::critical(
                    "window",
                    "The window couldn't open.",
                    json!({ "error": format!("{error:#}") }),
                );
                client_log::flush();
                cx.quit();
            }
        });
    })
    .detach();
}

/// What later starts of the app are opened with, or none when another is this
/// data folder's window, which was told what this one was opened with.
fn only(link: Option<&str>) -> Option<mpsc::UnboundedReceiver<String>> {
    match io().block_on(claim(&data_folder(), link.unwrap_or_default())) {
        Ok(Claim::First(heard)) => Some(heard),
        Ok(Claim::Told) => None,
        // Two windows are better than none.
        Err(_) => Some(mpsc::unbounded().1),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "render-whiteboard") {
        if let Err(error) = whiteboard::render() {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(feature = "capture")]
    let pictures = args.first().is_some_and(|arg| arg == "capture");
    #[cfg(not(feature = "capture"))]
    let pictures = false;
    let link = args.iter().find(|arg| links::is_link(arg)).cloned();
    let heard = if pictures {
        mpsc::unbounded().1
    } else if let Some(heard) = only(link.as_deref()) {
        heard
    } else {
        return;
    };
    client_log::init(client_log::Options {
        product: "multibots",
        version: updates::VERSION,
        process: "app",
        directory: client_log::directory("Multibots"),
        file: "multibots.jsonl",
        export: &["*.jsonl"],
        startup: client_log::Fields::new(),
    });
    let app = gpui_platform::application().with_assets(Assets);
    let (opened, opening) = mpsc::unbounded();
    app.on_open_urls(move |links| {
        for link in links {
            opened.unbounded_send(link).ok();
        }
    });
    app.on_reopen(links::show);
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        theme::load(cx);
        theme::set(cx.window_appearance(), cx);
        kept::init(cx);
        store::init(cx);
        whiteboard::init(cx);
        files::init(cx);
        comments::init(cx);
        sending::init(cx);
        nav::init(cx);
        shortcuts::init(cx);
        links::init(cx);
        updates::init(cx);
        team::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &CheckForUpdates, cx| updates::check(cx));
        cx.on_action(|_: &RestartToUpdate, cx| updates::install(cx));
        cx.on_action(|_: &ReportProblem, cx| cx.open_url(REPORT));
        #[cfg(feature = "capture")]
        if pictures {
            capture::run(&args[1..], cx);
            return;
        }
        cx.set_app_identity("com.multibots", "Multibot");
        notifications::init(cx);
        #[cfg(target_os = "macos")]
        menus::init(cx);
        links::register(cx);
        open(cx);
        let mut asked = select(heard, opening);
        cx.spawn(async move |cx| {
            while let Some(link) = asked.next().await {
                cx.update(|cx| {
                    links::show(cx);
                    links::open(&link, cx);
                });
            }
        })
        .detach();
        if let Some(link) = link {
            links::open(&link, cx);
        }
    });
}
