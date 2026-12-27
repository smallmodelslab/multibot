//! Plain text and code, as it is written.

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px, relative,
};
use gpui_component::{
    input::{Editor, EditorState},
    v_flex,
};

use crate::ui::muted;

/// A line longer than this, as in minified code, is cut into several.
const LONGEST_LINE: usize = 8000;

pub struct Lines {
    editor: Entity<EditorState>,
    /// What it leaves out.
    note: Option<SharedString>,
    /// Words rather than code.
    prose: bool,
}

fn cut(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    if text.lines().all(|line| line.len() <= LONGEST_LINE) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + text.len() / LONGEST_LINE);
    for line in text.split_inclusive('\n') {
        let mut length = 0;
        for letter in line.chars() {
            if length >= LONGEST_LINE && letter != '\n' {
                out.push('\n');
                length = 0;
            }
            out.push(letter);
            length += letter.len_utf8();
        }
    }
    out
}

impl Lines {
    pub fn new(
        text: &str,
        note: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cut(text);
        Self {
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
            .child(div().flex_1().min_h_0().child(editor))
            .children(
                self.note
                    .clone()
                    .map(|note| muted(note, cx).px(px(20.)).py(px(10.))),
            )
    }
}
