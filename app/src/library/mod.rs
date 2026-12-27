//! What the bot made and sent, newest first, with what the user pinned over the
//! rest: of all its threads as a page, or of one beside its conversation.

mod formats;
mod items;
pub mod kinds;
mod linked;
mod thumbs;
mod viewer;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, canvas, div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use multibot_client::protocol::{Attachment, ThreadDetail, feature_command};
use serde_json::{Value, json};

pub use self::{items::name_of, linked::with_cards};
use self::{
    items::{Item, What, own_items, page_item},
    kinds::{is_media, type_of},
    thumbs::{thumbnail, thumbs},
    viewer::{Shown, Source, mark},
};
use crate::{
    cards::{hold, hosts},
    details::SIDE,
    files,
    links::browse,
    nav::{go, nav},
    pages,
    store::{self, Key},
    talk::{Talk, talk, targets},
    theme::ActivePalette as _,
    time::{days_ago, now},
    ui::{IconName, confirm, fade, headed, icon, icon_button, menu_icon, muted, pill},
};

/// How many a heading shows at first, and more at a time.
const STEP: usize = 5;
/// How long what was just gone to is lit.
const LIT_MS: u64 = 1600;

/// A kind of thing to show alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Pages,
    Media,
    Links,
    Files,
    Pinned,
}

const FILTERS: [(Filter, &str); 6] = [
    (Filter::All, "All"),
    (Filter::Pages, "Pages"),
    (Filter::Media, "Media"),
    (Filter::Links, "Links"),
    (Filter::Files, "Files"),
    (Filter::Pinned, "Pinned"),
];

/// A thread's own files and links, read from all it said, so only as that
/// changes.
struct Known {
    detail: Arc<ThreadDetail>,
    items: Vec<Item>,
}

/// An item, whose of those held it is, and whether it is pinned.
type Listed = (Item, usize, bool);

/// What one thread's servers say its library holds.
struct Held {
    talk: Talk,
    items: Vec<Item>,
    pinned: Vec<SharedString>,
}

pub struct Library {
    /// None for all of them.
    thread: Option<SharedString>,
    known: HashMap<SharedString, Known>,
    filter: Filter,
    /// How many each heading shows, past the first few.
    shown: HashMap<&'static str, usize>,
    scroll: ScrollHandle,
    /// What was just gone to, and whether it is yet to be scrolled to.
    lit: Option<(SharedString, Instant)>,
    seeks: bool,
    _subscriptions: [Subscription; 3],
}

fn pins(thread: &SharedString) -> Key {
    Key::feature("library", "pins", Some(thread.clone()), Value::Null)
}

/// Whether an entry answered, or won't.
fn settled<T>(value: &Option<T>, key: &Key, cx: &App) -> bool {
    value.is_some() || store::failure(key, cx).is_some()
}

fn is(item: &Item, filter: Filter) -> bool {
    match filter {
        Filter::All => true,
        Filter::Pages => matches!(item.what, What::Page(_)),
        Filter::Media => item.media().is_some(),
        Filter::Links => matches!(item.what, What::Link(_)),
        Filter::Files => matches!(item.what, What::File(_)) && item.media().is_none(),
        Filter::Pinned => false,
    }
}

/// Keeps something at the top of its thread's library, or no longer.
fn pin(item: &Item, pinned: bool, cx: &mut App) {
    let key = pins(&item.thread);
    let id = item.id.to_string();
    // Shown at once, ahead of its server.
    store::patch::<Vec<String>>(&key, cx, |ids| {
        ids.retain(|each| *each != id);
        if pinned {
            ids.insert(0, id.clone());
        }
    });
    let input = json!({ "id": id, "pinned": pinned });
    let command = feature_command("library", "pin", Some(&item.thread), input);
    store::send(command, Some(key), cx);
}

fn delete_page(item: &Item, window: &mut Window, cx: &mut App) {
    let What::Page(page) = &item.what else {
        return;
    };
    let answered = confirm(
        format!("Delete “{}”?", page.title),
        page.shared
            .as_ref()
            .map(|_| "Its link stops working.".into()),
        "Delete page",
        true,
        window,
        cx,
    );
    let (thread, id) = (item.thread.clone(), page.id.clone());
    cx.spawn(async move |cx| {
        if answered.await == Ok(true) {
            cx.update(|cx| pages::delete(&thread, &id.into(), cx));
        }
    })
    .detach();
}

/// Opens a file of a thread's. A picture or video has `among` beside it, the
/// others of where it is.
pub fn open_file(
    thread: &SharedString,
    file: &Attachment,
    among: &[Attachment],
    window: &mut Window,
    cx: &mut App,
) {
    let shown = |file: &Attachment| Shown {
        source: Source::Thread(thread.clone()),
        file: file.clone(),
    };
    let at = among.iter().position(|each| each.path == file.path);
    match at.filter(|_| is_media(&file.name, &file.kind)) {
        Some(at) => viewer::open(among.iter().map(shown).collect(), at, window, cx),
        None => viewer::open(vec![shown(file)], 0, window, cx),
    }
}

/// Opens a file on this computer, by its whole path.
pub fn open_here(file: &Attachment, window: &mut Window, cx: &mut App) {
    let shown = Shown {
        source: Source::Here,
        file: file.clone(),
    };
    viewer::open(vec![shown], 0, window, cx);
}

/// Opens what a tool gave the bot, as `markdown`, `text`, `csv` or `json`.
pub fn open_result(title: &str, text: &str, format: &str, window: &mut Window, cx: &mut App) {
    let ending = match format {
        "markdown" => "md",
        "csv" | "json" => format,
        _ => "txt",
    };
    // One it can be saved under.
    let apart = |letter: char| letter.is_control() || r#"/\:*?"<>|"#.contains(letter);
    let name = format!("{}.{ending}", title.replace(apart, "-"));
    let shown = Shown {
        source: Source::Words(text.to_owned().into()),
        file: Attachment {
            kind: type_of(&name),
            size: text.len() as u64,
            name,
            ..Attachment::default()
        },
    };
    viewer::open(vec![shown], 0, window, cx);
}

/// Copies a picture of a thread's as one.
pub fn copy_picture(thread: &SharedString, file: &Attachment, cx: &mut App) {
    let shown = Shown {
        source: Source::Thread(thread.clone()),
        file: file.clone(),
    };
    viewer::copy_picture(&shown, cx);
}

impl Library {
    /// All the threads' and team bots', as a page.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::of(None, window, cx)
    }

    /// One thread's, filling and scrolling in the place it is given.
    pub fn of_thread(thread: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::of(Some(thread), window, cx)
    }

    fn of(thread: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let thumbs = thumbs(cx);
        Self {
            thread,
            known: HashMap::new(),
            filter: Filter::All,
            shown: HashMap::new(),
            scroll: ScrollHandle::new(),
            lit: None,
            seeks: false,
            _subscriptions: [
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&nav(cx), |_, _, cx| cx.notify()),
                cx.observe(&thumbs, |_, _, cx| cx.notify()),
            ],
        }
    }

    /// What its threads hold, or none until all of it is known, so that no row
    /// moves as more comes.
    fn held(&mut self, cx: &mut App) -> Option<Vec<Held>> {
        let talks = match &self.thread {
            Some(id) => talk(id, cx).into_iter().collect(),
            None => {
                store::threads(cx)?;
                targets("", cx)
            }
        };
        let mut there = true;
        let mut held = Vec::new();
        for talk in talks {
            let id = &talk.id;
            let detail = store::thread(id, cx);
            there &= settled(&detail, &Key::Thread(id.clone()), cx);
            let pinned = store::read::<Vec<String>>(&pins(id), cx);
            there &= settled(&pinned, &pins(id), cx);
            let made = pages::all(id, cx);
            there &= settled(&made, &pages::key(id), cx);
            let mut items = Vec::new();
            if let Some(detail) = detail {
                let same = |known: &Known| Arc::ptr_eq(&known.detail, &detail);
                if !self.known.get(id).is_some_and(same) {
                    let items = own_items(id, &detail);
                    self.known.insert(id.clone(), Known { detail, items });
                }
                items.clone_from(&self.known[id].items);
            }
            items.extend(
                made.iter()
                    .flat_map(|made| made.iter())
                    .map(|page| page_item(id, page)),
            );
            held.push(Held {
                pinned: pinned
                    .iter()
                    .flat_map(|ids| ids.iter())
                    .map(|id| id.clone().into())
                    .collect(),
                talk,
                items,
            });
        }
        let ids: HashSet<_> = held.iter().map(|held| held.talk.id.clone()).collect();
        self.known.retain(|id, _| ids.contains(id));
        there.then_some(held)
    }

    fn open(&self, item: &Item, media: &[Shown], window: &mut Window, cx: &mut App) {
        match &item.what {
            What::Link(url) => browse(url, cx),
            What::Page(page) => {
                pages::open(&item.thread, &page.id.clone().into(), cx);
                go(cx, |nav| nav.details = true);
            }
            What::File(file) => {
                let shown = Shown {
                    source: Source::Thread(item.thread.clone()),
                    file: file.clone(),
                };
                match media.iter().position(|each| *each == shown) {
                    Some(at) => viewer::open(media.to_vec(), at, window, cx),
                    None => viewer::open(vec![shown], 0, window, cx),
                }
            }
        }
    }

    /// The light over what was just gone to, as it goes out.
    fn light(&self, id: &str, cx: &App) -> Option<AnyElement> {
        let (_, at) = self
            .lit
            .as_ref()
            .filter(|(lit, at)| **lit == *id && at.elapsed() < Duration::from_millis(LIT_MS))?;
        let light = cx.palette().focus;
        Some(
            div()
                .absolute()
                .inset_0()
                .rounded(px(8.))
                .with_animation(
                    SharedString::from(format!("{id}-lit-{at:?}")),
                    Animation::new(Duration::from_millis(LIT_MS)),
                    move |mark, at| mark.bg(light.opacity(0.2 * (1. - at))),
                )
                .into_any_element(),
        )
    }

    /// Brings the row just gone to into sight, once it knows its place.
    fn seek(&self, id: &SharedString, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sought = self.seeks && self.lit.as_ref().is_some_and(|(lit, _)| lit == id);
        let this = cx.entity().downgrade();
        sought.then(|| {
            canvas(
                move |bounds, _, cx| {
                    this.update(cx, |this, cx| {
                        this.seeks = false;
                        let room = this.scroll.bounds();
                        let offset = this.scroll.offset();
                        let to = offset.y + room.center().y - bounds.center().y;
                        let most = this.scroll.max_offset().y;
                        this.scroll
                            .set_offset(point(offset.x, to.clamp(-most, px(0.))));
                        cx.notify();
                    })
                    .ok();
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
            .into_any_element()
        })
    }

    fn row(
        &self,
        item: &Item,
        talk: &Talk,
        pinned: bool,
        media: &Arc<Vec<Shown>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = SharedString::from(format!("{}/{}", item.thread, item.id));
        let colors = cx.palette();
        let shown = match &item.what {
            What::File(file) => {
                let image = is(item, Filter::Media) && file.kind.starts_with("image/");
                let image = image.then(|| thumbnail(&item.thread, file, cx)).flatten();
                mark(image, file, 5., cx)
            }
            What::Link(_) => icon(IconName::Globe).into_any_element(),
            What::Page(_) => icon(IconName::FileChartColumn).into_any_element(),
        };
        let from = self.thread.is_none().then(|| talk.title.clone());
        let about = [from, item.about.clone()]
            .into_iter()
            .flatten()
            .map(|about| {
                div()
                    .flex_shrink_0()
                    .max_w(px(180.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(colors.text_muted)
                    .child(about)
            });
        let why = hold("library", talk, &hosts(cx));
        let undeletable = hold("pages", talk, &hosts(cx));
        let menu = {
            let item = item.clone();
            icon_button(
                SharedString::from(format!("{place}-more")),
                IconName::Ellipsis,
                "More",
            )
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let pinning = {
                    let item = item.clone();
                    let (label, mark) = if pinned {
                        ("Unpin", IconName::PinOff)
                    } else {
                        ("Pin", IconName::Pin)
                    };
                    entry(label, mark, why.as_ref())
                        .on_click(move |_, _, cx| pin(&item, !pinned, cx))
                };
                let menu = menu.item(pinning);
                match &item.what {
                    What::File(file) => {
                        let (thread, path) = (item.thread.clone(), file.path.clone());
                        let (to, saved) = (thread.clone(), path.clone());
                        menu.item(
                            entry("Open in its app", IconName::ExternalLink, None).on_click(
                                move |_, _, cx| files::open_with_system(&thread, &path, cx),
                            ),
                        )
                        .item(
                            entry("Save…", IconName::Download, None).on_click(move |_, _, cx| {
                                files::save(&to, vec![saved.clone()], cx)
                            }),
                        )
                    }
                    What::Page(_) => {
                        let item = item.clone();
                        menu.item(
                            entry("Delete…", IconName::Trash, undeletable.as_ref())
                                .danger()
                                .on_click(move |_, window, cx| delete_page(&item, window, cx)),
                        )
                    }
                    What::Link(_) => menu,
                }
            })
        };
        let group = SharedString::from(format!("{place}-row"));
        let (opened, media) = (item.clone(), media.clone());
        div()
            .group(group.clone())
            .relative()
            .mx(px(-8.))
            .children(self.light(&item.id, cx))
            .children(self.seek(&item.id, cx))
            .child(
                h_flex()
                    .id(place)
                    .h(px(34.))
                    .px(px(8.))
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|row| row.bg(colors.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open(&opened, &media, window, cx);
                    }))
                    .child(
                        h_flex()
                            .size(px(24.))
                            .flex_shrink_0()
                            .justify_center()
                            .text_color(colors.text_secondary)
                            .child(shown),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(10.))
                            .children(about)
                            .group_hover(group.clone(), |about| about.opacity(0.)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px(4.))
                    .opacity(0.)
                    .group_hover(group, |more| more.opacity(1.))
                    .child(menu),
            )
            .into_any_element()
    }
}

/// An entry of a menu, whose hint says why where it can't be used.
fn entry(label: &'static str, mark: IconName, why: Option<&SharedString>) -> PopupMenuItem {
    let Some(why) = why.cloned() else {
        return PopupMenuItem::new(label).icon(menu_icon(mark));
    };
    PopupMenuItem::element(move |_, _| {
        let why = why.clone();
        div()
            .id(label)
            .w_full()
            .child(label)
            .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
    })
    .icon(menu_icon(mark))
    .disabled(true)
}

impl Library {
    fn show(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if filter == self.filter {
            return;
        }
        self.filter = filter;
        self.shown.clear();
        cx.notify();
    }

    /// The kinds to pick from in a panel, whose own parts have the row over
    /// it.
    fn kinds(
        there: Vec<(Filter, &'static str)>,
        filter: Filter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.entity().downgrade();
        let shown = there.iter().find(|(each, _)| *each == filter);
        Button::new("kinds")
            .ghost()
            .small()
            .label(shown.map_or("All", |(_, label)| label))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                there.iter().fold(menu, |menu, (each, label)| {
                    let (this, each) = (this.clone(), *each);
                    menu.item(PopupMenuItem::new(*label).checked(each == filter).on_click(
                        move |_, _, cx| {
                            this.update(cx, |this, cx| this.show(each, cx)).ok();
                        },
                    ))
                })
            })
            .into_any_element()
    }

    /// What it shows, under its filters.
    fn list(&mut self, held: Vec<Held>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut all: Vec<Listed> = Vec::new();
        for (from, held) in held.iter().enumerate() {
            for item in &held.items {
                all.push((item.clone(), from, held.pinned.contains(&item.id)));
            }
        }
        all.sort_by(|a, b| b.0.at.total_cmp(&a.0.at));
        let has = |filter: Filter| {
            all.iter().any(|(item, _, pinned)| {
                if filter == Filter::Pinned {
                    *pinned
                } else {
                    is(item, filter)
                }
            })
        };
        let there: Vec<_> = FILTERS
            .into_iter()
            .filter(|(filter, _)| *filter == Filter::All || has(*filter))
            .collect();
        // The last of a kind went while it alone was shown.
        if !there.iter().any(|(filter, _)| *filter == self.filter) {
            self.filter = Filter::All;
        }
        let asked = nav(cx).read(cx).reveal.clone();
        let asked = asked.filter(|asked| all.iter().any(|(item, ..)| item.id == *asked));
        let within = |filter: Filter, item: &Item, pinned: bool| {
            if filter == Filter::Pinned {
                pinned
            } else {
                is(item, filter)
            }
        };
        // One searched for, which the filter hides.
        if let Some(asked) = &asked
            && !all
                .iter()
                .any(|(item, _, pinned)| item.id == *asked && within(self.filter, item, *pinned))
        {
            self.filter = Filter::All;
        }
        let filter = self.filter;
        all.retain(|(item, _, pinned)| within(filter, item, *pinned));
        let media: Arc<Vec<Shown>> = Arc::new(
            all.iter()
                .filter_map(|(item, ..)| {
                    Some(Shown {
                        source: Source::Thread(item.thread.clone()),
                        file: item.media()?.clone(),
                    })
                })
                .collect(),
        );
        let now = now();
        let mut groups: [(&'static str, Vec<Listed>); 4] = [
            ("Pinned", Vec::new()),
            ("Today", Vec::new()),
            ("This week", Vec::new()),
            ("Older", Vec::new()),
        ];
        for each in all {
            let place = match days_ago(each.0.at, now) {
                _ if each.2 => 0,
                ..=0 => 1,
                1..7 => 2,
                _ => 3,
            };
            groups[place].1.push(each);
        }
        let mut parts = Vec::new();
        let mut kinds = None;
        if there.len() > 2 && self.thread.is_none() {
            parts.push(
                h_flex()
                    .gap(px(4.))
                    .children(there.into_iter().map(|(each, label)| {
                        pill(label, each == filter, cx)
                            .on_click(cx.listener(move |this, _, _, cx| this.show(each, cx)))
                    }))
                    .into_any_element(),
            );
        } else if there.len() > 2 {
            kinds = Some(Self::kinds(there, filter, cx));
        }
        for (title, items) in groups {
            if items.is_empty() {
                continue;
            }
            let mut shown = self.shown.get(title).copied().unwrap_or(STEP);
            if let Some(asked) = &asked
                && let Some(at) = items.iter().position(|(item, ..)| item.id == *asked)
            {
                shown = shown.max((at + 1).div_ceil(STEP) * STEP);
                self.shown.insert(title, shown);
                self.lit = Some((asked.clone(), Instant::now()));
                self.seeks = true;
                cx.defer(|cx| go(cx, |nav| nav.reveal = None));
            }
            let rows: Vec<_> = items
                .iter()
                .take(shown)
                .map(|(item, from, pinned)| self.row(item, &held[*from].talk, *pinned, &media, cx))
                .collect();
            parts.push(
                headed(title, div().children(kinds.take()))
                    .child(v_flex().children(rows))
                    .when(items.len() > shown, |group| {
                        group.child(
                            h_flex().child(
                                Button::new(title)
                                    .ghost()
                                    .ml(px(-8.))
                                    .px(px(8.))
                                    .h(px(28.))
                                    .label("Show more")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.shown.insert(title, shown + STEP);
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .into_any_element(),
            );
        }
        parts
    }
}

impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.thread.is_none();
        let parts = match self.held(cx) {
            Some(held) if held.iter().any(|held| !held.items.is_empty()) => self.list(held, cx),
            Some(_) => vec![muted("Nothing yet", cx).into_any_element()],
            None => Vec::new(),
        };
        let colors = cx.palette();
        let scrolled = div()
            .id("library")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        if !page {
            return scrolled
                .child(
                    v_flex()
                        .px(px(SIDE))
                        .pt(px(8.))
                        .pb(px(24.))
                        .gap(px(24.))
                        .children(parts),
                )
                .into_any_element();
        }
        let back = colors.background_0;
        div()
            .size_full()
            .relative()
            .bg(back)
            .child(
                scrolled.child(
                    v_flex()
                        .w_full()
                        .max_w(px(720.))
                        .mx_auto()
                        .px(px(24.))
                        .pt(px(56.))
                        .pb(px(48.))
                        .gap(px(28.))
                        .children(parts),
                ),
            )
            // What scrolls goes under the window's top.
            .child(fade(false, back, 56., 0.4))
            .into_any_element()
    }
}
