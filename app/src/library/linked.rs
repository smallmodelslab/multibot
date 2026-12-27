//! A link on a line of its own in a message of the bot's, as a card that opens
//! it in the browser. Hovering that shows the page first.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
    time::Duration,
};

use gpui::{
    App, AppContext as _, Global, Image, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, div, img, px,
};
use gpui_component::{
    h_flex,
    hover_card::HoverCard,
    text::{MarkdownExtensions, MarkdownNode, TextView, markdown_ast::Node},
    v_flex,
};
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::items::place_of;
use crate::{
    links::browse,
    plugins::logos::fetch,
    store::{self, Key},
    theme::{ActivePalette as _, MEDIUM},
    ui::{Floating as _, IconName, icon},
};

const CARD: &str = "link";

struct Link {
    url: SharedString,
    name: SharedString,
}

/// What a page says it is.
#[derive(Deserialize)]
struct Page {
    title: Option<SharedString>,
    description: Option<SharedString>,
    image: Option<SharedString>,
}

/// The pages' pictures by their addresses; none for one on its way, or that
/// can't be had.
#[derive(Default)]
struct Pictures(HashMap<SharedString, Option<Arc<Image>>>);
impl Global for Pictures {}

fn picture(address: &SharedString, cx: &mut App) -> Option<Arc<Image>> {
    if let Some(had) = cx.default_global::<Pictures>().0.get(address) {
        return had.clone();
    }
    let address = address.clone();
    let pictures = cx.default_global::<Pictures>();
    pictures.0.insert(address.clone(), None);
    cx.spawn(async move |cx| {
        let from = address.clone();
        let fetched = cx.background_spawn(async move { fetch(&from) }).await;
        if let Ok(image) = fetched {
            cx.update(|cx| {
                let pictures = cx.default_global::<Pictures>();
                pictures.0.insert(address, Some(Arc::new(image)));
                cx.refresh_windows();
            });
        }
    })
    .detach();
    None
}

fn words(nodes: &[Node]) -> String {
    let each = nodes.iter().map(|node| match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        _ => node
            .children()
            .map(|nodes| words(nodes))
            .unwrap_or_default(),
    });
    each.collect()
}

/// The link a paragraph is, when it is only that and in no list or quote.
fn alone(node: &Node) -> Option<Link> {
    let Node::Paragraph(paragraph) = node else {
        return None;
    };
    let [Node::Link(link)] = paragraph.children.as_slice() else {
        return None;
    };
    if paragraph.position.as_ref()?.start.column != 1 {
        return None;
    }
    let url = Url::parse(&link.url).ok()?;
    if !["https", "http"].contains(&url.scheme()) {
        return None;
    }
    let words = words(&link.children);
    let name = if words.contains("://") {
        url.host_str().unwrap_or(&link.url).to_owned()
    } else if words.trim().is_empty() {
        link.url.clone()
    } else {
        words
    };
    Some(Link {
        url: link.url.clone().into(),
        name: name.into(),
    })
}

fn page(url: &SharedString, cx: &mut App) -> Option<impl IntoElement + use<>> {
    let key = Key::feature("library", "link", None, json!({ "url": url }));
    let page = store::read::<Page>(&key, cx)?;
    let title = page.title.clone()?;
    let image = page.image.as_ref().and_then(|image| picture(image, cx));
    let colors = cx.palette();
    Some(
        v_flex()
            .w(px(300.))
            .children(image.map(|image| {
                img(image)
                    .w_full()
                    .h(px(157.))
                    .object_fit(ObjectFit::Cover)
                    .bg(colors.hover)
            }))
            .child(
                v_flex()
                    .px(px(12.))
                    .py(px(10.))
                    .gap(px(2.))
                    .text_size(px(12.))
                    .child(div().text_size(px(13.)).font_weight(MEDIUM).child(title))
                    .children(page.description.clone().map(|about| {
                        div()
                            .text_color(colors.text_secondary)
                            .line_clamp(3)
                            .text_ellipsis()
                            .child(about)
                    }))
                    .child(
                        div()
                            .truncate()
                            .text_color(colors.text_muted)
                            .child(url.clone()),
                    ),
            ),
    )
}

fn card(node: &MarkdownNode, cx: &mut App) -> Option<impl IntoElement + use<>> {
    let link = node.data::<Link>()?;
    let at = node.source_range().map_or(0, |range| range.start);
    let colors = cx.palette();
    let (opened, hovered) = (link.url.clone(), link.url.clone());
    let face = h_flex()
        .id(("link", at))
        .w(px(280.))
        .max_w_full()
        .gap(px(10.))
        .p(px(7.))
        .pr(px(14.))
        .rounded(px(12.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.background_0)
        .hover(|face| face.bg(colors.hover))
        .cursor_pointer()
        .on_click(move |_, _, cx| browse(&opened, cx))
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(36.))
                .rounded(px(7.))
                .bg(colors.hover)
                .text_color(colors.text_secondary)
                .child(icon(IconName::Globe)),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(MEDIUM)
                        .child(link.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(colors.text_muted)
                        .child(SharedString::from(place_of(&link.url).to_owned())),
                ),
        );
    let shown = HoverCard::new(("link-page", at))
        .anchor(gpui::Anchor::TopLeft)
        .open_delay(Duration::from_millis(300))
        .appearance(false)
        .trigger(face)
        .content(move |_, _, cx| {
            div().children(page(&hovered, cx).map(|page| {
                div()
                    .floating(px(12.), cx)
                    .overflow_hidden()
                    .shadow_md()
                    .text_color(cx.palette().text)
                    .child(page)
            }))
        });
    Some(shown)
}

/// Draws the links on lines of their own in a message as cards.
pub fn with_cards(text: TextView) -> TextView {
    // One for all of them: another would have each message read again.
    static LINKS: LazyLock<MarkdownExtensions> = LazyLock::new(|| {
        MarkdownExtensions::default()
            .block_parser(|node, cx| {
                let link = alone(node)?;
                let (name, source) = (link.name.clone(), cx.node_source(node)?.to_owned());
                Some(MarkdownNode::new(CARD, link).text(name).markdown(source))
            })
            .block_renderer(CARD, |node, _, cx| div().children(card(node, cx)))
    });
    text.markdown_extensions(LINKS.clone())
}
