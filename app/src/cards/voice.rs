//! What the bot said aloud: a voice memo, and what a voice chat leaves, each a
//! line high until it opens on its transcript.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_base::SelectableText;
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    collapsible::Collapsible,
    h_flex, v_flex,
};
use multibot_client::protocol::feature_command;
use multibot_live::{MemoPlayer, MemoProblem, Playing};
use serde::Deserialize;
use serde_json::json;

use super::{CardView, Look, Place};
use crate::{
    store,
    theme::{ActivePalette as _, SEMIBOLD},
    toast,
    ui::{Held as _, IconName, icon, moving},
};

/// How many levels a memo is drawn with.
const BARS: usize = 48;

/// A length as a clock shows it, such as 1:05.
fn length(seconds: f64) -> String {
    let whole = seconds.max(0.).round() as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A row that opens on its transcript.
fn opening(
    row: impl IntoElement,
    open: bool,
    button: Button,
    words: AnyElement,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let colors = cx.palette();
    let turn = moving("turn", f32::from(u8::from(open)), 180, window, cx);
    let button = button
        .small()
        .outline()
        .child(
            h_flex().gap(px(4.)).child("Transcript").child(
                icon(IconName::ChevronDown)
                    .size(px(14.))
                    .text_color(colors.text_secondary)
                    .rotate(gpui::radians(turn * std::f32::consts::PI)),
            ),
        )
        .aria_expanded(open)
        .flex_shrink_0();
    Collapsible::new()
        .motion_id("transcript")
        .open(open)
        .w(px(376.))
        .max_w_full()
        .child(
            h_flex()
                .gap(px(12.))
                .justify_between()
                .text_size(px(13.))
                .child(row)
                .child(button),
        )
        .content(
            div().pt(px(8.)).pb(px(4.)).child(
                div()
                    .id("words")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .bg(colors.background_0)
                    .text_size(px(13.))
                    .child(words),
            ),
        )
        .into_any_element()
}

#[derive(Deserialize)]
pub(super) struct Sound {
    id: String,
    text: String,
    seconds: Option<f64>,
    levels: Option<Vec<f32>>,
}

pub(super) struct Memo {
    open: bool,
    player: Entity<MemoPlayer>,
    _subscriptions: [Subscription; 2],
}

/// How loud the memo is along it, the part that played over the rest.
fn levels(levels: Option<&[f32]>, played: f32, cx: &gpui::App) -> impl IntoElement + use<> {
    let colors = cx.palette();
    let quiet = vec![0.2; BARS];
    let levels = levels.unwrap_or(&quiet).to_vec();
    let count = levels.len().max(1) as f32;
    h_flex()
        .h(px(24.))
        .gap(px(2.))
        .min_w_0()
        .overflow_hidden()
        .children(levels.into_iter().enumerate().map(move |(index, level)| {
            let on = (index as f32 + 0.5) / count <= played;
            div()
                .flex_shrink_0()
                .w(px(2.))
                .h(px(5. + level.clamp(0., 1.) * 17.))
                .rounded_full()
                .bg(if on { colors.text } else { colors.text_muted })
        }))
}

impl Look for Memo {
    const FEATURE: &'static str = "voice";
    type Data = Sound;

    fn new(sound: &Sound, of: &Place, _: &mut Window, cx: &mut Context<CardView<Self>>) -> Self {
        let runtime = store::runtime(cx);
        let player = cx.new(|_| MemoPlayer::new(runtime, of.talk.id.clone(), sound.id.clone()));
        Self {
            open: false,
            _subscriptions: [
                cx.observe(&player, |_, _, cx| cx.notify()),
                cx.subscribe(&player, |_, _, MemoProblem(problem), cx| {
                    toast::failed(problem.clone(), cx);
                }),
            ],
            player,
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let open = this.look.open;
        let player = this.look.player.read(cx);
        let (state, played) = (player.state(), player.played());
        let (mark, label) = if state == Playing::Playing {
            (IconName::Pause, "Pause voice memo")
        } else {
            (IconName::Play, "Play voice memo")
        };
        let hold = this.hold(cx).filter(|_| state == Playing::Stopped);
        let round = ButtonCustomVariant::new(cx)
            .color(colors.accent)
            .foreground(colors.accent_text)
            .hover(colors.accent.opacity(0.85))
            .active(colors.accent.opacity(0.75));
        let play = Button::new("play")
            .custom(round)
            .icon(icon(mark).size(px(14.)))
            .size(px(32.))
            .rounded(px(16.))
            .accessibility_label(label)
            .loading(state == Playing::Loading)
            .on_click(cx.listener(|this, _, _, cx| {
                this.look
                    .player
                    .update(cx, |player, cx| match player.state() {
                        Playing::Playing => player.pause(cx),
                        _ => player.play(None, cx),
                    });
            }))
            .held(hold);
        let row = h_flex()
            .gap(px(10.))
            .min_w_0()
            .child(play)
            .child(levels(this.data.levels.as_deref(), played, cx))
            .children(this.data.seconds.map(|seconds| {
                div()
                    .text_color(colors.text_secondary)
                    .child(length(seconds))
            }));
        let words = div()
            .px(px(10.))
            .py(px(8.))
            .child(SelectableText::new("said", this.data.text.clone()))
            .into_any_element();
        let button = Button::new("open")
            .accessibility_label(if open {
                "Hide transcript"
            } else {
                "Show transcript"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.look.open = !this.look.open;
                cx.notify();
            }));
        opening(row, open, button, words, window, cx)
    }
}

#[derive(Deserialize)]
pub(super) struct Chat {
    id: String,
    seconds: f64,
}

#[derive(Clone, Deserialize)]
struct Turn {
    role: String,
    text: String,
}

#[derive(Default)]
pub(super) struct VoiceChat {
    open: bool,
    loading: bool,
    /// What was said, had once the user first opens it.
    turns: Option<Vec<Turn>>,
}

impl CardView<VoiceChat> {
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.look.loading {
            return;
        }
        cx.notify();
        if self.look.open || self.look.turns.is_some() {
            self.look.open = !self.look.open;
            return;
        }
        self.look.loading = true;
        let input = json!({ "id": self.data.id });
        let asks = feature_command("voice", "chat", Some(self.thread()), input);
        let asked = store::call::<Vec<Turn>>(asks, cx);
        cx.spawn(async move |this, cx| {
            let turns = asked.await;
            this.update(cx, |this, cx| {
                this.look.loading = false;
                match turns {
                    Ok(turns) => {
                        this.look.turns = Some(turns);
                        this.look.open = true;
                    }
                    Err(error) => toast::error(&error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Look for VoiceChat {
    const FEATURE: &'static str = "voice";
    type Data = Chat;

    fn new(_: &Chat, _: &Place, _: &mut Window, _: &mut Context<CardView<Self>>) -> Self {
        Self::default()
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let colors = cx.palette();
        let VoiceChat {
            open,
            loading,
            turns,
        } = &this.look;
        let name = this.name().clone();
        let words = v_flex()
            .children(turns.iter().flatten().enumerate().map(|(index, turn)| {
                v_flex()
                    .px(px(10.))
                    .py(px(8.))
                    .when(index > 0, |turn| {
                        turn.border_t_1().border_color(colors.border)
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(SEMIBOLD)
                            .text_color(colors.text_secondary)
                            .child(if turn.role == "user" {
                                SharedString::from("You")
                            } else {
                                name.clone()
                            }),
                    )
                    .child(SelectableText::new(("said", index), turn.text.clone()))
            }))
            .into_any_element();
        let row = h_flex()
            .gap(px(8.))
            .child(icon(IconName::AudioLines))
            .child("Voice chat")
            .child(
                div()
                    .text_color(colors.text_secondary)
                    .child(length(this.data.seconds)),
            );
        let open = *open;
        let button = Button::new("open")
            .accessibility_label(if open {
                "Hide transcript"
            } else {
                "Show transcript"
            })
            .loading(*loading)
            .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
            .held(this.hold(cx).filter(|_| turns.is_none()));
        opening(row, open, button, words, window, cx)
    }
}
