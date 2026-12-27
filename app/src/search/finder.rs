//! Finds words in the conversation on screen, over its top: the newest message
//! with them first, then older ones.

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    h_flex,
    input::{Enter, Escape, Input, InputEvent, InputState},
    text::{RangeHighlight, TextViewState},
};
use multibot_client::protocol::ThreadDetail;
use regex::Regex;

use super::matching::{line_with, matcher, words_pattern};
use crate::{
    shortcuts::label,
    store,
    theme::ActivePalette as _,
    ui::{Floating as _, Held as _, IconName, icon_button},
};

/// Places in a text, and how each is lit.
type Marks = Vec<(Range<usize>, HighlightStyle)>;

pub enum FinderEvent {
    /// Goes to a message.
    Show(SharedString),
    Close,
}

pub struct Finder {
    thread: SharedString,
    field: Entity<InputState>,
    words: String,
    word: Option<Regex>,
    /// What it was last looked for in.
    said: Option<Arc<ThreadDetail>>,
    /// The messages with the words, the newest first.
    ids: Vec<SharedString>,
    /// The one shown: the newest, then those stepped to.
    shown: Option<SharedString>,
    /// It is yet to be brought into sight.
    seeks: bool,
    /// How often the words changed.
    turn: usize,
    /// What the text of each message was lit for last.
    lit: HashMap<SharedString, (usize, bool, usize)>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<FinderEvent> for Finder {}

/// What the words are lit in, and those of the message shown.
fn lights(dark: bool) -> [(Hsla, Hsla); 2] {
    let (all, words) = if dark {
        (rgb(0x6b_5510), rgb(0xf4_f4f5))
    } else {
        (rgb(0xff_e58a), rgb(0x1d_1d1f))
    };
    let now = if dark { rgb(0xf5_b85a) } else { rgb(0xff_b02e) };
    [
        (all.into(), words.into()),
        (now.into(), rgb(0x1d_1d1f).into()),
    ]
}

impl Finder {
    pub fn new(thread: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this thread"));
        field.update(cx, |field, cx| field.focus(window, cx));
        let subscriptions = [
            cx.subscribe(&field, |this, field, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let words = field.read(cx).value().to_string();
                    this.write(words, cx);
                }
            }),
            cx.observe(&store::store(cx), |this, _, cx| this.look(cx)),
        ];
        Self {
            thread,
            field,
            words: String::new(),
            word: None,
            said: None,
            ids: Vec::new(),
            shown: None,
            seeks: false,
            turn: 0,
            lit: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Asked for again, it takes other words.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    }

    fn write(&mut self, words: String, cx: &mut Context<Self>) {
        self.words = words;
        self.said = None;
        self.shown = None;
        self.turn += 1;
        self.look(cx);
        if let Some(newest) = self.ids.first().cloned() {
            self.show(newest, cx);
        }
    }

    /// Looks again as more is said.
    fn look(&mut self, cx: &mut Context<Self>) {
        let detail = store::thread(&self.thread, cx);
        let same = match (&detail, &self.said) {
            (Some(now), Some(before)) => Arc::ptr_eq(now, before),
            _ => false,
        };
        if same {
            return;
        }
        let each = matcher(&self.words);
        self.word = each.as_ref().map(|_| words_pattern(self.words.trim()));
        self.ids = match (&each, &self.word, &detail) {
            (Some(each), Some(word), Some(detail)) => detail
                .messages
                .iter()
                .rev()
                .filter(|message| line_with(message, each).is_some_and(|line| word.is_match(&line)))
                .map(|message| message.id.clone().into())
                .collect(),
            _ => Vec::new(),
        };
        self.said = detail;
        cx.notify();
    }

    fn at(&self) -> usize {
        let shown = self.shown.as_ref();
        shown
            .and_then(|shown| self.ids.iter().position(|id| id == shown))
            .unwrap_or(0)
    }

    fn show(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.shown = Some(id.clone());
        self.seeks = true;
        cx.emit(FinderEvent::Show(id));
        cx.notify();
    }

    /// To an older one, or back to a newer, past the end to the other.
    fn step(&mut self, older: bool, cx: &mut Context<Self>) {
        let count = self.ids.len();
        if count == 0 {
            return;
        }
        let by = if older { 1 } else { count - 1 };
        let id = self.ids[(self.at() + by) % count].clone();
        self.show(id, cx);
    }

    /// The words in the text of a message as it is drawn.
    fn places(&self, text: &str) -> Vec<Range<usize>> {
        let word = self.word.iter();
        word.flat_map(|word| word.find_iter(text).map(|found| found.range()))
            .collect()
    }

    /// How the words in a message of the user's are lit, and the place to
    /// bring into sight.
    pub fn marks(
        &self,
        id: &str,
        text: &str,
        cx: &Context<super::super::conversation::Conversation>,
    ) -> (Marks, Option<Range<usize>>) {
        let now = self.shown.as_deref() == Some(id);
        let (light, words) = lights(cx.palette().dark)[usize::from(now)];
        let places = self.places(text);
        let first = places.first().cloned().filter(|_| now && self.seeks);
        let style = HighlightStyle {
            background_color: Some(light),
            color: Some(words),
            ..HighlightStyle::default()
        };
        let marks = places.into_iter().map(|place| (place, style)).collect();
        (marks, first)
    }

    /// It is in sight now.
    pub fn sought(&mut self) {
        self.seeks = false;
    }

    /// Lights the words in a message of the bot's, once for what it says.
    pub fn light(&mut self, id: &str, text: &Entity<TextViewState>, cx: &mut Context<Self>) {
        let now = self.shown.as_deref() == Some(id);
        let drawn = text.read(cx).rendered_text();
        let drawn = drawn.as_str();
        let is = (self.turn, now, drawn.len());
        let seeks = now && self.seeks;
        if self.lit.get(id) == Some(&is) && !seeks {
            return;
        }
        self.lit.insert(id.to_owned().into(), is);
        let places = self.places(drawn);
        let (light, words) = lights(cx.palette().dark)[usize::from(now)];
        text.update(cx, |text, cx| {
            if seeks && let Some(first) = places.first() {
                text.reveal_range(first.clone(), cx).ok();
            }
            let marks = places
                .into_iter()
                .map(|place| RangeHighlight::new(place, light).with_foreground(words));
            text.set_range_highlights(marks, cx).ok();
        });
        if seeks {
            self.seeks = false;
        }
    }
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let written = !self.words.trim().is_empty();
        let hold = match (self.ids.is_empty(), written) {
            (false, _) => None,
            (_, true) => Some("No message here has that"),
            _ => Some("Write what to find first"),
        };
        let count = written.then(|| {
            if self.ids.is_empty() {
                "None".to_owned()
            } else {
                format!("{} of {}", self.at() + 1, self.ids.len())
            }
        });
        let step = |id: &'static str, name, says: &str, keys: &str, older: bool| {
            let says = format!("{says}  {}", label(keys, cx));
            (id, name, says, older)
        };
        let steps = [
            step("older", IconName::ChevronUp, "Older", "enter", true),
            step(
                "newer",
                IconName::ChevronDown,
                "Newer",
                "shift-enter",
                false,
            ),
        ];
        h_flex()
            .id("finder")
            .occlude()
            .w_full()
            .h(px(36.))
            .floating(px(14.), cx)
            .capture_action(cx.listener(|this, enter: &Enter, _, cx| {
                cx.stop_propagation();
                this.step(!enter.shift, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(FinderEvent::Close);
            }))
            .child(
                Input::new(&self.field)
                    .aria_label("Find in this thread")
                    .appearance(false)
                    .flex_1()
                    .min_w_0()
                    .pl(px(14.))
                    .pr(px(4.)),
            )
            .children(count.map(|count| {
                div()
                    .flex_shrink_0()
                    .pl(px(4.))
                    .pr(px(10.))
                    .text_size(px(12.))
                    .text_color(colors.text_muted)
                    .child(count)
            }))
            // What moves through what was found, set apart from it.
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h_full()
                    .gap(px(2.))
                    .px(px(4.))
                    .border_l_1()
                    .border_color(colors.border)
                    .children(steps.map(|(id, name, says, older)| {
                        icon_button(id, name, says)
                            .when(hold.is_none(), |button| {
                                button.on_click(cx.listener(move |this, _, _, cx| {
                                    this.step(older, cx);
                                }))
                            })
                            .held(hold)
                    }))
                    .child(
                        icon_button(
                            "close-finder",
                            IconName::X,
                            format!("Close  {}", label("escape", cx)),
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FinderEvent::Close))),
                    ),
            )
    }
}
