//! Where shapes stand, and groups of them.

use super::EMU;
use crate::{
    page::{Affine, Rect},
    xml::{Look as _, Node, is_true},
};

/// Where a group puts what is in it.
#[derive(Clone, Copy)]
pub struct Frame {
    pub scale: (f32, f32),
    pub offset: (f32, f32),
    pub turn: Affine,
}

impl Frame {
    pub const SAME: Self = Self {
        scale: (1., 1.),
        offset: (0., 0.),
        turn: Affine::SAME,
    };

    pub fn rect(&self, rect: Rect) -> Rect {
        Rect::new(
            rect.x * self.scale.0 + self.offset.0,
            rect.y * self.scale.1 + self.offset.1,
            rect.w * self.scale.0,
            rect.h * self.scale.1,
        )
    }
}

/// A shape's place, before it is turned.
#[derive(Clone, Copy)]
pub struct Stand {
    pub rect: Rect,
    pub degrees: f32,
    pub flips: (bool, bool),
}

impl Stand {
    pub fn read(node: Node) -> Option<Self> {
        let rect = |place: &str, size: &str| {
            let (place, size) = (node.child(place)?, node.child(size)?);
            Some(Rect::new(
                place.number("x")? / EMU,
                place.number("y")? / EMU,
                size.number("cx")?.max(0.) / EMU,
                size.number("cy")?.max(0.) / EMU,
            ))
        };
        let flips = |name| node.attr(name).is_some_and(is_true);
        Some(Self {
            rect: rect("off", "ext")?,
            degrees: node.number("rot").unwrap_or(0.) / 60_000.,
            flips: (flips("flipH"), flips("flipV")),
        })
    }

    pub fn turn(&self, rect: Rect) -> Affine {
        if self.degrees == 0. && self.flips == (false, false) {
            return Affine::SAME;
        }
        Affine::around(rect, self.degrees, self.flips.0, self.flips.1)
    }

    /// The frame of what is in a group that stands here.
    pub fn inside(&self, node: Node, frame: Frame) -> Frame {
        let rect = frame.rect(self.rect);
        let get = |parent: &str, name: &str| {
            node.child(parent)
                .and_then(|node| node.number(name))
                .map(|value| value / EMU)
        };
        let (x, y) = (
            get("chOff", "x").unwrap_or(self.rect.x),
            get("chOff", "y").unwrap_or(self.rect.y),
        );
        let scale = |size: Option<f32>, to: f32| match size {
            Some(size) if size > 0. => to / size,
            _ => 1.,
        };
        let scale = (
            scale(get("chExt", "cx"), rect.w),
            scale(get("chExt", "cy"), rect.h),
        );
        Frame {
            scale,
            offset: (rect.x - x * scale.0, rect.y - y * scale.1),
            turn: self.turn(rect).then(frame.turn),
        }
    }
}
