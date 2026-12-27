//! What a search takes for its words, as the servers' own takes them: whatever
//! their case and accents, all of them, in any order.

use std::{collections::HashMap, ops::Range, sync::LazyLock};

use gpui::{App, HighlightStyle, SharedString, StyledText};
use multibot_client::protocol::Message;
use regex::{Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization as _;

use crate::{theme::ActivePalette as _, words::preview};

/// The Latin letters taken for one another: each with no accent, then every
/// one that is it with some.
static ACCENTED: LazyLock<HashMap<char, String>> = LazyLock::new(|| {
    let mut accented: HashMap<char, String> = [('d', "đ"), ('i', "ı"), ('l', "ł"), ('o', "ø")]
        .map(|(base, letters)| (base, letters.to_owned()))
        .into();
    for letter in ('\u{df}'..='\u{24f}').chain('\u{1e00}'..='\u{1eff}') {
        let mut parts = letter.nfd();
        if let (Some(base @ 'a'..='z'), Some(_)) = (parts.next(), parts.next()) {
            accented.entry(base).or_default().push(letter);
        }
    }
    accented
});
static BASES: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
    ACCENTED
        .iter()
        .flat_map(|(base, letters)| letters.chars().map(|letter| (letter, *base)))
        .collect()
});

/// Finds some words as they are written.
pub fn words_pattern(words: &str) -> Regex {
    let mut pattern = String::new();
    for letter in words.nfc().collect::<String>().to_lowercase().chars() {
        let base = BASES.get(&letter).copied().unwrap_or(letter);
        if let Some(others) = ACCENTED.get(&base) {
            pattern.push_str(&format!("[{base}{others}]"));
        } else if letter.is_whitespace() {
            pattern.push_str(r"\s+");
        } else {
            pattern.push_str(&regex::escape(&letter.to_string()));
        }
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .size_limit(50 << 20)
        .build()
        .unwrap_or_else(|_| Regex::new("$^").unwrap())
}

/// Text with every one of a search's words, anywhere in it and in any order.
#[derive(Clone)]
pub struct Matcher {
    words: Vec<Regex>,
}

pub fn matcher(query: &str) -> Option<Matcher> {
    let mut words: Vec<&str> = query.split_whitespace().collect();
    // The longest, which the least has, is looked for first.
    words.sort_by_key(|word| std::cmp::Reverse(word.chars().count()));
    words.dedup();
    let words: Vec<_> = words.into_iter().map(words_pattern).collect();
    (!words.is_empty()).then_some(Matcher { words })
}

impl Matcher {
    pub fn within(&self, text: &str) -> bool {
        self.words.iter().all(|word| word.is_match(text))
    }

    /// Whether some text starts with one of them.
    pub fn starts(&self, text: &str) -> bool {
        self.words
            .iter()
            .any(|word| word.find(text).is_some_and(|found| found.start() == 0))
    }

    /// Where they are in some text, in order and apart.
    pub fn places(&self, text: &str) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = self
            .words
            .iter()
            .flat_map(|word| word.find_iter(text).map(|found| found.range()))
            .filter(|range| !range.is_empty())
            .collect();
        found.sort_by_key(|range| (range.start, range.end));
        let mut places: Vec<Range<usize>> = Vec::new();
        for range in found {
            match places.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => places.push(range),
            }
        }
        places
    }
}

/// Text with the words that were searched for in it marked.
pub fn marked(text: impl Into<SharedString>, found: Option<&Matcher>, cx: &App) -> StyledText {
    let text = text.into();
    let mark = HighlightStyle {
        background_color: Some(cx.palette().focus.opacity(0.24)),
        ..HighlightStyle::default()
    };
    let places = found.map_or_else(Vec::new, |found| found.places(&text));
    StyledText::new(text).with_highlights(places.into_iter().map(|place| (place, mark)))
}

/// A message as its conversation shows it, on one line, when it has what is
/// looked for: what only a message's markdown has, such as the address of a
/// link, is no words of its.
pub fn line_with(message: &Message, found: &Matcher) -> Option<String> {
    let text = message.words();
    if text.is_empty() || !found.within(text) {
        return None;
    }
    let line = if message.mine() && !message.text.is_empty() {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        preview(text)
    };
    found.within(&line).then_some(line)
}
