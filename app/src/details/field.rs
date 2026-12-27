//! Words the user sets of a thread or a team bot, in the place that shows
//! them: saved once the user leaves them.

use gpui::{App, Entity, Window};
use gpui_base::input::{InputBaseState, InputModeKind};

pub struct Field<M: InputModeKind> {
    pub state: Entity<InputBaseState<M>>,
    /// As the servers have it, or are being told.
    saved: String,
}

impl<M: InputModeKind> Field<M> {
    pub fn new(state: Entity<InputBaseState<M>>, saved: &str) -> Self {
        Self {
            state,
            saved: saved.to_owned(),
        }
    }

    fn says(&self, cx: &App) -> String {
        self.state.read(cx).value().trim().to_owned()
    }

    /// Takes on what was changed elsewhere, but where the user is writing.
    pub fn take(&mut self, saved: &str, window: &mut Window, cx: &mut App) {
        if self.saved == saved {
            return;
        }
        if self.says(cx) == self.saved.trim() {
            self.state.update(cx, |state, cx| {
                state.set_value(saved.to_owned(), window, cx);
            });
        }
        saved.clone_into(&mut self.saved);
    }

    /// What the user wrote, to be saved now.
    pub fn written(&mut self, cx: &App) -> Option<String> {
        let says = self.says(cx);
        (says != self.saved.trim()).then(|| {
            self.saved.clone_from(&says);
            says
        })
    }

    /// Left, it shows its start again; one that can't be empty keeps what it said.
    pub fn settle(&self, window: &mut Window, cx: &mut App) {
        let mut says = self.says(cx);
        if says.is_empty() {
            says.clone_from(&self.saved);
        }
        self.state
            .update(cx, |state, cx| state.set_value(says, window, cx));
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.says(cx).is_empty()
    }
}
