//! The accounts and tools the bot works with: the connectors, then, once there
//! is a Composio key, the apps it reaches through that, those connected first.
//! Each connects with a sign-in in the browser.

mod adding;
mod composio;
pub mod connectors;
pub mod logos;

use std::{collections::HashMap, time::Duration};

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    skeleton::Skeleton,
    v_flex,
};
use multibot_client::protocol::Plugin;
use serde_json::json;

use self::{
    adding::{Adding, Closed},
    composio::{ApiKey, Apps, apps, named},
    connectors::{
        Connector, Finish, Standing, Status, app_line, cancel, connect, disconnect, ends_elsewhere,
        says,
    },
};
use crate::{
    settings::parts::{Forms, written},
    store,
    theme::ActivePalette as _,
    ui::{IconName, boxed, icon, icon_button, muted},
};

/// The least a tile is wide, and what is between them.
const TILE: f32 = 200.;
const GAP: f32 = 8.;
const WIDEST: f32 = 720.;

pub struct Plugins {
    search: Entity<InputState>,
    key: Entity<ApiKey>,
    forms: Forms,
    finishing: HashMap<String, Entity<Finish>>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

type Act = Box<dyn Fn(&mut gpui::App)>;
/// Lets an app go: what the button says, and what it does.
type Remove = (&'static str, Act);

impl Plugins {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = written("", "Search apps", window, cx);
        let (attempts, apps) = (connectors::attempts(cx), apps(cx));
        if composio(cx) {
            apps.update(cx, Apps::refresh);
        }
        Self {
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&attempts, |_, _, cx| cx.notify()),
                cx.observe(&apps, |_, _, cx| cx.notify()),
                cx.subscribe(&search, |this, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.searched(cx);
                    }
                }),
            ],
            search,
            key: cx.new(|cx| ApiKey::new(window, cx)),
            forms: Forms::default(),
            finishing: HashMap::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        if composio(cx) {
            apps(cx).update(cx, |apps, cx| {
                apps.search(query, Duration::from_millis(250), cx);
            });
        }
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.forms.is_open("adding") {
            self.forms.close();
            return cx.notify();
        }
        let adding = cx.new(|cx| Adding::new(window, cx));
        cx.subscribe_in(&adding, window, |this, _, Closed(added), window, cx| {
            this.forms.close();
            if *added {
                // Where the one added shows.
                this.search
                    .update(cx, |search, cx| search.set_value("", window, cx));
                this.scroll.set_offset(point(px(0.), px(0.)));
                this.searched(cx);
            }
            cx.notify();
        })
        .detach();
        self.forms.open("adding", adding);
        cx.notify();
    }

    fn connector(
        &mut self,
        connector: &Connector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = connector.id.clone();
        let asking = connectors::attempts(cx).read(cx).asking(&id);
        let finish = ends_elsewhere(connector, cx).then(|| {
            self.finishing
                .entry(id.clone())
                .or_insert_with(|| cx.new(|cx| Finish::new(connector, window, cx)))
                .clone()
                .into_any_element()
        });
        let lets_go = |id: String| move |cx: &mut gpui::App| disconnect(&id, cx);
        let remove: Option<Remove> = match connector.status {
            Status::Connecting => {
                let id = id.clone();
                Some(("Cancel", Box::new(move |cx| cancel(&id, cx))))
            }
            _ if !connector.catalog => Some(("Remove", Box::new(lets_go(id.clone())))),
            Status::NotConnected => None,
            _ => Some(("Disconnect", Box::new(lets_go(id.clone())))),
        };
        let on_click = (connector.status != Status::Connected).then(|| {
            let id = id.clone();
            Box::new(move |cx: &mut gpui::App| connect(&id, None, cx)) as Act
        });
        tile(
            &id,
            Some(&id),
            &connector.name,
            connector.standing(asking),
            on_click,
            remove,
            finish,
            cx,
        )
    }

    /// How many tiles are beside each other in the room there is.
    fn columns(&self) -> u16 {
        let room = f32::from(self.scroll.bounds().size.width).min(WIDEST) - 48.;
        ((room + GAP) / (TILE + GAP)).floor().max(1.) as u16
    }
}

fn composio(cx: &gpui::App) -> bool {
    store::state(cx).is_some_and(|state| state.plugins.composio)
}

/// An app: a click connects it, unless it already is, and the × on hover lets
/// it go. `under` goes under its name.
#[expect(clippy::too_many_arguments, reason = "what a tile shows and does")]
fn tile(
    id: &str,
    logo: Option<&str>,
    name: &str,
    standing: Option<Standing>,
    on_click: Option<Act>,
    remove: Option<Remove>,
    under: Option<AnyElement>,
    cx: &mut gpui::App,
) -> AnyElement {
    let colors = cx.palette();
    let group = SharedString::from(format!("app-{id}"));
    let line = app_line(logo, name.to_owned(), standing, cx);
    v_flex()
        .id(ElementId::from(group.clone()))
        .group(group.clone())
        .border_1()
        .border_color(colors.border)
        .rounded(px(10.))
        .child(
            div()
                .relative()
                .child(
                    h_flex()
                        .id("connect")
                        // Room for where it stands, so that showing moves
                        // nothing.
                        .min_h(px(52.))
                        .py(px(8.))
                        .pl(px(10.))
                        .pr(px(36.))
                        .rounded(px(9.))
                        .child(line)
                        .when_some(on_click, |body, on_click| {
                            body.cursor_pointer()
                                .hover(|body| body.bg(colors.tint(0.05)))
                                .on_click(move |_, _, cx| on_click(cx))
                        }),
                )
                .children(remove.map(|(label, remove)| {
                    h_flex()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(6.))
                        .invisible()
                        .group_hover(group, |x| x.visible())
                        .child(
                            icon_button("remove", IconName::X, label)
                                .on_click(move |_, _, cx| remove(cx)),
                        )
                })),
        )
        .children(under.map(|under| div().px(px(10.)).pb(px(8.)).child(under)))
        .into_any_element()
}

fn plugin(
    plugin: Plugin,
    connecting: &[String],
    connected: bool,
    cx: &mut gpui::App,
) -> AnyElement {
    let slug = plugin.slug.clone();
    let done = plugin.status == "connected";
    let standing = if !done && connecting.contains(&slug) {
        says("Finish in your browser")
    } else {
        match &*plugin.status {
            "connected" => says("Connected"),
            "needsReconnecting" => says("Sign in again"),
            _ => None,
        }
    };
    let on_click = (!done).then(|| {
        let slug = slug.clone();
        Box::new(move |cx: &mut gpui::App| {
            store::tell("connectPlugin", json!([slug]), cx);
        }) as Act
    });
    let remove = connected.then(|| {
        let slug = slug.clone();
        let remove: Box<dyn Fn(&mut gpui::App)> =
            Box::new(move |cx| apps(cx).update(cx, |apps, cx| apps.disconnect(&slug, cx)));
        ("Disconnect", remove)
    });
    tile(
        &format!("composio-{slug}"),
        plugin.logo.as_deref(),
        &plugin.name,
        standing,
        on_click,
        remove,
        None,
        cx,
    )
}

/// What stands where the apps will be.
fn placeholders(count: usize, cx: &gpui::App) -> Vec<AnyElement> {
    let border = cx.palette().border;
    (0..count)
        .map(|index| {
            h_flex()
                .min_h(px(54.))
                .px(px(10.))
                .gap(px(10.))
                .border_1()
                .border_color(border)
                .rounded(px(10.))
                .child(Skeleton::new().size(px(28.)).rounded(px(8.)))
                .child(
                    Skeleton::new()
                        .h(px(12.))
                        .w(px([96., 72., 110., 84.][index % 4])),
                )
                .into_any_element()
        })
        .collect()
}

impl Render for Plugins {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let page = colors.background_0;
        if self.scroll.bounds().size.width == px(0.) {
            // It knows its room once it was drawn.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let query = self.search.read(cx).value();
        let state = store::state(cx);
        let list = connectors::list(cx);
        let failure = store::failure(&connectors::key(), cx);
        let found: Option<Vec<Connector>> = list.as_ref().map(|list| {
            list.iter()
                .filter(|each| named(&query, &each.name, &each.id))
                .cloned()
                .collect()
        });
        let red = |failure: SharedString| div().text_color(colors.red).child(failure);
        let mut tiles = Vec::new();
        // What went wrong, or that there are none, under them.
        let mut notes = Vec::new();
        match &found {
            Some(found) => {
                for each in found {
                    tiles.push(self.connector(each, window, cx));
                }
            }
            None => match failure {
                Some(failure) => notes.push(red(failure)),
                None => tiles.extend(placeholders(4, cx)),
            },
        }
        let none = found.as_ref().is_some_and(Vec::is_empty);
        if let Some(state) = state.filter(|state| state.plugins.composio) {
            let connecting = &state.plugins.connecting;
            let all = apps(cx);
            all.update(cx, |apps, cx| apps.follow(connecting, cx));
            let own = |slug: &str| {
                list.iter()
                    .flat_map(|list| list.iter())
                    .any(|each| each.catalog && each.id == slug)
            };
            let (listed, failure) = {
                let all = all.read(cx);
                (all.listed(&own), all.failure())
            };
            match (listed, failure) {
                (Some(listed), _) => {
                    if listed.is_empty() && none {
                        notes.push(muted("No apps found", cx));
                    }
                    for each in listed {
                        let connected = all.read(cx).has(&each.slug);
                        tiles.push(plugin(each, connecting, connected, cx));
                    }
                }
                (None, Some(failure)) => notes.push(red(failure)),
                (None, None) => tiles.extend(placeholders(12, cx)),
            }
            // More load on their own as the end comes near.
            let left = self.scroll.max_offset().y + self.scroll.offset().y;
            if left < px(400.) {
                all.update(cx, Apps::more);
            }
        } else if none {
            notes.push(muted("No apps found", cx));
        }
        let (_, form) = self.forms.of("adding", window, cx);
        let head = h_flex()
            .gap_2()
            .child(
                h_flex()
                    .flex_1()
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(15.))
                    .bg(colors.tint(0.06))
                    .child(
                        icon(IconName::Search)
                            .size(px(14.))
                            .text_color(colors.text_muted),
                    )
                    .child(
                        Input::new(&self.search)
                            .aria_label("Search apps")
                            .appearance(false)
                            .cleanable(true)
                            .flex_1()
                            .p_0()
                            .h(px(26.))
                            .text_size(px(13.)),
                    ),
            )
            .child(
                Button::new("add-connector")
                    .ghost()
                    .icon(icon(IconName::Plus))
                    .size(px(26.))
                    .rounded(px(13.))
                    .accessibility_label("Add a connector")
                    .tooltip("Add a connector")
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            );
        div()
            .size_full()
            .relative()
            .bg(page)
            .child(
                div()
                    .id("plugins")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(WIDEST))
                            .mx_auto()
                            .px_6()
                            .pt(px(56.))
                            .pb(px(48.))
                            .child(head)
                            .children(form.map(|form| div().pt_3().child(boxed().child(form))))
                            .child(
                                div()
                                    .pt_3()
                                    .grid()
                                    .grid_cols(self.columns())
                                    .items_start()
                                    .gap(px(GAP))
                                    .children(tiles),
                            )
                            .children(notes.into_iter().map(|note| note.px(px(10.)).pt_2()))
                            .child(div().pt(px(28.)).child(self.key.clone())),
                    ),
            )
            // What scrolls goes under the window's top.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right(px(12.))
                    .h(px(56.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(page, 0.4),
                        linear_color_stop(page.opacity(0.), 1.),
                    )),
            )
    }
}
