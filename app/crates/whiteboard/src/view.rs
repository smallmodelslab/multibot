//! The board in a window: it paints itself, follows the pointer and the
//! keyboard, and tells of what is changed on it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle,
    ElementInputHandler, Entity, EntityInputHandler, ExternalPaths, FocusHandle, Focusable,
    HitboxBehavior, ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, PathPromptOptions, PinchEvent, Pixels, Render, ScrollEvent, Styled as _,
    Subscription, Task, UTF16Selection, Window, canvas, div, point, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_component::notification::Notification;
use gpui_component::slider::{SliderEvent, SliderState};
use gpui_component::{ActiveTheme as _, GlobalState, WindowExt as _};

use crate::arrange;
use crate::clip;
use crate::commands::{self, Command, Do, Picker};
use crate::editor::{Document, Editor, Keys, Pointer, Tool, View};
use crate::files::{self, Picture};
use crate::paint::{Painter, Stage};
use crate::png::{self, Look};
use crate::scene::{BoardFile, Element, Point, files_used};
use crate::style::Change;
use crate::text;

/// What is changed reaches the others this long after it started to be, so a
/// stroke or a drag is few changes.
const SETTLE: Duration = Duration::from_millis(250);
const BLINK: Duration = Duration::from_millis(530);
/// How much larger than the board a saved picture is.
const SAVED_SCALE: f64 = 2.;
/// The longest side a saved picture has.
const SAVED_SIDE: f64 = 8192.;

type Report = dyn Fn(Vec<Element>, Vec<BoardFile>, &mut App);

impl gpui::EventEmitter<Document> for Whiteboard {}

/// A composer drag can only send a draft from the same thread.
#[derive(Clone)]
pub struct DragPrompt(pub gpui::SharedString);

type Hold = dyn Fn(&App) -> Option<gpui::SharedString>;
struct Prompts {
    thread: gpui::SharedString,
    hold: Rc<Hold>,
}

pub struct Prompt {
    pub at: Point,
    pub send: bool,
}
impl gpui::EventEmitter<Prompt> for Whiteboard {}

/// A board people draw on while it follows what others change.
pub struct Whiteboard {
    pub(crate) editor: Editor,
    pub(crate) focus: FocusHandle,
    /// What is open beside the controls.
    pub(crate) picker: Option<Picker>,
    prompts: Option<Prompts>,
    pub(crate) placing: bool,
    dragging_prompt: bool,
    over_canvas: bool,
    /// The colour typed in a picker.
    pub(crate) typed: Entity<InputState>,
    pub(crate) opacity: Entity<SliderState>,
    painter: Painter,
    files: HashMap<String, BoardFile>,
    pictures: HashMap<String, Arc<Picture>>,
    /// The images' files the others have.
    known_files: HashSet<String>,
    report: Rc<Report>,
    /// Set while changes wait to be told.
    settling: Option<Task<()>>,
    /// Where the canvas is in the window, once it was laid out.
    bounds: Option<Bounds<Pixels>>,
    /// The last automatic fit. Panning or zooming by hand takes precedence.
    fitted: Option<View>,
    /// A link from chat can arrive before the canvas has its first bounds.
    visit: Option<Point>,
    /// Space to leave for controls when fitting the drawing.
    bottom: f64,
    /// When used as the whole window, a drag area underneath the tools.
    title_bar: Option<Pixels>,
    /// The pointer's place on the canvas, and what was held with it.
    pointer: Point,
    keys: Keys,
    /// Whether Space is held, which moves the view.
    space: bool,
    caret: bool,
    blinking: Option<Task<()>>,
    _subscriptions: [Subscription; 4],
}

fn keys(held: Modifiers, cx: &App) -> Keys {
    Keys {
        shift: held.shift,
        alt: held.alt,
        ctrl: held.secondary(cx),
    }
}

impl Whiteboard {
    /// Shows a board as it is kept. `report` is given each element the person
    /// changes, as it is then, and the images' files the board does not have
    /// yet; what is still unsaid when the board is let go of is told then.
    pub fn new(
        elements: Vec<Element>,
        files: Vec<BoardFile>,
        report: impl Fn(Vec<Element>, Vec<BoardFile>, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        commands::bind(cx);
        let typed = cx.new(|cx| InputState::new(window, cx));
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(10.)
                .default_value(100.)
        });
        let focus = cx.focus_handle();
        let subscriptions = [
            cx.on_release(|this, cx| {
                this.editor.finish();
                this.flush(cx);
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.space = false;
                // What a picker changes is still being written.
                if this.picker.is_none() {
                    this.editor.stop_writing(false);
                    this.touched(cx);
                }
            }),
            cx.subscribe_in(
                &typed,
                window,
                |this, typed, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let color = typed.read(cx).value().trim().to_owned();
                        this.pick_typed(&color, cx);
                    }
                    InputEvent::PressEnter { .. } => this.close_picker(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &opacity,
                window,
                |this, _, event: &SliderEvent, window, cx| {
                    let (value, done) = match event {
                        SliderEvent::Change(value) => (value, false),
                        SliderEvent::Release(value) => (value, true),
                    };
                    this.restyle(&Change::Opacity(f64::from(value.start())), done, cx);
                    if done {
                        this.focus.focus(window, cx);
                    }
                },
            ),
        ];
        let mut board = Self {
            editor: Editor::new(elements),
            focus,
            picker: None,
            prompts: None,
            placing: false,
            dragging_prompt: false,
            over_canvas: false,
            typed,
            opacity,
            painter: Painter::default(),
            files: HashMap::new(),
            pictures: HashMap::new(),
            known_files: HashSet::new(),
            report: Rc::new(report),
            settling: None,
            bounds: None,
            fitted: None,
            visit: None,
            bottom: 64.,
            title_bar: None,
            pointer: [0., 0.],
            keys: Keys::default(),
            space: false,
            caret: true,
            blinking: None,
            _subscriptions: subscriptions,
        };
        board.keep_files(files, cx);
        // Text a bot wrote may just have been measured.
        board.settle(cx);
        board
    }

    pub fn with_title_bar(mut self, height: Pixels) -> Self {
        self.title_bar = Some(height);
        self
    }

    pub fn with_prompts(
        mut self,
        thread: gpui::SharedString,
        hold: impl Fn(&App) -> Option<gpui::SharedString> + 'static,
    ) -> Self {
        self.prompts = Some(Prompts {
            thread,
            hold: Rc::new(hold),
        });
        self
    }

    fn accepts(&self, drag: &DragPrompt, cx: &App) -> bool {
        self.prompts
            .as_ref()
            .is_some_and(|p| p.thread == drag.0 && (p.hold)(cx).is_none())
    }

    pub fn aim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.finish();
        self.editor.set_tool(Tool::Select);
        self.editor.select_none();
        self.picker = None;
        self.placing = !self.placing;
        self.focus.focus(window, cx);
        self.touched(cx);
    }

    fn prompt(&mut self, at: Point, send: bool, cx: &mut Context<Self>) {
        self.placing = false;
        self.dragging_prompt = false;
        self.picker = None;
        self.editor.select_none();
        let at = crate::grid::precise(at);
        cx.emit(Prompt { at, send });
        cx.notify();
    }

    pub fn visit(&mut self, at: Point, cx: &mut Context<Self>) {
        self.visit = Some(at);
        cx.notify();
    }

    pub fn on_screen(&self, at: Point) -> gpui::Point<Pixels> {
        let [x, y] = self.editor.view.to_screen(at);
        point(px(x as f32), px(y as f32))
            + self
                .bounds
                .map_or_else(Default::default, |bounds| bounds.origin)
    }

    /// Takes elements and images others changed or added, leaving alone what
    /// the person is in the middle of changing.
    pub fn receive(
        &mut self,
        elements: Vec<Element>,
        files: Vec<BoardFile>,
        cx: &mut Context<Self>,
    ) {
        let follow = self.following()
            && elements.iter().any(|element| {
                !element.is_deleted
                    && self
                        .editor
                        .board
                        .any(&element.id)
                        .is_none_or(|already| element.newer_than(already))
            });
        self.editor.receive(elements);
        if follow {
            self.fit();
        }
        self.keep_files(files, cx);
        self.settle(cx);
        cx.notify();
    }

    /// Finish an open line or text edit before the model reads the board.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.placing = false;
        self.dragging_prompt = false;
        self.picker = None;
        self.editor.finish();
        self.flush(cx);
        cx.notify();
    }

    /// Tells at once what has been changed, as before the window closes.
    pub fn flush(&mut self, cx: &mut App) {
        self.settling = None;
        let changed = self.editor.changes();
        if changed.is_empty() {
            return;
        }
        let files = files_used(&changed)
            .into_iter()
            .filter(|id| !self.known_files.contains(id))
            .filter_map(|id| self.files.get(&id).cloned())
            .collect::<Vec<_>>();
        self.known_files
            .extend(files.iter().map(|file| file.id.clone()));
        let report = self.report.clone();
        report(changed, files, cx);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        if self.settling.is_some() {
            return;
        }
        self.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                this.flush(cx);
                // What waited for a change to end may be shown now.
                cx.notify();
            })
            .ok();
        }));
    }

    /// Keeps the files others have, and readies their images.
    fn keep_files(&mut self, files: Vec<BoardFile>, cx: &mut Context<Self>) {
        for file in files {
            self.known_files.insert(file.id.clone());
            if self.files.insert(file.id.clone(), file.clone()).is_some() {
                continue;
            }
            cx.spawn(async move |this, cx| {
                let id = file.id.clone();
                let read = cx.background_spawn(async move { files::read(&file) }).await;
                // One that cannot be read stays shown as missing.
                if let Ok(picture) = read {
                    this.update(cx, |this, cx| {
                        this.pictures.insert(id, Arc::new(picture));
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// After anything was done to the board.
    pub(crate) fn touched(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.keep_caret(cx);
        cx.notify();
    }

    /// Shows the caret, then has it blink while text is written.
    fn keep_caret(&mut self, cx: &mut Context<Self>) {
        self.caret = true;
        self.blinking = self.editor.writing.is_some().then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(BLINK).await;
                    let blinked = this.update(cx, |this, cx| {
                        this.caret = !this.caret;
                        cx.notify();
                    });
                    if blinked.is_err() {
                        break;
                    }
                }
            })
        });
    }

    fn say(&self, wrong: impl Into<gpui::SharedString>, window: &mut Window, cx: &mut App) {
        window.push_notification(Notification::error(wrong), cx);
    }

    // The pointer.

    fn on_canvas(&self, at: gpui::Point<Pixels>) -> Point {
        let origin = self
            .bounds
            .map_or(point(px(0.), px(0.)), |bounds| bounds.origin);
        let at = at - origin;
        [f64::from(at.x.as_f32()), f64::from(at.y.as_f32())]
    }

    fn follow(&mut self, at: gpui::Point<Pixels>, held: Modifiers, cx: &App) {
        self.pointer = self.on_canvas(at);
        self.keys = keys(held, cx);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(event.position, event.modifiers, cx);
        self.focus.focus(window, cx);
        self.picker = None;
        GlobalState::suppress_text_selection(cx);
        match event.button {
            MouseButton::Left if self.space => self.editor.press_pan(self.pointer),
            MouseButton::Left if self.placing => {
                self.prompt(self.editor.view.to_board(self.pointer), false, cx);
                return;
            }
            MouseButton::Left => {
                if event.click_count == 2
                    && self.editor.tool == Tool::Select
                    && let Some(document) = self.editor.document(Some(self.pointer))
                {
                    cx.emit(document);
                    return;
                }
                self.editor
                    .press(self.pointer, self.keys, event.click_count);
            }
            MouseButton::Middle => self.editor.press_pan(self.pointer),
            _ => return,
        }
        self.touched(cx);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, over: bool, cx: &mut Context<Self>) {
        let last = self.pointer;
        self.follow(event.position, event.modifiers, cx);
        self.over_canvas = over;
        if self.placing || self.dragging_prompt {
            cx.notify();
            if !self.editor.is_dragging() {
                return;
            }
        }
        if self.editor.is_dragging() {
            if event.pressed_button.is_none() {
                // The button was let go of where it could not be heard.
                self.editor.release(last, self.keys, 0);
            } else {
                self.editor.drag(self.pointer, self.keys);
            }
            self.touched(cx);
        } else if over {
            let before = (self.editor.pointer, self.editor.suggested.clone());
            self.editor.hover(self.pointer, self.keys);
            if self.editor.is_laying() {
                self.settle(cx);
                cx.notify();
            } else if before != (self.editor.pointer, self.editor.suggested.clone()) {
                cx.notify();
            }
        }
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if !self.editor.is_dragging() || event.button == MouseButton::Right {
            return;
        }
        self.follow(event.position, event.modifiers, cx);
        self.editor
            .release(self.pointer, self.keys, event.click_count);
        self.touched(cx);
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let [x, y] = [f64::from(delta.x.as_f32()), f64::from(delta.y.as_f32())];
        let at = self.on_canvas(event.position);
        let view = &mut self.editor.view;
        if event.modifiers.secondary(cx) {
            let step = y.clamp(-10., 10.) / 100.;
            // Closer in, each notch goes further.
            let further = view.zoom.max(1.).log10() * y.signum() * (y.abs() / 20.).min(1.);
            view.zoom_at(view.zoom + step + further, at);
        } else {
            let by = if event.modifiers.shift && x == 0. {
                [y, 0.]
            } else {
                [x, y]
            };
            view.scroll = [
                view.scroll[0] + by[0] / view.zoom,
                view.scroll[1] + by[1] / view.zoom,
            ];
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        let at = self.on_canvas(event.position);
        let view = &mut self.editor.view;
        view.zoom_at(view.zoom * (1. + f64::from(event.delta)), at);
        cx.notify();
    }

    fn cursor(&self) -> CursorStyle {
        if self.space && !self.editor.is_dragging() {
            return CursorStyle::OpenHand;
        }
        if self.placing || self.dragging_prompt {
            return CursorStyle::Crosshair;
        }
        match self.editor.pointer {
            Pointer::Plain => CursorStyle::Arrow,
            Pointer::Hand => CursorStyle::PointingHand,
            // No system has the web's four arrows, so what moves is held.
            Pointer::Move if self.editor.is_moving() => CursorStyle::ClosedHand,
            Pointer::Move => CursorStyle::OpenHand,
            Pointer::Cross => CursorStyle::Crosshair,
            Pointer::Grab => CursorStyle::OpenHand,
            Pointer::Grabbing => CursorStyle::ClosedHand,
            Pointer::Text => CursorStyle::IBeam,
            Pointer::Across => CursorStyle::ResizeLeftRight,
            Pointer::Down => CursorStyle::ResizeUpDown,
            Pointer::Falling => CursorStyle::ResizeUpLeftDownRight,
            Pointer::Rising => CursorStyle::ResizeUpRightDownLeft,
        }
    }

    // The keyboard.

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.editor.writing.is_none()
            && event.keystroke.key == "space"
            && !event.keystroke.modifiers.modified()
        {
            self.space = true;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" && self.space {
            self.space = false;
            cx.notify();
        }
    }

    /// A key held or let go of changes what a drag does at once.
    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        self.keys = keys(event.modifiers, cx);
        if self.editor.is_dragging() {
            self.editor.drag(self.pointer, self.keys);
            self.touched(cx);
        }
    }

    fn center(&self) -> Point {
        let [width, height] = self.editor.view.size;
        [width / 2., height / 2.]
    }

    pub(crate) fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.placing && matches!(command, Command::Escape | Command::Use(_) | Command::Typst) {
            self.placing = false;
            cx.notify();
            if command == Command::Escape {
                return;
            }
        }
        let zoom = self.editor.view.zoom;
        let editor = &mut self.editor;
        match command {
            Command::Use(Tool::Image) => self.choose_image(window, cx),
            // Its key pressed again goes to the next way arrows go.
            Command::Use(Tool::Arrow) if editor.tool == Tool::Arrow => editor.next_arrow_type(),
            Command::Use(tool) => editor.set_tool(tool),
            Command::KeepTool => editor.locked = !editor.locked,
            Command::Undo | Command::Redo => {
                let back = command == Command::Undo;
                if editor.writing.is_some() {
                    editor.edit(|writing, _| writing.undo(back));
                } else {
                    editor.undo(back);
                }
            }
            Command::SelectAll => {
                if editor.writing.is_some() {
                    editor.edit(|writing, _| writing.select(0..writing.text.len()));
                } else {
                    editor.select_all();
                }
            }
            Command::Escape => {
                if self.picker.is_some() {
                    self.close_picker(window, cx);
                    return;
                }
                if !editor.escape() {
                    cx.propagate();
                    return;
                }
            }
            Command::Typst => cx.emit(Document::default()),
            Command::Enter => {
                if let Some(document) = editor.document(None) {
                    cx.emit(document);
                } else {
                    editor.enter();
                }
            }
            Command::EditLine => {
                if editor.can_edit_line() {
                    editor.edit_line();
                } else {
                    editor.enter();
                }
            }
            Command::Cut | Command::Copy => {
                self.copy(cx);
                if command == Command::Cut {
                    let editor = &mut self.editor;
                    if editor.writing.is_some() {
                        editor.edit(|writing, _| {
                            if !writing.selection().is_empty() {
                                writing.insert("");
                            }
                        });
                    } else {
                        editor.delete();
                    }
                }
            }
            Command::Paste | Command::PastePlain => {
                self.paste(command == Command::PastePlain, window, cx);
            }
            Command::CopyImage => self.copy_image(window, cx),
            Command::SaveImage => self.save_image(window, cx),
            Command::CopyStyle => editor.copy_style(),
            Command::PasteStyle => editor.paste_style(),
            Command::Duplicate => editor.duplicate(),
            Command::Delete => editor.delete(),
            Command::Clear => self.ask_to_clear(window, cx),
            Command::Group => {
                if editor.can_group() {
                    editor.arrange(arrange::group);
                }
            }
            Command::Ungroup => editor.arrange(arrange::ungroup),
            Command::Order(order) => editor.arrange(|board, selected, group| {
                arrange::reorder(board, selected, group, order);
            }),
            Command::Flip { down } => {
                editor.arrange(|board, selected, _| arrange::flip(board, selected, down, zoom));
            }
            Command::Align(axis, to) => {
                if editor.selected.len() > 1 {
                    editor.arrange(|board, selected, group| {
                        arrange::align(board, selected, group, axis, to);
                    });
                }
            }
            Command::Distribute(axis) => {
                if editor.selected.len() > 2 {
                    editor.arrange(|board, selected, group| {
                        arrange::distribute(board, selected, group, axis);
                    });
                }
            }
            Command::Lock => {
                let locked = editor.selection().iter().all(|element| element.locked);
                editor.set_locked(!locked);
            }
            Command::UnlockAll => editor.unlock_all(),
            Command::Nudge(x, y) => {
                editor.nudge([f64::from(x), f64::from(y)]);
            }
            Command::BindText => editor.bind_text(),
            Command::UnbindText => editor.unbind_text(),
            Command::WrapText => editor.wrap_text(),
            Command::FitText => editor.stop_wrapping(),
            Command::Font { larger } => editor.step_font(larger),
            Command::Zoom { closer } => editor.zoom_by(if closer { 0.1 } else { -0.1 }),
            Command::ZoomReset => editor.zoom_to(1.),
            Command::Fit { selected: false } => self.fit(),
            Command::Fit { selected: true } => editor.zoom_to_fit(true, self.bottom),
            Command::Page(x, y) => {
                let view = &mut editor.view;
                for (axis, by) in [x, y].into_iter().enumerate() {
                    view.scroll[axis] += f64::from(by) * view.size[axis] / view.zoom;
                }
            }
            Command::Pick(picker) => self.open_picker(picker, window, cx),
            Command::NextFont => {
                let fonts = crate::controls::FONTS.map(|(font, _)| font);
                let own = editor.shared(
                    |element| element.text().map(|text| text.font_family),
                    editor.style.font,
                );
                let at = fonts
                    .iter()
                    .position(|font| Some(*font) == own)
                    .map_or(0, |at| at + 1);
                editor.restyle(&Change::Font(fonts[at % fonts.len()]), true);
            }
            Command::Help => crate::controls::show_help(window, cx),
            Command::Go(go, selecting) => editor.go(go, selecting),
            Command::DeleteTo(go) => editor.edit(|writing, rows| writing.delete(go, rows)),
            Command::NewLine => editor.edit(|writing, _| writing.insert("\n")),
            Command::Indent { out } => editor.edit(|writing, _| writing.indent(out)),
        }
        self.touched(cx);
    }

    pub(crate) fn restyle(&mut self, change: &Change, done: bool, cx: &mut Context<Self>) {
        self.editor.restyle(change, done);
        self.touched(cx);
    }

    pub(crate) fn zoom_text(&self) -> String {
        format!("{:.0}%", self.editor.view.zoom * 100.)
    }

    // The clipboard and files.

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(writing) = &self.editor.writing {
            let words = &writing.text[writing.selection()];
            if !words.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(words.to_owned()));
            }
            return;
        }
        let elements = self.editor.copied();
        if elements.is_empty() {
            return;
        }
        let used = files_used(&elements);
        let files: Vec<&BoardFile> = used.iter().filter_map(|id| self.files.get(id)).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(clip::write(&elements, &files)));
    }

    fn paste(&mut self, plain: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(copied) = cx.read_from_clipboard() else {
            return;
        };
        let words = copied.text().filter(|words| !words.is_empty());
        if self.editor.writing.is_some() {
            if let Some(words) = words {
                self.editor.edit(|writing, _| writing.insert(&words));
            }
            return;
        }
        // What is copied goes where the pointer is.
        let [x, y] = self.pointer;
        let [width, height] = self.editor.view.size;
        let over = (0. ..=width).contains(&x) && (0. ..=height).contains(&y);
        let at = if over { [x, y] } else { self.center() };
        if let Some(words) = words {
            if !plain && let Some((elements, files)) = clip::read(&words) {
                for file in files {
                    self.add_file(file, cx);
                }
                self.editor.paste(elements, at);
            } else if !plain && words.trim_start().starts_with("<svg") {
                self.add_images(
                    vec![Source::Bytes(words.into_bytes())],
                    Some(at),
                    window,
                    cx,
                );
            } else {
                self.editor.paste_text(&words, at);
            }
            return;
        }
        let images = copied
            .entries
            .into_iter()
            .flat_map(|entry| match entry {
                ClipboardEntry::Image(image) => vec![Source::Bytes(image.bytes)],
                ClipboardEntry::ExternalPaths(paths) => {
                    paths.0.into_iter().map(Source::Path).collect()
                }
                ClipboardEntry::String(_) => Vec::new(),
            })
            .collect();
        self.add_images(images, Some(at), window, cx);
    }

    /// The picture and its editable source travel and undo as one element.
    pub fn typeset(
        &mut self,
        opened: &Document,
        source: String,
        png: String,
        size: (u32, u32),
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use base64::{Engine as _, prelude::BASE64_STANDARD};
        let bytes = BASE64_STANDARD.decode(&png)?;
        let id = sha1_smol::Sha1::from(&bytes).digest().to_string();
        anyhow::ensure!(
            size.0 > 0 && size.1 > 0,
            "The document has no visible page."
        );
        let dimensions = (f64::from(size.0), f64::from(size.1));
        self.editor
            .typeset(opened, source, id.clone(), dimensions, self.center())?;
        self.add_file(
            BoardFile {
                id,
                mime_type: "image/png".into(),
                data_url: format!("data:image/png;base64,{png}"),
            },
            cx,
        );
        self.touched(cx);
        self.flush(cx);
        Ok(())
    }

    /// A copied image's file, which the others may not have yet.
    fn add_file(&mut self, file: BoardFile, cx: &mut Context<Self>) {
        if !self.files.contains_key(&file.id) {
            let known = self.known_files.contains(&file.id);
            let id = file.id.clone();
            self.keep_files(vec![file], cx);
            if !known {
                self.known_files.remove(&id);
            }
        }
    }

    /// Puts images on the board at a place on the canvas, or has the pointer
    /// place the one there is.
    fn add_images(
        &mut self,
        images: Vec<Source>,
        at: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (index, image) in images.into_iter().enumerate() {
            let reading = cx.background_spawn(async move {
                let bytes = match image {
                    Source::Bytes(bytes) => bytes,
                    Source::Path(path) => std::fs::read(path)?,
                };
                let file = files::make(&bytes)?;
                let picture = files::read(&file)?;
                anyhow::Ok((file, picture))
            });
            cx.spawn_in(window, async move |this, window| {
                let read = reading.await;
                this.update_in(window, |this, window, cx| {
                    let (file, picture) = match read {
                        Ok(read) => read,
                        Err(error) => {
                            let too_large = error.to_string();
                            let wrong = if too_large.starts_with("That image") {
                                too_large
                            } else {
                                "That image can’t be read.".into()
                            };
                            this.say(wrong, window, cx);
                            return;
                        }
                    };
                    let id = file.id.clone();
                    let size = (picture.width, picture.height);
                    this.files.insert(id.clone(), file);
                    this.pictures.insert(id.clone(), Arc::new(picture));
                    match at {
                        Some([x, y]) => {
                            // Several are spread out for each to be seen.
                            let step = 24. * index as f64;
                            this.editor.add_image(id, size, [x + step, y + step]);
                        }
                        None => {
                            this.editor.set_tool(Tool::Image);
                            this.editor.image = Some((id, size));
                        }
                    }
                    this.touched(cx);
                })
                .ok();
            })
            .detach();
        }
    }

    fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        };
        let choosing = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, window| {
            let Ok(Ok(Some(paths))) = choosing.await else {
                return;
            };
            let images = paths.into_iter().map(Source::Path).collect();
            this.update_in(window, |this, window, cx| {
                this.add_images(images, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.on_canvas(window.mouse_position());
        let images = paths.paths().iter().cloned().map(Source::Path).collect();
        self.add_images(images, Some(at), window, cx);
    }

    /// The selection, or the whole board, as a PNG on white.
    fn picture(&self) -> anyhow::Result<Vec<u8>> {
        let board = &self.editor.board;
        let copied = self.editor.copied();
        let drawn: Vec<&Element> = if copied.is_empty() {
            board.live().collect()
        } else {
            copied.iter().collect()
        };
        let room = png::room_for(board, &drawn);
        let scale = SAVED_SCALE.min(SAVED_SIDE / room.width().max(room.height()));
        let look = Look {
            scale,
            dark: false,
            background: true,
        };
        Ok(png::render(board, &drawn, &self.pictures, look)?.encode_png()?)
    }

    fn copy_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.finish();
        match self.picture() {
            Ok(bytes) => {
                let image = gpui::Image::from_bytes(ImageFormat::Png, bytes);
                cx.write_to_clipboard(ClipboardItem::new_image(&image));
            }
            Err(_) => self.say("The board is too large to copy as an image.", window, cx),
        }
    }

    fn save_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.finish();
        let Ok(bytes) = self.picture() else {
            self.say("The board is too large to save as an image.", window, cx);
            return;
        };
        let folder = std::env::home_dir().unwrap_or_default();
        let choosing = cx.prompt_for_new_path(&folder, Some("whiteboard.png"));
        cx.spawn_in(window, async move |this, window| {
            let Ok(Ok(Some(path))) = choosing.await else {
                return;
            };
            let saved = window
                .background_spawn(async move { std::fs::write(path, bytes) })
                .await;
            if let Err(error) = saved {
                this.update_in(window, |this, window, cx| {
                    this.say(format!("The image couldn’t be saved: {error}"), window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    // Painting.

    fn following(&self) -> bool {
        self.fitted == Some(self.editor.view)
            && !self.editor.is_dragging()
            && self.editor.writing.is_none()
            && !self.editor.is_laying()
    }

    fn fit(&mut self) {
        self.editor.zoom_to_fit(false, self.bottom);
        self.fitted = Some(self.editor.view);
    }

    /// A prompt can grow as text streams in. Respect a manual pan or zoom.
    pub fn set_bottom_inset(&mut self, height: Pixels, cx: &mut Context<Self>) {
        let bottom = (f64::from(height.as_f32()) + 12.).max(64.);
        if self.bottom == bottom {
            return;
        }
        self.bottom = bottom;
        if self.following() {
            self.fit();
            cx.notify();
        }
    }

    fn lay_out(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if bounds.is_empty() || (self.bounds == Some(bounds) && self.visit.is_none()) {
            return;
        }
        let first = self.bounds.is_none();
        let follow = first || self.following();
        let center = self.editor.view.to_board(self.center());
        self.bounds = Some(bounds);
        self.editor.view.size = [
            f64::from(bounds.size.width.as_f32()),
            f64::from(bounds.size.height.as_f32()),
        ];
        if first {
            self.pointer = self.center();
        }
        if let Some(at) = self.visit.take() {
            self.fitted = None;
            let view = &mut self.editor.view;
            view.zoom = view.zoom.max(1.);
            view.center_on(at);
        } else if follow {
            self.fit();
        } else if self.fitted.is_none() {
            // Entering full screen can resize the board after following a link.
            self.editor.view.center_on(center);
        }
        cx.notify();
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let stage = Stage {
            origin: [
                f64::from(bounds.origin.x.as_f32()),
                f64::from(bounds.origin.y.as_f32()),
            ],
            view: self.editor.view,
            dark: cx.theme().is_dark(),
            density: f64::from(window.scale_factor()),
            highlight: cx.theme().selection,
            caret: self.caret,
        };
        self.painter
            .paint(&self.editor, &self.pictures, &stage, window);
    }

    fn surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let board = cx.entity();
        let measured = board.clone();
        let focus = self.focus.clone();
        let writing = self.editor.writing.is_some();
        let cursor = self.cursor();
        let painted = canvas(
            move |bounds, window, cx| {
                measured.update(cx, |board, cx| board.lay_out(bounds, cx));
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox, window, cx| {
                window.set_cursor_style(cursor, &hitbox);
                if writing {
                    let input = ElementInputHandler::new(bounds, board.clone());
                    window.handle_input(&focus, input, cx);
                }
                board.update(cx, |board, cx| board.paint(bounds, window, cx));
                let (own, over) = (board.clone(), hitbox.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && over.is_hovered(window) {
                        if event.button != MouseButton::Right {
                            window.capture_pointer(over.id);
                        }
                        own.update(cx, |board, cx| board.mouse_down(event, window, cx));
                    }
                });
                let own = board.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() {
                        let over = hitbox.is_hovered(window);
                        own.update(cx, |board, cx| board.mouse_move(event, over, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        board.update(cx, |board, cx| board.mouse_up(event, cx));
                    }
                });
            },
        );
        let menu = cx.entity();
        div()
            .id("surface")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .key_context(if writing {
                commands::WRITING
            } else {
                commands::CONTEXT
            })
            .on_action(cx.listener(|this, Do(command): &Do, window, cx| {
                this.run(*command, window, cx);
            }))
            .on_key_down(cx.listener(|this, event, _, cx| this.key_down(event, cx)))
            .on_key_up(cx.listener(|this, event, _, cx| this.key_up(event, cx)))
            .on_modifiers_changed(cx.listener(|this, event, _, cx| {
                this.modifiers_changed(event, cx);
            }))
            .on_scroll(cx.listener(|this, event, window, cx| this.scroll(event, window, cx)))
            .on_pinch(cx.listener(|this, event, _, cx| this.pinch(event, cx)))
            .on_drag_move::<DragPrompt>(cx.listener(
                |this, drag: &gpui::DragMoveEvent<DragPrompt>, _, cx| {
                    if !this.dragging_prompt
                        && drag
                            .dragged_item()
                            .downcast_ref::<DragPrompt>()
                            .is_some_and(|source| this.accepts(source, cx))
                    {
                        this.dragging_prompt = true;
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(|this, drag: &DragPrompt, window, cx| {
                if this.accepts(drag, cx) {
                    let at = this.on_canvas(window.mouse_position());
                    this.prompt(this.editor.view.to_board(at), true, cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_files(paths, window, cx);
            }))
            .child(painted.size_full())
            .context_menu(move |shown, window, cx| {
                menu.update(cx, |board, cx| {
                    let at = board.on_canvas(window.mouse_position());
                    let has_any = board.editor.select_at(at);
                    board.touched(cx);
                    let shown = if let Some(prompts) = &board.prompts {
                        let place = board.editor.view.to_board(at);
                        let ask = match (prompts.hold)(cx) {
                            Some(_) => {
                                let hold = prompts.hold.clone();
                                crate::controls::unavailable("Ask here", move |cx| {
                                    hold(cx)
                                        .unwrap_or_else(|| "Reopen the menu to ask here.".into())
                                })
                            }
                            None => PopupMenuItem::new("Ask here").on_click(
                                cx.listener(move |board, _, _, cx| board.prompt(place, false, cx)),
                            ),
                        };
                        shown.item(ask).separator()
                    } else {
                        shown
                    };
                    board.menu_of(shown, has_any)
                })
            })
    }
}

/// Where an image comes from.
enum Source {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

impl Focusable for Whiteboard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Whiteboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.dragging_prompt &= cx.has_active_drag();
        let background = gpui::rgb(if cx.theme().is_dark() {
            0x121212
        } else {
            0xffffff
        });
        div()
            .id("whiteboard")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(background)
            .text_size(px(13.))
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(|this, event, window, cx| this.picker_key(event, window, cx)))
            .child(crate::grid::surface(self.editor.view, cx.theme().is_dark()))
            .child(self.surface(cx))
            .children(
                ((self.placing || self.dragging_prompt) && self.over_canvas && !self.space)
                    .then(|| crate::grid::aim(self.editor.view, self.pointer)),
            )
            .children(
                self.title_bar
                    .filter(|_| !window.is_fullscreen())
                    .map(|height| {
                        // Keep the strip above the canvas so a window drag cannot
                        // leave a stroke, and below the tools so they stay clickable.
                        div().absolute().top_0().left_0().right_0().occlude().child(
                            gpui_component::TitleBar::new()
                                .window_controls(false)
                                .h(height)
                                .bg(gpui::transparent_black()),
                        )
                    }),
            )
            .children(self.controls(window, cx))
    }
}

// Writing, through the system's input methods.

/// A place in text counted as the systems count it, in bytes.
fn from_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (byte, one) in text.char_indices() {
        if units >= at {
            return byte;
        }
        units += one.len_utf16();
    }
    text.len()
}

fn to_utf16(text: &str, range: Range<usize>) -> Range<usize> {
    let count = |to: usize| text[..to].encode_utf16().count();
    count(range.start)..count(range.end)
}

impl EntityInputHandler for Whiteboard {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.editor.writing.as_ref()?.text;
        let range = from_utf16(text, range.start)..from_utf16(text, range.end);
        *adjusted = Some(to_utf16(text, range.clone()));
        Some(text.get(range)?.to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let writing = self.editor.writing.as_ref()?;
        Some(UTF16Selection {
            range: to_utf16(&writing.text, writing.selection()),
            reversed: writing.head < writing.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let writing = self.editor.writing.as_ref()?;
        Some(to_utf16(&writing.text, writing.marked.clone()?))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(writing) = &mut self.editor.writing {
            writing.marked = None;
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.edit(|writing, _| {
            let range = range
                .map(|range| {
                    from_utf16(&writing.text, range.start)..from_utf16(&writing.text, range.end)
                })
                .or(writing.marked.clone())
                .unwrap_or(writing.selection());
            writing.replace(range, &text::normalize(text));
            writing.marked = None;
        });
        self.touched(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.edit(|writing, _| {
            let range = range
                .map(|range| {
                    from_utf16(&writing.text, range.start)..from_utf16(&writing.text, range.end)
                })
                .or(writing.marked.clone())
                .unwrap_or(writing.selection());
            let start = range.start;
            writing.replace(range, text);
            writing.marked = (!text.is_empty()).then(|| start..start + text.len());
            if let Some(selected) = selected {
                let within = from_utf16(text, selected.start)..from_utf16(text, selected.end);
                writing.select(start + within.start..start + within.end);
            }
        });
        self.touched(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let writing = self.editor.writing.as_ref()?;
        let element = self.editor.board.get(&writing.id)?;
        let rows = self.editor.rows()?;
        let [x, y] = rows.caret(from_utf16(&writing.text, range.start));
        let extent = self.editor.board.extent(element);
        let view = self.editor.view;
        let [left, top] = view.to_screen([extent.left + x, extent.top + y]);
        Some(Bounds::new(
            bounds.origin + point(px(left as f32), px(top as f32)),
            size(px(1.), px((rows.height() * view.zoom) as f32)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.editor.view.to_board(self.on_canvas(at));
        let index = self.editor.index_at(at)?;
        Some(to_utf16(&self.editor.writing.as_ref()?.text, 0..index).end)
    }
}
