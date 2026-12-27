//! Opens Office files, each in a window of its own:
//!
//! `cargo run -p multibot-office --example open -- report.docx`
//!
//! With `--out <folder>` it saves pictures of them instead, of the pages or
//! sheets in `--pages 1,4` or the first, and in the dark with `--dark`.

use std::{path::PathBuf, time::Duration};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, QuitMode, WindowBounds,
    WindowOptions, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use multibot_office::{Pages, Sheet};

struct Options {
    files: Vec<PathBuf>,
    out: Option<PathBuf>,
    pages: Vec<usize>,
    is_dark: bool,
    size: (f32, f32),
}

fn options() -> Options {
    let mut options = Options {
        files: Vec::new(),
        out: None,
        pages: vec![1],
        is_dark: false,
        size: (1000., 760.),
    };
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut next = || arguments.next().unwrap_or_default();
        match argument.as_str() {
            "--dark" => options.is_dark = true,
            "--out" => options.out = Some(next().into()),
            "--pages" => {
                options.pages = next().split(',').filter_map(|it| it.parse().ok()).collect();
            }
            "--size" => {
                if let Some((w, h)) = next().split_once('x') {
                    options.size = (w.parse().unwrap_or(1000.), h.parse().unwrap_or(760.));
                }
            }
            _ => options.files.push(argument.into()),
        }
    }
    options
}

fn main() {
    let options = options();
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            if options.out.is_some() {
                cx.set_quit_mode(QuitMode::Explicit);
            }
            let mode = if options.is_dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            Theme::change(mode, None, cx);
            cx.spawn(async move |cx| {
                for file in &options.files {
                    let shown = match show(file, &options, cx).await {
                        Ok(shown) => shown,
                        Err(error) => {
                            eprintln!("{}: {error:#}", file.display());
                            continue;
                        }
                    };
                    if let Some(out) = &options.out
                        && let Err(error) = save(file, out, &options, shown, cx).await
                    {
                        eprintln!("{}: {error:#}", file.display());
                    }
                }
                if options.out.is_some() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

/// Runs the same on either view.
macro_rules! on {
    ($view:expr, $inner:ident => $run:expr) => {
        match $view {
            View::Pages($inner) => $run,
            View::Sheet($inner) => $run,
        }
    };
}

#[derive(Clone)]
enum View {
    Pages(Entity<Pages>),
    Sheet(Entity<Sheet>),
}

type Shown = (AnyWindowHandle, View);

async fn show(file: &PathBuf, options: &Options, cx: &mut AsyncApp) -> anyhow::Result<Shown> {
    let bytes = std::fs::read(file)?;
    let kind = file
        .extension()
        .map(|kind| kind.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let (sender, receiver) = futures::channel::oneshot::channel();
    let opening = cx.update(|cx| {
        let bounds = Bounds::centered(None, size(px(options.size.0), px(options.size.1)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: options.out.is_none(),
                focus: options.out.is_none(),
                ..WindowOptions::default()
            },
            move |window, cx| {
                let view = match kind.as_str() {
                    "csv" | "tsv" => {
                        let sign = (kind == "tsv").then_some('\t');
                        View::Sheet(cx.new(|cx| Sheet::delimited(bytes, sign, window, cx)))
                    }
                    "ods" => View::Sheet(cx.new(|cx| Sheet::workbook(bytes, window, cx))),
                    kind if kind.starts_with("xl") => {
                        View::Sheet(cx.new(|cx| Sheet::workbook(bytes, window, cx)))
                    }
                    kind if kind.starts_with("pp") || kind.starts_with("pot") => {
                        View::Pages(cx.new(|cx| Pages::slides(bytes, window, cx)))
                    }
                    _ => View::Pages(cx.new(|cx| Pages::word(bytes, window, cx))),
                };
                let _ = sender.send(view.clone());
                cx.new(|cx| on!(view, view => Root::new(view, window, cx)))
            },
        )
    });
    Ok((opening.await?.into(), receiver.await?))
}

async fn save(
    file: &std::path::Path,
    out: &std::path::Path,
    options: &Options,
    (window, view): Shown,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let clock = cx.background_executor().clone();
    let wait = |milliseconds| clock.timer(Duration::from_millis(milliseconds));
    let started = std::time::Instant::now();
    // One that isn't shown has no size until it is given one.
    cx.update_window(window, |_, window, _| {
        window.resize(size(px(options.size.0), px(options.size.1)));
    })?;
    while !cx.update(|cx| on!(&view, view => view.read(cx).is_ready())) {
        if started.elapsed() > Duration::from_secs(60) {
            anyhow::bail!("still reading after a minute");
        }
        wait(20).await;
    }
    let count = cx.update(|cx| on!(&view, view => view.read(cx).len()));
    println!(
        "{}: {count} pages or sheets in {:?}",
        file.display(),
        started.elapsed()
    );
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    for page in options.pages.iter().filter(|page| **page <= count.max(1)) {
        cx.update(|cx| {
            on!(&view, view => view.update(cx, |view, cx| view.go_to(page - 1, cx)));
        });
        // Pictures are painted as they come into sight.
        for _ in 0..3 {
            cx.update_window(window, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
            wait(250).await;
        }
        let picture = cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.render_to_image()
        })??;
        picture.save(out.join(format!("{name}-{page}.png")))?;
    }
    cx.update_window(window, |_, window, _| window.remove_window())?;
    Ok(())
}
