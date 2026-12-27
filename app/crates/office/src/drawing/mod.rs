//! What Word, slides and charts share: the drawing part of the format.

pub mod body;
pub mod chart;
pub mod color;
pub mod fill;
pub mod geometry;
pub mod line;
pub mod math;
pub mod shape;
pub mod stand;
pub mod table;

use crate::{parts::Parts, text::Shaper};

/// Everything there is to read from, and to measure letters with.
pub struct Desk<'a> {
    pub parts: Parts<'a>,
    pub shaper: Shaper,
}

/// The format's own unit of length, of which a pixel has this many.
pub const EMU: f32 = 9525.;
