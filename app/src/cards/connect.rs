//! An app the bot needs, to connect from the conversation. Its server turns
//! the card done once the app is connected.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use serde::Deserialize;

use super::{CardView, Look, Place, frame};
use crate::{
    plugins::connectors::{
        self, Connector, Finish, Status, app_line, cancel, connect, ends_elsewhere, says,
    },
    theme::ActivePalette as _,
    ui::Held as _,
};

#[derive(Deserialize)]
pub(super) struct Asked {
    /// Its id, or the address of a server the bot named.
    connector: String,
    name: String,
}

pub(super) struct Connect {
    finish: Option<Entity<Finish>>,
    _attempts: Subscription,
}

impl Asked {
    fn url(&self) -> Option<&str> {
        self.connector.contains("://").then_some(&self.connector)
    }

    fn is(&self, connector: &Connector) -> bool {
        match self.url() {
            Some(url) => connector.url.as_deref() == Some(url),
            None => connector.id == self.connector,
        }
    }
}

impl Look for Connect {
    const FEATURE: &'static str = "connectors";
    type Data = Asked;

    fn new(_: &Asked, _: &Place, _: &mut Window, cx: &mut Context<CardView<Self>>) -> Self {
        let attempts = connectors::attempts(cx);
        Self {
            finish: None,
            _attempts: cx.observe(&attempts, |_, _, cx| cx.notify()),
        }
    }

    fn draw(
        this: &mut CardView<Self>,
        window: &mut Window,
        cx: &mut Context<CardView<Self>>,
    ) -> AnyElement {
        let list = connectors::list(cx);
        let connector = list
            .as_ref()
            .and_then(|list| list.iter().find(|each| this.data.is(each)))
            .cloned();
        let id = connector
            .as_ref()
            .map_or(&this.data.connector, |connector| &connector.id)
            .clone();
        let attempts = connectors::attempts(cx);
        let asking = {
            let attempts = attempts.read(cx);
            attempts.asking(&id) || attempts.asking(&this.data.connector)
        };
        let waiting = this.waiting();
        let status = connector.as_ref().map(|connector| connector.status);
        let standing = if !waiting {
            says(if this.chose("later") {
                "Not connected"
            } else {
                "Connected"
            })
        } else if let Some(connector) = &connector {
            connector.standing(asking)
        } else {
            asking.then(|| says("Connecting")).flatten()
        };
        let elsewhere = waiting
            && connector
                .as_ref()
                .is_some_and(|connector| ends_elsewhere(connector, cx));
        let finish = connector.filter(|_| elsewhere).map(|connector| {
            this.look
                .finish
                .get_or_insert_with(|| cx.new(|cx| Finish::new(&connector, window, cx)))
                .clone()
        });
        let url = this.data.url().map(|url| {
            div()
                .text_size(px(12.5))
                .text_color(cx.palette().text_muted)
                .child(url.to_owned())
        });
        let line = app_line(Some(&id), this.data.name.clone(), standing, cx);
        let card = frame().child(line).children(url).children(finish);
        if !waiting {
            return card.into_any_element();
        }
        let busy = this
            .hold(cx)
            .or_else(|| asking.then(|| SharedString::from("Waiting for the server to respond…")));
        let loading = list
            .is_none()
            .then(|| SharedString::from("Loading connectors…"));
        let label = match status {
            Some(Status::Connected) => "Continue",
            Some(Status::Connecting) => "Reopen",
            _ => "Connect",
        };
        card.action(
            this.button("later", "Not now", cx, move |this, _, cx| {
                if status == Some(Status::Connecting) {
                    cancel(&id, cx);
                }
                this.decide("later", None, cx);
            })
            .held(busy.clone()),
        )
        .action(
            this.main_button("connect", label, cx, move |this, _, cx| {
                if status == Some(Status::Connected) {
                    return this.decide("connected", None, cx);
                }
                let name = this.data.url().map(|_| &*this.data.name);
                connect(&this.data.connector, name, cx);
            })
            .held(busy.or(loading)),
        )
        .into_any_element()
    }
}
