//! What a page's frame is served: the page, whose scripts run with no network,
//! no storage and an origin of nothing's, and the shell around it, which can
//! show nothing but the page. A link in one is for the app to open, where a
//! script of the page's own could open one to tell its address something. One
//! way out is left, which no browser's policy closes: a script may still try to
//! reach another browser (WebRTC), which tells a server it names that the page
//! was opened, and from where, and may carry what it holds.

use serde_json::json;

const PAGE: &str = "default-src 'none'; script-src 'unsafe-inline'; \
    style-src 'unsafe-inline'; img-src data: blob:; font-src data:; \
    media-src data: blob:; base-uri 'none'; form-action 'none'";
const SHELL: &str = "default-src 'none'; script-src 'unsafe-inline'; \
    style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; \
    form-action 'none'; frame-ancestors 'none'";

pub struct Served {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

fn served(status: u16, policy: String, body: String) -> Served {
    let off = "camera=(), display-capture=(), geolocation=(), microphone=()";
    Served {
        status,
        headers: vec![
            ("cache-control", "no-store".into()),
            ("content-security-policy", policy),
            ("content-type", "text/html; charset=utf-8".into()),
            ("permissions-policy", off.into()),
            ("referrer-policy", "no-referrer".into()),
            ("x-content-type-options", "nosniff".into()),
        ],
        body: body.into_bytes(),
    }
}

/// One to print may open the browser's own print dialog.
fn sandbox(prints: bool) -> &'static str {
    if prints {
        "allow-scripts allow-modals"
    } else {
        "allow-scripts"
    }
}

/// The page as its thread's server has it, or that it has none.
pub fn page(html: Option<String>, prints: bool) -> Served {
    let policy = format!("{PAGE}; sandbox {}", sandbox(prints));
    match html {
        Some(html) => served(200, policy, html),
        None => served(404, policy, String::new()),
    }
}

pub fn nothing() -> Served {
    page(None, false)
}

/// What is around a page served under `at`, which a policy knows as `frames`.
/// What it says has the `key`, which the page never sees.
pub fn shell(title: &str, key: &str, at: &str, frames: &str, prints: bool) -> Served {
    let title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;");
    let options = json!({ "at": at, "key": key, "print": prints });
    let html = include_str!("shell.html")
        .replace("{options}", &options.to_string())
        .replace("{sandbox}", sandbox(prints))
        .replace("{title}", &title);
    served(200, format!("{SHELL}; frame-src {frames}"), html)
}
