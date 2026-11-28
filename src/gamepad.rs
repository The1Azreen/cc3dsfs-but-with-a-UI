//! Game controllers: drive the HOME Menu and the shortcuts with a gamepad,
//! for the Pi kiosk on a TV (no keyboard) and couch use on Windows.
//!
//! Buttons become the keys the UI already understands: the D-pad and left
//! stick are the arrow keys (with repeat while held), A is Return, B is
//! Escape, LB / RB are Shift+Tab / Tab. Start (or the HOME / Guide button)
//! opens and closes the menu, Select takes a screenshot.

use std::time::{Duration, Instant};

use gilrs::{Axis, Button, EventType, Gilrs};

/// What a controller asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    /// A: select / toggle.
    Accept,
    /// B: back.
    Back,
    /// LB / RB.
    Previous,
    Next,
    /// Start or HOME / Guide.
    Menu,
    /// Select / Back / View.
    Screenshot,
}

/// Repeat for a held direction: first after this long, then every `REPEAT`.
const FIRST_REPEAT: Duration = Duration::from_millis(400);
const REPEAT: Duration = Duration::from_millis(110);
/// How far the stick must be pushed to count as a direction (and released
/// below `STICK_RELEASE` to let go), so a resting stick never moves the focus.
const STICK_PRESS: f32 = 0.6;
const STICK_RELEASE: f32 = 0.35;

const DIRECTIONS: [Action; 4] = [Action::Up, Action::Down, Action::Left, Action::Right];

/// One held direction: from the D-pad, the stick, or both.
#[derive(Default, Clone, Copy)]
struct Held {
    dpad: bool,
    stick: bool,
    next_repeat: Option<Instant>,
}

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    held: [Held; 4],
}

fn direction_index(action: Action) -> Option<usize> {
    DIRECTIONS.iter().position(|d| *d == action)
}

fn button_action(button: Button) -> Option<Action> {
    Some(match button {
        Button::DPadUp => Action::Up,
        Button::DPadDown => Action::Down,
        Button::DPadLeft => Action::Left,
        Button::DPadRight => Action::Right,
        Button::South => Action::Accept,
        Button::East => Action::Back,
        Button::LeftTrigger => Action::Previous,
        Button::RightTrigger => Action::Next,
        Button::Start | Button::Mode => Action::Menu,
        Button::Select => Action::Screenshot,
        _ => return None,
    })
}

impl Gamepads {
    /// Starts listening for controllers. Without controller support on this
    /// system it stays silent rather than failing.
    pub fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(g) => Some(g),
            Err(gilrs::Error::NotImplemented(g)) => Some(g),
            Err(e) => {
                eprintln!("controllers unavailable: {e}");
                None
            }
        };
        Self { gilrs, held: [Held::default(); 4] }
    }

    /// Reads controller events and returns the actions to run, including
    /// repeats of held directions. Call this often (every frame or so).
    pub fn poll(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        let Some(gilrs) = self.gilrs.as_mut() else { return actions };
        let mut events = Vec::new();
        while let Some(event) = gilrs.next_event() {
            events.push(event.event);
        }
        for event in events {
            match event {
                EventType::ButtonPressed(button, _) => match button_action(button) {
                    Some(a) if direction_index(a).is_some() => self.set_direction(a, true, false, now, &mut actions),
                    Some(a) => actions.push(a),
                    None => {}
                },
                EventType::ButtonReleased(button, _) => {
                    if let Some(a) = button_action(button).filter(|a| direction_index(*a).is_some()) {
                        self.set_direction(a, false, false, now, &mut actions);
                    }
                }
                EventType::AxisChanged(axis, value, _) => {
                    let (negative, positive) = match axis {
                        Axis::LeftStickX => (Action::Left, Action::Right),
                        // gilrs reports up as positive.
                        Axis::LeftStickY => (Action::Down, Action::Up),
                        _ => continue,
                    };
                    for (action, amount) in [(negative, -value), (positive, value)] {
                        let i = direction_index(action).unwrap();
                        let pressed = if self.held[i].stick { amount > STICK_RELEASE } else { amount > STICK_PRESS };
                        if pressed != self.held[i].stick {
                            self.set_direction(action, pressed, true, now, &mut actions);
                        }
                    }
                }
                EventType::Disconnected => self.held = [Held::default(); 4],
                _ => {}
            }
        }
        self.repeats(now, &mut actions);
        actions
    }

    fn set_direction(&mut self, action: Action, pressed: bool, stick: bool, now: Instant, actions: &mut Vec<Action>) {
        let held = &mut self.held[direction_index(action).unwrap()];
        let was_held = held.dpad || held.stick;
        if stick {
            held.stick = pressed;
        } else {
            held.dpad = pressed;
        }
        let is_held = held.dpad || held.stick;
        if is_held && !was_held {
            actions.push(action);
            held.next_repeat = Some(now + FIRST_REPEAT);
        } else if !is_held {
            held.next_repeat = None;
        }
    }

    fn repeats(&mut self, now: Instant, actions: &mut Vec<Action>) {
        for (i, held) in self.held.iter_mut().enumerate() {
            if let Some(at) = held.next_repeat.filter(|at| now >= *at) {
                actions.push(DIRECTIONS[i]);
                held.next_repeat = Some(at.max(now - REPEAT) + REPEAT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads() -> Gamepads {
        Gamepads { gilrs: None, held: [Held::default(); 4] }
    }

    #[test]
    fn held_direction_repeats_after_a_pause() {
        let mut p = pads();
        let t0 = Instant::now();
        let mut actions = Vec::new();
        p.set_direction(Action::Down, true, false, t0, &mut actions);
        assert_eq!(actions, [Action::Down]);
        actions.clear();
        p.repeats(t0 + Duration::from_millis(300), &mut actions);
        assert!(actions.is_empty());
        p.repeats(t0 + FIRST_REPEAT, &mut actions);
        p.repeats(t0 + FIRST_REPEAT + REPEAT, &mut actions);
        assert_eq!(actions, [Action::Down, Action::Down]);
        actions.clear();
        p.set_direction(Action::Down, false, false, t0 + Duration::from_secs(1), &mut actions);
        p.repeats(t0 + Duration::from_secs(2), &mut actions);
        assert!(actions.is_empty());
    }

    #[test]
    fn dpad_and_stick_together_count_once() {
        let mut p = pads();
        let t0 = Instant::now();
        let mut actions = Vec::new();
        p.set_direction(Action::Left, true, false, t0, &mut actions);
        p.set_direction(Action::Left, true, true, t0, &mut actions);
        p.set_direction(Action::Left, false, false, t0, &mut actions);
        assert_eq!(actions, [Action::Left]);
        assert!(p.held[2].stick && p.held[2].next_repeat.is_some());
    }

    #[test]
    fn buttons_map_to_actions() {
        assert_eq!(button_action(Button::South), Some(Action::Accept));
        assert_eq!(button_action(Button::East), Some(Action::Back));
        assert_eq!(button_action(Button::Mode), Some(Action::Menu));
        assert_eq!(button_action(Button::North), None);
    }
}
