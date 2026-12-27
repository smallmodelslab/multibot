//! Switching a thread between its transcript and its board.

use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};
use multibot_client::protocol::Role;

use super::Conversation;
use crate::{
    kept::keep,
    nav::go,
    sending, store,
    theme::ActivePalette as _,
    toast,
    ui::{muted, quiet_button},
    whiteboard::Stage,
    window::STRIP,
};

impl Conversation {
    pub(super) fn hold(&self, cx: &App) -> Option<SharedString> {
        let hold = self.talk.hold();
        if !self.on_board || hold.is_some() {
            return hold;
        }
        let state = store::state(cx)?;
        let old = state.hosts.iter().find(|host| {
            (host.this || host.id == self.talk.thread.server) && !host.can(crate::whiteboard::REPL)
        })?;
        let computer = if old.this {
            "this computer"
        } else {
            old.name.as_str()
        };
        Some(format!("Update Multibot on {computer} to ask about the board.").into())
    }

    /// An empty thread needs a server-side board before the first stroke.
    pub(super) fn start_board(&self, window: &mut Window, cx: &mut Context<Self>) {
        let made = sending::make(&self.talk.id, true, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = made.await {
                this.update_in(cx, |this, window, cx| {
                    this.show_board(false, window, cx);
                    toast::error(&error, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn flush_board(&self, cx: &mut Context<Self>) {
        if let Some(stage) = &self.stage {
            stage.update(cx, |stage, cx| stage.flush(cx));
        }
    }

    pub(super) fn show_board(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_board == on {
            return;
        }
        self.on_board = on;
        keep(cx, |kept| {
            if on {
                kept.boards.insert(self.talk.id.to_string());
            } else {
                kept.boards.remove(self.talk.id.as_ref());
            }
        });
        if on {
            self.finding = false;
            go(cx, |nav| {
                nav.details = false;
                nav.beside = None;
            });
            if self.talk.starts {
                self.start_board(window, cx);
            }
        } else {
            self.flush_board(cx);
        }
        self.composer.update(cx, |composer, cx| {
            composer.board = on;
            composer.take_back(window, cx);
            composer.hold = self.hold(cx);
            composer.rehint(window, cx);
            composer
                .field
                .update(cx, |field, cx| field.focus(window, cx));
        });
        cx.notify();
    }

    /// The model's live text goes above the prompt, outside the drawing.
    pub(super) fn board(
        &mut self,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let talk = &self.talk;
        let thread = &talk.thread;
        let colors = cx.palette();
        let page = v_flex()
            .opacity(opacity)
            .flex_1()
            .min_h_0()
            .pt(STRIP)
            .px(px(12.))
            .pb(px(10.))
            .gap(px(8.));
        if talk.starts {
            return page
                .items_center()
                .justify_center()
                .child(muted("Opening board…", cx));
        }
        let stage = self
            .stage
            .get_or_insert_with(|| cx.new(|cx| Stage::new(talk.id.clone(), window, cx)))
            .clone();
        let error = thread
            .last
            .as_ref()
            .filter(|last| last.board && last.role == Role::Error);
        let answer = self
            .stream
            .as_deref()
            .or(thread.board_text.as_deref())
            .filter(|text| !text.is_empty())
            .or(thread.working.as_deref());
        page.child(div().flex_1().min_h_0().child(stage))
            .when(thread.waiting > 0 || thread.drafts > 0, |page| {
                page.child(h_flex().justify_center().child(
                    quiet_button("review-chat", "Review in chat").on_click(
                        cx.listener(|this, _, window, cx| this.show_board(false, window, cx)),
                    ),
                ))
            })
            .when_some(error.map(|error| error.words()).or(answer), |page, text| {
                page.child(
                    div()
                        .id("board-answer")
                        .w_full()
                        .max_w(px(736.))
                        .mx_auto()
                        .px(px(24.))
                        .max_h(px(88.))
                        .overflow_y_scroll()
                        .track_scroll(&self.stream_scroll)
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(if error.is_some() {
                            colors.red
                        } else {
                            colors.link
                        })
                        .child(text.to_owned()),
                )
            })
    }
}
