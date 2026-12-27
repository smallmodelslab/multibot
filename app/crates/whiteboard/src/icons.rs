//! Icons no icon set has: the ways lines and shapes can look.

use gpui::Styled as _;
use gpui_component::Icon;

use crate::scene::{Arrowhead, FillStyle, StrokeStyle};
use crate::style::ArrowType;
use crate::text;

fn drawn(width: f64, body: &str) -> Icon {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    );
    Icon::empty().data(svg.as_bytes()).size(gpui::px(20.))
}

pub fn fill(style: FillStyle) -> Icon {
    let square = r#"<rect x="3" y="3" width="14" height="14" rx="3"/>"#;
    let down = r#"<path d="M3.5 10.5 10.5 3.5M4 16 16 4M9.5 16.5l7-7"/>"#;
    let up = r#"<path d="m9.5 3.5 7 7M4 4l12 12M3.5 9.5l7 7"/>"#;
    match style {
        FillStyle::Hachure => drawn(1.25, &format!("{square}{down}")),
        FillStyle::CrossHatch => drawn(1.25, &format!("{square}{down}{up}")),
        FillStyle::Solid => drawn(
            1.25,
            r#"<rect x="3" y="3" width="14" height="14" rx="3" fill="black"/>"#,
        ),
        FillStyle::Zigzag => drawn(
            1.25,
            &format!(r#"{square}<path d="m4 12 4-7 1 9 4-9 0 10 3-6"/>"#),
        ),
    }
}

pub fn width(width: f64) -> Icon {
    drawn(width * 1.1, r#"<path d="M4 10h12"/>"#)
}

pub fn dash(style: StrokeStyle) -> Icon {
    match style {
        StrokeStyle::Solid => drawn(1.5, r#"<path d="M3 10h14"/>"#),
        StrokeStyle::Dashed => drawn(1.5, r#"<path d="M3 10h2.8M8.6 10h2.8M14.2 10H17"/>"#),
        StrokeStyle::Dotted => drawn(
            2.,
            r#"<path d="M3 10h.01M6.5 10h.01M10 10h.01M13.5 10h.01M17 10h.01"/>"#,
        ),
    }
}

/// How steady the hand is: 0, 1 or 2.
pub fn roughness(roughness: f64) -> Icon {
    if roughness < 1. {
        drawn(1.4, r#"<path d="M3 13c2.5-7 5-8 7-3.5S14.5 14 17 7"/>"#)
    } else if roughness < 2. {
        drawn(
            1.4,
            r#"<path d="M3 13.5C5 6 8 5 9.5 9.5S14 14.5 17 6.5M4 12c2-5 4-6 6-1.5"/>"#,
        )
    } else {
        drawn(
            1.4,
            r#"<path d="M2.5 12C4 7 6 4 8 6.5s-3 8-.5 7.5 4-9 6-8-2 7 0 7.5 3-3 4-6.5M4 14.5c3-2 8-9 12.5-9"/>"#,
        )
    }
}

pub fn edges(round: bool) -> Icon {
    let rest = r#"<path stroke-width="1.6" d="M16.5 8.5v.01M16.5 12.5v.01M16.5 16.5v.01M12.5 16.5v.01M8.5 16.5v.01"/>"#;
    if round {
        drawn(
            1.4,
            &format!(r#"<path d="M4 16.5V10a6 6 0 0 1 6-6h6.5"/>{rest}"#),
        )
    } else {
        drawn(1.4, &format!(r#"<path d="M4 16.5V4h12.5"/>{rest}"#))
    }
}

pub fn arrow(kind: ArrowType) -> Icon {
    match kind {
        ArrowType::Sharp => drawn(1.4, r#"<path d="M4 16 16 4M9.5 4H16v6.5"/>"#),
        ArrowType::Round => drawn(
            1.4,
            r#"<path d="M4 16.5C4 10 8 6.5 16 6.5M12.5 3 16 6.5 12.5 10"/>"#,
        ),
        ArrowType::Elbow => drawn(
            1.4,
            r#"<path d="M3.5 15H8a2 2 0 0 0 2-2V8a2 2 0 0 1 2-2h4.5M13.5 3l3 3-3 3"/>"#,
        ),
    }
}

/// The end of a line, on its right, or its start on its left.
pub fn head(head: Option<Arrowhead>, start: bool) -> Icon {
    let body = match head {
        None => r#"<path d="M4 10h12"/>"#,
        Some(Arrowhead::Arrow) => r#"<path d="M3 10h14M12.5 5.5 17 10l-4.5 4.5"/>"#,
        Some(Arrowhead::Bar) => r#"<path d="M3 10h14M17 5v10"/>"#,
        Some(Arrowhead::Dot | Arrowhead::Circle) => {
            r#"<path d="M3 10h8"/><circle cx="14" cy="10" r="3" fill="black"/>"#
        }
        Some(Arrowhead::CircleOutline) => r#"<path d="M3 10h8"/><circle cx="14" cy="10" r="3"/>"#,
        Some(Arrowhead::Triangle) => {
            r#"<path d="M3 10h8"/><path d="m11 5.5 6 4.5-6 4.5z" fill="black"/>"#
        }
        Some(Arrowhead::TriangleOutline) => {
            r#"<path d="M3 10h8"/><path d="m11 5.5 6 4.5-6 4.5z"/>"#
        }
        Some(Arrowhead::Diamond) => {
            r#"<path d="M3 10h6"/><path d="m9 10 4-3.5 4 3.5-4 3.5z" fill="black"/>"#
        }
        Some(Arrowhead::DiamondOutline) => {
            r#"<path d="M3 10h6"/><path d="m9 10 4-3.5 4 3.5-4 3.5z"/>"#
        }
        Some(Arrowhead::CrowfootOne) => r#"<path d="M3 10h14M13.5 5.5v9"/>"#,
        Some(Arrowhead::CrowfootMany) => r#"<path d="M3 10h14M11 10l6-4.5M11 10l6 4.5"/>"#,
        Some(Arrowhead::CrowfootOneOrMany) => {
            r#"<path d="M3 10h14M11 10l6-4.5M11 10l6 4.5M8.5 5.5v9"/>"#
        }
    };
    if start {
        drawn(
            1.4,
            &format!(r#"<g transform="matrix(-1 0 0 1 20 0)">{body}</g>"#),
        )
    } else {
        drawn(1.4, body)
    }
}

/// Two letters in a face of the board's.
pub fn face(family: i64) -> Icon {
    let line = text::line("Aa", family);
    let mut path = String::new();
    if let Some(outline) = &line.outline {
        let scale = 13.;
        let left = (20. - line.width * scale) / 2.;
        let at = |point: tiny_skia::Point| {
            format!(
                "{:.2} {:.2}",
                left + f64::from(point.x) * scale,
                14.5 + f64::from(point.y) * scale
            )
        };
        for segment in outline.segments() {
            use tiny_skia::PathSegment::*;
            path += &match segment {
                MoveTo(to) => format!("M{}", at(to)),
                LineTo(to) => format!("L{}", at(to)),
                QuadTo(a, to) => format!("Q{} {}", at(a), at(to)),
                CubicTo(a, b, to) => format!("C{} {} {}", at(a), at(b), at(to)),
                Close => "Z".into(),
            };
        }
    }
    drawn(
        0.,
        &format!(r#"<path d="{path}" fill="black" stroke="none"/>"#),
    )
}

/// Squares behind what has no colour.
pub fn clear() -> Icon {
    drawn(
        0.,
        r#"<path d="M0 0h10v10H0zM10 10h10v10H10z" fill="black" stroke="none"/>"#,
    )
}
