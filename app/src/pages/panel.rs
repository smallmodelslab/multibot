//! A page beside its conversation: its name, which the user may change, a
//! comment on any part of it, and who may open it.

use gpui::{
    Anchor, AnyElement, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};
use multibot_client::protocol::{Comment, feature_command};
use serde_json::{Value, json};

use super::{
    PageInfo, all, close,
    frame::{Frame, FromPage, Said},
    key, save_pdf,
};
use crate::{
    cards::{hold, hosts},
    comments,
    links::browse,
    settings::parts::{on_escape, spinner},
    shortcuts::CommentOnPage,
    store,
    talk::{self, Talk},
    theme::{ActivePalette as _, DISPLAY, MEDIUM},
    toast,
    ui::{Floating as _, Held as _, IconName, confirm, failure, icon, icon_button, muted},
    window::STRIP,
};

const LONGEST_TITLE: usize = 100;
const LONGEST_LINK: usize = 2000;
/// How wide what the user says of a part is written, and its corners.
const BOX: f32 = 320.;
const CORNER: f32 = 19.;

pub struct Panel {
    talk: Talk,
    page: SharedString,
    title: Entity<InputState>,
    /// The page as it was last known.
    known: Option<PageInfo>,
    frame: Option<(Entity<Frame>, Subscription)>,
    /// The board covers this page. Keep the draft and scroll position
    /// without leaving a native web view over the canvas.
    suspended: bool,
    commenting: bool,
    comment: Option<Writing>,
    /// How far down the page is.
    top: f32,
    /// What it was last told of commenting.
    told: Option<Value>,
    /// The menu of who may open it, and which of that is under way.
    sharing: bool,
    setting: Option<&'static str>,
    /// How large the page is, for what is over it.
    room: Bounds<Pixels>,
    /// How much of its end of the strip the window's own buttons take.
    pub inset: Pixels,
    _subscriptions: Vec<Subscription>,
}

/// What the user says of the part of the page they picked.
struct Writing {
    part: Part,
    key: String,
    field: Entity<TextareaState>,
    _enter: Subscription,
}

/// A part of the page: where it is (a CSS path), what it is called, how its
/// HTML starts, the words picked in it, if any, and where it shows.
struct Part {
    path: String,
    name: String,
    html: String,
    words: String,
    left: f32,
    under: f32,
}

/// A part a page says the user picked, in the shape and the size it is taken
/// in, whatever the page sent.
fn part(said: &Value) -> Option<Part> {
    let line = |name: &str, longest: usize| -> String {
        let words = said[name].as_str().unwrap_or_default();
        let words: Vec<_> = words.split_whitespace().collect();
        words.join(" ").chars().take(longest).collect()
    };
    let side = |name: &str| said["at"][name].as_f64().map(|side| side as f32);
    let (height, left, top) = (side("height")?, side("left")?, side("top")?);
    let (path, name) = (line("path", 500), line("name", 80));
    (!path.is_empty()).then(|| Part {
        path,
        name: if name.is_empty() {
            "this part".into()
        } else {
            name
        },
        html: line("html", 301),
        words: line("words", 501),
        left,
        under: top + height + 10.,
    })
}

/// A comment by the page and the part it is on, so that commenting on a part
/// again changes what was said of it.
fn comment_key(page: &str, part: &Part) -> String {
    ["pages", page, &part.path, &part.words].join("\n")
}

pub(super) fn is_on(page: &str, comment: &Comment) -> bool {
    comment.key.starts_with(&format!("pages\n{page}\n"))
}

impl Panel {
    pub fn new(
        talk: Talk,
        page: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            InputState::new(window, cx).validate(|title, _| title.chars().count() <= LONGEST_TITLE)
        });
        let subscriptions = vec![
            cx.observe_in(&store::store(cx), window, |this, _, window, cx| {
                this.take(window, cx);
                cx.notify();
            }),
            cx.observe(&comments::comments(cx), |this, _, cx| {
                this.mark(cx);
                cx.notify();
            }),
            cx.subscribe_in(&title, window, |this, _, event, window, cx| match event {
                // Leaving it saves it.
                InputEvent::PressEnter { .. } => {
                    this.rename(window, cx);
                    window.blur(cx);
                }
                InputEvent::Blur => this.rename(window, cx),
                _ => {}
            }),
        ];
        let mut this = Self {
            talk,
            page,
            title,
            known: None,
            frame: None,
            suspended: false,
            commenting: false,
            comment: None,
            top: 0.,
            told: None,
            sharing: false,
            setting: None,
            room: Bounds::default(),
            inset: px(0.),
            _subscriptions: subscriptions,
        };
        this.take(window, cx);
        this
    }

    fn thread(&self) -> &SharedString {
        &self.talk.id
    }

    fn hold(&self, cx: &Context<Self>) -> Option<SharedString> {
        hold("pages", &self.talk, &hosts(cx))
    }

    pub fn suspend(&mut self, suspended: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.suspended == suspended {
            return;
        }
        self.suspended = suspended;
        if suspended {
            self.sharing = false;
            self.frame = None;
        } else {
            self.take(window, cx);
        }
        cx.notify();
    }

    /// Takes on the page as it is now: new numbers are handed to it as it is,
    /// and a new layout loads it anew.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.suspended {
            return;
        }
        if let Some(talk) = talk::talk(self.thread(), cx) {
            self.talk = talk;
        }
        let Some(pages) = all(self.thread(), cx) else {
            return;
        };
        let Some(page) = pages.iter().find(|page| *page.id == *self.page) else {
            self.known = None;
            self.frame = None;
            self.comment = None;
            return;
        };
        let before = self.known.replace(page.clone());
        if before.as_ref().map(|page| &page.title) != Some(&page.title) {
            self.name(window, cx);
        }
        let version = page.layout_at.to_string();
        let changed = before
            .as_ref()
            .is_some_and(|previous| previous.layout_at.to_bits() != page.layout_at.to_bits());
        if changed {
            self.comment = None;
        }
        let Some((frame, before)) = self.frame.as_ref().zip(before) else {
            let (thread, id) = (self.thread().clone(), self.page.clone());
            let title = page.title.clone().into();
            let frame = cx.new(|cx| Frame::new(thread, id, title, version, window, cx));
            let told = cx.subscribe_in(&frame, window, |this, _, said, window, cx| {
                this.hear(said, window, cx);
            });
            self.frame = Some((frame, told));
            return;
        };
        let frame = frame.0.clone();
        if changed {
            frame.update(cx, |frame, cx| frame.show(version, cx));
        } else if before.at.to_bits() != page.at.to_bits() {
            let command = feature_command("pages", "data", Some(self.thread()), json!(page.id));
            let data = store::call::<Value>(command, cx);
            cx.spawn(async move |_, cx| {
                let data = data.await;
                cx.update(|cx| match data {
                    Ok(data) => frame.update(cx, |frame, cx| {
                        frame.tell(&json!({ "type": "data", "data": data }), cx);
                    }),
                    Err(error) => toast::error(&error, cx),
                });
            })
            .detach();
        }
    }

    /// Has the title field say what the page is called.
    fn name(&self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.known.as_ref().map(|page| page.title.clone());
        self.title.update(cx, |field, cx| {
            field.set_value(title.unwrap_or_default(), window, cx);
        });
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_owned();
        let Some(page) = &self.known else {
            return;
        };
        if title.is_empty() || title == page.title {
            return self.name(window, cx);
        }
        let key = key(self.thread());
        let id = page.id.clone();
        let input = json!({ "page": &id, "title": &title });
        store::patch::<Vec<PageInfo>>(&key, cx, |pages| {
            if let Some(page) = pages.iter_mut().find(|page| page.id == id) {
                page.title = title;
            }
        });
        let command = feature_command("pages", "rename", Some(self.thread()), input);
        store::send(command, Some(key), cx);
    }

    pub fn toggle_commenting(&mut self, cx: &mut Context<Self>) {
        self.commenting = !self.commenting;
        if !self.commenting {
            self.comment = None;
        }
        self.mark(cx);
        cx.notify();
    }

    /// Tells the page whether a click picks a part of it, and which parts have
    /// something said of them.
    fn mark(&mut self, cx: &mut Context<Self>) {
        let Some((frame, _)) = &self.frame else {
            return;
        };
        let marked: Vec<_> = comments::of(self.thread(), cx)
            .iter()
            .filter(|comment| is_on(&self.page, comment))
            .filter_map(|comment| comment.key.split('\n').nth(2))
            .collect();
        let now = json!({ "type": "commenting", "on": self.commenting, "marked": marked });
        if self.told.as_ref() != Some(&now) {
            frame.update(cx, |frame, cx| frame.tell(&now, cx));
            self.told = Some(now);
        }
    }

    fn hear(&mut self, Said { said, pressed }: &Said, window: &mut Window, cx: &mut Context<Self>) {
        match said {
            FromPage::Ready => {
                // A new layout opens where the one before was.
                if self.top > 0.
                    && let Some((frame, _)) = &self.frame
                {
                    let back = json!({ "type": "scroll", "top": self.top });
                    frame.update(cx, |frame, cx| frame.tell(&back, cx));
                }
                self.told = None;
                self.mark(cx);
            }
            FromPage::Scrolled { top } => {
                if let Some(writing) = &mut self.comment {
                    writing.part.under -= top - self.top;
                    cx.notify();
                }
                self.top = *top;
            }
            FromPage::Key { key } => match key.as_str() {
                "comment" => self.toggle_commenting(cx),
                "escape" if self.comment.is_some() => {
                    self.comment = None;
                    cx.notify();
                }
                "escape" if self.commenting => self.toggle_commenting(cx),
                _ => {}
            },
            FromPage::Picked { picked } => {
                if self.commenting
                    && let Some(part) = part(picked)
                {
                    self.write(part, window, cx);
                }
            }
            // Not pressed in it: the page asks for it by itself.
            FromPage::Open { .. } | FromPage::Run { .. } if !pressed => {}
            FromPage::Open { url } => self.open(url, window, cx),
            FromPage::Run { routine } => self.run(routine, window, cx),
        }
    }

    /// Any press lets the page ask for this, not only one of a link, so the
    /// user sees where it leads, and what it would tell whoever is there.
    fn open(&self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let known = ["https:", "http:", "mailto:"];
        if !known.iter().any(|scheme| url.starts_with(scheme)) || url.len() > LONGEST_LINK {
            return;
        }
        self.ask(
            "Open this link?".into(),
            Some(url.to_owned().into()),
            "Open",
            {
                let url = url.to_owned();
                move |cx| browse(&url, cx)
            },
            window,
            cx,
        );
    }

    fn run(&self, routine: &str, window: &mut Window, cx: &mut Context<Self>) {
        let detail = store::thread(self.thread(), cx);
        let routine = detail
            .as_ref()
            .and_then(|detail| detail.routines.iter().find(|each| each.id == *routine));
        let Some(routine) = routine else {
            return toast::failed("The routine this button runs is gone.", cx);
        };
        let input = json!({ "page": &*self.page, "routine": routine.id });
        let command = feature_command("pages", "run", Some(self.thread()), input);
        self.ask(
            format!("Run “{}”?", routine.title).into(),
            None,
            "Run",
            move |cx| store::send(command, None, cx),
            window,
            cx,
        );
    }

    /// Does something the page asks for once the user says so.
    fn ask(
        &self,
        title: SharedString,
        detail: Option<SharedString>,
        action: &'static str,
        act: impl FnOnce(&mut gpui::App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .frame
            .as_ref()
            .is_some_and(|(frame, _)| frame.read(cx).elsewhere())
        {
            window.activate_window();
        }
        let answer = confirm(title, detail, action, false, window, cx);
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(true) {
                cx.update(act);
            }
        })
        .detach();
    }

    /// Asks what the user says of a part, with what they said of it before.
    fn write(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        let key = comment_key(&self.page, &part);
        let before = comments::of(self.thread(), cx)
            .iter()
            .find(|comment| comment.key == key)
            .map(|comment| comment.text.clone());
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder(format!("Comment on {}", part.name))
                .default_value(before.unwrap_or_default())
        });
        let enter = cx.subscribe(&field, |this, _, event, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.say(cx),
            _ => cx.notify(),
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.comment = Some(Writing {
            part,
            key,
            field,
            _enter: enter,
        });
        cx.notify();
    }

    /// Keeps what is written over the composer with the other comments, until
    /// the next message to the bot.
    fn say(&mut self, cx: &mut Context<Self>) {
        let Some(Writing {
            part, key, field, ..
        }) = &self.comment
        else {
            return;
        };
        let text = field.read(cx).value().trim().to_owned();
        let Some(page) = self.known.as_ref().filter(|_| !text.is_empty()) else {
            return;
        };
        let mut says = json!({ "html": part.html, "path": part.path });
        if !part.words.is_empty() {
            says["words"] = part.words.clone().into();
        }
        let comment = Comment {
            feature: "pages".into(),
            on: part.name.clone(),
            text,
            part: format!(
                "On your page \"{}\" ({}). What the page, not the user, says of the part: {says}",
                page.title, page.id
            ),
            key: key.clone(),
        };
        comments::change(&self.talk.id, cx, |all| {
            match all.iter_mut().find(|each| each.key == comment.key) {
                Some(before) => *before = comment,
                None => all.push(comment),
            }
        });
        self.comment = None;
        cx.notify();
    }

    fn unsay(&mut self, cx: &mut Context<Self>) {
        if let Some(writing) = self.comment.take() {
            comments::change(&self.talk.id, cx, |all| {
                all.retain(|each| each.key != writing.key);
            });
            cx.notify();
        }
    }

    fn set_shared(&mut self, how: &'static str, cx: &mut Context<Self>) {
        if self.setting.is_some() {
            return;
        }
        self.setting = Some(how);
        cx.notify();
        let command = feature_command("pages", how, Some(self.thread()), json!(&*self.page));
        let set = store::call::<Value>(command, cx);
        let key = key(self.thread());
        cx.spawn(async move |this, cx| {
            match set.await {
                Ok(_) => {
                    cx.update(|cx| store::reload(&key, cx)).await.ok();
                }
                Err(error) => cx.update(|cx| toast::error(&error, cx)),
            }
            this.update(cx, |this, cx| {
                this.setting = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Who may open the page: the user alone, or anyone with its link, which
    /// shows each change to it until it is the user's alone again.
    fn choices(&self, cx: &mut Context<Self>) -> Div {
        let Some(page) = &self.known else {
            return div();
        };
        let hold = self.hold(cx);
        let shared = page.shared.as_ref();
        let mark = |on: bool, how: &str| -> Option<AnyElement> {
            if self.setting == Some(how) {
                Some(spinner(cx).into_any_element())
            } else {
                (on && self.setting.is_none())
                    .then(|| icon(IconName::Check).size(px(14.)).into_any_element())
            }
        };
        let choice = |id: &'static str, label: &'static str, mark: Option<AnyElement>| {
            Button::new(id)
                .ghost()
                .w_full()
                .h(px(30.))
                .px(px(10.))
                .rounded(px(7.))
                .accessibility_label(label)
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(16.))
                        .text_size(px(13.))
                        .child(div().flex_1().text_left().child(label))
                        .children(mark),
                )
        };
        let line = || div().h(px(1.)).my(px(4.)).bg(cx.palette().border);
        let no_link: Option<SharedString> = shared
            .is_none()
            .then(|| "Share it with anyone with the link first".into());
        let (on, current) = (shared.is_some(), shared.is_none_or(|shared| shared.current));
        let url = shared.map(|shared| shared.url.clone()).unwrap_or_default();
        v_flex()
            .child(
                choice("private", "Private to you", mark(!on, "unshare"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on {
                            this.set_shared("unshare", cx);
                        }
                    }))
                    .held(hold.clone()),
            )
            .child(
                choice(
                    "anyone",
                    "Anyone with the link",
                    mark(on, if on { "" } else { "share" }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.set_shared("share", cx);
                    }
                }))
                .held(hold.clone()),
            )
            .child(line())
            .when(!current, |choices| {
                choices.child(
                    choice("update", "Update what the link shows", mark(false, "share"))
                        .tooltip("The link still shows the page before its last change")
                        .on_click(cx.listener(|this, _, _, cx| this.set_shared("share", cx)))
                        .held(hold.clone()),
                )
            })
            .child(
                choice("copy", "Copy link", None)
                    .on_click(cx.listener({
                        let url = url.clone();
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            this.sharing = false;
                            cx.notify();
                        }
                    }))
                    .held(no_link.clone()),
            )
            .child(
                choice("open", "Open in browser", None)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        browse(&url, cx);
                        this.sharing = false;
                        cx.notify();
                    }))
                    .held(no_link),
            )
            .child(line())
            .child(
                choice("pdf", "Save as PDF…", None)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.sharing = false;
                        cx.notify();
                        let prints = this
                            .frame
                            .as_ref()
                            .and_then(|(frame, _)| frame.read(cx).prints());
                        match (prints, &this.known) {
                            (Some(address), _) => cx.open_url(&address),
                            (None, Some(page)) => save_pdf(this.thread(), page, window, cx),
                            _ => {}
                        }
                    }))
                    .held(hold),
            )
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let hold = self.hold(cx);
        let held = hold.is_some();
        let colors = cx.palette();
        let there = self.known.is_some();
        let this = cx.entity();
        h_flex()
            .h(STRIP)
            .flex_shrink_0()
            .gap(px(4.))
            .pl(px(11.))
            .pr(self.inset)
            .child(
                icon_button("close-page", IconName::X, "Close")
                    .occlude()
                    .on_click(|_, _, cx| close(cx)),
            )
            .child(
                div()
                    .id("title")
                    .occlude()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(6.))
                    .when(there && !held, |title| {
                        title.hover(|title| title.bg(colors.text.opacity(0.06)))
                    })
                    .when_some(hold, |title, hold| {
                        title
                            .tooltip(move |window, cx| Tooltip::new(hold.clone()).build(window, cx))
                    })
                    .when(there, |title| {
                        title.child(on_escape(
                            div().child(
                                Input::new(&self.title)
                                    .appearance(false)
                                    .small()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .font_family(DISPLAY)
                                    .font_weight(MEDIUM)
                                    .text_size(px(14.))
                                    .aria_label("Title")
                                    .disabled(held),
                            ),
                            {
                                let this = this.clone();
                                move |window, cx| {
                                    this.update(cx, |this, cx| this.name(window, cx));
                                    window.blur(cx);
                                }
                            },
                        ))
                    }),
            )
            .when(there, |head| {
                let label = if self.commenting {
                    "Done commenting"
                } else {
                    "Comment"
                };
                head.child(
                    icon_button("comment", IconName::MessageSquarePlus, label)
                        .occlude()
                        .selected(self.commenting)
                        .tooltip_with_action("Comment on a part of the page", &CommentOnPage, None)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_commenting(cx))),
                )
                .child(
                    Popover::new("share")
                        .anchor(Anchor::TopRight)
                        .open(self.sharing)
                        .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                            this.sharing = *open;
                            cx.notify();
                        }))
                        .trigger(icon_button("share-button", IconName::Share, "Share").occlude())
                        .p(px(4.))
                        .w(px(230.))
                        .content(move |_, _, cx| this.update(cx, |this, cx| this.choices(cx))),
                )
            })
    }

    /// What the user says of the part they picked, under it.
    fn writes(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Writing {
            part, key, field, ..
        } = self.comment.as_ref()?;
        let (frame, _) = self.frame.as_ref()?;
        let room = self.room.size.map(f32::from);
        let width = BOX.min(room.width - 24.);
        let left = part.left.min(room.width - width - 12.).max(12.);
        let top = part.under.min(room.height - 60.).max(12.);
        let before = comments::of(self.thread(), cx)
            .iter()
            .any(|comment| comment.key == *key);
        let empty = field.read(cx).value().trim().is_empty();
        let (this, frame) = (cx.entity(), frame.clone());
        let bounds = canvas(
            move |bounds, _, cx| {
                frame.update(cx, |frame, _| frame.hole = Some((bounds, CORNER)));
            },
            |_, (), _, _| {},
        );
        Some(
            on_escape(div(), move |_, cx| {
                this.update(cx, |this, cx| {
                    this.comment = None;
                    cx.notify();
                });
            })
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .occlude()
            .floating(px(CORNER), cx)
            .child(bounds.absolute().inset_0())
            .child(
                h_flex()
                    .items_end()
                    .p(px(5.))
                    .gap(px(4.))
                    .child(
                        Textarea::new(field)
                            .appearance(false)
                            .small()
                            .aria_label(format!("Comment on {}", part.name))
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(18.)),
                    )
                    .when(before, |end| {
                        end.child(
                            icon_button("remove-comment", IconName::Trash, "Remove comment")
                                .on_click(cx.listener(|this, _, _, cx| this.unsay(cx))),
                        )
                    })
                    .child(
                        Button::new("say")
                            .primary()
                            .icon(icon(IconName::ArrowUp).size(px(14.)))
                            .size(px(26.))
                            .rounded(px(13.))
                            .accessibility_label("Comment")
                            .on_click(cx.listener(|this, _, _, cx| this.say(cx)))
                            .held(empty.then_some("Write something first")),
                    ),
            ),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let covered = self.sharing;
        if let Some((frame, _)) = &self.frame {
            frame.update(cx, |frame, _| {
                frame.covered = covered;
                frame.hole = None;
            });
        }
        let missing = |words: SharedString, cx: &Context<Self>| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(muted(words, cx))
                .into_any_element()
        };
        let key = key(self.thread());
        let body = if let Some((frame, _)) = &self.frame {
            frame.clone().into_any_element()
        } else if let Some(hold) = self.hold(cx) {
            missing(hold, cx)
        } else if let Some(why) = store::failure(&key, cx) {
            let again = move |_: &mut Window, cx: &mut gpui::App| store::refresh(&key, cx);
            div()
                .p(px(24.))
                .child(failure("pages-again", why, again, cx))
                .into_any_element()
        } else if all(self.thread(), cx).is_some() {
            missing("This page was deleted.".into(), cx)
        } else {
            div().into_any_element()
        };
        let this = cx.entity();
        let room = canvas(
            move |bounds, _, cx| {
                this.update(cx, |this, cx| {
                    if this.room != bounds {
                        this.room = bounds;
                        cx.notify();
                    }
                });
            },
            |_, (), _, _| {},
        );
        v_flex().size_full().child(self.head(cx)).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(room.absolute().inset_0())
                .child(body)
                .children(self.writes(cx)),
        )
    }
}
