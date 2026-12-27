//! Undoing and redoing one's own changes, whatever others do meanwhile: each
//! step keeps only the fields it changed.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value, json};

use crate::board::Board;
use crate::scene::Element;

type Fields = Map<String, Value>;

/// Which elements are selected.
pub type Selection = BTreeSet<String>;

struct Change {
    id: String,
    before: Fields,
    after: Fields,
}

struct Step {
    changes: Vec<Change>,
    selected: [Selection; 2],
}

#[derive(Default)]
pub struct History {
    done: Vec<Step>,
    undone: Vec<Step>,
}

/// Fields that say which version of an element it is, not what it is.
const OWN: [&str; 5] = ["id", "version", "versionNonce", "updated", "seed"];

fn fields(element: &Element) -> Fields {
    let Value::Object(mut fields) = element.to_json() else {
        return Fields::new();
    };
    for key in OWN {
        fields.remove(key);
    }
    fields
}

fn change(id: String, before: Option<Element>, now: &Element) -> Option<Change> {
    let gone = || Fields::from_iter([("isDeleted".to_owned(), json!(true))]);
    let was = before.filter(|before| !before.is_deleted);
    let (before, after) = match (was, now.is_deleted) {
        (None, true) => return None,
        (None, false) => (gone(), fields(now)),
        (Some(was), true) => (fields(&was), gone()),
        (Some(was), false) => {
            let (was, now) = (fields(&was), fields(now));
            let keys: BTreeSet<&String> = was
                .keys()
                .chain(now.keys())
                .filter(|key| was.get(*key) != now.get(*key))
                .collect();
            // A field only one side has is nothing on the other.
            let changed = |all: &Fields| {
                keys.iter()
                    .map(|key| {
                        (
                            (*key).clone(),
                            all.get(*key).cloned().unwrap_or(Value::Null),
                        )
                    })
                    .collect()
            };
            (changed(&was), changed(&now))
        }
    };
    if before.is_empty() && after.is_empty() {
        return None;
    }
    Some(Change { id, before, after })
}

impl History {
    /// Keeps what changed on the board as one step.
    pub fn keep(
        &mut self,
        before: HashMap<String, Option<Element>>,
        board: &Board,
        selected: [Selection; 2],
    ) {
        let changes: Vec<_> = before
            .into_iter()
            .filter_map(|(id, before)| {
                let now = board.any(&id)?;
                change(id, before, now)
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        self.undone.clear();
        self.done.push(Step { changes, selected });
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Takes the last step back, or makes it again, telling what was selected
    /// then. Steps others have since made mean nothing are passed over.
    pub fn go(&mut self, board: &mut Board, back: bool) -> Option<Selection> {
        loop {
            let (from, to) = if back {
                (&mut self.done, &mut self.undone)
            } else {
                (&mut self.undone, &mut self.done)
            };
            let step = from.pop()?;
            let mut changed = false;
            for change in &step.changes {
                let fields = if back { &change.before } else { &change.after };
                changed |= board.change(&change.id, |element| {
                    if let Value::Object(mut all) = element.to_json() {
                        all.extend(fields.clone());
                        if let Some(next) = Element::from_json(all.into()) {
                            *element = next;
                        }
                    }
                });
            }
            for change in &step.changes {
                let holds = |id: &str| board.get(id).is_some();
                let Some(element) = board.get(&change.id) else {
                    continue;
                };
                let mut next = element.clone();
                next.bound_elements.retain(|bound| holds(&bound.id));
                if let Some(line) = next.linear_mut() {
                    for held in [&mut line.start_binding, &mut line.end_binding] {
                        if held.as_ref().is_some_and(|held| !holds(&held.element_id)) {
                            *held = None;
                        }
                    }
                }
                board.change(&change.id, |element| *element = next);
            }
            let selected = step.selected[usize::from(!back)].clone();
            to.push(step);
            if changed {
                board.take_before();
                return Some(selected);
            }
        }
    }
}
