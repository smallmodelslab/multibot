//! A fixed grid in board coordinates. These names and the size are shared
//! with packages/whiteboard/src/grid.ts. No grid mark enters the scene.
use gpui::{Div, ParentElement as _, Styled as _, div, px, rgb};

use crate::{editor::View, scene::Point};

const CELL: f64 = 200.;

fn column(index: i64) -> String {
    let mut number = if index < 0 { -index } else { index + 1 };
    let mut letters = String::new();
    while number > 0 {
        number -= 1;
        letters.insert(0, char::from(b'A' + (number % 26) as u8));
        number /= 26;
    }
    if index < 0 {
        letters.insert(0, '-');
    }
    letters
}

fn name(x: i64, y: i64) -> String {
    let row = if y < 0 { y } else { y + 1 };
    format!("{}{row}", column(x))
}

pub(super) fn precise(at: Point) -> Point {
    at.map(|n| (n * 100.).round() / 100.)
}

pub fn address(at: Point) -> String {
    // Use integer hundredths for both halves of an address, including at
    // cell boundaries and for points to the left of or above A1.
    let side = (CELL * 100.) as i64;
    let [(x, dx), (y, dy)] = at.map(|v| {
        let n = (v * 100.).round() as i64;
        (n.div_euclid(side), n.rem_euclid(side) as f64 / 100.)
    });
    format!("{}  +{dx}, +{dy}", name(x, y))
}

/// Only draw the visible cells. Thin the labels at low zoom while keeping
/// the lines and the precise address under the pointer.
pub(super) fn surface(view: View, dark: bool) -> Div {
    let area = view.bounds();
    let line = rgb(if dark { 0x24262a } else { 0xe8ebef });
    let ink = rgb(if dark { 0x8993a2 } else { 0x778293 });
    let stride = (80. / (CELL * view.zoom)).ceil().max(1.) as i64;
    let columns = (area.left / CELL).floor() as i64..=(area.right / CELL).floor() as i64;
    let rows = (area.top / CELL).floor() as i64..=(area.bottom / CELL).floor() as i64;
    let mut grid = div()
        .absolute()
        .inset_0()
        .text_color(ink)
        .text_size(px(13.))
        .line_height(px(15.));
    for i in columns {
        let left = px(view.to_screen([i as f64 * CELL, 0.])[0].round() as f32);
        grid = grid.child(
            div()
                .absolute()
                .left(left)
                .top_0()
                .bottom_0()
                .w(px(1.))
                .bg(line),
        );
        if i % stride != 0 {
            continue;
        }
        for j in rows.clone().filter(|n| n % stride == 0) {
            let top = px(view.to_screen([0., j as f64 * CELL])[1].round() as f32);
            grid = grid.child(
                div()
                    .absolute()
                    .left(left + px(6.))
                    .top(top + px(3.))
                    .child(name(i, j)),
            );
        }
    }
    for j in rows {
        let top = px(view.to_screen([0., j as f64 * CELL])[1].round() as f32);
        grid = grid.child(
            div()
                .absolute()
                .top(top)
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(line),
        );
    }
    grid
}

/// The cell and exact offsets follow a drag, including over existing work.
pub(super) fn aim(view: View, pointer: Point) -> Div {
    let at = precise(view.to_board(pointer));
    let [x, y] = pointer.map(|v| px(v as f32));
    let [left, top] = view.to_screen(at.map(|v| (v / CELL).floor() * CELL));
    let width = px((CELL * view.zoom) as f32);
    let blue = rgb(0x2067d5);
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .size(width)
                .bg(gpui::rgba(0x3288ee12))
                .border_1()
                .border_color(blue),
        )
        .child(
            div()
                .absolute()
                .left(x - px(5.))
                .top(y - px(5.))
                .size(px(10.))
                .rounded_full()
                .border_2()
                .border_color(rgb(0xffffff))
                .bg(blue),
        )
        .child(
            div()
                .absolute()
                .left(px(
                    (pointer[0] + 14.).min(view.size[0] - 174.).max(4.) as f32
                ))
                .top(px((pointer[1] - 35.).max(4.) as f32))
                .bg(blue)
                .text_color(rgb(0xffffff))
                .rounded(px(8.))
                .px(px(9.))
                .py(px(4.))
                .text_size(px(13.))
                .shadow_sm()
                .child(address(at)),
        )
}
