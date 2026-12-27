//! What can be done to a board from the keyboard, its menus and its buttons.

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate};

use crate::arrange::{Align, Order};
use crate::editor::Tool;
use crate::writing::Go;

/// The board's place among the window's key contexts, with `writing` while
/// text is being written on it.
pub const CONTEXT: &str = "Whiteboard";
pub const WRITING: &str = "Whiteboard writing";

/// What opens beside the controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Stroke,
    Background,
    StartHead,
    EndHead,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Use(Tool),
    KeepTool,
    Undo,
    Redo,
    SelectAll,
    Escape,
    Enter,
    EditLine,
    Cut,
    Copy,
    Paste,
    PastePlain,
    CopyImage,
    SaveImage,
    Typst,
    CopyStyle,
    PasteStyle,
    Duplicate,
    Delete,
    Clear,
    Group,
    Ungroup,
    Order(Order),
    /// Over the board's middle line, across or down.
    Flip {
        down: bool,
    },
    /// Along an axis, 0 across and 1 down.
    Align(usize, Align),
    Distribute(usize),
    Lock,
    UnlockAll,
    Nudge(i8, i8),
    BindText,
    UnbindText,
    WrapText,
    FitText,
    Font {
        larger: bool,
    },
    Zoom {
        closer: bool,
    },
    ZoomReset,
    Fit {
        selected: bool,
    },
    Page(i8, i8),
    Pick(Picker),
    NextFont,
    Help,
    // While writing.
    Go(Go, bool),
    DeleteTo(Go),
    NewLine,
    Indent {
        out: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = whiteboard, no_json)]
pub struct Do(pub Command);

const MAC: bool = cfg!(target_os = "macos");

/// Keys that work at any time on the board.
const ALWAYS: [(&str, Command); 17] = [
    ("secondary-z", Command::Undo),
    ("secondary-shift-z", Command::Redo),
    ("secondary-y", Command::Redo),
    ("secondary-a", Command::SelectAll),
    ("secondary-x", Command::Cut),
    ("secondary-c", Command::Copy),
    ("secondary-v", Command::Paste),
    ("secondary-shift-v", Command::PastePlain),
    ("escape", Command::Escape),
    ("secondary-=", Command::Zoom { closer: true }),
    ("secondary-+", Command::Zoom { closer: true }),
    ("secondary--", Command::Zoom { closer: false }),
    ("secondary-0", Command::ZoomReset),
    ("secondary-shift-.", Command::Font { larger: true }),
    ("secondary-shift-,", Command::Font { larger: false }),
    ("secondary-shift-e", Command::SaveImage),
    ("shift-alt-c", Command::CopyImage),
];

/// Keys for drawing, which are letters while writing.
const DRAWING: [(&str, Command); 66] = [
    ("v", Command::Use(Tool::Select)),
    ("1", Command::Use(Tool::Select)),
    ("r", Command::Use(Tool::Rectangle)),
    ("2", Command::Use(Tool::Rectangle)),
    ("d", Command::Use(Tool::Diamond)),
    ("3", Command::Use(Tool::Diamond)),
    ("o", Command::Use(Tool::Ellipse)),
    ("4", Command::Use(Tool::Ellipse)),
    ("a", Command::Use(Tool::Arrow)),
    ("5", Command::Use(Tool::Arrow)),
    ("l", Command::Use(Tool::Line)),
    ("6", Command::Use(Tool::Line)),
    ("x", Command::Use(Tool::Draw)),
    ("7", Command::Use(Tool::Draw)),
    ("p", Command::Use(Tool::Draw)),
    ("t", Command::Use(Tool::Text)),
    ("8", Command::Use(Tool::Text)),
    ("9", Command::Use(Tool::Image)),
    ("e", Command::Use(Tool::Erase)),
    ("0", Command::Use(Tool::Erase)),
    ("h", Command::Use(Tool::Hand)),
    ("q", Command::KeepTool),
    ("enter", Command::Enter),
    ("secondary-enter", Command::EditLine),
    ("backspace", Command::Delete),
    ("delete", Command::Delete),
    ("secondary-backspace", Command::Clear),
    ("secondary-delete", Command::Clear),
    ("secondary-d", Command::Duplicate),
    ("secondary-g", Command::Group),
    ("secondary-shift-g", Command::Ungroup),
    ("secondary-[", Command::Order(Order::Backward)),
    ("secondary-]", Command::Order(Order::Forward)),
    (
        if MAC { "cmd-alt-[" } else { "ctrl-shift-[" },
        Command::Order(Order::Back),
    ),
    (
        if MAC { "cmd-alt-]" } else { "ctrl-shift-]" },
        Command::Order(Order::Front),
    ),
    ("secondary-alt-c", Command::CopyStyle),
    ("secondary-alt-v", Command::PasteStyle),
    ("shift-h", Command::Flip { down: false }),
    ("shift-v", Command::Flip { down: true }),
    ("secondary-shift-left", Command::Align(0, Align::Start)),
    ("secondary-shift-right", Command::Align(0, Align::End)),
    ("secondary-shift-up", Command::Align(1, Align::Start)),
    ("secondary-shift-down", Command::Align(1, Align::End)),
    ("alt-h", Command::Distribute(0)),
    ("alt-v", Command::Distribute(1)),
    ("secondary-shift-l", Command::Lock),
    ("left", Command::Nudge(-1, 0)),
    ("right", Command::Nudge(1, 0)),
    ("up", Command::Nudge(0, -1)),
    ("down", Command::Nudge(0, 1)),
    ("shift-left", Command::Nudge(-5, 0)),
    ("shift-right", Command::Nudge(5, 0)),
    ("shift-up", Command::Nudge(0, -5)),
    ("shift-down", Command::Nudge(0, 5)),
    ("pageup", Command::Page(0, 1)),
    ("pagedown", Command::Page(0, -1)),
    ("shift-pageup", Command::Page(1, 0)),
    ("shift-pagedown", Command::Page(-1, 0)),
    ("shift-1", Command::Fit { selected: false }),
    ("shift-2", Command::Fit { selected: true }),
    ("shift-3", Command::Fit { selected: true }),
    ("s", Command::Pick(Picker::Stroke)),
    ("g", Command::Pick(Picker::Background)),
    ("shift-f", Command::NextFont),
    ("shift-/", Command::Help),
    ("?", Command::Help),
];

const WORDS: &str = if MAC { "alt" } else { "ctrl" };

/// Keys for writing, `selecting` being the ones held with Shift.
fn writing() -> Vec<(String, Command)> {
    let mut keys = vec![
        ("enter".to_owned(), Command::NewLine),
        ("shift-enter".into(), Command::NewLine),
        ("secondary-enter".into(), Command::Escape),
        ("tab".into(), Command::Indent { out: false }),
        ("shift-tab".into(), Command::Indent { out: true }),
        ("secondary-]".into(), Command::Indent { out: false }),
        ("secondary-[".into(), Command::Indent { out: true }),
        ("backspace".into(), Command::DeleteTo(Go::Left)),
        ("shift-backspace".into(), Command::DeleteTo(Go::Left)),
        ("delete".into(), Command::DeleteTo(Go::Right)),
        (
            format!("{WORDS}-backspace"),
            Command::DeleteTo(Go::WordLeft),
        ),
        (format!("{WORDS}-delete"), Command::DeleteTo(Go::WordRight)),
    ];
    let mut ways = vec![
        ("left".to_owned(), Go::Left),
        ("right".into(), Go::Right),
        ("up".into(), Go::Up),
        ("down".into(), Go::Down),
        (format!("{WORDS}-left"), Go::WordLeft),
        (format!("{WORDS}-right"), Go::WordRight),
        ("home".into(), Go::RowStart),
        ("end".into(), Go::RowEnd),
        ("secondary-home".into(), Go::Start),
        ("secondary-end".into(), Go::End),
    ];
    if MAC {
        keys.push(("cmd-backspace".into(), Command::DeleteTo(Go::RowStart)));
        ways.extend([
            ("cmd-left".to_owned(), Go::RowStart),
            ("cmd-right".into(), Go::RowEnd),
            ("cmd-up".into(), Go::Start),
            ("cmd-down".into(), Go::End),
        ]);
    }
    for (key, go) in ways {
        let (held, last) = key
            .rsplit_once('-')
            .map_or(("", &*key), |(held, last)| (held, last));
        let dash = if held.is_empty() { "" } else { "-" };
        keys.push((format!("{held}{dash}shift-{last}"), Command::Go(go, true)));
        keys.push((key, Command::Go(go, false)));
    }
    keys
}

struct Bound;
impl gpui::Global for Bound {}

/// Binds the board's keys, after the app's own for them to come first where
/// the board has the focus.
pub fn bind(cx: &mut App) {
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    let mut bindings = Vec::new();
    let mut add = |keys: &str, command: Command, context: &str| {
        let context = KeyBindingContextPredicate::parse(context)
            .ok()
            .map(Into::into);
        bindings.extend(KeyBinding::load(
            keys,
            Box::new(Do(command)),
            context,
            false,
            None,
            cx,
        ));
    };
    for (keys, command) in ALWAYS {
        add(keys, command, CONTEXT);
    }
    for (keys, command) in DRAWING {
        add(keys, command, "Whiteboard && !writing");
    }
    for (keys, command) in writing() {
        add(&keys, command, "Whiteboard && writing");
    }
    cx.bind_keys(bindings);
}

/// The list of what the keys do.
pub const HELP: [(&str, &[&str]); 34] = [
    ("Select", &["v", "1"]),
    ("Rectangle", &["r", "2"]),
    ("Diamond", &["d", "3"]),
    ("Ellipse", &["o", "4"]),
    ("Arrow, again for its shape", &["a", "5"]),
    ("Line", &["l", "6"]),
    ("Draw", &["p", "7"]),
    ("Text", &["t", "8"]),
    ("Image", &["9"]),
    ("Eraser", &["e", "0"]),
    ("Hand", &["h"]),
    ("Keep the tool after drawing", &["q"]),
    ("Write in a shape", &["enter"]),
    ("Edit a line’s points", &["secondary-enter"]),
    ("Stroke colour", &["s"]),
    ("Background colour", &["g"]),
    ("Next font", &["shift-f"]),
    (
        "Larger or smaller text",
        &["secondary-shift-.", "secondary-shift-,"],
    ),
    ("Duplicate", &["secondary-d"]),
    ("Group or ungroup", &["secondary-g", "secondary-shift-g"]),
    ("Forward or backward", &["secondary-]", "secondary-["]),
    (
        "Copy or paste style",
        &["secondary-alt-c", "secondary-alt-v"],
    ),
    ("Flip", &["shift-h", "shift-v"]),
    ("Align", &["secondary-shift-left", "secondary-shift-up"]),
    ("Distribute", &["alt-h", "alt-v"]),
    ("Lock or unlock", &["secondary-shift-l"]),
    ("Select everything", &["secondary-a"]),
    ("Undo or redo", &["secondary-z", "secondary-shift-z"]),
    ("Zoom", &["secondary-=", "secondary--"]),
    ("Zoom to 100%", &["secondary-0"]),
    ("Show everything", &["shift-1"]),
    ("Show the selection", &["shift-2"]),
    ("Copy as an image", &["shift-alt-c"]),
    ("Save as an image", &["secondary-shift-e"]),
];
