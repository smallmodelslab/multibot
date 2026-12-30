//! A message, and what can be done with it: hovering it shows a few quick
//! reactions, reply, and a menu with the rest, which a right click opens too.

use std::{f32::consts::TAU, sync::Arc, time::Duration};

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, AppContext as _, ClipboardItem, Context,
    Corners, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, relative, white,
};
use gpui_base::SelectableText;
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    text::{TextView, TextViewState},
    v_flex,
};
use multibot_client::protocol::{
    Forwarded, Message, Quote, REACTIONS, Role, command, comments_text,
};
use serde_json::json;

use super::Conversation;
use crate::{
    attention::THINKING,
    files,
    library::{copy_picture, with_cards},
    nav::open_message,
    sending::{is_pending, sending},
    store::{self, Key},
    talk::{Talk, targets},
    theme::{ActivePalette as _, SEMIBOLD, bot_color},
    time::time_of,
    ui::{Floating as _, IconName, confirm, icon, menu_icon, moving, prose, quiet_button},
    words::preview,
};

const LIT_MS: u64 = 1400;

/// The user's own words in a message: none in one sent with comments alone,
/// whose text says them.
fn words_of(message: &Message) -> &str {
    if !message.comments.is_empty() && message.text == comments_text(&message.comments) {
        ""
    } else {
        &message.text
    }
}

/// Its words, to copy or pass on: a message of the bot's that shows files has
/// none of its own.
fn copied(message: &Message) -> &str {
    if message.files.is_empty() {
        message.words()
    } else {
        ""
    }
}

/// Adds or takes back the user's reaction, shown at once.
fn react(thread: &SharedString, id: &str, emoji: &str, cx: &mut gpui::App) {
    store::patch_thread(thread, cx, |detail| {
        let Some(message) = detail.messages.iter_mut().find(|each| each.id == id) else {
            return;
        };
        let reactions = &mut Arc::make_mut(message).reactions;
        match reactions.iter().position(|each| each == emoji) {
            Some(at) => drop(reactions.remove(at)),
            None => reactions.push(emoji.into()),
        }
    });
    store::send(
        command(
            "message.react",
            json!({ "threadId": &**thread, "messageId": id, "emoji": emoji }),
        ),
        Some(Key::Thread(thread.clone())),
        cx,
    );
}

/// Everything to do with a message, in the bar's menu and on a right click
/// alike.
#[derive(Clone)]
struct Acts {
    talk: Talk,
    author: SharedString,
    message: Arc<Message>,
    conversation: WeakEntity<Conversation>,
}

impl Acts {
    fn reply(&self, window: &mut Window, cx: &mut gpui::App) {
        let message = self.message.clone();
        self.conversation
            .update(cx, |this, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.reply(message, window, cx));
            })
            .ok();
    }

    fn edit(&self, window: &mut Window, cx: &mut gpui::App) {
        let message = self.message.clone();
        self.conversation
            .update(cx, |this, cx| {
                let words = words_of(&message).to_owned();
                this.composer.update(cx, |composer, cx| {
                    composer.edit(message, &words, window, cx);
                });
            })
            .ok();
    }

    fn delete(&self, window: &mut Window, cx: &mut gpui::App) {
        let answered = confirm("Delete this message?", None, "Delete", true, window, cx);
        let (thread, id) = (self.talk.id.clone(), self.message.id.clone());
        cx.spawn(async move |cx| {
            if answered.await == Ok(true) {
                cx.update(|cx| {
                    let args = json!({ "threadId": &*thread, "messageId": id });
                    store::send(command("message.delete", args), None, cx);
                });
            }
        })
        .detach();
    }

    fn menu(&self, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let act = |run: fn(&Self, &mut Window, &mut gpui::App)| {
            let acts = self.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                run(&acts, window, cx);
            }
        };
        let message = &self.message;
        let files = if message.files.is_empty() {
            &message.attachments
        } else {
            &message.files
        };
        let picture = match files.as_slice() {
            [file] if file.kind.starts_with("image/") => Some(file.clone()),
            _ => None,
        };
        let words = copied(message).to_owned();
        menu.min_w(px(176.))
            .item(
                PopupMenuItem::new("Reply")
                    .icon(menu_icon(IconName::Reply))
                    .on_click(act(Self::reply)),
            )
            .when(!files.is_empty(), |menu| {
                let paths: Vec<_> = files.iter().map(|file| file.path.clone()).collect();
                let thread = self.talk.id.clone();
                menu.item(
                    PopupMenuItem::new(if files.len() > 1 {
                        "Download all"
                    } else {
                        "Download"
                    })
                    .icon(menu_icon(IconName::Download))
                    .on_click(move |_, _, cx| files::save(&thread, paths.clone(), cx)),
                )
            })
            .when_some(picture, |menu, picture| {
                let thread = self.talk.id.clone();
                menu.item(
                    PopupMenuItem::new("Copy image")
                        .icon(menu_icon(IconName::Copy))
                        .on_click(move |_, _, cx| copy_picture(&thread, &picture, cx)),
                )
            })
            .when(!words.is_empty(), |menu| {
                let passed = Forwarded {
                    author: self.author.to_string(),
                    text: words.clone(),
                };
                let to = targets(&self.talk.id, cx);
                menu.when(!to.is_empty(), |menu| {
                    menu.submenu_with_icon(
                        Some(menu_icon(IconName::Forward)),
                        "Forward",
                        window,
                        cx,
                        move |menu, _, _| {
                            to.iter()
                                .fold(menu.max_h(px(320.)).scrollable(true), |menu, talk| {
                                    let (id, passed) = (talk.id.clone(), passed.clone());
                                    menu.item(PopupMenuItem::new(talk.title.clone()).on_click(
                                        move |_, _, cx| {
                                            let args = json!({
                                                "threadId": &*id,
                                                "text": "",
                                                "uploads": [],
                                                "forwarded": passed,
                                            });
                                            store::send(command("thread.send", args), None, cx);
                                        },
                                    ))
                                })
                        },
                    )
                })
                .item(
                    PopupMenuItem::new("Copy text")
                        .icon(menu_icon(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
                        }),
                )
            })
            .when(message.role == Role::User, |menu| {
                menu.separator()
                    .when(message.mine(), |menu| {
                        menu.item(
                            PopupMenuItem::new("Edit")
                                .icon(menu_icon(IconName::Pencil))
                                .on_click(act(Self::edit)),
                        )
                    })
                    .item(
                        PopupMenuItem::new("Delete")
                            .icon(menu_icon(IconName::Trash))
                            .danger()
                            .on_click(act(Self::delete)),
                    )
            })
    }
}

/// What a message of the user's replies to, comments on or forwards, set in
/// from its text.
fn set_in(author: impl Into<SharedString>, text: impl IntoElement) -> gpui::Div {
    v_flex()
        .pl(px(8.))
        .my(px(2.))
        .border_l_2()
        .border_color(white())
        .opacity(0.75)
        .child(
            div()
                .text_size(px(12.))
                .font_weight(SEMIBOLD)
                .child(author.into()),
        )
        .child(text)
}

impl Conversation {
    fn text_of(&mut self, message: &Message, cx: &mut Context<Self>) -> TextView {
        let state = self
            .texts
            .entry(message.id.clone())
            .or_insert_with(|| cx.new(|cx| TextViewState::markdown(&message.text, cx)))
            .clone();
        state.update(cx, |state, cx| state.set_text(&message.text, cx));
        if let Some((finder, _)) = &self.finder {
            finder.update(cx, |finder, cx| finder.light(&message.id, &state, cx));
        }
        let this = cx.entity().downgrade();
        with_cards(prose(TextView::new(&state), cx))
            .selectable(true)
            .on_reveal(move |line, _, cx| {
                this.update(cx, |this, cx| this.bring(line, cx)).ok();
            })
    }

    /// The user's words, with those the finder finds in them lit.
    fn own_words(&self, id: &str, words: String, cx: &mut Context<Self>) -> SelectableText {
        let found = self.finder.as_ref().map(|(finder, _)| {
            let (marks, seek) = finder.read(cx).marks(id, &words, cx);
            (finder.clone(), marks, seek)
        });
        let text = SelectableText::new(SharedString::from(format!("{id}-text")), words)
            .selection_color(white().opacity(0.3));
        let Some((finder, marks, seek)) = found else {
            return text;
        };
        let text = text.highlights(marks);
        let Some(seek) = seek else {
            return text;
        };
        let this = cx.entity().downgrade();
        text.reveal_range(seek).on_reveal(move |line, _, cx| {
            finder.update(cx, |finder, _| finder.sought());
            this.update(cx, |this, cx| this.bring(line, cx)).ok();
        })
    }

    fn quote(&self, quote: &Quote, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = store::state(cx);
        let author = quote.from.clone().map_or_else(
            || self.talk.author(quote.role, state.as_deref()),
            Into::into,
        );
        let (thread, id) = (
            self.talk.id.clone(),
            SharedString::from(quote.message_id.clone()),
        );
        div()
            .id(SharedString::from(format!("quote-{id}")))
            .cursor_pointer()
            .on_click(move |_, _, cx| open_message(thread.clone(), id.clone(), cx))
            .child(set_in(
                author,
                div()
                    .text_size(px(12.5))
                    .line_clamp(2)
                    .child(preview(&quote.text)),
            ))
    }

    fn bubble(
        &mut self,
        message: &Arc<Message>,
        corners: Corners<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mine = message.mine();
        let files = !message.attachments.is_empty() || !message.files.is_empty();
        let files = files.then(|| self.files(message, cx));
        let round = |bubble: gpui::Div| {
            bubble
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_bl(corners.bottom_left)
                .rounded_br(corners.bottom_right)
                .px(px(12.))
                .py(px(8.))
                .text_size(px(14.))
                .line_height(relative(1.45))
        };
        if mine {
            let words = words_of(message).to_owned();
            let says = message.reply_to.is_some()
                || !words.is_empty()
                || !message.comments.is_empty()
                || message.forwarded.is_some();
            return v_flex()
                .items_end()
                .gap(px(4.))
                .children(files)
                .when(says, |column| {
                    column.child(
                        round(v_flex())
                            .max_w_full()
                            .bg(bot_color(self.talk.hue))
                            .text_color(white())
                            .when_some(message.reply_to.as_ref(), |bubble, quote| {
                                bubble.child(self.quote(quote, cx))
                            })
                            .when(!words.is_empty(), |bubble| {
                                bubble.child(self.own_words(&message.id, words, cx))
                            })
                            .children(message.comments.iter().map(|comment| {
                                set_in(comment.on.clone(), div().child(comment.text.clone()))
                            }))
                            .when_some(message.forwarded.as_ref(), |bubble, passed| {
                                bubble.child(set_in(
                                    format!("Forwarded from {}", passed.author),
                                    div().child(passed.text.clone()),
                                ))
                            }),
                    )
                })
                .into_any_element();
        }
        let colors = cx.palette();
        let (fill, red) = (colors.bubble, colors.red);
        if !message.files.is_empty() {
            return div().children(files).into_any_element();
        }
        let bubble = round(v_flex()).max_w_full().gap(px(6.)).bg(fill);
        if !message.cards.is_empty() {
            return bubble
                .children(
                    message
                        .cards
                        .iter()
                        .map(|card| self.cards.card(&self.talk, message, card, window, cx)),
                )
                .into_any_element();
        }
        if let Some(draft) = self.cards.draft(&self.talk, message, window, cx) {
            return bubble.child(draft).into_any_element();
        }
        // What another bot of the user's said or was told, while they had
        // several.
        let head = match (&message.from, &message.to) {
            (Some(from), _) => Some(format!("From {}", from.name)),
            (_, Some(to)) => Some(format!("To {}", to.name)),
            _ => None,
        };
        bubble
            .when(message.role == Role::Error, |bubble| bubble.text_color(red))
            .children(head.map(|head| {
                div()
                    .text_size(px(12.))
                    .font_weight(SEMIBOLD)
                    .text_color(cx.palette().text_secondary)
                    .child(head)
            }))
            .children(files)
            .when(!message.text.is_empty(), |bubble| {
                bubble.child(self.text_of(message, cx))
            })
            .into_any_element()
    }

    /// The bar of what is done most with a message, over its top, at the end
    /// away from its side.
    fn bar(&self, acts: &Acts, shown: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = &acts.message.id;
        let mine = acts.message.mine();
        let button = |name: &str| {
            Button::new(SharedString::from(format!("{id}-{name}")))
                .ghost()
                .size(px(28.))
                .rounded(px(8.))
        };
        h_flex()
            .absolute()
            .top(px(-22. + 3. * (1. - shown)))
            .when(mine, |track| track.left(px(-8.)))
            .when(!mine, |track| track.right(px(-8.)))
            .opacity(shown)
            .child(
                h_flex()
                    .id(SharedString::from(format!("{id}-bar")))
                    .occlude()
                    .flex_shrink_0()
                    .gap(px(1.))
                    .p(px(2.))
                    .floating(px(10.), cx)
                    .shadow_md()
                    .on_hover(cx.listener({
                        let id = id.clone();
                        move |this, over: &bool, _, cx| {
                            this.hovered_bar = over.then(|| id.clone());
                            cx.notify();
                        }
                    }))
                    .children(REACTIONS[..4].iter().map(|emoji| {
                        let (thread, id) = (self.talk.id.clone(), id.clone());
                        button(emoji)
                            .child(*emoji)
                            .accessibility_label(format!("React with {emoji}"))
                            .on_click(move |_, _, cx| react(&thread, &id, emoji, cx))
                    }))
                    .child({
                        let acts = acts.clone();
                        button("reply")
                            .icon(icon(IconName::Reply))
                            .tooltip("Reply")
                            .on_click(move |_, window, cx| acts.reply(window, cx))
                    })
                    .child({
                        let acts = acts.clone();
                        let this = cx.entity().downgrade();
                        let id = id.clone();
                        button("more")
                            .icon(icon(IconName::Ellipsis))
                            .accessibility_label("More actions")
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                                acts.menu(menu, window, cx)
                            })
                            .on_open_change(move |open, _, cx| {
                                this.update(cx, |this, cx| {
                                    this.menu = open.then(|| id.clone());
                                    cx.notify();
                                })
                                .ok();
                            })
                    }),
            )
    }

    pub(super) fn message(
        &mut self,
        message: Arc<Message>,
        before: bool,
        after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mine = message.mine();
        let id = message.id.clone();
        let (full, joined) = (px(14.), px(5.));
        let corner = |joins: bool| if joins { joined } else { full };
        let corners = if mine {
            Corners {
                top_left: full,
                top_right: corner(before),
                bottom_right: corner(after),
                bottom_left: full,
            }
        } else {
            Corners {
                top_left: corner(before),
                top_right: full,
                bottom_right: full,
                bottom_left: corner(after),
            }
        };
        let pending = is_pending(&message);
        let bubble = self.bubble(&message, corners, window, cx);
        let is = |at: &Option<String>| at.as_deref() == Some(&*id);
        let over = is(&self.hovered) || is(&self.hovered_bar) || is(&self.menu);
        let shown = moving(
            SharedString::from(format!("{id}-shown")),
            f32::from(u8::from(over && !pending)),
            140,
            window,
            cx,
        );
        let author = message.from.as_ref().map_or_else(
            || self.talk.author(message.role, store::state(cx).as_deref()),
            |from| from.name.clone().into(),
        );
        let acts = Acts {
            talk: self.talk.clone(),
            author,
            message: message.clone(),
            conversation: cx.entity().downgrade(),
        };
        let colors = cx.palette();
        let sent = div()
            .flex_shrink_0()
            .pb(px(2.))
            .text_size(px(11.5))
            .text_color(colors.text_muted)
            .opacity(shown)
            .child(time_of(message.at));
        let lit = self
            .lit
            .as_ref()
            .filter(|(lit, at)| **lit == *id && at.elapsed() < Duration::from_millis(LIT_MS));
        let light = colors.focus;
        let lit = lit.map(|_| {
            div()
                .absolute()
                .inset(px(-4.))
                .rounded(px(18.))
                .with_animation(
                    SharedString::from(format!("{id}-lit")),
                    Animation::new(Duration::from_millis(LIT_MS)),
                    move |mark, at| mark.bg(light.opacity(0.2 * (1. - at))),
                )
        });
        let acted = div()
            .id(SharedString::from(id.clone()))
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .map(|acted| {
                if mine {
                    acted.max_w(relative(0.8)).items_end()
                } else {
                    acted.max_w(relative(0.88)).items_start()
                }
            })
            .on_hover(cx.listener({
                let id = id.clone();
                move |this, over: &bool, _, cx| {
                    if *over {
                        this.hovered = Some(id.clone());
                    } else if this.hovered.as_ref() == Some(&id) {
                        this.hovered = None;
                    }
                    cx.notify();
                }
            }))
            .children(lit)
            .child(bubble)
            .when(
                message.board && message.role == Role::User && !pending,
                |acted| {
                    let at = message.board_at;
                    acted.child(
                        quiet_button(
                            "open-board",
                            at.map_or_else(
                                || "Open board".to_owned(),
                                |at| format!("Open board · {}", multibot_whiteboard::address(at)),
                            ),
                        )
                        .ghost()
                        .text_color(colors.link)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_board_at(at, window, cx);
                            },
                        )),
                    )
                },
            )
            .when(!message.reactions.is_empty(), |acted| {
                acted.child(self.reactions(&message, cx))
            })
            .when(shown > 0.01, |acted| {
                acted.child(self.bar(&acts, shown, cx))
            });
        let acted = if pending {
            let arrived = sending(cx).read(cx).arrived(&id);
            v_flex()
                .max_w(relative(0.8))
                .items_end()
                .opacity(0.7)
                .child(acted.max_w_full())
                .children(arrived.map(|part| self.arrived(part, cx)))
                .into_any_element()
        } else {
            acted
                .context_menu(move |menu, window, cx| {
                    let (thread, id) = (acts.talk.id.clone(), acts.message.id.clone());
                    let menu = menu.item(PopupMenuItem::element(move |_, _| {
                        // From where the icons below it are, to as far from the end.
                        h_flex()
                            .ml(px(-20.))
                            .mr(px(-6.))
                            .justify_between()
                            .children(REACTIONS.iter().map(|emoji| {
                                let (thread, id) = (thread.clone(), id.clone());
                                Button::new(*emoji)
                                    .ghost()
                                    .size(px(28.))
                                    .child(*emoji)
                                    .accessibility_label(format!("React with {emoji}"))
                                    .on_click(move |_, _, cx| react(&thread, &id, emoji, cx))
                            }))
                    }));
                    acts.menu(menu.separator(), window, cx)
                })
                .into_any_element()
        };
        v_flex()
            .w_full()
            .child(h_flex().w_full().items_end().gap(px(8.)).map(|line| {
                if mine {
                    line.justify_end().child(sent).child(acted)
                } else {
                    line.child(acted).child(sent)
                }
            }))
            .when(message.edited, |column| {
                column.child(
                    div()
                        .when(mine, |note| note.text_right())
                        .px(px(4.))
                        .pt(px(2.))
                        .text_size(px(11.5))
                        .text_color(cx.palette().text_muted)
                        .child("Edited"),
                )
            })
    }

    /// The user's reactions, under what they are to; clicking one takes it
    /// back.
    fn reactions(&self, message: &Message, cx: &Context<Self>) -> impl IntoElement + use<> {
        let fill = cx
            .palette()
            .bubble
            .blend(bot_color(self.talk.hue).opacity(0.18));
        h_flex()
            .flex_wrap()
            .gap(px(4.))
            .pt(px(4.))
            .children(message.reactions.iter().map(|emoji| {
                let (thread, id) = (self.talk.id.clone(), message.id.clone());
                let emoji = emoji.clone();
                div()
                    .id(SharedString::from(format!("{id}-{emoji}")))
                    .flex()
                    .items_center()
                    .h(px(24.))
                    .px(px(8.))
                    .rounded_full()
                    .bg(fill)
                    .cursor_pointer()
                    .child(emoji.clone())
                    .on_click(move |_, _, cx| react(&thread, &id, &emoji, cx))
            }))
    }

    /// How much of a message's files is there.
    fn arrived(&self, part: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.palette();
        div()
            .mt(px(5.))
            .w(px(120.))
            .h(px(3.))
            .rounded_full()
            .bg(colors.active)
            .child(
                div()
                    .h_full()
                    .w(relative(part.clamp(0., 1.)))
                    .rounded_full()
                    .bg(bot_color(self.talk.hue)),
            )
    }

    pub(super) fn working(
        &self,
        doing: SharedString,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.palette();
        let dot = colors.text_muted;
        h_flex()
            .id("working")
            .role(gpui::Role::Status)
            .aria_label(doing.clone())
            .gap(px(8.))
            .child(
                h_flex()
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(4.))
                    .rounded(px(14.))
                    .bg(colors.bubble)
                    .children((0..3).map(|index| {
                        div().size(px(6.)).rounded_full().with_animation(
                            ("typing", index as usize),
                            Animation::new(Duration::from_millis(1200))
                                .repeat()
                                .with_max_fps(24.),
                            move |mark, at| {
                                let wave = ((at - index as f32 * 0.16) * TAU).sin().max(0.);
                                mark.bg(dot.opacity(0.4 + 0.6 * wave))
                            },
                        )
                    })),
            )
            .when(doing != THINKING, |row| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(colors.text_muted)
                        .child(doing),
                )
            })
    }
}
