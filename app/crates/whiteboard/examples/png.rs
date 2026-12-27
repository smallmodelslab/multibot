//! Draws a board's JSON, its elements and files, as a PNG.

use std::fs;

use multibot_whiteboard::{BoardFile, Element, render_png};

#[derive(serde::Deserialize)]
struct Scene {
    elements: Vec<Element>,
    files: Vec<BoardFile>,
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        anyhow::bail!("png <board.json> <board.png>");
    };
    let scene: Scene = serde_json::from_slice(&fs::read(from)?)?;
    fs::write(to, render_png(&scene.elements, &scene.files)?)?;
    Ok(())
}
