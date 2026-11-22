//! Status LED patterns for the two channels of the bi-colour `LED1`
//! (nets `LED1` on `PB12` and `LED2` on `PB13`). Which colour each channel is
//! has not been confirmed on the board.
//!
//! | State  | LED1 channel            | LED2 channel     |
//! |--------|-------------------------|------------------|
//! | Init   | alternating with LED2 at 2 Hz | alternating |
//! | Run    | 1 Hz heartbeat          | off              |
//! | EtbCut | off                     | solid            |
//! | IgnCut | off                     | 4 Hz blink       |
//!
//! The heartbeat is driven from the control loop, so it freezes if the loop
//! stalls (the watchdog then resets the MCU).

use crate::monitor::State;

/// Returns (LED1 on, LED2 on) for the given state and uptime.
pub fn pattern(state: State, uptime_ms: u64) -> (bool, bool) {
    match state {
        State::Init => {
            let a = (uptime_ms / 250) % 2 == 0;
            (a, !a)
        }
        State::Run => ((uptime_ms % 1_000) < 100, false),
        State::EtbCut => (false, true),
        State::IgnCut => (false, (uptime_ms / 125) % 2 == 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(pattern(State::Run, 50), (true, false));
        assert_eq!(pattern(State::Run, 500), (false, false));
        assert_eq!(pattern(State::EtbCut, 123), (false, true));
        assert_eq!(pattern(State::IgnCut, 0), (false, true));
        assert_eq!(pattern(State::IgnCut, 125), (false, false));
        assert_eq!(pattern(State::Init, 0), (true, false));
        assert_eq!(pattern(State::Init, 250), (false, true));
    }
}
