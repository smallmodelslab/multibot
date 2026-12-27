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
    ui::{Floating as _, IconName, icon, moving, muted, quiet_button},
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
        if state
            .hosts
            .iter()
            .any(|host| host.this && !host.can(crate::whiteboard::REPL))
        {
            return Some(store::runtime_hint(cx).unwrap_or_else(|| {
                "Update the Multibot runtime on this computer to ask about the board.".into()
            }));
        }
        let server = state.hosts.iter().find(|host| {
            host.id == self.talk.thread.server && !host.can(crate::whiteboard::REPL)
        })?;
        Some(format!("Update Multibot on {} to ask about the board.", server.name).into())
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

    fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Entity<Stage> {
        self.stage
            .get_or_insert_with(|| {
                cx.new(|cx| Stage::new(self.talk.id.clone(), self.composer.clone(), window, cx))
            })
            .clone()
    }

    pub(super) fn open_board_at(
        &mut self,
        at: Option<[f64; 2]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_board(true, window, cx);
        if let Some(at) = at {
            let view = self.stage(window, cx).read(cx).view.clone();
            view.update(cx, |view, cx| view.visit(at, cx));
        }
    }

    /// Only the canvas takes up space. The controls and the model's live
    /// answer float above it and never become part of a board screenshot.
    pub(super) fn board(
        &mut self,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.palette();
        let page = div().opacity(opacity).relative().size_full();
        let page = if self.talk.starts {
            page.flex()
                .items_center()
                .justify_center()
                .child(muted("Opening board…", cx))
        } else {
            page.child(self.stage(window, cx))
        };
        let thread = &self.talk.thread;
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
        let size = window.viewport_size();
        let target = self
            .composer
            .read(cx)
            .target(cx)
            .zip(self.stage.as_ref())
            .map(|(at, stage)| stage.read(cx).view.read(cx).on_screen(at))
            .filter(|p| p.x >= px(0.) && p.x <= size.width && p.y >= px(0.) && p.y <= size.height);
        let pinned = moving(
            "pinned-prompt",
            if target.is_some() { 1. } else { 0. },
            160,
            window,
            cx,
        );
        // The same field follows a pin. When it pans out of sight the
        // field returns to the bottom, still addressed to that cell.
        let prompt = v_flex()
            .opacity(if target.is_some() {
                pinned
            } else {
                1. - pinned
            })
            .gap(px(6.))
            .children(
                self.stage
                    .as_ref()
                    .map(|stage| stage.read(cx).measure_prompt(target.is_some())),
            )
            .when(target.is_none(), |bar| {
                bar.absolute().bottom_0().left(px(224.)).right(px(224.))
            })
            .when(thread.waiting > 0 || thread.drafts > 0, |page| {
                page.child(h_flex().mx_auto().occlude().child(
                    quiet_button("review-chat", "Review in chat").on_click(
                        cx.listener(|this, _, window, cx| this.show_board(false, window, cx)),
                    ),
                ))
            })
            .when_some(
                error
                    .map(|error| error.words())
                    .or(answer.filter(|_| target.is_none() || thread.working.is_some())),
                |page, text| {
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
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(if error.is_some() {
                                colors.red
                            } else {
                                colors.link
                            })
                            .child(text.to_owned()),
                    )
                },
            )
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
        let page = page.child(back);
        if let Some(at) = target {
            let left = at.x + px(430.) > size.width;
            let above = at.y + px(240.) > size.height;
            let corner = match (left, above) {
                (false, false) => gpui::Anchor::TopLeft,
                (true, false) => gpui::Anchor::TopRight,
                (false, true) => gpui::Anchor::BottomLeft,
                (true, true) => gpui::Anchor::BottomRight,
            };
            let offset = gpui::point(
                px(if left { -12. } else { 12. }),
                px(if above { -8. } else { 8. }),
            );
            page.child(
                div()
                    .absolute()
                    .left(at.x - px(6.))
                    .top(at.y - px(6.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(colors.link)
                    .border_2()
                    .border_color(colors.field)
                    .shadow_sm(),
            )
            .child(
                gpui::anchored()
                    .position(at + offset)
                    .anchor(corner)
                    .snap_to_window_with_margin(gpui::Edges {
                        left: px(12.),
                        top: px(58.),
                        right: px(12.),
                        bottom: px(54.),
                    })
                    .child(prompt.w(px(410.))),
            )
        } else {
            page.child(prompt)
        }
    }
}
