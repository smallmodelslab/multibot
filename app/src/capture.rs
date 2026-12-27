//! Takes pictures of the window in a state a script brings it to: `multibot
//! capture <script> <folder>`, in builds with the `capture` feature. The window
//! is never shown, and no input reaches the screen or another app.
//!
//! A script has a step a line:
//!
//! ```text
//! size 1320 860        dark | light       wait <ms>
//! go <thread id>       pane settings | plugins | library
//! details [computer | library | details | knowledge]
//! click <x> <y>        right <x> <y>      move <x> <y>
//! drag <x> <y> <x> <y> scroll <x> <y> <down>
//! key <keystroke…>     type <text>
//! shot <name>
//! ```

use std::{path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, Window,
    WindowAppearance, point, px, size,
};

use crate::{
    nav::{self, Pane, Tab},
    store, theme,
};

struct Stage {
    window: AnyWindowHandle,
    folder: PathBuf,
}

impl Stage {
    fn with<R>(
        &self,
        cx: &mut AsyncApp,
        act: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> Result<R> {
        self.window.update(cx, |_, window, cx| act(window, cx))
    }

    /// The system asks nothing of a window that isn't shown, so each step
    /// draws it.
    async fn settle(&self, ms: u64, cx: &mut AsyncApp) -> Result<()> {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
        self.with(cx, |window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
    }

    async fn send(&self, input: PlatformInput, cx: &mut AsyncApp) -> Result<()> {
        self.with(cx, |window, cx| {
            window.dispatch_event(input, cx);
        })?;
        self.settle(20, cx).await
    }

    /// Presses a button at the first place, and lets go of it at the last.
    async fn press(&self, button: MouseButton, at: &[f32], cx: &mut AsyncApp) -> Result<()> {
        let places: Vec<_> = at
            .as_chunks()
            .0
            .iter()
            .map(|[x, y]| point(px(*x), px(*y)))
            .collect();
        let [first, .., last] = &[places.clone(), places].concat()[..] else {
            bail!("say where");
        };
        let moved = |position, pressed_button| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button,
                ..Default::default()
            })
        };
        self.send(moved(*first, None), cx).await?;
        self.send(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: *first,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        )
        .await?;
        if first != last {
            // The first starts a drag, the second moves it.
            for _ in 0..2 {
                self.send(moved(*last, Some(button)), cx).await?;
            }
        }
        self.send(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: *last,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        )
        .await
    }

    async fn step(&self, step: &str, cx: &mut AsyncApp) -> Result<()> {
        let (name, rest) = step.split_once(' ').unwrap_or((step, ""));
        let numbers: Vec<f32> = rest
            .split(' ')
            .filter_map(|number| number.parse().ok())
            .collect();
        match name {
            "wait" => self.settle(rest.parse()?, cx).await?,
            "size" => {
                self.with(cx, |window, _| {
                    window.resize(size(px(numbers[0]), px(numbers[1])));
                })?;
            }
            "dark" => cx.update(|cx| theme::set(WindowAppearance::Dark, cx)),
            "light" => cx.update(|cx| theme::set(WindowAppearance::Light, cx)),
            "go" => cx.update(|cx| nav::open_thread(rest.to_owned(), cx)),
            "pane" => {
                let pane = match rest {
                    "settings" => Pane::Settings,
                    "plugins" => Pane::Plugins,
                    _ => Pane::Library,
                };
                cx.update(|cx| nav::open_pane(pane, cx));
            }
            "details" => {
                let tab = match rest {
                    "library" => Tab::Library,
                    "settings" => Tab::Settings,
                    "knowledge" => Tab::Knowledge,
                    _ => Tab::Computer,
                };
                cx.update(|cx| nav::open_details(Some(tab), cx));
            }
            "click" | "drag" => self.press(MouseButton::Left, &numbers, cx).await?,
            "right" => self.press(MouseButton::Right, &numbers, cx).await?,
            "move" => {
                let position = point(px(numbers[0]), px(numbers[1]));
                let moved = MouseMoveEvent {
                    position,
                    ..Default::default()
                };
                self.send(PlatformInput::MouseMove(moved), cx).await?;
            }
            "scroll" => {
                let scrolled = ScrollEvent {
                    position: point(px(numbers[0]), px(numbers[1])),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-numbers[2]))),
                    ..Default::default()
                };
                self.send(PlatformInput::Scroll(scrolled), cx).await?;
            }
            "key" => {
                for key in rest.split(' ') {
                    let os = cx.update(|cx| cx.platform_info().os);
                    let key = Keystroke::parse_with_os(key, os)?;
                    self.with(cx, |window, cx| window.dispatch_keystroke(key, cx))?;
                    self.settle(20, cx).await?;
                }
            }
            "type" => {
                for letter in rest.chars() {
                    let key = Keystroke {
                        modifiers: Modifiers::default(),
                        key: if letter == ' ' {
                            "space".into()
                        } else {
                            letter.to_string()
                        },
                        key_char: Some(letter.to_string()),
                    };
                    self.with(cx, |window, cx| window.dispatch_keystroke(key, cx))?;
                }
            }
            "shot" => {
                // What the first draw measured, the second has.
                self.settle(50, cx).await?;
                self.settle(50, cx).await?;
                let picture = self.with(cx, |window, _| window.render_to_image())??;
                let file = self.folder.join(format!("{rest}.png"));
                picture.save(&file)?;
                println!("{}", file.display());
            }
            _ => bail!("no step is called that"),
        }
        self.settle(20, cx).await
    }
}

async fn perform(script: String, folder: PathBuf, cx: &mut AsyncApp) -> Result<()> {
    let window = cx.update(crate::open_hidden).await?.into();
    let stage = Stage { window, folder };
    // Pictures are of where things come to rest.
    cx.update(|cx| cx.set_reduce_motion(true));
    #[cfg(windows)]
    crate::pages::take_pictures();
    for _ in 0..300 {
        stage.settle(50, cx).await?;
        if cx.update(|cx| store::threads(cx).is_some()) {
            break;
        }
    }
    for step in script.lines().map(str::trim) {
        if !step.is_empty() && !step.starts_with('#') {
            stage
                .step(step, cx)
                .await
                .with_context(|| step.to_owned())?;
        }
    }
    Ok(())
}

/// Runs the script once the app is up, then ends.
pub fn run(args: &[String], cx: &mut App) {
    let read = || -> Result<(String, PathBuf)> {
        let [script, folder] = args else {
            bail!("multibot capture <script> <folder>");
        };
        anyhow::ensure!(
            std::env::var_os("MULTIBOTS_HOME").is_some(),
            "Set MULTIBOTS_HOME to a folder of the pictures' own."
        );
        std::fs::create_dir_all(folder)?;
        Ok((std::fs::read_to_string(script)?, folder.into()))
    };
    let asked = read();
    cx.spawn(async move |cx| {
        let done = async {
            let (script, folder) = asked?;
            perform(script, folder, cx).await
        }
        .await;
        if let Err(error) = &done {
            eprintln!("{error:#}");
        }
        std::process::exit(i32::from(done.is_err()));
    })
    .detach();
}
