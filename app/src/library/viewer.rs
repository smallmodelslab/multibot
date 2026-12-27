//! What a file opens in, over the window. The pictures and videos beside it in
//! its conversation or library are a step away.

use std::{
    fs::{self, File},
    io::{Cursor, Read as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, ClipboardItem, Context, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement as _, Pixels,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, SvgRenderer, Task, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    WindowExt as _,
    dialog::DialogEntrance,
    h_flex,
    menu::{ContextMenuExt as _, PopupMenuItem},
    spinner::Spinner,
    v_flex,
};
use image::RgbaImage;
use multibot_client::protocol::Attachment;

use super::{
    formats::{self, Beside, Picture, Read, read_picture},
    kinds::{Format, format_of, icon_of, is_media},
    thumbs::{thumbnail, thumbs},
};
use crate::{
    files,
    theme::{ActivePalette as _, MEDIUM},
    toast,
    ui::{IconName, focus_soon, icon, icon_button, main_button, menu_icon, muted, quiet_button},
    window::STRIP,
    words::bytes,
};

const WIDEST: f32 = 1120.;
/// The space kept around the viewer below the window's top strip.
const EDGE: f32 = 24.;
const HEAD: f32 = 44.;
const THUMBNAIL: f32 = 56.;

/// Where what is shown is.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// In a thread's folder.
    Thread(SharedString),
    /// On this computer, by its whole path, as a file on its way to a thread.
    Here,
    /// In no file: words a tool gave the bot.
    Words(SharedString),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub source: Source,
    pub file: Attachment,
}

/// How a file is shown here; none where the system's apps are left to.
fn shows(file: &Attachment) -> Option<Format> {
    format_of(&file.name, &file.kind)
}

fn plays(file: &Attachment) -> bool {
    matches!(
        format_of(&file.name, &file.kind),
        Some(Format::Video | Format::Audio)
    )
}

impl Shown {
    fn media(&self) -> bool {
        is_media(&self.file.name, &self.file.kind)
    }

    /// Where it is on this computer, brought here first where it isn't.
    fn bring(&self, cx: &App) -> Task<Result<PathBuf>> {
        match &self.source {
            Source::Thread(thread) => files::bring(thread, &self.file.path, cx),
            _ => Task::ready(Ok(self.file.path.clone().into())),
        }
    }

    pub fn open_with_system(&self, cx: &mut App) {
        match &self.source {
            Source::Thread(thread) => files::open_with_system(thread, &self.file.path, cx),
            _ => cx.open_with_system(Path::new(&self.file.path)),
        }
    }

    fn save(&self, cx: &mut App) {
        if let Source::Thread(thread) = &self.source {
            files::save(thread, vec![self.file.path.clone()], cx);
            return;
        }
        let downloads = dirs::download_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&downloads, Some(&self.file.name));
        let shown = self.clone();
        cx.spawn(async move |cx| {
            let saved: Result<()> = async {
                let Some(to) = asked.await?? else {
                    return Ok(());
                };
                match &shown.source {
                    Source::Words(words) => fs::write(to, words.as_bytes())?,
                    _ => {
                        fs::copy(&shown.file.path, to)?;
                    }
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
}

/// Copies a picture as one, for a document or another app to take.
pub fn copy_picture(shown: &Shown, cx: &mut App) {
    let brought = shown.bring(cx);
    let name = shown.file.name.clone();
    let svg = cx.svg_renderer();
    cx.spawn(async move |cx| {
        let copied = async {
            let path = brought.await?;
            let of = name.clone();
            cx.background_spawn(async move {
                let data = fs::read(path)?;
                let format = image::guess_format(&data)
                    .ok()
                    .and_then(|format| gpui::ImageFormat::from_mime_type(format.to_mime_type()));
                Ok(match format {
                    Some(format) => Some(gpui::Image::from_bytes(format, data)),
                    // An SVG, which few apps take, goes as pixels.
                    None => as_png(&of, data, svg),
                })
            })
            .await
        }
        .await;
        cx.update(|cx| match copied {
            Ok(Some(image)) => cx.write_to_clipboard(ClipboardItem::new_image(&image)),
            Ok(None) => toast::failed(format!("{name} can’t be copied as an image."), cx),
            Err(error) => toast::error(&error, cx),
        });
    })
    .detach();
}

fn as_png(name: &str, data: Vec<u8>, svg: SvgRenderer) -> Option<gpui::Image> {
    let drawn = read_picture(name, data, svg).ok()?;
    let size = drawn.size(0);
    let mut pixels = drawn.as_bytes(0)?.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let (width, height) = (size.width.0.cast_unsigned(), size.height.0.cast_unsigned());
    let mut png = Cursor::new(Vec::new());
    RgbaImage::from_raw(width, height, pixels)?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    let png = png.into_inner();
    Some(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))
}

/// The viewer's width, which what it shows lays itself out by.
pub fn width(window: &Window) -> Pixels {
    (window.viewport_size().width - px(2. * EDGE)).min(px(WIDEST))
}

/// Opens one, or with others beside it the one at `at`. What only plays opens in
/// the system's own app.
pub fn open(among: Vec<Shown>, at: usize, window: &mut Window, cx: &mut App) {
    let Some(shown) = among.get(at) else {
        return;
    };
    if plays(&shown.file) {
        shown.open_with_system(cx);
        return;
    }
    let viewer = cx.new(|cx| Viewer::new(among, at, window, cx));
    let focus = viewer.focus_handle(cx);
    window.open_dialog(cx, move |dialog, window, _| {
        let viewer = viewer.clone();
        let tall = window.viewport_size().height - STRIP - px(EDGE);
        dialog
            .p_0()
            .close_button(false)
            .entrance(DialogEntrance::FadeSlide)
            .w(width(window))
            .h(tall)
            .margin_top(STRIP)
            .rounded(px(14.))
            .content(move |content, _, _| content.size_full().child(viewer.clone()))
    });
    focus_soon(focus, window);
}

enum State {
    Coming,
    /// The view of it, and what a picture tells this one.
    Shown(AnyView, Option<Subscription>),
    /// It plays, which the system's app does.
    Plays,
    NoPreview,
    Failed(SharedString),
}

struct Viewer {
    among: Vec<Shown>,
    at: usize,
    state: State,
    copied: bool,
    focus: FocusHandle,
    strip: ScrollHandle,
    /// Reads what is shown, given up on going to another.
    reading: Option<Task<()>>,
    _subscription: Subscription,
}

fn data_of(path: &Path, most: u64) -> Result<(Vec<u8>, u64)> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::with_capacity(size.min(most) as usize);
    file.take(most).read_to_end(&mut data)?;
    Ok((data, size))
}

impl Viewer {
    fn new(among: Vec<Shown>, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let thumbs = thumbs(cx);
        let mut this = Self {
            among,
            at,
            state: State::Coming,
            copied: false,
            focus: cx.focus_handle(),
            strip: ScrollHandle::new(),
            reading: None,
            _subscription: cx.observe(&thumbs, |_, _, cx| cx.notify()),
        };
        this.load(window, cx);
        this
    }

    fn shown(&self) -> &Shown {
        &self.among[self.at]
    }

    fn step(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if to == self.at || to >= self.among.len() {
            return;
        }
        self.at = to;
        self.load(window, cx);
        window.focus(&self.focus, cx);
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.strip.scroll_to_item(self.at);
        self.reading = None;
        self.copied = false;
        cx.notify();
        let shown = self.shown().clone();
        let format = match shows(&shown.file) {
            Some(Format::Video | Format::Audio) => {
                self.state = State::Plays;
                return;
            }
            Some(format) => format,
            None => {
                self.state = State::NoPreview;
                return;
            }
        };
        self.state = State::Coming;
        let brought = shown.bring(cx);
        let name = SharedString::from(shown.file.name.clone());
        self.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let data = match shown.source {
                Source::Words(words) => Ok((words.as_bytes().to_vec(), words.len() as u64)),
                _ => match brought.await {
                    Ok(path) => {
                        let most = formats::needs(format);
                        cx.background_spawn(async move { data_of(&path, most) })
                            .await
                    }
                    Err(error) => Err(error),
                },
            };
            let read = match data {
                Ok((data, size)) => {
                    let Ok(reading) =
                        cx.update(|_, cx| formats::read_apart(name, format, data, size, cx))
                    else {
                        return;
                    };
                    reading.await.map_err(SharedString::from)
                }
                Err(error) => Err(error.to_string().into()),
            };
            this.update_in(cx, |this, window, cx| {
                this.state = match read {
                    Ok(Read::Picture(image)) => {
                        let picture = cx.new(|cx| Picture::new(image, cx));
                        let beside =
                            cx.subscribe_in(&picture, window, |_, _, _: &Beside, window, cx| {
                                window.close_dialog(cx);
                            });
                        State::Shown(picture.into(), Some(beside))
                    }
                    Ok(read) => State::Shown(read.show(window, cx), None),
                    Err(why) => State::Failed(why),
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || self.among.len() < 2 {
            return;
        }
        match event.keystroke.key.as_str() {
            "left" => self.step(self.at.saturating_sub(1), window, cx),
            "right" => self.step(self.at + 1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Source::Words(words) = &self.shown().source else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(words.to_string()));
        self.copied = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown = self.shown();
        let words = matches!(shown.source, Source::Words(_));
        let app = if format_of(&shown.file.name, &shown.file.kind) == Some(Format::Html) {
            (IconName::Globe, "Open in the browser")
        } else {
            (IconName::ExternalLink, "Open in its app")
        };
        h_flex()
            .h(px(HEAD))
            .flex_shrink_0()
            .pl(px(16.))
            .pr(px(9.))
            .gap(px(2.))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .items_baseline()
                    .child(
                        div()
                            .truncate()
                            .font_weight(MEDIUM)
                            .child(shown.file.name.clone()),
                    )
                    .when(!words && shown.file.size > 0, |line| {
                        line.child(
                            muted(bytes(shown.file.size), cx)
                                .flex_shrink_0()
                                .text_size(px(12.)),
                        )
                    }),
            )
            .when(words, |head| {
                let (mark, label) = if self.copied {
                    (IconName::Check, "Copied")
                } else {
                    (IconName::Copy, "Copy")
                };
                head.child(
                    icon_button("copy", mark, label)
                        .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                )
            })
            .child(
                icon_button("save", IconName::Download, "Save…")
                    .on_click(cx.listener(|this, _, _, cx| this.shown().save(cx))),
            )
            .when(!words, |head| {
                head.child(
                    icon_button("open", app.0, app.1)
                        .on_click(cx.listener(|this, _, _, cx| this.shown().open_with_system(cx))),
                )
            })
            .child(
                icon_button("close", IconName::X, "Close")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    }

    /// What stands where there is nothing of it to show, over a way on.
    fn plain(&self, says: Option<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        let file = &self.shown().file;
        let plays = matches!(self.state, State::Plays);
        let open = cx.listener(|this, _: &gpui::ClickEvent, _: &mut Window, cx| {
            this.shown().open_with_system(cx);
        });
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                icon(icon_of(&file.name, &file.kind))
                    .size(px(32.))
                    .text_color(cx.palette().text_muted),
            )
            .children(says.map(|says| muted(says, cx).text_center().max_w(px(420.))))
            .when(!matches!(self.shown().source, Source::Words(_)), |plain| {
                plain.child(if plays {
                    main_button("play", "Play").on_click(open)
                } else {
                    quiet_button("open-in-app", "Open in its app").on_click(open)
                })
            })
            .into_any_element()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.state {
            State::Coming => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(Spinner::new().color(cx.palette().text_muted))
                .into_any_element(),
            State::Shown(view, None) => view.clone().into_any_element(),
            State::Shown(view, Some(_)) => {
                let (copied, saved) = (self.shown().clone(), self.shown().clone());
                div()
                    .id("picture-menu")
                    .size_full()
                    .child(view.clone())
                    .context_menu(move |menu, _, _| {
                        let (copied, saved) = (copied.clone(), saved.clone());
                        menu.item(
                            PopupMenuItem::new("Copy image")
                                .icon(menu_icon(IconName::Copy))
                                .on_click(move |_, _, cx| copy_picture(&copied, cx)),
                        )
                        .item(
                            PopupMenuItem::new("Save image…")
                                .icon(menu_icon(IconName::Download))
                                .on_click(move |_, _, cx| saved.save(cx)),
                        )
                    })
                    .into_any_element()
            }
            State::Plays => self.plain(None, cx),
            State::NoPreview => self.plain(Some("This kind of file has no preview.".into()), cx),
            State::Failed(why) => self.plain(Some(why.clone()), cx),
        }
    }

    /// The pictures and videos to step among.
    fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let thumbnails: Vec<_> = self
            .among
            .iter()
            .enumerate()
            .map(|(place, each)| {
                let image = match &each.source {
                    Source::Thread(thread) if !plays(&each.file) => {
                        thumbnail(thread, &each.file, cx)
                    }
                    _ => None,
                };
                let shown = place == self.at;
                div()
                    .id(place)
                    .size(px(THUMBNAIL))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(cx.palette().bubble)
                    .cursor_pointer()
                    .opacity(if shown { 1. } else { 0.5 })
                    .when(!shown, |tile| tile.hover(|tile| tile.opacity(0.75)))
                    .on_click(cx.listener(move |this, _, window, cx| this.step(place, window, cx)))
                    .child(mark(image, &each.file, 8., cx))
            })
            .collect();
        h_flex()
            .justify_center()
            .px(px(16.))
            .pb(px(14.))
            .pt(px(6.))
            .child(
                h_flex()
                    .id("strip")
                    .max_w_full()
                    .gap(px(6.))
                    .overflow_x_scroll()
                    .track_scroll(&self.strip)
                    .children(thumbnails),
            )
    }
}

/// What stands for a file, filling its place: a small one of a picture, or the
/// icon of its kind.
pub fn mark(
    image: Option<Arc<gpui::RenderImage>>,
    file: &Attachment,
    radius: f32,
    cx: &App,
) -> AnyElement {
    match image {
        Some(image) => img(image)
            .size_full()
            .rounded(px(radius))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => h_flex()
            .size_full()
            .justify_center()
            .text_color(cx.palette().text_secondary)
            .child(icon(icon_of(&file.name, &file.kind)))
            .into_any_element(),
    }
}

impl Focusable for Viewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let among = self.among.len() > 1 && self.shown().media();
        v_flex()
            .size_full()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(cx.palette().background_0)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.head(cx))
            .child(div().flex_1().min_h_0().child(self.body(cx)))
            .when(among, |viewer| viewer.child(self.strip(cx)))
    }
}
