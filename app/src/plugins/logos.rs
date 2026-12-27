//! The apps' logos: those of Multibot's own catalog come with it, and
//! Composio's are fetched once each while the app runs.

use std::{collections::HashMap, io::Read as _, sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Global, Image, ImageFormat};

use super::connectors::attempts;

const OWN: [(&str, &[u8]); 4] = [
    (
        "linear",
        include_bytes!("../../assets/connectors/linear.svg"),
    ),
    (
        "multifactory",
        include_bytes!("../../assets/connectors/multifactory.svg"),
    ),
    (
        "notion",
        include_bytes!("../../assets/connectors/notion.svg"),
    ),
    ("t3", include_bytes!("../../assets/connectors/t3.svg")),
];
const LARGEST: u64 = 2_000_000;
/// Fetched at once.
const TOGETHER: usize = 6;

#[derive(Default)]
struct Logos {
    /// By their id or address; none for one on its way, or that can't be had.
    had: HashMap<String, Option<Arc<Image>>>,
    waiting: Vec<String>,
    fetching: usize,
}
impl Global for Logos {}

fn format_of(kind: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG") {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.starts_with(b"RIFF") {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF8") {
        return Some(ImageFormat::Gif);
    }
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1000)]);
    (kind.contains("svg") || start.contains("<svg")).then_some(ImageFormat::Svg)
}

pub fn fetch(url: &str) -> Result<Image> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut answer = agent.get(url).call()?;
    let kind = answer
        .headers()
        .get("content-type")
        .and_then(|kind| kind.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut bytes = Vec::new();
    answer
        .body_mut()
        .as_reader()
        .take(LARGEST)
        .read_to_end(&mut bytes)?;
    let format = format_of(&kind, &bytes).context("It is no picture.")?;
    Ok(Image::from_bytes(format, bytes))
}

/// A connector's logo by its id, or one at an address, once it is here.
pub fn logo(of: &str, cx: &mut App) -> Option<Arc<Image>> {
    let logos = cx.default_global::<Logos>();
    if let Some(logo) = logos.had.get(of) {
        return logo.clone();
    }
    let own = OWN.iter().find(|(id, _)| *id == of);
    let logo = own.map(|(_, svg)| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.to_vec())));
    logos.had.insert(of.to_owned(), logo.clone());
    if logo.is_none() && of.starts_with("https://") {
        logos.waiting.push(of.to_owned());
        next(cx);
    }
    logo
}

fn next(cx: &mut App) {
    let logos = cx.default_global::<Logos>();
    if logos.fetching >= TOGETHER {
        return;
    }
    // The newest asked for is what the user looks at.
    let Some(url) = logos.waiting.pop() else {
        return;
    };
    logos.fetching += 1;
    cx.spawn(async move |cx| {
        let fetched = cx
            .background_spawn({
                let url = url.clone();
                async move { fetch(&url) }
            })
            .await;
        cx.update(|cx| {
            let logos = cx.default_global::<Logos>();
            logos.fetching -= 1;
            logos.had.insert(url, fetched.ok().map(Arc::new));
            // Those that show them look again.
            attempts(cx).update(cx, |_, cx| cx.notify());
            next(cx);
        });
    })
    .detach();
}
