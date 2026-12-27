//! The user's mouse and keyboard on another computer's screen, as
//! Multidesktop's own web app has them: physical keys, so that computer's
//! keyboard layout applies, and points in its own pixels.

use gpui::{App, Bounds, Keystroke, Modifiers, Pixels, Point, ScrollDelta};

use super::{
    keys::{self, Pressed},
    session::{Button, Input, Session},
};

/// The longest text typed there; a longer one, or one of several lines, whose
/// ends would press Return, is pasted from that computer's clipboard.
const LONGEST: usize = 1000;

/// What the user does here that is still to end there.
#[derive(Default)]
pub struct Controls {
    /// The keys down there.
    pressed: Vec<&'static str>,
    held: Vec<Button>,
    /// Where the pointer is there.
    at: Option<(i32, i32)>,
    modifiers: Modifiers,
    pub capslock: bool,
    /// What was scrolled of a line, until it is a whole one.
    wheel: Point<f32>,
    /// What was copied last was copied there.
    pub copied_there: bool,
    /// Which shortcut pastes on the computer being controlled.
    pub mac: bool,
    /// The key that pastes is down.
    pasting: bool,
}

impl Controls {
    pub fn holds(&self) -> bool {
        !self.held.is_empty()
    }

    /// Moves there, to where the pointer is on the screen as it is `painted`.
    pub fn point(&mut self, to: Point<Pixels>, painted: Bounds<Pixels>, session: &mut Session) {
        let Some(screen) = session.status.and_then(|status| status.screen) else {
            return;
        };
        let inside = |at: Pixels, from: Pixels, length: Pixels, all: f32| {
            ((at - from) / length * all).floor().clamp(0., all - 1.) as i32
        };
        let x = inside(to.x, painted.origin.x, painted.size.width, screen.width);
        let y = inside(to.y, painted.origin.y, painted.size.height, screen.height);
        if self.at.replace((x, y)) != Some((x, y)) {
            session.input(&[Input::Move { x, y }]);
        }
    }

    pub fn button(&mut self, button: Button, down: bool, session: &mut Session) {
        if self.held.contains(&button) == down {
            return;
        }
        if down {
            self.held.push(button);
        } else {
            self.held.retain(|held| *held != button);
        }
        session.input(&[Input::Button { button, down }]);
    }

    /// Lets go of the buttons.
    pub fn let_go(&mut self, session: &mut Session) {
        while let Some(button) = self.held.last().copied() {
            self.button(button, false, session);
        }
    }

    pub fn scroll(&mut self, delta: ScrollDelta, session: &mut Session) {
        // Here, what is scrolled moves with the wheel; there, the lines count
        // the way they go by.
        self.wheel -= match delta {
            ScrollDelta::Pixels(pixels) => pixels.map(|pixels| f32::from(pixels) / 40.),
            ScrollDelta::Lines(lines) => lines,
        };
        let whole = self.wheel.map(f32::trunc);
        if whole != Point::default() {
            self.wheel -= whole;
            session.input(&[Input::Scroll {
                dx: whole.x as i32,
                dy: whole.y as i32,
            }]);
        }
    }

    pub fn modifiers(&mut self, now: Modifiers, session: &mut Session) {
        let was = std::mem::replace(&mut self.modifiers, now);
        if was == now {
            return;
        }
        self.pasting = false;
        let mut events = Vec::new();
        for (key, was, down) in [
            ("shift", was.shift, now.shift),
            ("control", was.control, now.control),
            ("alt", was.alt, now.alt),
            ("meta", was.platform, now.platform),
        ] {
            if was == down {
                continue;
            }
            if down {
                self.pressed.push(key);
            } else {
                self.pressed.retain(|pressed| *pressed != key);
            }
            events.push(Input::Key { key, down });
        }
        session.input(&events);
        // macOS never says a key went up while Command was down.
        if cfg!(target_os = "macos") && was.platform && !now.platform {
            self.release(session);
        }
    }

    pub fn capslock(&mut self, on: bool, session: &mut Session) {
        if std::mem::replace(&mut self.capslock, on) != on {
            session.input(&tap("capslock"));
        }
    }

    pub fn key_down(
        &mut self,
        keystroke: &Keystroke,
        modifiers: Modifiers,
        session: &mut Session,
        cx: &App,
    ) {
        self.modifiers(modifiers, session);
        let key = match keys::pressed(keystroke, modifiers.shift, cx) {
            Some(Pressed::Key(key)) => key,
            Some(Pressed::Text(text)) => return session.input(&[Input::Text { text }]),
            None => return,
        };
        // That computer repeats the keys held down there itself.
        let paste = key == "v" && (modifiers.platform || modifiers.control) && !modifiers.alt;
        let held = self.pressed.contains(&key);
        if keys::repeats().unwrap_or(held || (paste && self.pasting)) {
            return;
        }
        if paste {
            self.pasting = true;
            return self.paste(session, cx);
        }
        if !held {
            self.pressed.push(key);
        }
        session.input(&[Input::Key { key, down: true }]);
    }

    pub fn key_up(&mut self, keystroke: &Keystroke, session: &mut Session) {
        for key in keys::released(keystroke) {
            self.pasting &= key != "v";
            if let Some(at) = self.pressed.iter().position(|pressed| *pressed == key) {
                self.pressed.remove(at);
                session.input(&[Input::Key { key, down: false }]);
            }
        }
    }

    /// Pastes what was copied last: there, since the user has it, pasted
    /// there; else here, typed there, so that a password neither stays on that
    /// computer's clipboard nor reaches a bot from it.
    fn paste(&self, session: &mut Session, cx: &App) {
        let text = Some(())
            .filter(|()| !self.copied_there)
            .and_then(|()| cx.read_from_clipboard()?.text())
            .unwrap_or_default();
        if text.is_empty() || text.chars().count() > LONGEST || text.contains(['\r', '\n']) {
            if !text.is_empty() {
                session.copy(&text);
            }
            // Switch the shortcut modifier only for the paste, preserving Shift
            // and restoring what is still physically down on this keyboard.
            let (paste, other) = if self.mac {
                ("meta", "control")
            } else {
                ("control", "meta")
            };
            let mut events = Vec::new();
            let add = !self.pressed.contains(&paste);
            let lift = self.pressed.contains(&other);
            if add {
                events.push(Input::Key {
                    key: paste,
                    down: true,
                });
            }
            if lift {
                events.push(Input::Key {
                    key: other,
                    down: false,
                });
            }
            events.extend(tap("v"));
            if lift {
                events.push(Input::Key {
                    key: other,
                    down: true,
                });
            }
            if add {
                events.push(Input::Key {
                    key: paste,
                    down: false,
                });
            }
            session.input(&events);
            return;
        }
        // Typed without the shortcut's keys, which stay down here.
        let each = |down| self.pressed.iter().map(move |key| Input::Key { key, down });
        // GNOME opens Activities when Super goes up with nothing pressed since
        // it went down.
        let meta = self.pressed.contains(&"meta");
        let also = || tap("control").into_iter().filter(move |_| meta);
        let events: Vec<_> = also()
            .chain(each(false))
            .chain([Input::Text { text }])
            .chain(each(true))
            .chain(also())
            .collect();
        session.input(&events);
    }

    /// Lets go of all that is down there.
    pub fn release(&mut self, session: &mut Session) {
        let keys = self
            .pressed
            .drain(..)
            .map(|key| Input::Key { key, down: false });
        let buttons = self.held.drain(..).map(|button| Input::Button {
            button,
            down: false,
        });
        let events: Vec<_> = keys.chain(buttons).collect();
        session.input(&events);
        self.at = None;
        self.modifiers = Modifiers::default();
        self.pasting = false;
    }
}

fn tap(key: &'static str) -> [Input; 2] {
    [
        Input::Key { key, down: true },
        Input::Key { key, down: false },
    ]
}
