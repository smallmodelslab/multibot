//! Text written in shapes and on arrows, and how large either has to be.

use std::f64::consts::SQRT_2;

use crate::board::Board;
use crate::scene::{Element, Kind, Point, TextAlign, VerticalAlign};
use crate::text;

const PADDING: f64 = 5.;

/// How wide text in or on an element may be.
pub fn max_width(container: &Element, font_size: f64) -> f64 {
    let width = container.width;
    match container.kind {
        Kind::Linear(_) => (0.7 * width).max(11. * font_size),
        Kind::Ellipse => (width / 2. * SQRT_2).round() - PADDING * 2.,
        Kind::Diamond => (width / 2.).round() - PADDING * 2.,
        _ => width - PADDING * 2.,
    }
}

fn max_height(container: &Element) -> f64 {
    let height = container.height;
    match container.kind {
        Kind::Ellipse => (height / 2. * SQRT_2).round() - PADDING * 2.,
        Kind::Diamond => (height / 2.).round() - PADDING * 2.,
        _ => height - PADDING * 2.,
    }
}

/// How large a shape has to be to hold text of a size, one way.
pub fn size_to_hold(container: &Element, length: f64) -> f64 {
    let length = length.ceil() + PADDING * 2.;
    match container.kind {
        Kind::Ellipse => (length / SQRT_2 * 2.).round(),
        Kind::Diamond => 2. * length,
        _ => length,
    }
}

/// How small a shape may get around its label.
pub fn least_size(label: &Element) -> (f64, f64) {
    let Some(label) = label.text() else {
        return (0., 0.);
    };
    let widest = text::line_width("W", label.font_family, label.font_size);
    (
        widest + PADDING * 2.,
        label.font_size * label.line_height + PADDING * 2.,
    )
}

/// Where in its shape a label goes.
fn place_in(container: &Element, label: &Element) -> Point {
    let (align, vertical) = label
        .text()
        .map_or((TextAlign::Center, VerticalAlign::Middle), |text| {
            (text.text_align, text.vertical_align)
        });
    let (inset_x, inset_y) = match container.kind {
        Kind::Ellipse => {
            let share = 0.5 * (1. - SQRT_2 / 2.);
            (container.width * share, container.height * share)
        }
        Kind::Diamond => (container.width / 4., container.height / 4.),
        _ => (0., 0.),
    };
    let free_x = max_width(container, 0.) - label.width;
    let free_y = max_height(container) - label.height;
    let x = match align {
        TextAlign::Left => 0.,
        TextAlign::Center => free_x / 2.,
        TextAlign::Right => free_x,
    };
    let y = match vertical {
        VerticalAlign::Top => 0.,
        VerticalAlign::Middle => free_y / 2.,
        VerticalAlign::Bottom => free_y,
    };
    [
        container.x + inset_x + PADDING + x,
        container.y + inset_y + PADDING + y,
    ]
}

/// Puts an element's label back in its place.
pub fn place(board: &mut Board, container: &str) {
    let Some(container) = board.get(container) else {
        return;
    };
    let Some(label) = board.label(container) else {
        return;
    };
    let path = container.linear().is_some();
    let [x, y] = if path {
        board.label_place(container, label)
    } else {
        place_in(container, label)
    };
    let angle = if path { 0. } else { container.angle };
    let id = label.id.clone();
    board.change(&id, |label| (label.x, label.y, label.angle) = (x, y, angle));
}

/// Wraps and measures a text anew after its words or its face changed, and
/// makes room for it in what it is written in.
pub fn refresh(board: &mut Board, id: &str) {
    let Some(element) = board.get(id) else { return };
    let Some(written) = element.text() else {
        return;
    };
    let container = board.container(element);
    let (family, size) = (written.font_family, written.font_size);
    let shown = match container {
        Some(container) => text::wrap(
            &written.original_text,
            family,
            size,
            max_width(container, size),
        ),
        None if !written.auto_resize => {
            text::wrap(&written.original_text, family, size, element.width)
        }
        None => written.original_text.clone(),
    };
    let (width, height) = text::measure(&shown, family, size, written.line_height);
    let align = written.text_align;
    let container = container.map(|container| container.id.clone());
    board.change(id, |element| {
        let fits = container.is_some() || element.text().is_some_and(|text| text.auto_resize);
        let width = if fits { width } else { element.width };
        if container.is_none() {
            // Text grows away from the side it is set to, turned or not.
            let grown = width - element.width;
            let shift = match align {
                TextAlign::Left => 0.,
                TextAlign::Center => grown / 2.,
                TextAlign::Right => grown,
            };
            let (dx, dy) = keep_corner(element.angle, grown, height - element.height, shift);
            (element.x, element.y) = (element.x + dx, element.y + dy);
        }
        (element.width, element.height) = (width, height);
        if let Some(text) = element.text_mut() {
            text.text = shown;
        }
    });
    if let Some(container) = container {
        board.change(&container, |container| {
            if container.linear().is_some() {
                return;
            }
            if height > max_height(container) {
                container.height = size_to_hold(container, height);
            }
            if width > max_width(container, size) {
                container.width = size_to_hold(container, width);
            }
        });
        place(board, &container);
    }
}

/// How a turned box moves so that growing leaves its fixed corner in place.
fn keep_corner(angle: f64, dw: f64, dh: f64, shift: f64) -> (f64, f64) {
    let (sin, cos) = angle.sin_cos();
    // The middle moves by half the growth, less the shift, as it is turned.
    let (mx, my) = (dw / 2. - shift, dh / 2.);
    (mx * cos - my * sin - dw / 2., mx * sin + my * cos - dh / 2.)
}

/// Fits a label to its shape after the shape was resized; from the top, the
/// shape grows upward to keep holding it.
pub fn refit(board: &mut Board, container: &str, from_top: bool) {
    let Some(shape) = board.get(container) else {
        return;
    };
    let Some(label) = board.label(shape) else {
        return;
    };
    let Some(written) = label.text() else { return };
    let (family, size) = (written.font_family, written.font_size);
    let shown = text::wrap(&written.original_text, family, size, max_width(shape, size));
    let (width, height) = text::measure(&shown, family, size, written.line_height);
    let id = label.id.clone();
    board.change(&id, |label| {
        (label.width, label.height) = (width, height);
        if let Some(text) = label.text_mut() {
            text.text = shown;
        }
    });
    board.change(container, |shape| {
        if shape.linear().is_none() && height > max_height(shape) {
            let next = size_to_hold(shape, height);
            if from_top {
                shape.y -= next - shape.height;
            }
            shape.height = next;
        }
    });
    place(board, container);
}

/// How tall a shape has to be for its label, for one to shrink back to.
pub fn height_to_hold(board: &Board, container: &Element) -> f64 {
    board
        .label(container)
        .map_or(0., |label| size_to_hold(container, label.height))
}
