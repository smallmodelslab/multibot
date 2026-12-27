//! Switching a thread between its transcript and its board.

use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{button::ButtonVariants as _, h_flex, v_flex};
use multibot_client::protocol::Role;

use super::Conversation;
use crate::{
    kept::keep,
    sending, store,
    theme::ActivePalette as _,
    toast,
    ui::{Floating as _, IconName, icon, muted, quiet_button},
    whiteboard::Stage,
    window::toggle_at,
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

    pub(crate) fn show_board(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Only the canvas takes up space. The controls and the model's live
    /// answer float above it and never become part of a board screenshot.
    pub(super) fn board(
        &mut self,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let talk = &self.talk;
        let thread = &talk.thread;
        let colors = cx.palette();
        let page = div().opacity(opacity).relative().size_full();
        let page = if talk.starts {
            page.flex()
                .items_center()
                .justify_center()
                .child(muted("Opening board…", cx))
        } else {
            let stage = self
                .stage
                .get_or_insert_with(|| cx.new(|cx| Stage::new(talk.id.clone(), window, cx)))
                .clone();
            page.child(stage)
        };
        let back = div()
            .absolute()
            .top(px(12.))
            .left(px(toggle_at(window)))
            .occlude()
            .p(px(4.))
            .rounded(px(11.))
            .bg(colors.field)
            .border_1()
            .border_color(colors.field_border)
            .shadow_md()
            .child(
                quiet_button("back-to-chat", "Chat")
                    .ghost()
                    .icon(icon(IconName::ChevronLeft))
                    .h(px(28.))
                    .rounded(px(7.))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_board(false, window, cx)),
                    ),
            );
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
        // Keep the zoom and undo controls reachable even in a small window.
        let prompt = v_flex()
            .absolute()
            .bottom_0()
            .left(px(224.))
            .right(px(224.))
            .gap(px(6.))
            .children(
                self.stage
                    .as_ref()
                    .map(|stage| stage.read(cx).measure_prompt()),
            )
            .when(thread.waiting > 0 || thread.drafts > 0, |page| {
                page.child(h_flex().mx_auto().occlude().child(
                    quiet_button("review-chat", "Review in chat").on_click(
                        cx.listener(|this, _, window, cx| this.show_board(false, window, cx)),
                    ),
                ))
            })
            .when_some(error.map(|error| error.words()).or(answer), |page, text| {
                page.child(
                    div()
                        .id("board-answer")
                        .occlude()
                        .w_full()
                        .max_w(px(712.))
                        .mx_auto()
                        .px(px(12.))
                        .py(px(4.))
                        .floating(px(12.), cx)
                        .shadow_sm()
                        .max_h(px(90.))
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
            .children(self.notice(cx).map(|notice| {
                div()
                    .mx_auto()
                    .occlude()
                    .floating(px(12.), cx)
                    .shadow_sm()
                    .pt(px(8.))
                    .child(notice)
            }))
            .child(self.composer.clone());
        page.child(back).child(prompt)
    }
}
