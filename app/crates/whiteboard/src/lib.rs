//! A whiteboard people and bots draw on together: Excalidraw's elements, drawn
//! and changed natively.

mod arrange;
mod binding;
mod board;
mod clip;
mod color;
mod commands;
mod controls;
mod editor;
mod elbow;
mod files;
mod freehand;
mod geometry;
mod grid;
mod history;
mod hit;
mod icons;
mod index;
mod label;
mod line;
mod paint;
mod png;
mod resize;
mod restore;
mod rough;
mod scene;
mod shape;
mod style;
mod text;
mod view;
mod writing;

pub use editor::Document;
pub use grid::address;
pub use png::render_png;
pub use scene::{BoardFile, Element, files_used, merge_elements};
pub use view::{DragPrompt, Prompt, Whiteboard};

/// The outline of a frame.
const FRAME_WIDTH: f64 = 2.;
const FRAME_COLOR: u32 = 0xbbbbbb;
const FRAME_RADIUS: f64 = 8.;
