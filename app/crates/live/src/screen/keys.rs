//! The physical keys, as Multidesktop names them, so that the other computer's
//! keyboard layout applies. GPUI only says what a key types here.

use gpui::{App, Keystroke};

/// The keys named alike here and there.
const NAMED: [&str; 26] = [
    "backspace",
    "delete",
    "down",
    "end",
    "enter",
    "escape",
    "home",
    "left",
    "pagedown",
    "pageup",
    "right",
    "space",
    "tab",
    "up",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

/// What a key pressed here is there.
#[derive(Debug, PartialEq)]
pub enum Pressed {
    Key(&'static str),
    /// Only what it types is known.
    Text(String),
}

/// Whether the key pressed now is one held down that the system repeats, where
/// the system says so.
pub fn repeats() -> Option<bool> {
    system::repeats()
}

/// The key that was pressed.
pub fn pressed(keystroke: &Keystroke, shift: bool, cx: &App) -> Option<Pressed> {
    if let Some(key) = system::current() {
        return key.map(Pressed::Key);
    }
    if let Some(key) = NAMED.iter().find(|name| **name == keystroke.key) {
        return Some(Pressed::Key(key));
    }
    let modifiers = keystroke.modifiers;
    let types = !modifiers.control && !modifiers.alt && !modifiers.platform;
    if !system::knows(cx) && types {
        return keystroke.key_char.clone().map(Pressed::Text);
    }
    let layout = system::layout();
    let typing = |shift: bool| {
        layout
            .iter()
            .find(|key| keystroke.key == if shift { &*key.shifted } else { &*key.plain })
            .map(|key| key.name)
    };
    // One of the main keys types + and * with Shift, one of the keypad's
    // without.
    let key = if shift {
        typing(true).or_else(|| typing(false))
    } else {
        typing(false).or_else(|| keypad(&keystroke.key))
    };
    key.map(Pressed::Key)
}

/// The keys the one let go may have been, as Shift went up or down since.
pub fn released(keystroke: &Keystroke) -> Vec<&'static str> {
    if let Some(key) = system::current() {
        return key.into_iter().collect();
    }
    let named = NAMED.iter().copied().filter(|name| *name == keystroke.key);
    let layout = system::layout();
    let typing = layout
        .iter()
        .filter(|key| keystroke.key == *key.plain || keystroke.key == *key.shifted)
        .map(|key| key.name);
    named.chain(typing).chain(keypad(&keystroke.key)).collect()
}

fn keypad(key: &str) -> Option<&'static str> {
    Some(match key {
        "+" | "add" => "kp+",
        "-" | "subtract" => "kp-",
        "*" | "multiply" => "kp*",
        "/" | "divide" => "kp/",
        "." | "decimal" => "kp.",
        _ => return None,
    })
}

/// What a key types here, without Shift and with it.
struct Typed {
    name: &'static str,
    plain: String,
    shifted: String,
}

#[cfg(target_os = "macos")]
mod system {
    use gpui::App;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEvent};

    use super::Typed;

    fn event() -> Option<objc2::rc::Retained<NSEvent>> {
        NSApplication::sharedApplication(MainThreadMarker::new()?).currentEvent()
    }

    pub fn repeats() -> Option<bool> {
        Some(event().is_some_and(|event| event.isARepeat()))
    }

    /// The key macOS says is pressed or let go now.
    pub fn current() -> Option<Option<&'static str>> {
        Some(event().and_then(|event| name(event.keyCode())))
    }

    pub fn knows(_: &App) -> bool {
        true
    }

    pub fn layout() -> Vec<Typed> {
        Vec::new()
    }

    /// A key by its place, whatever it types.
    fn name(code: u16) -> Option<&'static str> {
        Some(match code {
            0 => "a",
            1 => "s",
            2 => "d",
            3 => "f",
            4 => "h",
            5 => "g",
            6 => "z",
            7 => "x",
            8 => "c",
            9 => "v",
            11 => "b",
            12 => "q",
            13 => "w",
            14 => "e",
            15 => "r",
            16 => "y",
            17 => "t",
            18 => "1",
            19 => "2",
            20 => "3",
            21 => "4",
            22 => "6",
            23 => "5",
            24 => "=",
            25 => "9",
            26 => "7",
            27 => "-",
            28 => "8",
            29 => "0",
            30 => "]",
            31 => "o",
            32 => "u",
            33 => "[",
            34 => "i",
            35 => "p",
            36 => "enter",
            37 => "l",
            38 => "j",
            39 => "'",
            40 => "k",
            41 => ";",
            42 => "\\",
            43 => ",",
            44 => "/",
            45 => "n",
            46 => "m",
            47 => ".",
            48 => "tab",
            49 => "space",
            50 => "`",
            51 => "backspace",
            53 => "escape",
            65 => "kp.",
            67 => "kp*",
            69 => "kp+",
            75 => "kp/",
            76 => "kpenter",
            78 => "kp-",
            81 => "kp=",
            82 => "kp0",
            83 => "kp1",
            84 => "kp2",
            85 => "kp3",
            86 => "kp4",
            87 => "kp5",
            88 => "kp6",
            89 => "kp7",
            91 => "kp8",
            92 => "kp9",
            96 => "f5",
            97 => "f6",
            98 => "f7",
            99 => "f3",
            100 => "f8",
            101 => "f9",
            103 => "f11",
            109 => "f10",
            111 => "f12",
            115 => "home",
            116 => "pageup",
            117 => "delete",
            118 => "f4",
            119 => "end",
            120 => "f2",
            121 => "pagedown",
            122 => "f1",
            123 => "left",
            124 => "right",
            125 => "down",
            126 => "up",
            _ => return None,
        })
    }
}

#[cfg(target_os = "windows")]
mod system {
    use gpui::App;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, ToUnicode, VK_SHIFT,
    };

    use super::Typed;

    /// The keys in rows, each from its first key's scan code on.
    const ROWS: [(u32, &str); 5] = [
        (0x02, "1234567890-="),
        (0x10, "qwertyuiop[]"),
        (0x1e, "asdfghjkl;'`"),
        (0x2b, "\\"),
        (0x2c, "zxcvbnm,./"),
    ];

    pub fn repeats() -> Option<bool> {
        None
    }

    pub fn current() -> Option<Option<&'static str>> {
        None
    }

    pub fn knows(_: &App) -> bool {
        true
    }

    /// What each key types in the layout chosen now.
    pub fn layout() -> Vec<Typed> {
        ROWS.iter()
            .flat_map(|(first, row)| {
                (0..row.len()).map(move |at| (first + at as u32, &row[at..=at]))
            })
            .map(|(scan, name)| Typed {
                name,
                plain: plain(scan),
                shifted: shifted(scan),
            })
            .collect()
    }

    fn plain(scan: u32) -> String {
        // SAFETY: takes numbers alone.
        let typed =
            unsafe { MapVirtualKeyW(MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX), MAPVK_VK_TO_CHAR) };
        // The bits above are set for one that only puts an accent on the next.
        char::from_u32(typed & 0xffff)
            .filter(|typed| *typed != '\0')
            .map(|typed| typed.to_ascii_lowercase().to_string())
            .unwrap_or_default()
    }

    fn shifted(scan: u32) -> String {
        let mut held = [0; 256];
        held[VK_SHIFT as usize] = 0x80;
        let mut typed = [0; 8];
        // SAFETY: the buffers are as long as it is told, and its flags leave
        // the keyboard's own state as it is.
        let length = unsafe {
            let key = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX);
            ToUnicode(
                key,
                scan,
                held.as_ptr(),
                typed.as_mut_ptr(),
                typed.len() as i32,
                0x5,
            )
        };
        String::from_utf16_lossy(&typed[..length.unsigned_abs().min(8) as usize])
            .to_ascii_lowercase()
    }
}

#[cfg(target_os = "linux")]
mod system {
    use gpui::App;

    use super::Typed;

    pub fn repeats() -> Option<bool> {
        None
    }

    pub fn current() -> Option<Option<&'static str>> {
        None
    }

    /// Of the layouts, only the US one's keys are known: what others type goes
    /// there as text.
    pub fn knows(cx: &App) -> bool {
        cx.keyboard_layout().name().starts_with("English (US")
    }

    pub fn layout() -> Vec<Typed> {
        const PLAIN: &str = "abcdefghijklmnopqrstuvwxyz1234567890-=[]\\;'`,./";
        const SHIFTED: &str = "abcdefghijklmnopqrstuvwxyz!@#$%^&*()_+{}|:\"~<>?";
        (0..PLAIN.len())
            .map(|at| Typed {
                name: &PLAIN[at..=at],
                plain: PLAIN[at..=at].into(),
                shifted: SHIFTED[at..=at].into(),
            })
            .collect()
    }
}
