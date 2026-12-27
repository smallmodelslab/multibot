//! Brings over what another AI assistant knows about the user.

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::{
    Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use multibot_client::protocol::command;
use serde_json::{Value, json};

use super::parts::{Doing, copy, feature_hold, follow, form, labeled, on_escape, stands, under};
use crate::{
    nav::open_thread,
    store,
    theme::ActivePalette as _,
    ui::{Held as _, IconName, boxed, focus_soon, icon, main_button, quiet_button, row, section},
};

/// What the user asks the other assistant.
const ASK: &str = "List everything you know about me, from your memory and our past chats, for another assistant to remember. Put one thing on each line, in my own words where you have them, under these headings: About me, such as my name, time zone and work; Preferences, how I like you to work and write; Rules, what I told you to always or never do; Work, what we did and when. Leave out guesses, passwords, card numbers, addresses and phone numbers. Answer with the list alone.";

pub struct Memory {
    answer: Entity<TextareaState>,
    open: bool,
    sending: Doing,
    _subscriptions: Vec<Subscription>,
}

impl Memory {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let answer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 14)
                .placeholder("Paste it here")
        });
        Self {
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.subscribe(&answer, |this, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.sending.problem = None;
                        cx.notify();
                    }
                }),
            ],
            answer,
            open: false,
            sending: Doing::default(),
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.sending.busy {
            self.open = false;
            self.sending.clear();
            cx.notify();
        }
    }

    /// Tells the main thread, which saves what is worth keeping and says so.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(threads) = store::threads(cx) else {
            return;
        };
        let main = threads.bot.main.clone();
        let answer = self.answer.read(cx).value().trim().to_owned();
        let text = format!(
            "Add this to your memory. It's what another AI assistant knows about me:\n\n{answer}"
        );
        let say = json!({ "threadId": main, "text": text, "uploads": [] });
        let sent = store::call::<Value>(command("thread.send", say), cx);
        follow(
            self,
            |this| &mut this.sending,
            sent,
            window,
            cx,
            // With Settings closed meanwhile, the user is left where they are.
            move |_, _, _, cx| open_thread(main, cx),
        );
    }
}

impl Render for Memory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let busy = self.sending.busy;
        let empty = self.answer.read(cx).value().trim().is_empty();
        let hold = store::state(cx)
            .and_then(|state| feature_hold("memory", &state))
            .or_else(|| empty.then(|| "Paste the other assistant's answer first".into()));
        let start = quiet_button("start-import", "Start import").on_click(cx.listener(
            |this, _, window, cx| {
                this.open = true;
                focus_soon(gpui::Focusable::focus_handle(&this.answer, cx), window);
                cx.notify();
            },
        ));
        let line = row(stands(
            "Import",
            "Bring over what another AI assistant knows about you.",
            None,
            cx,
        ))
        .icon(icon(IconName::Brain))
        .children((!self.open).then_some(start));
        let bordered = || div().border_1().border_color(colors.border).rounded(px(8.));
        let ask = bordered().child(
            h_flex()
                .items_start()
                .gap(px(8.))
                .pl(px(10.))
                .pr(px(4.))
                .py(px(4.))
                .line_height(px(20.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(colors.text_secondary)
                        .child(ASK),
                )
                .child(
                    div()
                        .my(px(-2.))
                        .child(copy("copy-ask", "Copy what to ask", ASK)),
                ),
        );
        let answer = bordered().child(
            Textarea::new(&self.answer)
                .aria_label("Its answer")
                .appearance(false)
                .disabled(busy)
                .xsmall()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(13.))
                .line_height(px(20.)),
        );
        let fields = [
            labeled("Ask it this", ask, cx).into_any_element(),
            labeled("Its answer", answer, cx).into_any_element(),
        ];
        let buttons = h_flex()
            .gap(px(6.))
            .child(
                quiet_button("cancel-import", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .held(busy.then_some("Sending it to Multibot…")),
            )
            .child(
                main_button("add-to-memory", "Add to memory")
                    .loading(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                    .held(hold.filter(|_| !busy)),
            );
        let close = cx.listener(|this, (), _, cx| this.close(cx));
        let problem = self.sending.problem.clone();
        let form = under(
            "import-memory",
            self.open,
            move |cx| {
                on_escape(
                    form(fields, problem.as_ref(), buttons, cx),
                    move |window, cx| close(&(), window, cx),
                )
                .into_any_element()
            },
            window,
            cx,
        );
        section("Memory").child(boxed().child(v_flex().child(line).children(form)))
    }
}
