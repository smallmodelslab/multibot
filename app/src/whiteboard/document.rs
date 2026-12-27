//! Typst source stays editable. Compile in the renderer before touching the
//! board so a syntax error or a cancelled edit leaves the previous sheet intact.

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    WindowExt as _, h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use multibot_whiteboard::{Document, Whiteboard};
use serde_json::json;

use crate::{
    store,
    theme::ActivePalette as _,
    typeset::Page,
    ui::{Held as _, heading, main_button, quiet_button},
};

struct Source {
    board: Entity<Whiteboard>,
    opened: Document,
    field: Entity<TextareaState>,
    rendering: bool,
    problem: Option<SharedString>,
    _changes: Subscription,
}

pub(super) fn edit(
    board: Entity<Whiteboard>,
    opened: &Document,
    window: &mut Window,
    cx: &mut App,
) {
    let field = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(8, 16)
            .submit_on_enter(false)
            .placeholder("= Research notes")
            .default_value(opened.source.clone())
    });
    let focus = field.read(cx).focus_handle(cx);
    let source = cx.new(|cx| Source {
        board,
        opened: opened.clone(),
        _changes: cx.subscribe(&field, |this: &mut Source, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.problem = None;
                cx.notify();
            }
        }),
        field,
        rendering: false,
        problem: None,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(px(560.).min(window.viewport_size().width - px(40.)))
            .overlay_closable(false)
            .title(heading("Typst document"))
            .on_ok(|_, _, _| false)
            .child(source.clone())
    });
    focus.focus(window, cx);
}

impl Source {
    fn hold(&self, cx: &App) -> Option<&'static str> {
        let text = self.field.read(cx).value();
        if self.rendering {
            Some("Rendering the document")
        } else if text.trim().is_empty() {
            Some("Write some Typst first")
        } else if text.as_ref() == self.opened.source {
            Some("Edit the source first")
        } else if text.len() > 128 * 1024 {
            Some("Split this into shorter documents")
        } else if store::state(cx).is_some_and(|state| {
            state
                .hosts
                .iter()
                .any(|host| host.this && !host.can(super::REPL))
        }) {
            Some("Update Multibot on this computer to typeset documents")
        } else {
            None
        }
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hold(cx).is_some() {
            return;
        }
        let source = self.field.read(cx).value().to_string();
        let page = store::ask::<Page>("typeset", json!([source]), cx);
        self.rendering = true;
        self.problem = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let page = page.await;
            this.update_in(cx, |this, window, cx| {
                this.rendering = false;
                cx.notify();
                if this.field.read(cx).value().as_ref() != source {
                    return;
                }
                let result = page.and_then(|page| {
                    this.board.update(cx, |board, cx| {
                        board.typeset(
                            &this.opened,
                            source,
                            page.png,
                            (page.width, page.height),
                            cx,
                        )
                    })
                });
                match result {
                    Ok(()) => {
                        window.close_dialog(cx);
                        this.board.focus_handle(cx).focus(window, cx);
                    }
                    Err(error) => this.problem = Some(error.to_string().into()),
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Source {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let action = if self.opened.id.is_some() {
            "Save"
        } else {
            "Add to board"
        };
        v_flex()
            .gap(px(12.))
            .child(
                Textarea::new(&self.field)
                    .aria_label("Typst source")
                    .text_size(px(14.))
                    .line_height(px(21.)),
            )
            .children(
                self.problem
                    .clone()
                    .map(|problem| div().text_color(cx.palette().red).child(problem)),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        quiet_button("cancel-typst", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        main_button("apply-typst", action)
                            .loading(self.rendering)
                            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)))
                            .held(self.hold(cx)),
                    ),
            )
    }
}
