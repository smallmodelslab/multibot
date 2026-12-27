//! The files a message carries: pictures as they are, any other as a tile with
//! its name.

use std::collections::HashSet;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px,
};
use gpui_component::{
    h_flex,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::{Attachment, Message};

use super::Conversation;
use crate::{
    files::{self, Copy},
    library::{
        self,
        kinds::{icon_of, is_media},
    },
    sending::is_pending,
    store,
    theme::{ActivePalette as _, MEDIUM},
    ui::{IconName, icon, menu_icon},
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

/// The pictures and videos of a conversation, each once.
fn media(thread: &SharedString, cx: &mut App) -> Vec<Attachment> {
    let Some(detail) = store::thread(thread, cx) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    detail
        .messages
        .iter()
        .flat_map(|message| {
            if message.files.is_empty() {
                &message.attachments
            } else {
                &message.files
            }
        })
        .filter(|file| is_media(&file.name, &file.kind) && seen.insert(file.path.clone()))
        .cloned()
        .collect()
}

fn picture_menu(menu: PopupMenu, thread: &SharedString, file: &Attachment) -> PopupMenu {
    let (from, copied) = (thread.clone(), file.clone());
    let (thread, path) = (thread.clone(), file.path.clone());
    menu.item(
        PopupMenuItem::new("Copy image")
            .icon(menu_icon(IconName::Copy))
            .on_click(move |_, _, cx| library::copy_picture(&from, &copied, cx)),
    )
    .item(
        PopupMenuItem::new("Save image…")
            .icon(menu_icon(IconName::Download))
            .on_click(move |_, _, cx| files::save(&thread, vec![path.clone()], cx)),
    )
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
            files::copy(&self.talk.id, &file.path, cx)
        } else {
            Copy::Coming
        };
        let open = {
            let thread = self.talk.id.clone();
            let (file, waits) = (file.clone(), is_pending(message));
            move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut App| {
                if waits {
                    library::open_here(&file, window, cx);
                } else {
                    let media = media(&thread, cx);
                    library::open_file(&thread, &file, &media, window, cx);
                }
            }
        };
        let colors = cx.palette();
        if file.kind.starts_with("image/") && !matches!(copy, Copy::Failed) {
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
            let frame = match copy {
                Copy::Here(path) => frame.child(
                    // Pictures that move do so only with an id.
                    img(path)
                        .id("frames")
                        .size_full()
                        .rounded(px(12.))
                        .object_fit(ObjectFit::Cover),
                ),
                _ => frame,
            };
            if is_pending(message) {
                return frame.into_any_element();
            }
            // In place of what the message's own menu does.
            let (thread, file) = (self.talk.id.clone(), file.clone());
            return frame
                .context_menu(move |menu, _, _| picture_menu(menu, &thread, &file))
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
                    .child(icon(icon_of(&file.name, &file.kind)).size(px(20.))),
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
