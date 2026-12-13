// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sidebar peeking over the page (GitHub #62), with Settings ›
//! Appearance › Sidebar › Show the sidebar when you point at it. With the
//! sidebar closed, the pointer resting on a sidebar button (250 ms) or on
//! the window's left edge (150 ms) slides the sidebar in over the page,
//! which doesn't move. It stays while the pointer is over it, or on its way
//! there (1.5 s to reach it), and goes 300 ms after the pointer leaves, or
//! at once on Esc or a click on the page. A click on the button, Ctrl+B or
//! F12 keeps it open as the ordinary sidebar.
//!
//! This is only the timing, kept apart from the window so it can be tested:
//! the workspace feeds it hovers and timer ends, and arms the timers it asks
//! for. A timer carries the serial it was armed with; any later hover bumps
//! the serial, so a stale timer does nothing.

use std::time::Duration;

/// A rest this long on a sidebar button shows the sidebar.
const BUTTON_REST: Duration = Duration::from_millis(250);
/// A rest this long on the window's left edge shows it.
const EDGE_REST: Duration = Duration::from_millis(150);
/// Shown, it waits this long for the pointer to reach it.
const REACH: Duration = Duration::from_millis(1500);
/// The pointer gone from it this long, it goes.
const LEAVE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Closed,
    /// The pointer resting on a trigger, not long enough yet.
    Waiting,
    /// Over the page. `entered`: the pointer has been on it.
    Shown { entered: bool },
}

/// Where the pointer is, as far as the peek is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// A sidebar button (the dock's, the top strip's, the title bar's).
    Button,
    /// The thin strip at the window's left edge.
    Edge,
    /// The sidebar itself, shown over the page.
    Panel,
}

#[derive(Debug, Default)]
pub(super) struct SidePeek {
    state: State,
    /// Bumped by every change: a timer armed before it does nothing.
    serial: u64,
    /// The pointer is on a trigger or on the panel.
    over: bool,
    /// Bumped each time it shows, for its slide-in to play again.
    pub shows: u64,
}

/// A timer the workspace should arm: when it ends, call `timer_ended` with
/// the serial.
pub(super) type Arm = Option<(Duration, u64)>;

impl SidePeek {
    pub fn shown(&self) -> bool {
        matches!(self.state, State::Shown { .. })
    }

    fn bump(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    /// The pointer came onto (`on`) or left a spot.
    pub fn hover(&mut self, spot: Spot, on: bool) -> Arm {
        self.over = on;
        let serial = self.bump();
        match (self.state, on) {
            (State::Closed, true) if spot != Spot::Panel => {
                self.state = State::Waiting;
                let rest = if spot == Spot::Edge {
                    EDGE_REST
                } else {
                    BUTTON_REST
                };
                Some((rest, serial))
            }
            // Moved on before the rest was up: nothing.
            (State::Waiting, false) => {
                self.state = State::Closed;
                None
            }
            (State::Shown { entered }, true) => {
                self.state = State::Shown {
                    entered: entered || spot == Spot::Panel,
                };
                None
            }
            // Off the panel: gone soon. Off the button before reaching the
            // panel: a while to get there.
            (State::Shown { entered }, false) => {
                Some((if entered { LEAVE } else { REACH }, serial))
            }
            _ => None,
        }
    }

    /// A timer armed with `serial` ran out. True when it changed something
    /// to draw; the second value is a further timer to arm.
    pub fn timer_ended(&mut self, serial: u64) -> (bool, Arm) {
        if serial != self.serial {
            return (false, None);
        }
        match self.state {
            State::Waiting => {
                self.state = State::Shown { entered: false };
                self.shows += 1;
                // Still on the button, most likely; if it has gone the
                // panel waits for it a while.
                let serial = self.bump();
                (true, (!self.over).then_some((REACH, serial)))
            }
            State::Shown { .. } if !self.over => {
                self.state = State::Closed;
                (true, None)
            }
            _ => (false, None),
        }
    }

    /// Esc, a click on the page, the sidebar opened for good, or the
    /// setting turned off: gone at once. True when it was showing.
    pub fn close(&mut self) -> bool {
        let was = self.shown();
        self.state = State::Closed;
        self.over = false;
        self.bump();
        was
    }

    /// Held open while something of it needs it (a menu from it is open):
    /// the timer that ended is armed again.
    pub fn hold(&mut self) -> Arm {
        self.shown().then(|| (LEAVE, self.bump()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the timer `arm` asked for, as the workspace would.
    fn fire(p: &mut SidePeek, arm: Arm) -> (bool, Arm) {
        let (_, serial) = arm.expect("a timer");
        p.timer_ended(serial)
    }

    #[test]
    fn a_pass_over_the_button_shows_nothing() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Button, true);
        assert_eq!(arm.map(|a| a.0), Some(BUTTON_REST));
        assert_eq!(p.hover(Spot::Button, false), None);
        // The rest's timer ends after the pointer moved on: nothing.
        assert_eq!(fire(&mut p, arm), (false, None));
        assert!(!p.shown());
    }

    #[test]
    fn a_rest_shows_it_and_leaving_the_panel_hides_it() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Button, true);
        assert_eq!(fire(&mut p, arm), (true, None));
        assert!(p.shown());
        // Off the button towards the panel, and onto it in time.
        let reach = p.hover(Spot::Button, false);
        assert_eq!(reach.map(|a| a.0), Some(REACH));
        assert_eq!(p.hover(Spot::Panel, true), None);
        assert_eq!(
            fire(&mut p, reach),
            (false, None),
            "stale once on the panel"
        );
        // Off the panel: gone after a moment.
        let leave = p.hover(Spot::Panel, false);
        assert_eq!(leave.map(|a| a.0), Some(LEAVE));
        assert_eq!(fire(&mut p, leave), (true, None));
        assert!(!p.shown());
    }

    #[test]
    fn coming_back_in_time_keeps_it() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Edge, true);
        assert_eq!(arm.map(|a| a.0), Some(EDGE_REST));
        fire(&mut p, arm);
        p.hover(Spot::Edge, false);
        p.hover(Spot::Panel, true);
        let leave = p.hover(Spot::Panel, false);
        p.hover(Spot::Panel, true);
        assert_eq!(fire(&mut p, leave), (false, None));
        assert!(p.shown());
    }

    #[test]
    fn never_reached_it_goes_after_a_while() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Button, true);
        fire(&mut p, arm);
        let reach = p.hover(Spot::Button, false);
        assert_eq!(fire(&mut p, reach), (true, None));
        assert!(!p.shown());
    }

    #[test]
    fn shown_after_the_pointer_left_the_button_still_waits_for_it() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Button, true);
        // Gone from the button in the same instant the rest ends: shown
        // anyway (the timer won), with time to reach it.
        p.over = false;
        let (changed, reach) = fire(&mut p, arm);
        assert!(changed && p.shown());
        assert_eq!(reach.map(|a| a.0), Some(REACH));
    }

    #[test]
    fn closing_stops_every_timer() {
        let mut p = SidePeek::default();
        let arm = p.hover(Spot::Button, true);
        fire(&mut p, arm);
        let leave = p.hover(Spot::Button, false);
        assert!(p.close());
        assert_eq!(fire(&mut p, leave), (false, None));
        assert!(!p.close(), "already closed");
        // The panel alone can't open it.
        assert_eq!(p.hover(Spot::Panel, true), None);
        assert!(!p.shown());
    }
}
