//! The user's own pointer, which GPUI has no way to hide.

/// Keeps the pointer hidden over the app's windows.
pub struct Hidden(());

impl Hidden {
    /// Nothing on Linux, where it stays an arrow over the one in the picture.
    pub fn begin() -> Option<Self> {
        show(false).then_some(Self(()))
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        show(true);
    }
}

#[cfg(target_os = "windows")]
fn show(shown: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor;

    // SAFETY: it takes no pointers. It counts, and each hiding here is
    // followed by one showing.
    unsafe { ShowCursor(shown.into()) };
    true
}

#[cfg(target_os = "macos")]
fn show(shown: bool) -> bool {
    use objc2_app_kit::NSCursor;

    // It counts too.
    if shown {
        NSCursor::unhide()
    } else {
        NSCursor::hide()
    }
    true
}

#[cfg(target_os = "linux")]
fn show(_: bool) -> bool {
    false
}
