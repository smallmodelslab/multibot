//! How lists, quotes and files say something in a line.

use std::sync::LazyLock;

use multibot_client::protocol::{Message, Thread};
use regex::Regex;

static MARKS: LazyLock<[(Regex, &str); 8]> = LazyLock::new(|| {
    [
        (r"!?\[([^\]]*)\]\([^)]*\)", "$1"),
        (r"(?m)^\s*(?:#{1,6}|>)\s+", ""),
        (r"\s*\|\s*", " "),
        (r"\*\*|~~|`", ""),
        (r"(^|[^\w*])\*(\S(?:[^*]*\S)?)\*", "$1$2"),
        (r"(^|[^\w])__(\S(?:.*?\S)?)__", "$1$2"),
        (r"(^|[^\w])_(\S(?:[^_]*\S)?)_", "$1$2"),
        (r"\s+", " "),
    ]
    .map(|(pattern, with)| (Regex::new(pattern).unwrap(), with))
});

/// A message's text without what markdown means by its marks: `user_id` keeps
/// its own.
pub fn preview(text: &str) -> String {
    let mut text = text.to_owned();
    for (marks, with) in MARKS.iter() {
        text = marks.replace_all(&text, *with).into_owned();
    }
    text.trim().to_owned()
}

/// What a thread last said, or what it is for before it said anything.
pub fn thread_preview(thread: &Thread) -> String {
    let Some(last) = &thread.last else {
        return preview(&thread.instructions);
    };
    preview(&match (&last.draft, &last.to, &last.from) {
        (Some(draft), ..) => format!("iMessage to {}: {}", draft.to, draft.text),
        (_, Some(to), _) => format!("To {}: {}", to.name, last.text),
        (.., Some(from)) => format!("{}: {}", from.name, last.text),
        _ => last.quoted(),
    })
}

/// What the composer shows of the message replied to or edited.
pub fn excerpt(text: &str) -> String {
    let mut chars = text.chars();
    let start: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        start + "…"
    } else {
        start
    }
}

pub fn excerpt_of(message: &Message) -> String {
    excerpt(&preview(&message.quoted()))
}

pub fn bytes(size: u64) -> String {
    let size = size as f64;
    match size {
        ..1024. => format!("{size} B"),
        ..1_048_576. => format!("{:.0} KB", size / 1024.),
        ..1_073_741_824. => format!("{:.1} MB", size / 1_048_576.),
        _ => format!("{:.1} GB", size / 1_073_741_824.),
    }
}
