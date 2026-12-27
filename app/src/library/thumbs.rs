//! The small pictures that stand for a thread's in lists, made from them once.

use std::{collections::HashMap, fs, sync::Arc};

use gpui::{App, AppContext as _, Entity, Global, RenderImage, SharedString};
use image::{Frame, RgbaImage, imageops::FilterType};
use multibot_client::protocol::Attachment;

use super::formats::read_picture;
use crate::files::{Copy, Written, copies, copy, written};

/// The least a side has, for the largest place one is shown in.
const SIDE: f32 = 128.;

#[derive(Default)]
pub struct Thumbs(HashMap<Written, Option<Arc<RenderImage>>>);

struct Handle(Entity<Thumbs>);
impl Global for Handle {}

/// For views to observe.
pub fn thumbs(cx: &mut App) -> Entity<Thumbs> {
    if let Some(known) = cx.try_global::<Handle>() {
        return known.0.clone();
    }
    let copies = copies(cx);
    let thumbs = cx.new(|cx| {
        cx.observe(&copies, |_, _, cx| cx.notify()).detach();
        Thumbs::default()
    });
    cx.set_global(Handle(thumbs.clone()));
    thumbs
}

fn smaller(image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    let (width, height) = (size.width.0 as f32, size.height.0 as f32);
    let part = SIDE / width.min(height);
    if part >= 1. {
        return Some(image);
    }
    let pixels = image.as_bytes(0)?.to_vec();
    let pixels = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    // A long, thin one is cut to its middle, as it is shown.
    let most = (width.min(height) * 2.) as u32;
    let (across, down) = ((width as u32).min(most), (height as u32).min(most));
    let middle = image::imageops::crop_imm(
        &pixels,
        (width as u32 - across) / 2,
        (height as u32 - down) / 2,
        across,
        down,
    );
    let small = image::imageops::resize(
        &*middle,
        ((across as f32 * part) as u32).max(1),
        ((down as f32 * part) as u32).max(1),
        FilterType::Triangle,
    );
    Some(Arc::new(RenderImage::new(vec![Frame::new(small)])))
}

/// One of a picture, or none until it is here and made, or when it can't be.
pub fn thumbnail(
    thread: &SharedString,
    file: &Attachment,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let key = written(thread, &file.path, cx);
    let thumbs = thumbs(cx);
    if let Some(known) = thumbs.read(cx).0.get(&key) {
        return known.clone();
    }
    let Copy::Here(path) = copy(thread, &file.path, cx) else {
        return None;
    };
    let name = file.name.clone();
    let svg = cx.svg_renderer();
    thumbs.update(cx, |thumbs, cx| {
        thumbs.0.insert(key.clone(), None);
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_spawn(async move {
                    smaller(read_picture(&name, fs::read(path).ok()?, svg).ok()?)
                })
                .await;
            this.update(cx, |thumbs, cx| {
                thumbs.0.insert(key, made);
                cx.notify();
            })
            .ok();
        })
        .detach();
    });
    None
}
