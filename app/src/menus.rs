//! The Mac's menu bar, and the menu of its Dock icon.

use gpui::{App, Menu, MenuItem, OsAction, SystemMenuType};
use gpui_component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};

use crate::{
    shortcuts::{
        Back, CheckForUpdates, CloseWindow, Forward, FullScreen, HideApp, HideOthers, Minimize,
        NewThread, NextThread, OpenLibrary, OpenPlugins, OpenSettings, PreviousThread, Quit,
        ReportProblem, RestartToUpdate, ShowAll, ShowShortcuts, ToggleDetails, ToggleSidebar,
    },
    updates::{self, State},
};

fn menu(name: &'static str, items: Vec<MenuItem>) -> Menu {
    Menu {
        name: name.into(),
        items,
        disabled: false,
    }
}

fn set(cx: &App) {
    let update = match updates::state(cx) {
        State::Ready(_) => MenuItem::action("Restart to Update", RestartToUpdate),
        _ => MenuItem::action("Check for Updates…", CheckForUpdates),
    };
    let line = MenuItem::separator;
    cx.set_menus([
        menu(
            "Multibot",
            vec![
                update,
                line(),
                MenuItem::action("Settings…", OpenSettings),
                line(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                line(),
                MenuItem::action("Hide Multibot", HideApp),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                line(),
                MenuItem::action("Quit Multibot", Quit),
            ],
        ),
        menu(
            "File",
            vec![
                MenuItem::action("New Thread", NewThread),
                line(),
                MenuItem::action("Close Window", CloseWindow),
            ],
        ),
        menu(
            "Edit",
            vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                line(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Hide or Show the Sidebar", ToggleSidebar),
                MenuItem::action("Thread Details", ToggleDetails),
                line(),
                MenuItem::action("Library", OpenLibrary),
                MenuItem::action("Plugins", OpenPlugins),
                line(),
                MenuItem::action("Previous Thread", PreviousThread),
                MenuItem::action("Next Thread", NextThread),
                MenuItem::action("Back", Back),
                MenuItem::action("Forward", Forward),
                line(),
                MenuItem::action("Full Screen", FullScreen),
            ],
        ),
        menu("Window", vec![MenuItem::action("Minimize", Minimize)]),
        menu(
            "Help",
            vec![
                MenuItem::action("Keyboard Shortcuts", ShowShortcuts),
                MenuItem::action("Report a Problem", ReportProblem),
            ],
        ),
    ]);
}

/// Sets them, and again as an update makes its item another.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    set(cx);
    cx.observe(&updates::updates(cx), |_, cx| set(cx)).detach();
}
