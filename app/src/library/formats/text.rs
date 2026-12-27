//! Plain text and code, as it is written.

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px, relative,
};
use gpui_component::{
    input::{Copy, Editor, EditorState},
    v_flex,
};

use crate::ui::muted;

/// A line longer than this, as in minified code, is cut into several.
const LONGEST_LINE: usize = 8000;

pub struct Lines {
    editor: Entity<EditorState>,
    /// Where in it lines were cut.
    cuts: Vec<usize>,
    /// What it leaves out.
    note: Option<SharedString>,
    /// Words rather than code.
    prose: bool,
}

fn cut(text: &str) -> (String, Vec<usize>) {
    let text = text.replace("\r\n", "\n");
    let mut cuts = Vec::new();
    if text.lines().all(|line| line.len() <= LONGEST_LINE) {
        return (text, cuts);
    }
    let mut out = String::with_capacity(text.len() + text.len() / LONGEST_LINE);
    for line in text.split_inclusive('\n') {
        let mut length = 0;
        for letter in line.chars() {
            if length >= LONGEST_LINE && letter != '\n' {
                cuts.push(out.len());
                out.push('\n');
                length = 0;
            }
            out.push(letter);
            length += letter.len_utf8();
        }
    }
    (out, cuts)
}

impl Lines {
    pub fn new(
        text: &str,
        note: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (text, cuts) = cut(text);
        Self {
            cuts,
            editor: cx.new(|cx| {
                EditorState::new(window, cx)
                    .line_number(false)
                    .folding(false)
                    .indent_guides(false)
                    .searchable(false)
                    .soft_wrap(true)
                    .default_value(text)
            }),
            note,
            prose: false,
        }
    }

    /// Copies what is selected as the file has it, in whole lines.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let text = editor.value();
        let mut selected = editor.selections();
        selected.sort_by_key(|(range, _)| range.start);
        let copied: Vec<_> = selected
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, _)| {
                let mut whole = String::with_capacity(range.len());
                let mut from = range.start;
                for &cut in self.cuts.iter().filter(|cut| range.contains(cut)) {
                    whole.push_str(&text[from..cut]);
                    from = cut + 1;
                }
                whole + &text[from..range.end]
            })
            .collect();
        if !copied.is_empty() {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(copied.join("\n")));
        }
    }

    pub fn prose(mut self) -> Self {
        self.prose = true;
        self
    }
}

impl Render for Lines {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut editor = Editor::new(&self.editor)
            .readonly(true)
            .appearance(false)
            .bordered(false)
            .h(relative(1.))
            .px(px(20.))
            .py(px(16.))
            .line_height(relative(1.5));
        if self.prose {
            let family = window.text_style().font_family;
            editor = editor.font_family(family).text_size(px(13.));
        }
        v_flex()
            .size_full()
            .capture_action(cx.listener(Self::copy))
            .child(div().flex_1().min_h_0().child(editor))
            .children(
                self.note
                    .clone()
                    .map(|note| muted(note, cx).px(px(20.)).py(px(10.))),
            )
    }
}
