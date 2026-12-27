//! Opens a board to draw on, with what a file has on it:
//!
//! `cargo run -p multibot-whiteboard --example board -- [board.json]`
//!
//! With `--script <script> <folder>` the window is never shown, and pictures
//! of it are taken in the states a script brings it to, a step a line:
//!
//! ```text
//! dark | light                 size 1100 720     wait <ms>
//! click [shift+alt+ctrl] <x> <y>                 double <x> <y>
//! right <x> <y>                move <x> <y>
//! drag [shift+alt+ctrl] <x> <y> <x> <y> …        hold … (a drag not let go of)
//! scroll [ctrl] <x> <y> <down>
//! key <keystroke…>             type <text>       drop <x> <y> <image>
//! receive <board.json>         shot <name>
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, ExternalPaths, FileDropEvent,
    Focusable as _, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, QuitMode, ScrollDelta, ScrollEvent, Window,
    WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use multibot_whiteboard::{BoardFile, Element, Whiteboard};

#[derive(Default, serde::Deserialize)]
struct Scene {
    elements: Vec<Element>,
    #[serde(default)]
    files: Vec<BoardFile>,
}

fn read(path: &Path) -> Result<Scene> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn set_mode(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_size = px(13.);
        theme.radius = px(8.);
    });
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let script = args.iter().position(|arg| arg == "--script");
    let (board, script) = args.split_at(script.unwrap_or(args.len()));
    let scene = board
        .first()
        .map(|path| read(path.as_ref()))
        .transpose()?
        .unwrap_or_default();
    let script = match script {
        [_, script, folder] => Some((fs::read_to_string(script)?, PathBuf::from(folder))),
        [] => None,
        _ => bail!("--script <script> <folder>"),
    };
    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            set_mode(ThemeMode::from(cx.window_appearance()), cx);
            cx.set_quit_mode(if script.is_some() {
                QuitMode::Explicit
            } else {
                QuitMode::LastWindowClosed
            });
            cx.spawn(async move |cx| {
                let done = match open(scene, script.is_none(), cx).await {
                    Ok(stage) => match script {
                        Some((script, folder)) => stage.perform(&script, &folder, cx).await,
                        None => return,
                    },
                    Err(error) => Err(error),
                };
                if let Err(error) = &done {
                    eprintln!("{error:#}");
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    Ok(())
}

async fn open(scene: Scene, shown: bool, cx: &mut AsyncApp) -> Result<Stage> {
    let (sender, board) = futures::channel::oneshot::channel();
    let opening = cx.update(|cx| {
        let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            show: shown,
            focus: shown,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let board =
                cx.new(|cx| Whiteboard::new(scene.elements, scene.files, report, window, cx));
            board.focus_handle(cx).focus(window, cx);
            sender.send(board.clone()).ok();
            cx.new(|cx| Root::new(board, window, cx))
        })
    });
    Ok(Stage {
        window: opening.await?.into(),
        board: board.await?,
    })
}

/// Where the app would tell the others.
fn report(changed: Vec<Element>, files: Vec<BoardFile>, _: &mut App) {
    for element in changed {
        let json = serde_json::to_value(&element).unwrap_or_default();
        println!(
            "{} {} {} {}",
            json["id"],
            json["type"],
            json["version"],
            if json["isDeleted"] == true {
                "deleted"
            } else {
                ""
            }
        );
    }
    for file in files {
        println!("{} {}", file.id, file.mime_type);
    }
}

struct Stage {
    window: AnyWindowHandle,
    board: Entity<Whiteboard>,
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
        self.settle(5, cx).await
    }

    async fn move_to(
        &self,
        position: Point<Pixels>,
        pressed_button: Option<MouseButton>,
        modifiers: Modifiers,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let moved = MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        };
        self.send(PlatformInput::MouseMove(moved), cx).await
    }

    async fn press(
        &self,
        button: MouseButton,
        modifiers: Modifiers,
        places: &[Point<Pixels>],
        click_count: usize,
        lift: bool,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let [position, rest @ ..] = places else {
            bail!("say where")
        };
        let mut position = *position;
        self.move_to(position, None, modifiers, cx).await?;
        let down = MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        };
        self.send(PlatformInput::MouseDown(down), cx).await?;
        for next in rest {
            for step in 1..=4 {
                let between = position + (*next - position) * (step as f32 / 4.);
                self.move_to(between, Some(button), modifiers, cx).await?;
            }
            position = *next;
        }
        if lift {
            let up = MouseUpEvent {
                button,
                position,
                modifiers,
                click_count,
            };
            self.send(PlatformInput::MouseUp(up), cx).await?;
        }
        Ok(())
    }

    async fn step(&self, step: &str, folder: &Path, cx: &mut AsyncApp) -> Result<()> {
        let (name, rest) = step.split_once(' ').unwrap_or((step, ""));
        let numbers: Vec<f32> = rest
            .split(' ')
            .filter_map(|number| number.parse().ok())
            .collect();
        let places: Vec<_> = numbers
            .as_chunks()
            .0
            .iter()
            .map(|[x, y]| point(px(*x), px(*y)))
            .collect();
        let held = rest.split(' ').next().unwrap_or_default();
        let held = Modifiers {
            shift: held.contains("shift"),
            alt: held.contains("alt"),
            control: held.contains("ctrl") && cfg!(not(target_os = "macos")),
            platform: held.contains("ctrl") && cfg!(target_os = "macos"),
            function: false,
        };
        let left = MouseButton::Left;
        match name {
            "wait" => self.settle(rest.parse()?, cx).await?,
            "size" => {
                self.with(cx, |window, _| {
                    window.resize(size(px(numbers[0]), px(numbers[1])));
                })?;
            }
            "dark" => cx.update(|cx| set_mode(ThemeMode::Dark, cx)),
            "light" => cx.update(|cx| set_mode(ThemeMode::Light, cx)),
            "click" | "drag" => self.press(left, held, &places, 1, true, cx).await?,
            "hold" => self.press(left, held, &places, 1, false, cx).await?,
            "double" => {
                self.press(left, held, &places, 1, true, cx).await?;
                self.press(left, held, &places, 2, true, cx).await?;
            }
            "right" => {
                self.press(MouseButton::Right, held, &places, 1, true, cx)
                    .await?
            }
            "move" => {
                for place in places {
                    self.move_to(place, None, held, cx).await?;
                }
            }
            "scroll" => {
                let scrolled = ScrollEvent {
                    position: places[0],
                    delta: ScrollDelta::Pixels(point(px(0.), px(-numbers[2]))),
                    modifiers: held,
                    ..Default::default()
                };
                self.send(PlatformInput::Scroll(scrolled), cx).await?;
            }
            "drop" => {
                let position = places[0];
                let file = rest.splitn(3, ' ').last().unwrap_or_default();
                let paths = ExternalPaths([PathBuf::from(file)].into_iter().collect());
                for step in [
                    FileDropEvent::Entered { position, paths },
                    FileDropEvent::Submit { position },
                ] {
                    self.send(PlatformInput::FileDrop(step), cx).await?;
                }
            }
            "key" => {
                for key in rest.split(' ') {
                    let os = cx.update(|cx| cx.platform_info().os);
                    let key = Keystroke::parse_with_os(key, os)?;
                    self.with(cx, |window, cx| window.dispatch_keystroke(key, cx))?;
                    self.settle(5, cx).await?;
                }
            }
            "type" => {
                for letter in rest.chars() {
                    let key = if letter == ' ' {
                        "space".into()
                    } else {
                        letter.to_string()
                    };
                    let key = Keystroke {
                        modifiers: Modifiers::default(),
                        key,
                        key_char: Some(letter.to_string()),
                    };
                    self.with(cx, |window, cx| window.dispatch_keystroke(key, cx))?;
                    self.settle(5, cx).await?;
                }
            }
            "receive" => {
                let scene = read(rest.as_ref())?;
                cx.update(|cx| {
                    self.board.update(cx, |board, cx| {
                        board.receive(scene.elements, scene.files, cx)
                    });
                });
            }
            "shot" => {
                // What the first draw measured, the second has.
                self.settle(30, cx).await?;
                self.settle(30, cx).await?;
                let picture = self.with(cx, |window, _| window.render_to_image())??;
                let file = folder.join(format!("{rest}.png"));
                picture.save(&file)?;
                println!("{}", file.display());
            }
            _ => bail!("no step is called that"),
        }
        self.settle(5, cx).await
    }

    async fn perform(&self, script: &str, folder: &Path, cx: &mut AsyncApp) -> Result<()> {
        // Pictures are of where things come to rest.
        cx.update(|cx| cx.set_reduce_motion(true));
        // A window that isn't shown has no size until it is given one.
        self.step("size 1100 720", folder, cx).await?;
        self.settle(100, cx).await?;
        for step in script.lines().map(str::trim) {
            if !step.is_empty() && !step.starts_with('#') {
                self.step(step, folder, cx)
                    .await
                    .with_context(|| step.to_owned())?;
            }
        }
        Ok(())
    }
}
