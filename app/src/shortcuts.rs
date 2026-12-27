//! What the window does at a keystroke, and the list of it.

use gpui::{
    Action, App, KeyBinding, Keystroke, ParentElement as _, Styled as _, Window, actions, div, px,
};
use gpui_component::{WindowExt as _, h_flex, v_flex};

use crate::{
    theme::ActivePalette as _,
    ui::{heading, muted},
};

actions!(
    multibot,
    [
        NewThread,
        Search,
        Find,
        ToggleSidebar,
        FocusComposer,
        PreviousThread,
        NextThread,
        CycleThreads,
        CycleThreadsBack,
        Back,
        Forward,
        OpenLibrary,
        OpenPlugins,
        ToggleDetails,
        ThreadSettings,
        CommentOnPage,
        SendMessage,
        Dictate,
        OpenSettings,
        ShowShortcuts,
        FullScreen,
        CloseWindow,
        Minimize,
        CheckForUpdates,
        RestartToUpdate,
        ReportProblem,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
    ]
);

/// Opens a thread by its place in the sidebar.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = multibot, no_json)]
pub struct OpenNth(pub usize);

pub struct Shortcut {
    pub label: &'static str,
    /// As GPUI writes them, `secondary` being ⌘ or Ctrl.
    pub keys: &'static [&'static str],
}

const MAC: bool = cfg!(target_os = "macos");
const FULL_SCREEN: &str = if MAC { "ctrl-cmd-f" } else { "f11" };

const NTH: [&str; 9] = [
    "secondary-1",
    "secondary-2",
    "secondary-3",
    "secondary-4",
    "secondary-5",
    "secondary-6",
    "secondary-7",
    "secondary-8",
    "secondary-9",
];

/// Every one, as the list has them.
const SHORTCUTS: [Shortcut; 21] = [
    Shortcut {
        label: "New thread",
        keys: &["secondary-n"],
    },
    Shortcut {
        label: "Search",
        keys: &["secondary-k"],
    },
    Shortcut {
        label: "Find in this thread",
        keys: &["secondary-f"],
    },
    Shortcut {
        label: "Hide or show the sidebar",
        keys: &["secondary-b"],
    },
    Shortcut {
        label: "Write a message",
        keys: &["secondary-i"],
    },
    Shortcut {
        label: "Send from anywhere",
        keys: &["secondary-enter"],
    },
    Shortcut {
        label: "New line",
        keys: &["shift-enter"],
    },
    Shortcut {
        label: "Dictate, pressed or held",
        keys: &["secondary-d"],
    },
    Shortcut {
        label: "Open thread 1 to 9 in the sidebar",
        keys: &["secondary-1", "secondary-9"],
    },
    Shortcut {
        label: "Previous thread",
        keys: &["alt-up"],
    },
    Shortcut {
        label: "Next thread",
        keys: &["alt-down"],
    },
    Shortcut {
        label: "Cycle through threads",
        keys: &["ctrl-tab"],
    },
    Shortcut {
        label: "Cycle through threads backwards",
        keys: &["ctrl-shift-tab"],
    },
    Shortcut {
        label: "Back",
        keys: &["secondary-["],
    },
    Shortcut {
        label: "Forward",
        keys: &["secondary-]"],
    },
    Shortcut {
        label: "Library",
        keys: &["secondary-shift-l"],
    },
    Shortcut {
        label: "Plugins",
        keys: &["secondary-shift-m"],
    },
    Shortcut {
        label: "Thread details",
        keys: &["secondary-alt-b"],
    },
    Shortcut {
        label: "Settings",
        keys: &["secondary-,"],
    },
    Shortcut {
        label: "Keyboard shortcuts",
        keys: &["secondary-/"],
    },
    Shortcut {
        label: "Full screen",
        keys: &[FULL_SCREEN],
    },
];

pub fn init(cx: &mut App) {
    let bindings: Vec<(&str, Box<dyn Action>)> = vec![
        ("secondary-n", Box::new(NewThread)),
        ("secondary-k", Box::new(Search)),
        ("secondary-f", Box::new(Find)),
        ("secondary-b", Box::new(ToggleSidebar)),
        ("secondary-i", Box::new(FocusComposer)),
        ("secondary-enter", Box::new(SendMessage)),
        ("secondary-d", Box::new(Dictate)),
        ("alt-up", Box::new(PreviousThread)),
        ("alt-down", Box::new(NextThread)),
        ("ctrl-tab", Box::new(CycleThreads)),
        ("ctrl-shift-tab", Box::new(CycleThreadsBack)),
        ("secondary-[", Box::new(Back)),
        ("secondary-]", Box::new(Forward)),
        ("secondary-shift-l", Box::new(OpenLibrary)),
        ("secondary-shift-m", Box::new(OpenPlugins)),
        ("secondary-alt-b", Box::new(ToggleDetails)),
        ("secondary-shift-,", Box::new(ThreadSettings)),
        ("secondary-shift-c", Box::new(CommentOnPage)),
        ("secondary-,", Box::new(OpenSettings)),
        ("secondary-/", Box::new(ShowShortcuts)),
        (FULL_SCREEN, Box::new(FullScreen)),
        ("secondary-w", Box::new(CloseWindow)),
        ("secondary-q", Box::new(Quit)),
    ];
    let nth = NTH
        .iter()
        .enumerate()
        .map(|(place, keys)| (*keys, Box::new(OpenNth(place)) as Box<dyn Action>));
    let mac = MAC.then(|| ("cmd-m", Box::new(Minimize) as Box<dyn Action>));
    let bindings: Vec<_> = bindings
        .into_iter()
        .chain(nth)
        .chain(mac)
        .map(|(keys, action)| {
            KeyBinding::load(keys, action, None, false, None, cx).expect("a keystroke")
        })
        .collect();
    cx.bind_keys(bindings);
}

/// A keystroke as this system writes it: ⇧⌘F, or Ctrl+Shift+F.
pub fn label(keys: &str, cx: &App) -> String {
    Keystroke::parse_with_os(keys, cx.platform_info().os).map_or_else(
        |_| keys.to_owned(),
        |keys| gpui_component::kbd::Kbd::format(&keys),
    )
}

/// Shows them all.
pub fn show(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let colors = cx.palette();
        dialog
            .title(heading("Keyboard shortcuts"))
            .w(px(420.))
            .child(
                v_flex()
                    .gap(px(6.))
                    .children(SHORTCUTS.iter().map(|shortcut| {
                        let keys: Vec<_> =
                            shortcut.keys.iter().map(|keys| label(keys, cx)).collect();
                        h_flex()
                            .justify_between()
                            .gap(px(16.))
                            .child(shortcut.label)
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(colors.bubble)
                                    .child(muted(keys.join(" – "), cx).text_size(px(12.))),
                            )
                    })),
            )
    });
}
