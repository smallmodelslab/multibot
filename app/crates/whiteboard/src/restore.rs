//! Puts right what others' elements may have wrong, as Excalidraw does when it
//! reads them.

use std::collections::{HashMap, HashSet};

use crate::board::{Board, nonce};
use crate::scene::{Bound, Element, Kind, now};

/// Whether an element is too small to be one.
pub fn is_nothing(element: &Element) -> bool {
    match element.points() {
        Some(points) => points.len() < 2,
        None => element.width == 0. && element.height == 0.,
    }
}

/// Elements as they can go on a board that has others.
pub fn restore(elements: Vec<Element>, board: &Board) -> Vec<Element> {
    let mut seen = HashSet::new();
    let mut elements: Vec<Element> = elements
        .into_iter()
        .filter(|element| element.is_deleted || !is_nothing(element))
        .filter(|element| seen.insert(element.id.clone()))
        .collect();
    for element in &mut elements {
        if !element.is_deleted && element.text().is_some_and(|text| text.text.is_empty()) {
            element.is_deleted = true;
            element.version += 1;
            element.version_nonce = nonce();
            element.updated = now();
        }
    }
    let at: HashMap<String, usize> = elements
        .iter()
        .enumerate()
        .map(|(at, element)| (element.id.clone(), at))
        .collect();
    let find = |elements: &[Element], id: &str| match at.get(id) {
        Some(at) => Some(elements[*at].clone()),
        None => board.any(id).cloned(),
    };
    let mut wider = Vec::new();
    for own in 0..elements.len() {
        let mut element = elements[own].clone();
        let exists = |id: &str| find(&elements, id).is_some();
        if element
            .frame_id
            .as_deref()
            .is_some_and(|frame| !exists(frame))
        {
            element.frame_id = None;
        }
        if let Kind::Linear(line) = &mut element.kind {
            let arrow = line.arrow;
            for binding in [&mut line.start_binding, &mut line.end_binding] {
                if binding
                    .as_ref()
                    .is_some_and(|held| !arrow || !exists(&held.element_id))
                {
                    *binding = None;
                }
            }
        }
        let mut bound = HashSet::new();
        element.bound_elements.retain(|held| {
            bound.insert(held.id.clone())
                && find(&elements, &held.id).is_some_and(|held| !held.is_deleted)
        });
        if let Some(held) = element.label_id()
            && let Some(text) = at.get(held).and_then(|at| elements[*at].text_mut())
            && text.container_id.is_none()
        {
            text.container_id = Some(element.id.clone());
        }
        if let Some(id) = element.container_id().map(str::to_owned) {
            let label = Bound {
                id: element.id.clone(),
                kind: "text".into(),
            };
            let lacks = |container: &Element| {
                !container
                    .bound_elements
                    .iter()
                    .any(|bound| bound.id == label.id)
            };
            match find(&elements, &id) {
                None => {
                    if let Some(text) = element.text_mut() {
                        text.container_id = None;
                    }
                }
                Some(mut container) if !element.is_deleted && lacks(&container) => {
                    match at.get(&id) {
                        Some(at) => elements[*at].bound_elements.push(label),
                        None => {
                            container.bound_elements.push(label);
                            wider.push(container);
                        }
                    }
                }
                Some(_) => {}
            }
        }
        elements[own] = element;
    }
    elements.extend(wider);
    elements
}
