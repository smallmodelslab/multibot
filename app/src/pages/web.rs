//! A page in the system's own webview, in the app's window. On Windows that is
//! a window over the app's own, so what the app draws over the page is cut out
//! of it, or a picture of the page is drawn in its place. On a Mac it is under
//! what the app draws.

use std::rc::Rc;

use futures::{channel::mpsc::UnboundedSender, lock::Mutex};
use gpui::{App, Global, Window};
use multibot_client::connect::data_folder;
use serde_json::Value;
use wry::{
    NewWindowResponse, PageLoadEvent, PermissionResponse, Rect, WebContext, WebView,
    WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
    http::Response,
    raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle},
};

use super::{
    frame::Heard,
    serve::{self, Served},
};

const SCHEME: &str = "multibot-page";
/// WebView2 has a scheme of an app's only as a host of its own.
const HOME: &str = if cfg!(windows) {
    "http://multibot-page.localhost/"
} else {
    "multibot-page://localhost/"
};
const AT: &str = "/page/";

/// Opening a webview runs the app meanwhile, which may open another.
#[derive(Clone)]
pub struct Shared(Rc<Mutex<WebContext>>);
impl Global for Shared {}

pub fn shared(cx: &mut App) -> Shared {
    if !cx.has_global::<Shared>() {
        let context = WebContext::new(Some(data_folder().join("webview")));
        cx.set_global(Shared(Rc::new(Mutex::new(context))));
    }
    cx.global::<Shared>().clone()
}

/// Windows 10 may lack WebView2. On a Mac, WebKit ships with the OS.
pub fn lacking() -> bool {
    #[cfg(target_os = "macos")]
    {
        false
    }
    #[cfg(windows)]
    {
        use webview2_com::{
            CoTaskMemPWSTR,
            Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString,
        };
        use windows::core::{PCWSTR, PWSTR};

        let mut version = PWSTR::null();
        // SAFETY: the default runtime writes a COM-allocated string to our out parameter.
        let result =
            unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
        drop(CoTaskMemPWSTR::from(version));
        result.is_err()
    }
}

/// The app's window, to open a webview in with the app out of use.
pub struct Parent(RawWindowHandle);

impl Parent {
    pub fn of(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        Some(Self(handle.as_raw()))
    }
}

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: what is opened in the window goes with it.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

pub enum Content {
    /// The page in the shell around it, with this title and key.
    Shown { title: String, key: String },
    /// The page alone.
    Printed,
}

pub struct View {
    web: WebView,
    #[cfg(target_os = "macos")]
    native: Option<gpui::NativeView>,
}

fn answer(served: Served) -> Response<Vec<u8>> {
    let mut response = Response::builder().status(served.status);
    for (name, value) in served.headers {
        response = response.header(name, value);
    }
    response.body(served.body).unwrap_or_default()
}

pub async fn open(
    content: Content,
    parent: Parent,
    dark: bool,
    shared: Shared,
    tell: UnboundedSender<Heard>,
) -> Result<View, String> {
    let (path, shell) = match content {
        Content::Shown { title, key } => {
            let frames = if cfg!(windows) {
                format!("{}{}", HOME.trim_end_matches('/'), AT)
            } else {
                format!("{SCHEME}:")
            };
            let shell = serve::shell(&title, &key, AT, &frames, false);
            ("/", Some(shell))
        }
        Content::Printed => ("/page/print", None),
    };
    // Served once: the page can't open it in its own place.
    let shell = std::sync::Mutex::new(shell);
    let night = if dark {
        (0x18, 0x18, 0x1b, 0xff)
    } else {
        (0xff, 0xff, 0xff, 0xff)
    };
    let mut context = shared.0.lock().await;
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_visible(false)
        .with_focused(false)
        .with_devtools(false)
        .with_hotkeys_zoom(false)
        .with_back_forward_navigation_gestures(false)
        .with_background_color(night)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_navigation_handler(|url| url.starts_with(HOME) || url == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_on_page_load_handler({
            let tell = tell.clone();
            move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    tell.unbounded_send(Heard::Loaded).ok();
                }
            }
        })
        .with_asynchronous_custom_protocol(SCHEME.into(), {
            let tell = tell.clone();
            move |_, request, responder| {
                let path = request.uri().path();
                if path.starts_with(AT) {
                    let reply =
                        Box::new(move |html| responder.respond(answer(serve::page(html, false))));
                    tell.unbounded_send(Heard::Document(reply)).ok();
                    return;
                }
                let shell = shell.lock().ok().filter(|_| path == "/");
                let shell = shell.and_then(|mut shell| shell.take());
                responder.respond(answer(shell.unwrap_or_else(serve::nothing)));
            }
        })
        .with_ipc_handler({
            let tell = tell.clone();
            move |message| {
                tell.unbounded_send(Heard::Said(message.into_body())).ok();
            }
        });
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows as _;
        builder
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
    };
    let web = builder
        .with_url(format!("{SCHEME}://localhost{path}"))
        .with_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(800, 800).into(),
        })
        .build_as_child(&parent)
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    windows_view::hear_focus(&web, tell).map_err(|error| error.to_string())?;
    #[cfg(target_os = "macos")]
    drop(tell);
    Ok(View {
        web,
        #[cfg(target_os = "macos")]
        native: None,
    })
}

fn said(done: wry::Result<()>) {
    if let Err(error) = done {
        client_log::error(
            "pages",
            "A page's webview didn't do as it was told.",
            serde_json::json!({ "error": error.to_string() }),
        );
    }
}

/// Acts on the webview with the app out of use, as the system may call back
/// into it.
pub fn act(view: &Rc<View>, cx: &App, act: impl FnOnce(&View) + 'static) {
    let view = view.clone();
    cx.foreground_executor()
        .spawn(async move { act(&view) })
        .detach();
}

impl View {
    pub fn run(&self, message: &Value) {
        said(self.web.evaluate_script(&format!("receive({message})")));
    }
}

#[cfg(all(windows, feature = "capture"))]
pub use windows_view::take_pictures;
#[cfg(windows)]
pub use windows_view::{Over, Placing};

#[cfg(windows)]
mod windows_view {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use base64::{Engine as _, prelude::BASE64_STANDARD};
    use futures::{
        channel::oneshot,
        future::{Either, select},
    };
    use gpui::{
        Bounds, Context, FocusHandle, Image, ImageFormat, Pixels, RenderImage, point, size,
    };
    use gpui_component::WindowExt as _;
    use serde_json::json;
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, FocusChangedEventHandler};
    use windows::{
        Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn,
        },
        core::HSTRING,
    };
    use wry::WebViewExtWindows as _;

    use super::{super::frame::Frame, *};

    /// How near the page the pointer has the app draw it, for hints and menus
    /// to show over it.
    const NEAR: f32 = 240.;

    static PICTURES: AtomicBool = AtomicBool::new(false);

    /// Shows every page as a picture of it, for a window that is itself only
    /// drawn as one.
    #[cfg(feature = "capture")]
    pub fn take_pictures() {
        PICTURES.store(true, Ordering::Relaxed);
    }

    /// The keyboard went into the page.
    pub fn hear_focus(web: &WebView, tell: UnboundedSender<Heard>) -> windows::core::Result<()> {
        let came = FocusChangedEventHandler::create(Box::new(move |_, _| {
            tell.unbounded_send(Heard::Focused).ok();
            Ok(())
        }));
        let mut token = 0;
        unsafe { web.controller().add_GotFocus(&came, &mut token) }
    }

    /// Where a webview is in the window and what is cut out of it, with its
    /// corners this round, in the screen's pixels.
    #[derive(Clone, PartialEq)]
    pub struct Place {
        bounds: Bounds<i32>,
        hole: Option<(Bounds<i32>, i32)>,
    }

    /// What the panel has over the page: a menu, or a box at these bounds, with
    /// its corners this round.
    pub struct Over {
        pub hole: Option<(Bounds<Pixels>, f32)>,
        pub covered: bool,
    }

    impl View {
        pub fn blur(&self) {
            said(self.web.focus_parent());
        }

        fn focus(&self) {
            said(self.web.focus());
        }

        /// None hides it.
        pub fn place(&self, place: Option<Place>) {
            let Some(Place { bounds, hole }) = place else {
                return said(self.web.set_visible(false));
            };
            said(self.web.set_bounds(Rect {
                position: PhysicalPosition::new(bounds.origin.x, bounds.origin.y).into(),
                size: PhysicalSize::new(bounds.size.width, bounds.size.height).into(),
            }));
            let shape = hole.map(|(hole, corner)| unsafe {
                let shape = CreateRectRgn(0, 0, bounds.size.width, bounds.size.height);
                let hole = CreateRoundRectRgn(
                    hole.left(),
                    hole.top(),
                    hole.right() + 1,
                    hole.bottom() + 1,
                    corner * 2,
                    corner * 2,
                );
                CombineRgn(Some(shape), Some(shape), Some(hole), RGN_DIFF);
                let _ = DeleteObject(hole.into());
                shape
            });
            // The system owns the region from here.
            unsafe { SetWindowRgn(self.web.hwnd(), shape, true) };
            said(self.web.set_visible(true));
        }

        async fn devtools(&self, method: &str, params: Value) -> Result<Value, String> {
            let (tell, answer) = oneshot::channel();
            let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                move |result, json| {
                    tell.send(result.map(|()| json)).ok();
                    Ok(())
                },
            ));
            unsafe {
                self.web.webview().CallDevToolsProtocolMethod(
                    &HSTRING::from(method),
                    &HSTRING::from(params.to_string()),
                    &done,
                )
            }
            .map_err(|error| error.to_string())?;
            let json = answer
                .await
                .map_err(|_| "The page has closed.".to_owned())?
                .map_err(|error| error.to_string())?;
            serde_json::from_str(&json).map_err(|error| error.to_string())
        }

        /// Clicks in the page, as a script did on the picture of it.
        #[cfg(feature = "capture")]
        pub async fn click(&self, at: gpui::Point<Pixels>) {
            for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
                let (x, y) = (f32::from(at.x), f32::from(at.y));
                let click =
                    json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 });
                self.devtools("Input.dispatchMouseEvent", click).await.ok();
            }
        }

        /// What it shows, as a PNG.
        async fn picture(&self) -> Option<Vec<u8>> {
            let shot = self.devtools("Page.captureScreenshot", json!({ "format": "png" }));
            BASE64_STANDARD
                .decode(shot.await.ok()?["data"].as_str()?)
                .ok()
        }

        /// All of the page as a PDF, once its fonts and pictures are in.
        pub async fn print(&self) -> Result<Vec<u8>, String> {
            let settled = "Promise.all([document.fonts.ready, ...[...document.images]\
                .map((image) => image.decode().catch(() => {}))]).then(() => true)";
            let settled = json!({ "expression": settled, "awaitPromise": true });
            self.devtools("Runtime.evaluate", settled).await?;
            let options = json!({ "preferCSSPageSize": true, "printBackground": true });
            let pdf = self.devtools("Page.printToPDF", options).await?;
            let pdf = pdf["data"].as_str().unwrap_or_default();
            BASE64_STANDARD
                .decode(pdf)
                .map_err(|error| error.to_string())
        }
    }

    #[derive(Clone, Copy, Default, PartialEq)]
    enum Still {
        #[default]
        No,
        /// What it shows is changing: seen as it is until it has.
        Changing,
        Taking,
        Taken,
    }

    /// Where the webview is, or the picture in its place.
    #[derive(Default)]
    pub struct Placing {
        place: Option<Place>,
        still: Still,
        picture: Option<Arc<RenderImage>>,
        /// Something is over it, which it would hide.
        under: bool,
        /// The keyboard is in the webview.
        held: bool,
        changes: usize,
    }

    impl Placing {
        pub fn picture(&self) -> Option<Arc<RenderImage>> {
            self.picture.clone().filter(|_| self.still == Still::Taken)
        }

        pub fn focused(&mut self) {
            self.held = true;
        }

        /// What it shows changes, so a picture of it no longer is.
        pub fn changes(&mut self, cx: &mut Context<Frame>) {
            self.changes += 1;
            if matches!(self.still, Still::No) {
                return;
            }
            self.still = Still::Changing;
            let turn = self.changes;
            cx.spawn(async move |frame, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                frame
                    .update(cx, |frame, cx| {
                        if frame.placing.changes == turn && frame.placing.still == Still::Changing {
                            frame.placing.still = Still::No;
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }

        /// Puts the webview where the frame just drawn has the page, or a
        /// picture of it there while something of the app's may be over it.
        pub fn arrange(
            &mut self,
            view: &Rc<View>,
            seen: Option<Bounds<Pixels>>,
            Over { hole, covered }: Over,
            focus: &FocusHandle,
            window: &mut Window,
            cx: &mut Context<Frame>,
        ) {
            self.under = covered || is_under(window, cx);
            let covered = self.under || seen.is_some_and(|seen| is_near(seen, window));
            if !covered && self.still != Still::No {
                self.still = Still::No;
                cx.notify();
            }
            let scale = window.scale_factor();
            let whole = |bounds: Bounds<Pixels>| {
                let at = |length: Pixels| (f32::from(length) * scale).round() as i32;
                let (left, top) = (at(bounds.left()), at(bounds.top()));
                Bounds::new(
                    point(left, top),
                    size(at(bounds.right()) - left, at(bounds.bottom()) - top),
                )
            };
            let place = seen
                .filter(|_| self.still != Still::Taken)
                .map(|seen| Place {
                    bounds: whole(seen),
                    hole: hole.map(|(mut hole, corner)| {
                        hole.origin -= seen.origin;
                        (whole(hole), (corner * scale).round() as i32)
                    }),
                });
            let types = place.is_some() && focus.is_focused(window);
            if self.held && !types {
                self.held = false;
                act(view, cx, View::blur);
            }
            if self.place != place {
                self.place.clone_from(&place);
                act(view, cx, move |view| view.place(place));
            }
            // A page seen again has the keyboard back.
            if types && !self.held {
                self.held = true;
                act(view, cx, View::focus);
            }
            // Only one that is seen has a picture to take.
            if self.still == Still::No && covered && self.place.is_some() {
                self.still = Still::Taking;
                self.take(view.clone(), cx);
            }
        }

        fn take(&self, view: Rc<View>, cx: &mut Context<Frame>) {
            let late = cx.background_executor().timer(Duration::from_millis(800));
            let svg = cx.svg_renderer();
            cx.spawn(async move |frame, cx| {
                let png = match select(Box::pin(view.picture()), late).await {
                    Either::Left((png, _)) => png,
                    Either::Right(_) => None,
                };
                let picture = cx
                    .background_executor()
                    .spawn(async move {
                        Image::from_bytes(ImageFormat::Png, png?)
                            .to_image_data(svg)
                            .ok()
                    })
                    .await;
                frame
                    .update(cx, |frame, cx| {
                        let placing = &mut frame.placing;
                        if placing.still == Still::Taking {
                            // Without one it stays, unless it hides something.
                            let taken = picture.is_some() || placing.under;
                            placing.still = if taken { Still::Taken } else { Still::No };
                            placing.picture = picture.or(placing.picture.take());
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
    }

    /// Whether the app has something over the page.
    fn is_under(window: &mut Window, cx: &mut App) -> bool {
        window.has_active_dialog(cx)
            || !window.notifications(cx).is_empty()
            || window
                .context_stack()
                .iter()
                .any(|context| context.contains("PopupMenu"))
    }

    /// Whether it may soon, by where the pointer is.
    fn is_near(seen: Bounds<Pixels>, window: &Window) -> bool {
        let pointer = window.mouse_position();
        let near = window.is_window_hovered()
            && pointer.x > seen.left() - gpui::px(NEAR)
            && !seen.contains(&pointer);
        near || PICTURES.load(Ordering::Relaxed)
    }
}

#[cfg(target_os = "macos")]
mod mac_view {
    use std::{ffi::c_void, path::PathBuf, ptr::NonNull};

    use futures::channel::oneshot;
    use gpui::{AnyElement, IntoElement as _, NativeView};
    use objc2::{ClassType as _, define_class, runtime::NSObject, sel};
    use objc2_app_kit::{
        NSPrintInfo, NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob,
        NSPrintingPaginationMode,
    };
    use objc2_foundation::{NSRect, NSString, NSURL};
    use wry::{WebViewExtMacOS as _, dpi::LogicalSize};

    use super::*;

    /// What a page's own styles leave around it on paper, in points.
    const MARGIN: f64 = 45.35;

    /// The file to print to, and who waits for what is in it.
    type Printing = (PathBuf, oneshot::Sender<Option<Vec<u8>>>);

    define_class!(
        // SAFETY: a plain object may be subclassed, and this one has no `Drop`.
        #[unsafe(super(NSObject))]
        struct Prints;

        impl Prints {
            /// Heard on a thread of the system's own.
            #[unsafe(method(printOperationDidRun:success:contextInfo:))]
            fn ran(_: &NSPrintOperation, done: bool, printing: *mut c_void) {
                // SAFETY: `start` gave it, and it is heard once.
                let (file, tell) = *unsafe { Box::from_raw(printing.cast::<Printing>()) };
                let pdf = done.then(|| std::fs::read(&file).ok()).flatten();
                std::fs::remove_file(&file).ok();
                tell.send(pdf).ok();
            }
        }
    );

    impl View {
        /// Gives the webview to GPUI, which draws it under its own content.
        pub fn attach(mut self, window: &mut Window, cx: &mut App) -> Result<Self, String> {
            said(self.web.set_visible(true));
            let web = self.web.webview();
            web.removeFromSuperview();
            let view = NonNull::from(&*web).cast();
            // SAFETY: a live `NSView`, just taken out of the window's own, that
            // only GPUI places from here on.
            let native = unsafe { NativeView::new(view, window, cx) };
            self.native = Some(native.map_err(|error| error.to_string())?);
            Ok(self)
        }

        pub fn element(&self) -> Option<AnyElement> {
            self.native.clone().map(|native| native.into_any_element())
        }

        /// All of the page as a PDF, on the paper the user prints on.
        pub async fn print(&self) -> Result<Vec<u8>, String> {
            let (tell, printed) = oneshot::channel();
            self.start(tell).ok_or("There is no window to print in.")?;
            printed
                .await
                .ok()
                .flatten()
                .ok_or_else(|| "The page couldn't be printed.".into())
        }

        /// Prints to a file with no panel shown; none without a window.
        fn start(&self, tell: oneshot::Sender<Option<Vec<u8>>>) -> Option<()> {
            let web = self.web.webview();
            let window = web.window()?;
            let file = std::env::temp_dir().join(format!("{}.pdf", uuid::Uuid::new_v4()));
            let info = NSPrintInfo::new();
            let paper = info.paperSize();
            info.setTopMargin(MARGIN);
            info.setRightMargin(MARGIN);
            info.setBottomMargin(MARGIN);
            info.setLeftMargin(MARGIN);
            info.setHorizontalPagination(NSPrintingPaginationMode::Automatic);
            info.setVerticalPagination(NSPrintingPaginationMode::Automatic);
            // WebKit lays a page out as wide as the view. A pixel of CSS is
            // three quarters of a point.
            let pixels = |points: f64| (points - MARGIN * 2.) / 0.75;
            said(self.web.set_bounds(Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: LogicalSize::new(pixels(paper.width), pixels(paper.height)).into(),
            }));
            // SAFETY: the keys and values are as the system documents them, and
            // the class it tells is never freed.
            unsafe {
                info.setJobDisposition(NSPrintSaveJob);
                info.dictionary().insert(
                    NSPrintJobSavingURL,
                    &NSURL::fileURLWithPath(&NSString::from_str(file.to_str()?)),
                );
                web.configuration()
                    .preferences()
                    .setShouldPrintBackgrounds(true);
                let print = web.printOperationWithPrintInfo(&info);
                print.setShowsPrintPanel(false);
                print.setShowsProgressPanel(false);
                // It has no size of its own, which AppKit doesn't promise to
                // print.
                if let Some(view) = print.view() {
                    view.setFrame(NSRect::new(Default::default(), paper));
                }
                print.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
                    &window,
                    Some(Prints::class().as_ref()),
                    Some(sel!(printOperationDidRun:success:contextInfo:)),
                    Box::into_raw(Box::new((file, tell) as Printing)).cast(),
                );
            }
            Some(())
        }
    }
}
