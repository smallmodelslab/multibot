//! A shape: its outline, filled and lined.

use super::{Desk, color::Skin, fill::Fill, geometry::geometry, line::Stroke};
use crate::{
    page::{self, Affine, Color, Item, Rect},
    xml::{Look as _, Node},
};

/// Where a shape's look is written, the most specific first.
pub struct Look<'a, 's> {
    pub own: Option<Node<'a>>,
    pub style: Option<Node<'a>>,
    /// Those of the shapes it stands in for.
    pub above: &'s [Node<'a>],
    /// What goes over whatever it is filled with.
    pub photo: Option<Fill>,
    pub skin: &'s Skin<'a>,
    /// The part it is in.
    pub part: &'s str,
    /// The fill of the group it is in.
    pub group: Option<&'s Fill>,
}

impl<'a> Desk<'a> {
    fn fill_of(&self, look: &Look<'a, '_>) -> Option<Fill> {
        let own = look.own;
        if own.and_then(|node| node.child("grpFill")).is_some() {
            return look.group.cloned();
        }
        let given = |node| self.fill(node, look.skin, look.part);
        let themed = || {
            let chosen = look.style?.child("fillRef")?;
            let index = chosen.number("idx")? as usize;
            let skin = look.skin.with(look.skin.color(chosen));
            let (node, part) = self.themed(&skin, index)?;
            self.read_fill(node, &skin, part)
        };
        // A fill laid over another by an effect hides most of it.
        own.and_then(|node| given(node.at(&["effectLst", "fillOverlay"])?))
            .or_else(|| own.and_then(given))
            .or_else(themed)
            .or_else(|| look.above.iter().copied().find_map(given))
    }

    fn line_of(&self, look: &Look<'a, '_>) -> Option<Stroke> {
        let line = |node: Node<'a>| Some((node.child("ln")?, look.skin.clone()));
        let themed = || {
            let chosen = look.style?.child("lnRef")?;
            let index = (chosen.number("idx")? as usize).checked_sub(1)?;
            let formats = look.skin.theme.node?.at(&["themeElements", "fmtScheme"])?;
            let node = formats.child("lnStyleLst")?.kids().nth(index)?;
            Some((node, look.skin.with(look.skin.color(chosen))))
        };
        let sources: Vec<(Node<'a>, Skin<'a>)> = look
            .own
            .and_then(line)
            .into_iter()
            .chain(themed())
            .chain(look.above.iter().copied().filter_map(line))
            .collect();
        self.line(&sources)
    }

    /// Draws a shape in `rect`, then turned by `by`. Gives back where its
    /// text goes, before it is turned.
    pub fn shape(
        &self,
        look: &Look<'a, '_>,
        rect: Rect,
        by: &Affine,
        items: &mut Vec<Item>,
    ) -> Rect {
        let parent = look
            .own
            .into_iter()
            .chain(look.above.iter().copied())
            .find(|node| node.child("prstGeom").or(node.child("custGeom")).is_some());
        let shape = geometry(parent, (rect.w, rect.h));
        let fill = self.fill_of(look);
        let line = self.line_of(look);
        let mut drawn = Vec::new();
        for path in shape.paths {
            let outline = path.outline.moved(&Affine::shift(rect.x, rect.y));
            if path.is_filled {
                for fill in fill.iter().chain(&look.photo) {
                    let fill = fill.clone().map(|color| path.shade(color));
                    drawn.extend(fill.over(outline.clone(), rect));
                }
            }
            if path.is_stroked
                && let Some(line) = &line
            {
                line.along(outline, &mut drawn);
            }
        }
        items.extend(page::place(drawn, by, &self.shaper.fonts));
        shape.text.moved(rect.x, rect.y)
    }

    /// The colour a shape's style gives its text.
    pub fn text_color(&self, style: Option<Node<'a>>, skin: &Skin<'a>) -> Option<Color> {
        skin.color(style?.child("fontRef")?)
    }
}

/// How letters on something turned by `by` are turned: never mirrored.
pub fn upright(by: &Affine, rect: Rect) -> Affine {
    if by.a * by.d - by.b * by.c < 0. {
        Affine::around(rect, 0., true, false).then(*by)
    } else {
        *by
    }
}
