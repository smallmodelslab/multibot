//! What can be done to several elements at once: grouping, ordering, lining
//! up, copying and removing.

use std::collections::{BTreeSet, HashMap, HashSet};

use rand::RngExt as _;

use crate::binding::{self, End};
use crate::board::{Board, new_id, nonce};
use crate::geometry::Bounds;
use crate::history::Selection;
use crate::label;
use crate::resize::scale_all;
use crate::scene::{Bound, Element, Kind, Point, now};

/// The group an element is taken hold of by: its outermost, or the outermost
/// inside the group being edited.
pub fn group_of<'a>(element: &'a Element, editing: Option<&str>) -> Option<&'a str> {
    let ids = &element.group_ids;
    let within = editing.and_then(|editing| ids.iter().position(|id| id == editing));
    ids[..within.unwrap_or(ids.len())]
        .last()
        .map(String::as_str)
}

pub fn is_in(element: &Element, group: &str) -> bool {
    element.group_ids.iter().any(|id| id == group)
}

/// Selected elements with the rest of their groups.
pub fn whole_groups(board: &Board, selected: &Selection, editing: Option<&str>) -> Selection {
    let groups: HashSet<&str> = selected
        .iter()
        .filter_map(|id| group_of(board.get(id)?, editing))
        .collect();
    board
        .live()
        .filter(|element| element.container_id().is_none())
        .filter(|element| {
            selected.contains(&element.id) || groups.iter().any(|group| is_in(element, group))
        })
        .map(|element| element.id.clone())
        .collect()
}

/// Selected elements with their labels and what is in selected frames, back
/// to front.
pub fn with_parts(board: &Board, selected: &Selection) -> Vec<String> {
    let has = |id: Option<&str>| id.is_some_and(|id| selected.contains(id));
    let in_frame = |element: &Element| {
        has(element.frame_id.as_deref())
            || board
                .container(element)
                .is_some_and(|container| has(container.frame_id.as_deref()))
    };
    board
        .live()
        .filter(|element| {
            selected.contains(&element.id) || has(element.container_id()) || in_frame(element)
        })
        .map(|element| element.id.clone())
        .collect()
}

/// Selected elements that move as one, each group or lone element with its
/// labels.
fn units(board: &Board, selected: &Selection, editing: Option<&str>) -> Vec<Vec<String>> {
    let mut units: Vec<(String, Vec<String>)> = Vec::new();
    for id in with_parts(board, selected) {
        let Some(element) = board.get(&id) else {
            continue;
        };
        let lead = board.container(element).unwrap_or(element);
        let key = group_of(lead, editing).unwrap_or(&lead.id).to_owned();
        match units.iter_mut().find(|(own, _)| *own == key) {
            Some((_, unit)) => unit.push(id),
            None => units.push((key, vec![id])),
        }
    }
    units.into_iter().map(|(_, unit)| unit).collect()
}

fn bounds_of(board: &Board, ids: &[String]) -> Bounds {
    board.bounds_of(ids.iter().filter_map(|id| board.get(id)))
}

fn shift(board: &mut Board, ids: &[String], [dx, dy]: Point) {
    for id in ids {
        board.change(id, |element| {
            (element.x, element.y) = (element.x + dx, element.y + dy)
        });
    }
    for id in ids {
        binding::follow(board, id, &|arrow| ids.iter().any(|id| id == arrow));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Middle,
    End,
}

/// Lines up what is selected along an axis, 0 across and 1 down.
pub fn align(
    board: &mut Board,
    selected: &Selection,
    editing: Option<&str>,
    axis: usize,
    to: Align,
) {
    let units = units(board, selected, editing);
    let all = bounds_of(board, &units.concat());
    let side = |bounds: Bounds| match (axis, to) {
        (0, Align::Start) => bounds.left,
        (0, Align::End) => bounds.right,
        (_, Align::Start) => bounds.top,
        (_, Align::End) => bounds.bottom,
        (_, Align::Middle) => bounds.center()[axis],
    };
    for unit in units {
        let mut by = [0., 0.];
        by[axis] = side(all) - side(bounds_of(board, &unit));
        shift(board, &unit, by);
    }
}

/// Spaces what is selected evenly along an axis.
pub fn distribute(board: &mut Board, selected: &Selection, editing: Option<&str>, axis: usize) {
    let span = |bounds: Bounds| match axis {
        0 => (bounds.left, bounds.right),
        _ => (bounds.top, bounds.bottom),
    };
    let mut units: Vec<_> = units(board, selected, editing)
        .into_iter()
        .map(|unit| (span(bounds_of(board, &unit)), unit))
        .collect();
    if units.len() < 3 {
        return;
    }
    let middle = |(low, high): (f64, f64)| (low + high) / 2.;
    units.sort_by(|a, b| middle(a.0).total_cmp(&middle(b.0)));
    let low = units
        .iter()
        .map(|unit| unit.0.0)
        .fold(f64::INFINITY, f64::min);
    let high = units
        .iter()
        .map(|unit| unit.0.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let filled: f64 = units.iter().map(|unit| unit.0.1 - unit.0.0).sum();
    let count = (units.len() - 1) as f64;
    let gap = (high - low - filled) / count;
    let mut moves = Vec::new();
    if gap >= 0. {
        let mut at = low;
        for (span, unit) in units {
            moves.push((unit, at - span.0));
            at += gap + span.1 - span.0;
        }
    } else {
        // With no room between them their middles are spaced instead.
        let first = units
            .iter()
            .find(|unit| unit.0.0 == low)
            .map_or(0., |unit| middle(unit.0));
        let last = units
            .iter()
            .find(|unit| unit.0.1 == high)
            .map_or(0., |unit| middle(unit.0));
        let step = (last - first) / count;
        let mut at = first;
        for (span, unit) in units {
            if span.0 != low && span.1 != high {
                at += step;
                moves.push((unit, at - middle(span)));
            }
        }
    }
    for (unit, by) in moves {
        shift(board, &unit, if axis == 0 { [by, 0.] } else { [0., by] });
    }
}

/// Mirrors what is selected, across or down.
pub fn flip(board: &mut Board, selected: &Selection, down: bool, zoom: f64) {
    let ids = with_parts(board, selected);
    let elements: Vec<_> = ids.iter().filter_map(|id| board.get(id)).cloned().collect();
    let held = |element: &Element| {
        End::BOTH
            .iter()
            .any(|end| binding::binding(element, *end).is_some())
    };
    let leads: Vec<_> = elements
        .iter()
        .filter(|one| one.container_id().is_none())
        .collect();
    if leads
        .iter()
        .all(|element| element.is_arrow() && held(element))
    {
        for arrow in leads {
            board.change(&arrow.id, |arrow| {
                if let Some(line) = arrow.linear_mut() {
                    std::mem::swap(&mut line.start_arrowhead, &mut line.end_arrowhead);
                }
            });
        }
        return;
    }
    let middle = bounds_of(board, &ids).center();
    let start = Board::new(elements.clone());
    scale_all(
        board,
        &start,
        &ids,
        middle,
        if down { [1., -1.] } else { [-1., 1.] },
        true,
    );
    for element in elements.iter().filter(|element| element.is_arrow()) {
        for end in End::BOTH {
            binding::rebind(board, &element.id, end, zoom);
        }
    }
    let now = bounds_of(board, &ids).center();
    shift(board, &ids, [middle[0] - now[0], middle[1] - now[1]]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Back,
    Backward,
    Forward,
    Front,
}

/// Moves what is selected behind or in front of the rest.
pub fn reorder(board: &mut Board, selected: &Selection, editing: Option<&str>, order: Order) {
    let moved: HashSet<String> = with_parts(board, selected).into_iter().collect();
    // Within a group being edited, only its own elements are passed.
    let among: Vec<&Element> = board
        .live()
        .filter(|element| editing.is_none_or(|group| is_in(element, group)))
        .collect();
    let mut units: Vec<(String, bool, Vec<String>)> = Vec::new();
    for element in &among {
        let lead = board.container(element).unwrap_or(element);
        let key = group_of(lead, editing).unwrap_or(&lead.id).to_owned();
        let is_moved = moved.contains(&element.id);
        match units
            .iter_mut()
            .find(|unit| unit.0 == key && unit.1 == is_moved)
        {
            Some(unit) => unit.2.push(element.id.clone()),
            None => units.push((key, is_moved, vec![element.id.clone()])),
        }
    }
    match order {
        Order::Back => units.sort_by_key(|unit| !unit.1),
        Order::Front => units.sort_by_key(|unit| unit.1),
        Order::Forward => {
            for at in (1..units.len()).rev() {
                if units[at - 1].1 && !units[at].1 {
                    units.swap(at - 1, at);
                }
            }
        }
        Order::Backward => {
            for at in 1..units.len() {
                if units[at].1 && !units[at - 1].1 {
                    units.swap(at - 1, at);
                }
            }
        }
    }
    let places: HashSet<&str> = among.iter().map(|element| element.id.as_str()).collect();
    let mut next = units.into_iter().flat_map(|unit| unit.2);
    let ids: Vec<String> = board
        .all()
        .map(|element| match places.contains(element.id.as_str()) {
            true => next.next().unwrap_or_else(|| element.id.clone()),
            false => element.id.clone(),
        })
        .collect();
    board.reorder(&ids, &moved);
}

/// Whether what is selected can be grouped: more than one group or element.
pub fn can_group(board: &Board, selected: &Selection, editing: Option<&str>) -> bool {
    units(board, selected, editing).len() > 1
}

pub fn group(board: &mut Board, selected: &Selection, editing: Option<&str>) {
    let ids = with_parts(board, selected);
    let new = new_id();
    for id in &ids {
        board.change(id, |element| {
            let at = editing
                .and_then(|editing| element.group_ids.iter().position(|id| id == editing))
                .unwrap_or(element.group_ids.len());
            element.group_ids.insert(at, new.clone());
        });
    }
    // A group lies together, where its front element was.
    let Some(front) = ids.last().cloned() else {
        return;
    };
    let members: HashSet<String> = ids.iter().cloned().collect();
    let mut order: Vec<String> = Vec::new();
    for element in board.all() {
        if element.id == front {
            order.extend(ids.iter().cloned());
        } else if !members.contains(&element.id) {
            order.push(element.id.clone());
        }
    }
    board.reorder(&order, &members);
}

/// The groups selected as wholes.
pub fn selected_groups(
    board: &Board,
    selected: &Selection,
    editing: Option<&str>,
) -> BTreeSet<String> {
    selected
        .iter()
        .filter_map(|id| group_of(board.get(id)?, editing))
        .map(str::to_owned)
        .collect()
}

pub fn ungroup(board: &mut Board, selected: &Selection, editing: Option<&str>) {
    let groups = selected_groups(board, selected, editing);
    let ids: Vec<String> = board.live().map(|element| element.id.clone()).collect();
    for id in ids {
        board.change(&id, |element| {
            element.group_ids.retain(|group| !groups.contains(group))
        });
    }
}

/// Copies of elements, holding on to each other as the originals do and to
/// nothing else.
pub fn copies(elements: &[Element], editing: Option<&str>) -> Vec<Element> {
    let ids: HashMap<&str, String> = elements
        .iter()
        .map(|element| (element.id.as_str(), new_id()))
        .collect();
    let mut groups: HashMap<String, String> = HashMap::new();
    elements
        .iter()
        .map(|element| {
            let mut copy = element.clone();
            copy.id = ids[element.id.as_str()].clone();
            copy.seed = rand::rng().random_range(1..i32::MAX);
            (copy.version, copy.version_nonce, copy.updated) = (1, nonce(), now());
            copy.index = None;
            let within = editing
                .and_then(|editing| copy.group_ids.iter().position(|id| id == editing))
                .unwrap_or(copy.group_ids.len());
            for group in &mut copy.group_ids[..within] {
                *group = groups.entry(group.clone()).or_insert_with(new_id).clone();
            }
            copy.bound_elements = element
                .bound_elements
                .iter()
                .filter_map(|bound| {
                    let id = ids.get(bound.id.as_str())?.clone();
                    Some(Bound {
                        id,
                        kind: bound.kind.clone(),
                    })
                })
                .collect();
            if let Some(frame) = element.frame_id.as_deref().and_then(|frame| ids.get(frame)) {
                copy.frame_id = Some(frame.clone());
            }
            match &mut copy.kind {
                Kind::Text(text) => {
                    text.container_id = text
                        .container_id
                        .as_deref()
                        .and_then(|container| ids.get(container))
                        .cloned();
                }
                Kind::Linear(line) => {
                    for held in [&mut line.start_binding, &mut line.end_binding] {
                        *held = held.take().and_then(|mut binding| {
                            binding.element_id = ids.get(binding.element_id.as_str())?.clone();
                            Some(binding)
                        });
                    }
                }
                _ => {}
            }
            copy
        })
        .collect()
}

/// Copies what is selected right above it, telling each copy's id by its
/// original's.
pub fn duplicate(
    board: &mut Board,
    selected: &Selection,
    editing: Option<&str>,
    by: Point,
) -> HashMap<String, String> {
    let mut made = HashMap::new();
    let ids = with_parts(board, selected);
    let elements: Vec<_> = ids.iter().filter_map(|id| board.get(id)).cloned().collect();
    let mut copies: HashMap<String, Element> = ids
        .iter()
        .cloned()
        .zip(self::copies(&elements, editing))
        .map(|(id, mut copy)| {
            (copy.x, copy.y) = (copy.x + by[0], copy.y + by[1]);
            made.insert(id.clone(), copy.id.clone());
            (id, copy)
        })
        .collect();
    for unit in units(board, selected, editing) {
        let mut above = unit.last().cloned();
        for id in unit {
            if let Some(copy) = copies.remove(&id) {
                let next = copy.id.clone();
                board.insert(copy, above.as_deref());
                above = Some(next);
            }
        }
    }
    made
}

/// Removes elements with their labels; what was in a removed frame stays.
pub fn remove(board: &mut Board, ids: &HashSet<String>) {
    let gone: Vec<String> = board
        .live()
        .filter(|element| {
            ids.contains(&element.id) || element.container_id().is_some_and(|id| ids.contains(id))
        })
        .map(|element| element.id.clone())
        .collect();
    binding::release(board, &gone);
    for id in &gone {
        board.change(id, |element| element.is_deleted = true);
    }
    let framed: Vec<String> = board
        .live()
        .filter(|element| {
            element
                .frame_id
                .as_ref()
                .is_some_and(|frame| gone.contains(frame))
        })
        .map(|element| element.id.clone())
        .collect();
    for id in framed {
        board.change(&id, |element| element.frame_id = None);
    }
}

/// Writes a selected text in the other selected element.
pub fn bind_text(board: &mut Board, text: &str, container: &str) {
    board.change(text, |text| {
        if let Some(text) = text.text_mut() {
            text.container_id = Some(container.to_owned());
            text.vertical_align = crate::scene::VerticalAlign::Middle;
            text.text_align = crate::scene::TextAlign::Center;
            text.auto_resize = true;
        }
    });
    board.change(container, |element| {
        element.bound_elements.push(Bound {
            id: text.to_owned(),
            kind: "text".into(),
        });
    });
    let order: Vec<String> = board
        .all()
        .map(|element| element.id.clone())
        .filter(|id| id != text)
        .flat_map(|id| {
            let label = (id == container).then(|| text.to_owned());
            [Some(id), label].into_iter().flatten()
        })
        .collect();
    board.reorder(&order, &HashSet::from([text.to_owned()]));
    label::refresh(board, text);
}

/// Takes the text out of an element, to stand on its own.
pub fn unbind_text(board: &mut Board, container: &str) -> Option<String> {
    let element = board.get(container)?;
    let label = board.label(element)?;
    let id = label.id.clone();
    let at = board.extent(label);
    let (width, height) = label.text().map(|text| {
        crate::text::measure(
            &text.original_text,
            text.font_family,
            text.font_size,
            text.line_height,
        )
    })?;
    board.change(&id, |label| {
        (label.width, label.height) = (width, height);
        (label.x, label.y) = (at.left, at.top);
        if let Some(text) = label.text_mut() {
            text.container_id = None;
            text.text = text.original_text.clone();
        }
    });
    board.change(container, |element| {
        element.bound_elements.retain(|bound| bound.id != id)
    });
    Some(id)
}
