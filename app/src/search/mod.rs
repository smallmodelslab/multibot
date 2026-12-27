//! Finding things: across every conversation, and words in the one on screen.

mod finder;
mod matching;
mod palette;

pub use finder::{Finder, FinderEvent};
pub use palette::toggle;
