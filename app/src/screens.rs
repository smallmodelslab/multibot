//! Other computers' screens, live: small in a thread's details, and large over
//! the window, to watch or to take over. The bot waits while the user has one.

use futures::future::join_all;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgb, white,
};
use gpui_component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex, v_flex,
};
use multibot_client::protocol::{CardState, Host, command};
use multibot_live::{Screen, Showing};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    cards::hosts,
    store::{self, Key},
    toast,
    ui::{Held as _, IconName, focus_soon, icon_button, main_button, quiet_button},
};

/// The window's top strip, and the space kept elsewhere around a screen.
const TOP: f32 = 34.;
const EDGE: f32 = 24.;

/// Whether one is shown large, which none is shown small beside.
#[derive(Default)]
struct Large(bool);
impl Global for Large {}

/// What the bot asks the user to do on a computer it uses.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub step: String,
    /// The computer it is on, by name; its host's id for the server the bot
    /// ran on, none for another it reached from there.
    pub computer: String,
    pub host_id: Option<String>,
}

impl Step {
    pub fn host<'a>(&self, hosts: &'a [Host]) -> Option<&'a Host> {
        hosts.iter().find(|host| match &self.host_id {
            Some(id) => host.id == *id,
            None => host.name == self.computer,
        })
    }
}

/// Why the user can't take over the screen of the computer called `name` from
/// here now.
pub fn hold(name: &str, host: Option<&Host>, hosts: &[Host]) -> Option<SharedString> {
    let Some(host) = host.filter(|host| host.online) else {
        return Some(format!("{name} isn't online.").into());
    };
    let here = hosts.iter().find(|host| host.this);
    here.into_iter()
        .chain([host])
        .find(|host| !host.can("takeover"))
        .map(|old| format!("Update Multibot on {} first.", old.name).into())
}

/// Opens a computer's screen over the window, for what the bot of a thread
/// asks there: only for one card's step, or for all of them.
pub fn open(
    thread: SharedString,
    host: Host,
    card: Option<String>,
    taking: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let stage = cx.new(|cx| Stage::new(thread, host, card, taking, window, cx));
    if !taking {
        let screen = stage.read(cx).screen.clone();
        focus_soon(screen.focus_handle(cx), window);
    }
    window.open_dialog(cx, move |dialog, window, cx| {
        let room = window.viewport_size();
        let taken = stage.read(cx).screen.read(cx).taken();
        let stage = stage.clone();
        dialog
            .p_0()
            .close_button(false)
            // Escape is that computer's while the user has its screen.
            .keyboard(!taken)
            .entrance(DialogEntrance::FadeSlide)
            .w(room.width - px(2. * EDGE))
            .h(room.height - px(TOP + EDGE))
            .margin_top(px(TOP))
            .rounded(px(14.))
            .content(move |content, _, _| content.size_full().child(stage.clone()))
    });
}

struct Stage {
    thread: SharedString,
    /// As it was then: one that goes away is no longer among the hosts.
    host: Host,
    card: Option<String>,
    /// The user has it, or is getting it, rather than watching.
    taking: bool,
    screen: Entity<Screen>,
    _subscriptions: [Subscription; 3],
}

/// What the bot asks for there, by its message and card.
struct Asked {
    message: String,
    card: String,
    step: String,
}

impl Stage {
    fn new(
        thread: SharedString,
        host: Host,
        card: Option<String>,
        taking: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(Large(true));
        let runtime = store::runtime(cx);
        let id = host.id.clone();
        let screen = cx.new(|cx| {
            let mut screen = Screen::new(runtime, id, Showing::Large, window, cx);
            if taking {
                screen.take(host.os == "macOS", window, cx);
            }
            screen
        });
        Self {
            thread,
            host,
            card,
            taking,
            _subscriptions: [
                cx.observe_in(&screen, window, |_, _, window, _| window.refresh()),
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.on_release(|_, cx| cx.set_global(Large(false))),
            ],
            screen,
        }
    }

    fn asked(&self, hosts: &[Host], cx: &mut App) -> Vec<Asked> {
        let Some(detail) = store::thread(&self.thread, cx) else {
            return Vec::new();
        };
        let cards = detail.messages.iter().flat_map(|message| {
            let cards = message.cards.iter().map(move |card| (message, card));
            cards.filter(|(_, card)| card.kind == "takeover" && card.state == CardState::Waiting)
        });
        cards
            .filter_map(|(message, card)| {
                let step = Step::deserialize(&card.data).ok()?;
                let asks = match &self.card {
                    Some(id) => card.id == *id,
                    None => step.host(hosts).is_some_and(|host| host.id == self.host.id),
                };
                asks.then(|| Asked {
                    message: message.id.clone(),
                    card: card.id.clone(),
                    step: step.step,
                })
            })
            .collect()
    }

    /// The bot goes on, told that what it asked for is done.
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.asked(&hosts(cx), cx);
        let decided: Vec<_> = asked
            .iter()
            .map(|asked| {
                let args = json!({
                    "threadId": &*self.thread,
                    "messageId": asked.message,
                    "cardId": asked.card,
                    "choice": "done",
                });
                store::call::<Value>(command("card.decide", args), cx)
            })
            .collect();
        let key = Key::Thread(self.thread.clone());
        cx.spawn(async move |_, cx| {
            for decided in join_all(decided).await {
                if let Err(error) = decided {
                    cx.update(|cx| toast::error(&error, cx));
                }
            }
            cx.update(|cx| store::refresh(&key, cx));
        })
        .detach();
        window.close_dialog(cx);
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let hosts = hosts(cx);
        let host = hosts.iter().find(|host| host.id == self.host.id);
        let hold = hold(&self.host.name, host, &hosts);
        let asked = self.asked(&hosts, cx);
        let taken = self.screen.read(cx).taken();
        let says = if !asked.is_empty() {
            let steps: Vec<_> = asked.iter().map(|asked| &*asked.step).collect();
            steps.join("\n")
        } else if self.taking {
            format!("Multibot waits on {} until you're done", self.host.name)
        } else {
            self.host.name.clone()
        };
        let done_hold = (!asked.is_empty() && !taken).then(|| {
            hold.clone()
                .unwrap_or_else(|| "Take control of the screen first.".into())
        });
        let light = |button: Button| button.text_color(white());
        h_flex()
            .flex_shrink_0()
            .gap(px(6.))
            .pl(px(16.))
            .pr(px(10.))
            .py(px(10.))
            .child(
                div()
                    .id("says")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .text_color(white())
                    .child(says),
            )
            .when(!self.taking, |bar| {
                bar.child(
                    quiet_button("take", "Take over")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.taking = true;
                            this.screen.update(cx, |screen, cx| {
                                screen.take(this.host.os == "macOS", window, cx)
                            });
                            cx.notify();
                        }))
                        .held(hold),
                )
            })
            .child(
                light(quiet_button("exit", "Exit").ghost())
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                main_button("done", "Done")
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx)))
                    .held(done_hold),
            )
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(rgb(0x0011_1111))
            .text_size(px(13.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.screen.clone())
                    .child(
                        div().absolute().top(px(8.)).right(px(8.)).child(
                            icon_button("close", IconName::X, "Close")
                                .bg(rgb(0x0011_1111))
                                .text_color(white())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                    ),
            )
            .child(self.bar(cx))
    }
}

/// A computer's screen in the details of a thread there, live while it is in
/// view, which opens large.
#[derive(IntoElement)]
pub struct Live {
    thread: SharedString,
    host: Host,
}

pub fn live(thread: SharedString, host: Host) -> Live {
    Live { thread, host }
}

/// The screen while it can be seen: the window shown, it not scrolled away,
/// and none shown large.
struct Watched {
    host: String,
    screen: Option<Entity<Screen>>,
    in_view: bool,
    /// How tall it was last, a room kept for it while it isn't seen.
    tall: Option<Pixels>,
    _subscriptions: [Subscription; 2],
}

impl Watched {
    fn new(host: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            host,
            screen: None,
            in_view: false,
            tall: None,
            _subscriptions: [
                cx.observe_window_visibility(window, |this, _, window, cx| this.look(window, cx)),
                cx.observe_global_in::<Large>(window, Self::look),
            ],
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.in_view && window.is_visible() && !cx.default_global::<Large>().0;
        if seen == self.screen.is_some() {
            return;
        }
        self.screen = seen.then(|| {
            let (runtime, host) = (store::runtime(cx), self.host.clone());
            cx.new(|cx| Screen::new(runtime, host, Showing::Small, window, cx))
        });
        cx.notify();
    }
}

impl RenderOnce for Live {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!("screen:{}", self.host.id));
        let host = self.host.id.clone();
        let watched = window.use_keyed_state(key, cx, |window, cx| Watched::new(host, window, cx));
        let (screen, tall) = (watched.read(cx).screen.clone(), watched.read(cx).tall);
        let place = canvas(
            move |bounds, window, cx| {
                let in_view = window.content_mask().bounds.intersects(&bounds);
                let changed = watched.update(cx, |this, _| {
                    if this.screen.is_some() {
                        this.tall = Some(bounds.size.height);
                    }
                    std::mem::replace(&mut this.in_view, in_view) != in_view
                });
                if changed {
                    window.defer(cx, move |window, cx| {
                        watched.update(cx, |this, cx| this.look(window, cx));
                    });
                }
            },
            |_, (), _, _| {},
        );
        let hold = hold(&self.host.name, Some(&self.host), &hosts(cx));
        let (thread, host) = (self.thread.clone(), self.host.clone());
        let (over, on) = (thread.clone(), host.clone());
        v_flex()
            .gap(px(8.))
            .items_start()
            .child(
                div()
                    .id("open-screen")
                    .relative()
                    .w_full()
                    .when(screen.is_none(), |room| match tall {
                        Some(tall) => room.h(tall),
                        None => room.aspect_ratio(1.6),
                    })
                    .rounded(px(8.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .aria_label(format!("Open {}'s screen", self.host.name))
                    .on_click(move |_, window, cx| {
                        open(thread.clone(), host.clone(), None, false, window, cx);
                    })
                    .children(screen)
                    .child(place.absolute().size_full()),
            )
            .child(
                quiet_button("take-over", "Take over")
                    .on_click(move |_, window, cx| {
                        open(over.clone(), on.clone(), None, true, window, cx);
                    })
                    .held(hold),
            )
    }
}
