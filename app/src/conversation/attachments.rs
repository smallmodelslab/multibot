//! The files a message carries: pictures as they are, any other as a tile with
//! its name.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use multibot_client::protocol::{Attachment, Message};

use super::Conversation;
use crate::{
    files::{self, Copy},
    sending::is_pending,
    theme::{ActivePalette as _, MEDIUM},
    ui::{IconName, icon},
    words::bytes,
};

const WIDEST: f32 = 340.;
const TALLEST: f32 = 280.;

fn picture_size(file: &Attachment) -> (f32, f32) {
    let (width, height) = (file.width.unwrap_or(4.), file.height.unwrap_or(3.));
    let fits = (WIDEST / width).min(TALLEST / height);
    // One smaller than that shows as large as it is.
    let scale = if file.width.is_some() {
        fits.min(1.)
    } else {
        fits
    };
    ((width * scale).max(48.), (height * scale).max(48.))
}

impl Conversation {
    pub(super) fn files(&self, message: &Message, cx: &mut App) -> AnyElement {
        let files = if message.files.is_empty() {
            &message.attachments
        } else {
            &message.files
        };
        v_flex()
            .gap(px(4.))
            .children(
                files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| self.file(message, index, file, cx)),
            )
            .into_any_element()
    }

    fn file(&self, message: &Message, index: usize, file: &Attachment, cx: &mut App) -> AnyElement {
        let id = SharedString::from(format!("{}-file-{index}", message.id));
        let copy = if is_pending(message) {
            Copy::Here(std::path::Path::new(&file.path).into())
        } else if file.kind.starts_with("image/") {
            files::copy(&self.talk.id, &file.path, file.size, cx)
        } else {
            Copy::Coming
        };
        let open = {
            let thread = self.talk.id.clone();
            let path = file.path.clone();
            move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
                files::open_with_system(&thread, &path, cx);
            }
        };
        let colors = cx.palette();
        if file.kind.starts_with("image/") && !matches!(copy, Copy::Failed(_)) {
            let (width, height) = picture_size(file);
            let frame = div()
                .id(id)
                .w(px(width))
                .h(px(height))
                .rounded(px(12.))
                .overflow_hidden()
                .bg(colors.bubble)
                .cursor_pointer()
                .on_click(open);
            return match copy {
                Copy::Here(path) => frame.child(
                    img(path)
                        .size_full()
                        .rounded(px(12.))
                        .object_fit(ObjectFit::Cover),
                ),
                _ => frame,
            }
            .into_any_element();
        }
        h_flex()
            .id(id)
            .gap(px(10.))
            .px(px(12.))
            .py(px(9.))
            .max_w(px(WIDEST))
            .rounded(px(12.))
            .bg(colors.bubble)
            .hover(|tile| tile.bg(colors.hover))
            .cursor_pointer()
            .on_click(open)
            .child(
                div()
                    .text_color(colors.text_secondary)
                    .child(icon(IconName::File).size_5()),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(MEDIUM)
                            .child(file.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text_muted)
                            .child(bytes(file.size)),
                    ),
            )
            .into_any_element()
    }
}
