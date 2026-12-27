//! An email as it was sent: who to and from, over what it says.

use chrono::{Local, TimeZone as _};
use gpui::{
    AnyView, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use gpui_base::SelectableText;
use gpui_component::{h_flex, v_flex};
use mail_parser::{Address, AddressList, MessageParser, PartKind};

use super::{
    prose::{Pictures, Prose, image_format},
    text::Lines,
};
use crate::{
    theme::{ActivePalette as _, SEMIBOLD},
    time::time_of,
    words::bytes,
};

pub struct Letter {
    subject: SharedString,
    /// Who and when, each under its name.
    details: Vec<(&'static str, SharedString)>,
    html: Option<String>,
    text: String,
    /// The pictures its HTML shows, by what that calls them.
    pictures: Pictures,
}

fn people(list: Option<AddressList<'_>>) -> String {
    let all = list.into_iter().flat_map(|list| {
        list.iter().flat_map(|each| match each {
            Address::Mailbox(mailbox) => vec![mailbox],
            Address::Group(group) => group.mailboxes().collect(),
        })
    });
    let named: Vec<_> = all
        .filter_map(|mailbox| match (mailbox.name(), mailbox.address()) {
            (Some(name), Some(address)) => Some(format!("{name} <{address}>")),
            (name, address) => name.or(address).map(ToOwned::to_owned),
        })
        .collect();
    named.join(", ")
}

pub fn read(data: &[u8]) -> Result<Letter, &'static str> {
    const NONE: &str = "This file can’t be read as an email.";
    let email = MessageParser::default().parse(data).ok_or(NONE)?;
    let subject = email.subject().unwrap_or_default().trim().to_owned();
    let (from, to) = (people(email.from()), people(email.to()));
    if subject.is_empty() && from.is_empty() && to.is_empty() {
        return Err(NONE);
    }
    let html = email.html_bodies().next().map(|html| html.into_owned());
    let html = html.filter(|_| {
        email
            .parts()
            .any(|part| matches!(part.kind(), PartKind::Html))
    });
    let pictures = Pictures::default();
    let mut attached = Vec::new();
    for part in email.attachments() {
        let kind = part.content_type().map_or_else(String::new, |kind| {
            format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or_default())
        });
        let id = part
            .content_id()
            .map(|id| id.trim_matches(['<', '>']).to_owned());
        let shown = id.filter(|id| {
            html.as_ref()
                .is_some_and(|html| html.contains(&format!("cid:{id}")))
        });
        if let (Some(id), Some(format)) = (shown, image_format(&kind)) {
            let image = gpui::Image::from_bytes(format, part.decoded().into_owned());
            pictures.insert(format!("cid:{id}"), image);
            continue;
        }
        let name = part.attachment_name().map_or(kind, ToOwned::to_owned);
        attached.push(format!("{name} ({})", bytes(part.decoded_len() as u64)));
    }
    let date = email.date().and_then(|date| {
        let at = Local.timestamp_opt(date.to_timestamp(), 0).single()?;
        let day = at.format("%B %-d, %Y");
        Some(format!(
            "{day} at {}",
            time_of(at.timestamp_millis() as f64)
        ))
    });
    let details = [
        ("From", from),
        ("To", to),
        ("Cc", people(email.cc())),
        ("Date", date.unwrap_or_default()),
        ("Attached", attached.join(", ")),
    ];
    Ok(Letter {
        subject: if subject.is_empty() {
            "No subject".into()
        } else {
            subject.into()
        },
        details: details
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (name, value.into()))
            .collect(),
        text: email
            .body_text(0)
            .map(|text| text.into_owned())
            .unwrap_or_default(),
        html,
        pictures,
    })
}

pub struct Email {
    subject: SharedString,
    details: Vec<(&'static str, SharedString)>,
    body: AnyView,
}

impl Email {
    pub fn new(letter: Letter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Letter {
            subject,
            details,
            html,
            text,
            pictures,
        } = letter;
        let body = match html {
            Some(html) => cx
                .new(|cx| Prose::html(&html, pictures, cx).letter())
                .into(),
            None => cx
                .new(|cx| Lines::new(&text, None, window, cx).prose())
                .into(),
        };
        Self {
            subject,
            details,
            body,
        }
    }
}

impl Render for Email {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .id("email-head")
                    .flex_shrink_0()
                    .max_h(relative(0.5))
                    .overflow_y_scroll()
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(14.))
                    .gap(px(2.))
                    .child(
                        div()
                            .pb(px(8.))
                            .text_size(px(17.))
                            .font_weight(SEMIBOLD)
                            .line_height(relative(1.3))
                            .child(SelectableText::new("subject", self.subject.clone())),
                    )
                    .children(self.details.iter().map(|(name, value)| {
                        h_flex()
                            .items_start()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w(px(58.))
                                    .flex_shrink_0()
                                    .text_color(colors.text_muted)
                                    .child(*name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(SelectableText::new(*name, value.clone())),
                            )
                    })),
            )
            .child(div().flex_1().min_h_0().child(self.body.clone()))
    }
}
