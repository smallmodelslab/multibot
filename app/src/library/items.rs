//! What a thread's library holds: the files the bot made or sent, the links it
//! sent, and its pages.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use gpui::SharedString;
use multibot_client::protocol::{Attachment, Message, Role, ThreadDetail};
use regex::Regex;
use url::Url;

use super::kinds::{is_media, type_of};
use crate::{pages::PageInfo, words::bytes};

/// Where what the user sends goes in a thread's folder: theirs, so its library
/// leaves it out.
const ATTACHED_IN: &str = "attachments/";

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    File(Attachment),
    Link(SharedString),
    Page(PageInfo),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Its thread's, as its server keeps what is pinned.
    pub id: SharedString,
    pub thread: SharedString,
    pub name: SharedString,
    /// A short fact about it.
    pub about: Option<SharedString>,
    pub at: f64,
    pub what: What,
}

pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn files_of(thread: &SharedString, detail: &ThreadDetail) -> Vec<Item> {
    // What the user sent is theirs, until the bot sends it back.
    let sent: HashSet<&str> = detail
        .messages
        .iter()
        .flat_map(|message| message.files.iter().map(|file| &*file.path))
        .collect();
    let shown = |path: &str| !path.starts_with(ATTACHED_IN) || sent.contains(path);
    detail
        .files
        .iter()
        .filter(|file| shown(&file.path))
        .map(|file| {
            let name = name_of(&file.path).to_owned();
            Item {
                id: format!("file:{}", file.path).into(),
                thread: thread.clone(),
                about: Some(bytes(file.size).into()),
                at: file.modified_at,
                what: What::File(Attachment {
                    kind: type_of(&name),
                    name: name.clone(),
                    path: file.path.clone(),
                    size: file.size,
                    ..Attachment::default()
                }),
                name: name.into(),
            }
        })
        .collect()
}

/// Where a link goes, without what every link starts with.
pub fn place_of(url: &str) -> &str {
    let place = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let place = place.strip_prefix("www.").unwrap_or(place);
    place.strip_suffix('/').unwrap_or(place)
}

/// One in Markdown, then one as it is, each with the parentheses that close
/// within it.
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\[([^\[\]]+)\]\(\s*<?(https?://(?:[^\s()<>]|\([^\s()<>]*\))+)>?[^)]*\)|(https?://(?:[^\s()<>"'`\]]|\([^\s()<>]*\))+)"#,
    )
    .unwrap()
});
static CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)```.*?(?:```|$)|`[^`\n]*`").unwrap());

struct Link {
    name: String,
    at: f64,
    url: String,
}

/// The links the bot sent the user, each once, as it last sent it; what it
/// shows as code is no link.
fn links_in<'a>(messages: impl Iterator<Item = &'a Message>) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    for message in messages {
        // The text of a card or of files only stands for them.
        if message.role != Role::Bot
            || message.to.is_some()
            || message.draft.is_some()
            || !message.cards.is_empty()
            || !message.files.is_empty()
            || !message.text.contains("://")
        {
            continue;
        }
        let said = CODE.replace_all(&message.text, " ");
        for link in LINK.captures_iter(&said) {
            let url = match (link.get(2), link.get(3)) {
                (Some(named), _) => named.as_str(),
                (_, Some(bare)) => {
                    let url = bare
                        .as_str()
                        .trim_end_matches(['.', ',', ';', ':', '!', '?', '*']);
                    let before = &said[..bare.start()];
                    // An underscore is part of the URL unless it closes emphasis.
                    let end = if before.ends_with("__") { "__" } else { "_" };
                    if before.ends_with('_') {
                        url.strip_suffix(end).unwrap_or(url)
                    } else {
                        url
                    }
                }
                _ => continue,
            };
            if Url::parse(url).is_err() {
                continue;
            }
            let words = link
                .get(1)
                .map(|words| words.as_str())
                .filter(|words| !words.contains("://"))
                .map(|words| words.replace(['*', '_', '~'], ""));
            let at = message.at;
            if let Some(place) = places.get(url) {
                let known = &mut found[*place];
                known.at = at;
                if let Some(words) = words {
                    known.name = words;
                }
            } else {
                places.insert(url.to_owned(), found.len());
                found.push(Link {
                    name: words.unwrap_or_else(|| place_of(url).to_owned()),
                    at,
                    url: url.to_owned(),
                });
            }
        }
    }
    found
}

fn links_of(thread: &SharedString, detail: &ThreadDetail) -> Vec<Item> {
    let messages = detail.messages.iter().map(|message| &**message);
    links_in(messages)
        .into_iter()
        .map(|Link { name, at, url }| {
            let host = Url::parse(&url)
                .ok()
                .and_then(|url| url.host_str().map(ToOwned::to_owned))
                .map(|host| host.trim_start_matches("www.").to_owned());
            Item {
                id: format!("link:{url}").into(),
                thread: thread.clone(),
                about: host.filter(|_| name != place_of(&url)).map(Into::into),
                name: name.into(),
                at,
                what: What::Link(url.into()),
            }
        })
        .collect()
}

/// A thread's own files and links.
pub fn own_items(thread: &SharedString, detail: &ThreadDetail) -> Vec<Item> {
    let mut items = files_of(thread, detail);
    items.extend(links_of(thread, detail));
    items
}

pub fn page_item(thread: &SharedString, page: &PageInfo) -> Item {
    Item {
        id: format!("page:{}", page.id).into(),
        thread: thread.clone(),
        name: page.title.clone().into(),
        about: page.shared.as_ref().map(|_| "Shared".into()),
        at: page.at,
        what: What::Page(page.clone()),
    }
}

impl Item {
    /// A picture or video, which the viewer shows among the others.
    pub fn media(&self) -> Option<&Attachment> {
        match &self.what {
            What::File(file) if is_media(&file.name, &file.kind) => Some(file),
            _ => None,
        }
    }
}
