//! APPS / TPS plausibility monitor and kill-output state machine.
//!
//! | State    | ETB kill | IGN kill | Meaning                                          |
//! |----------|----------|----------|--------------------------------------------------|
//! | `Init`   | on       | off      | After a power-on reset, waiting for healthy signals |
//! | `Run`    | off      | off      | Normal                                           |
//! | `EtbCut` | on       | off      | Throttle power shut down (T.4.2.5, IC.4.4.4, IC.4.7.2a), or start state after a watchdog/software reset |
//! | `IgnCut` | on       | on       | Throttle not confirmed closed within 1 s (IC.4.7.1b, IC.4.7.2b) |
//!
//! Leaving `Init`, `EtbCut` or `IgnCut` needs every check passing, the
//! throttle at or below its unpowered default position, and (optionally) the
//! pedal released, all continuously for `recovery_ms` (IC.4.7.3).
//!
//! "Closed" and "released" use the higher of the two sensors, never the mean,
//! and need both sensors of the pair valid.
//!
//! All timers measure from the first sample on which their condition is seen,
//! so a limit of N ms means at least N ms of observed samples.

use crate::sensor::{interpolate, pair, Pair, SensorCal};

/// Longest step credited to the recovery timer, so a stalled loop cannot
/// count unobserved time as healthy.
pub(crate) const MAX_RECOVERY_STEP_MS: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub apps1: SensorCal,
    pub apps2: SensorCal,
    pub tps1: SensorCal,
    pub tps2: SensorCal,
    pub pair_tolerance: u16,
    pub implausibility_ms: u32,
    pub target_check: bool,
    pub target_tolerance: u16,
    pub target_ms: u32,
    pub pedal_map: &'static [(u16, u16)],
    pub close_ms: u32,
    pub throttle_default_max: u16,
    pub closed_confirm_ms: u32,
    pub unpowered_max_mv: u32,
    pub recovery_ms: u32,
    pub recovery_requires_pedal_release: bool,
    pub pedal_released_max: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    Init = 0,
    Run = 1,
    EtbCut = 2,
    IgnCut = 3,
}

/// Fault bits, used both for "active now" and "caused the current shutdown".
pub mod fault {
    pub const APPS1_RANGE: u16 = 1 << 0;
    pub const APPS2_RANGE: u16 = 1 << 1;
    pub const APPS_DISAGREE: u16 = 1 << 2;
    pub const TPS1_RANGE: u16 = 1 << 3;
    pub const TPS2_RANGE: u16 = 1 << 4;
    pub const TPS_DISAGREE: u16 = 1 << 5;
    /// Throttle more than 10 % from the pedal-derived target (IC.4.7.2).
    pub const TARGET: u16 = 1 << 6;
    /// VDDA out of range: no ADC reading can be trusted.
    pub const VDDA: u16 = 1 << 7;
    /// Throttle not confirmed closed within 1 s of the ETB shutdown.
    pub const THROTTLE_NOT_CLOSED: u16 = 1 << 8;
    /// Started after a watchdog or software reset, so the previous state is
    /// unknown and the board starts with the ETB cut.
    pub const ABNORMAL_RESET: u16 = 1 << 9;

    pub const APPS_MASK: u16 = APPS1_RANGE | APPS2_RANGE | APPS_DISAGREE;
    pub const TPS_MASK: u16 = TPS1_RANGE | TPS2_RANGE | TPS_DISAGREE;
}

/// Sensor-side voltages for one loop.
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    pub apps1_mv: u32,
    pub apps2_mv: u32,
    pub tps1_mv: u32,
    pub tps2_mv: u32,
    pub vdda_ok: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub state: State,
    pub etb_cut: bool,
    pub ign_cut: bool,
    /// Pedal travel, permille, when both APPS are valid and agree.
    pub pedal: Option<u16>,
    /// Throttle position, permille, when both TPS are valid and agree.
    pub throttle: Option<u16>,
    /// Faults present this loop.
    pub active: u16,
    /// Faults that caused the current shutdown, or that persisted past their
    /// limit while in `Init`. Cleared on recovery.
    pub tripped: u16,
}

/// Time since a condition was first seen, continuously true. Restarts at 0.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Persist {
    pub(crate) on: bool,
    pub(crate) ms: u32,
}

impl Persist {
    pub(crate) const OFF: Self = Self { on: false, ms: 0 };

    pub(crate) fn update(&mut self, cond: bool, dt_ms: u32) -> u32 {
        match (cond, self.on) {
            (false, _) => *self = Self::OFF,
            (true, false) => *self = Self { on: true, ms: 0 },
            (true, true) => self.ms = self.ms.saturating_add(dt_ms),
        }
        self.ms
    }

    pub(crate) fn at_least(&self, ms: u32) -> bool {
        self.on && self.ms >= ms
    }
}

pub struct Monitor {
    pub(crate) p: Params,
    pub(crate) state: State,
    pub(crate) apps: Persist,
    pub(crate) tps: Persist,
    pub(crate) target: Persist,
    pub(crate) closed: Persist,
    pub(crate) open: Persist,
    pub(crate) healthy: Persist,
    pub(crate) tripped: u16,
}

impl Monitor {
    /// `abnormal_reset`: the MCU was reset by the watchdog or software, not
    /// by power-on. The car may have been in a shutdown state, so start with
    /// the ETB cut and the normal 1 s ignition escalation armed.
    pub const fn new(p: Params, abnormal_reset: bool) -> Self {
        Self {
            p,
            state: if abnormal_reset { State::EtbCut } else { State::Init },
            apps: Persist::OFF,
            tps: Persist::OFF,
            target: Persist::OFF,
            closed: Persist::OFF,
            open: Persist::OFF,
            healthy: Persist::OFF,
            tripped: if abnormal_reset { fault::ABNORMAL_RESET } else { 0 },
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Run one loop. `dt_ms` is the time since the previous call.
    pub fn step(&mut self, i: &Inputs, dt_ms: u32) -> Report {
        let p = self.p;
        let none = Pair { value: None, max: None, a_out_of_range: false, b_out_of_range: false, disagree: false };

        let mut active = 0u16;
        let (apps, tps) = if i.vdda_ok {
            let apps = pair(p.apps1.travel(i.apps1_mv), p.apps2.travel(i.apps2_mv), p.pair_tolerance);
            let tps = pair(p.tps1.travel(i.tps1_mv), p.tps2.travel(i.tps2_mv), p.pair_tolerance);
            active |= bit(apps.a_out_of_range, fault::APPS1_RANGE)
                | bit(apps.b_out_of_range, fault::APPS2_RANGE)
                | bit(apps.disagree, fault::APPS_DISAGREE)
                | bit(tps.a_out_of_range, fault::TPS1_RANGE)
                | bit(tps.b_out_of_range, fault::TPS2_RANGE)
                | bit(tps.disagree, fault::TPS_DISAGREE);
            (apps, tps)
        } else {
            active |= fault::VDDA;
            (none, none)
        };

        let apps_bad = !i.vdda_ok || apps.implausible();
        let tps_bad = !i.vdda_ok || tps.implausible();

        let target_bad = p.target_check
            && self.state == State::Run
            && match (apps.value, tps.value) {
                (Some(a), Some(t)) => t.abs_diff(interpolate(p.pedal_map, a)) > p.target_tolerance,
                _ => false,
            };
        active |= bit(target_bad, fault::TARGET);

        let throttle_closed = matches!(tps.max, Some(t) if t <= p.throttle_default_max);
        let pedal_released =
            !p.recovery_requires_pedal_release || matches!(apps.max, Some(a) if a <= p.pedal_released_max);
        let unpowered = i.vdda_ok
            && [i.apps1_mv, i.apps2_mv, i.tps1_mv, i.tps2_mv].iter().all(|&v| v < p.unpowered_max_mv);

        let apps_ms = self.apps.update(apps_bad, dt_ms);
        let tps_ms = self.tps.update(tps_bad, dt_ms);
        let target_ms = self.target.update(target_bad, dt_ms);
        self.closed.update(throttle_closed, dt_ms);
        let closed_confirmed = self.closed.at_least(p.closed_confirm_ms);
        let healthy = active == 0 && throttle_closed && pedal_released;
        self.healthy.update(healthy, dt_ms.min(MAX_RECOVERY_STEP_MS));
        let recovered = self.healthy.at_least(p.recovery_ms);

        let mut trip = 0u16;
        if apps_ms > p.implausibility_ms {
            trip |= active & (fault::APPS_MASK | fault::VDDA);
        }
        if tps_ms > p.implausibility_ms {
            trip |= active & (fault::TPS_MASK | fault::VDDA);
        }
        if target_ms > p.target_ms {
            trip |= fault::TARGET;
        }

        match self.state {
            State::Init => {
                self.tripped |= trip;
                // After power-on the ECU may simply be off (all sensors near
                // 0 V): hold the ETB cut but leave the ignition alone. Any
                // other reading that does not confirm the throttle closed
                // escalates exactly as in EtbCut.
                let open_ms = self.open.update(!closed_confirmed && !unpowered, dt_ms);
                if open_ms > p.close_ms {
                    self.tripped |= fault::THROTTLE_NOT_CLOSED;
                    self.state = State::IgnCut;
                } else if recovered {
                    self.enter_run();
                }
            }
            State::Run => {
                if trip != 0 {
                    self.tripped = trip;
                    self.open = Persist::OFF;
                    self.state = State::EtbCut;
                }
            }
            State::EtbCut | State::IgnCut => {
                self.tripped |= trip;
                if self.state == State::EtbCut {
                    // An invalid TPS cannot confirm the throttle closed.
                    let open_ms = self.open.update(!closed_confirmed, dt_ms);
                    if open_ms > p.close_ms {
                        self.tripped |= fault::THROTTLE_NOT_CLOSED;
                        self.state = State::IgnCut;
                    }
                }
                if recovered {
                    self.enter_run();
                }
            }
        }

        Report {
            state: self.state,
            etb_cut: self.state != State::Run,
            ign_cut: self.state == State::IgnCut,
            pedal: apps.value,
            throttle: tps.value,
            active,
            tripped: self.tripped,
        }
    }

    fn enter_run(&mut self) {
        self.state = State::Run;
        self.tripped = 0;
        self.target = Persist::OFF;
        self.open = Persist::OFF;
    }
}

fn bit(cond: bool, mask: u16) -> u16 {
    if cond {
        mask
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PARAMS;

    fn mv(c: SensorCal, permille: u32) -> u32 {
        let (z, f) = (c.zero_mv as i64, c.full_mv as i64);
        (z + (f - z) * permille as i64 / 1_000) as u32
    }

    /// Inputs with pedal and throttle at the given travel.
    fn at(pedal: u32, throttle: u32) -> Inputs {
        Inputs {
            apps1_mv: mv(PARAMS.apps1, pedal),
            apps2_mv: mv(PARAMS.apps2, pedal),
            tps1_mv: mv(PARAMS.tps1, throttle),
            tps2_mv: mv(PARAMS.tps2, throttle),
            vdda_ok: true,
        }
    }

    const UNPOWERED: Inputs = Inputs { apps1_mv: 0, apps2_mv: 0, tps1_mv: 0, tps2_mv: 0, vdda_ok: true };

    /// `n` samples at 1 ms.
    fn run(m: &mut Monitor, i: &Inputs, n: u32) -> Report {
        let mut r = m.step(i, 1);
        for _ in 1..n {
            r = m.step(i, 1);
        }
        r
    }

    /// Samples needed for a "more than N ms" limit to fire: the first sample
    /// counts as 0 ms.
    fn over(ms: u32) -> u32 {
        ms + 2
    }

    /// Samples needed for an "at least N ms" condition.
    fn at_least(ms: u32) -> u32 {
        ms + 1
    }

    fn running() -> Monitor {
        let mut m = Monitor::new(PARAMS, false);
        run(&mut m, &at(0, 0), at_least(PARAMS.recovery_ms));
        assert_eq!(m.state(), State::Run);
        m
    }

    #[test]
    fn boots_with_etb_cut_then_runs_after_one_second_healthy() {
        let mut m = Monitor::new(PARAMS, false);
        let r = run(&mut m, &at(0, 0), at_least(PARAMS.recovery_ms) - 1);
        assert_eq!((r.state, r.etb_cut, r.ign_cut), (State::Init, true, false));
        let r = m.step(&at(0, 0), 1);
        assert_eq!((r.state, r.etb_cut), (State::Run, false));
    }

    #[test]
    fn unpowered_sensors_after_power_on_keep_etb_cut_without_ignition_kill() {
        let mut m = Monitor::new(PARAMS, false);
        let r = run(&mut m, &UNPOWERED, 10_000);
        assert_eq!((r.state, r.etb_cut, r.ign_cut), (State::Init, true, false));
        assert_ne!(r.tripped & fault::APPS1_RANGE, 0, "faults are reported in Init");
    }

    #[test]
    fn partial_sensor_failure_after_power_on_cuts_ignition() {
        let mut m = Monitor::new(PARAMS, false);
        let mut i = at(0, 0);
        i.tps1_mv = 0; // one TPS dead, the rest powered
        let r = run(&mut m, &i, over(PARAMS.close_ms));
        assert_eq!((r.state, r.ign_cut), (State::IgnCut, true));
    }

    #[test]
    fn abnormal_reset_starts_cut_and_escalates_if_throttle_unknown() {
        let mut m = Monitor::new(PARAMS, true);
        let r = m.step(&UNPOWERED, 1);
        assert_eq!((r.state, r.etb_cut, r.tripped), (State::EtbCut, true, fault::ABNORMAL_RESET));
        let r = run(&mut m, &UNPOWERED, over(PARAMS.close_ms));
        assert_eq!(r.state, State::IgnCut);
    }

    #[test]
    fn abnormal_reset_recovers_when_healthy() {
        let mut m = Monitor::new(PARAMS, true);
        let r = run(&mut m, &at(0, 0), at_least(PARAMS.recovery_ms));
        assert_eq!((r.state, r.tripped), (State::Run, 0));
    }

    #[test]
    fn apps_disagreement_trips_after_the_limit() {
        let mut m = running();
        let mut i = at(300, 300);
        i.apps2_mv = mv(PARAMS.apps2, 420); // 12 % apart
        let r = run(&mut m, &i, over(PARAMS.implausibility_ms) - 1);
        assert_eq!(r.state, State::Run, "exactly the limit must not trip");
        let r = m.step(&i, 1);
        assert_eq!((r.state, r.etb_cut, r.ign_cut), (State::EtbCut, true, false));
        assert_eq!(r.tripped, fault::APPS_DISAGREE);
    }

    #[test]
    fn short_glitch_does_not_trip() {
        let mut m = running();
        let mut bad = at(300, 300);
        bad.apps1_mv = 0;
        run(&mut m, &bad, PARAMS.implausibility_ms);
        run(&mut m, &at(300, 300), 1);
        let r = run(&mut m, &bad, PARAMS.implausibility_ms);
        assert_eq!(r.state, State::Run);
    }

    #[test]
    fn open_circuit_apps_trips() {
        let mut m = running();
        let mut i = at(200, 200);
        i.apps1_mv = 0; // pull-down: open circuit reads 0 V
        let r = run(&mut m, &i, over(PARAMS.implausibility_ms));
        assert_eq!(r.state, State::EtbCut);
        assert_eq!(r.tripped, fault::APPS1_RANGE);
    }

    #[test]
    fn throttle_that_closes_stays_etb_cut_only() {
        let mut m = running();
        let mut i = at(500, 500);
        i.apps2_mv = 5_000;
        run(&mut m, &i, over(PARAMS.implausibility_ms));
        // ETB power gone, spring closes the throttle.
        i.tps1_mv = mv(PARAMS.tps1, 0);
        i.tps2_mv = mv(PARAMS.tps2, 0);
        let r = run(&mut m, &i, 5_000);
        assert_eq!((r.state, r.ign_cut), (State::EtbCut, false));
    }

    #[test]
    fn throttle_stuck_open_escalates_to_ignition_after_one_second() {
        let mut m = running();
        let mut i = at(500, 500);
        i.apps2_mv = 5_000;
        run(&mut m, &i, over(PARAMS.implausibility_ms));
        let r = run(&mut m, &i, over(PARAMS.close_ms) - 1);
        assert_eq!(r.state, State::EtbCut);
        let r = m.step(&i, 1);
        assert_eq!((r.state, r.etb_cut, r.ign_cut), (State::IgnCut, true, true));
        assert_ne!(r.tripped & fault::THROTTLE_NOT_CLOSED, 0);
    }

    #[test]
    fn closed_is_judged_by_the_higher_tps() {
        let mut m = running();
        let mut i = at(500, 500);
        i.apps2_mv = 5_000;
        run(&mut m, &i, over(PARAMS.implausibility_ms));
        // TPS1 just below "closed", TPS2 just above, within pair tolerance:
        // the mean would pass as closed, the higher reading must not.
        let d = u32::from(PARAMS.throttle_default_max);
        i.tps1_mv = mv(PARAMS.tps1, d - 40);
        i.tps2_mv = mv(PARAMS.tps2, d + 40);
        let r = run(&mut m, &i, over(PARAMS.close_ms));
        assert_eq!(r.state, State::IgnCut);
    }

    #[test]
    fn bouncing_throttle_cannot_postpone_ignition_kill() {
        let mut m = running();
        let mut i = at(500, 500);
        i.apps2_mv = 5_000;
        run(&mut m, &i, over(PARAMS.implausibility_ms));
        let closed = Inputs { tps1_mv: mv(PARAMS.tps1, 0), tps2_mv: mv(PARAMS.tps2, 0), ..i };
        let o = u32::from(PARAMS.throttle_default_max) + 30;
        let open = Inputs { tps1_mv: mv(PARAMS.tps1, o), tps2_mv: mv(PARAMS.tps2, o), ..i };
        for _ in 0..30 {
            run(&mut m, &closed, PARAMS.closed_confirm_ms / 2);
            run(&mut m, &open, 5);
        }
        assert_eq!(m.state(), State::IgnCut);
    }

    #[test]
    fn tps_failure_cannot_confirm_closed_so_ignition_is_cut() {
        let mut m = running();
        let mut i = at(0, 0);
        i.tps1_mv = 0;
        let r = run(&mut m, &i, over(PARAMS.implausibility_ms) + over(PARAMS.close_ms));
        assert_eq!(r.state, State::IgnCut);
        assert_ne!(r.tripped & fault::TPS1_RANGE, 0);
    }

    #[test]
    fn recovery_needs_one_second_closed_and_released() {
        let mut m = running();
        let mut i = at(500, 500);
        i.tps2_mv = mv(PARAMS.tps2, 700);
        run(&mut m, &i, over(PARAMS.implausibility_ms));
        assert_eq!(m.state(), State::EtbCut);
        // Fault gone and throttle closed, but pedal still pressed.
        let r = run(&mut m, &at(500, 0), 3_000);
        assert_eq!(r.state, State::EtbCut);
        let r = run(&mut m, &at(0, 0), at_least(PARAMS.recovery_ms) - 1);
        assert_eq!(r.state, State::EtbCut);
        let r = m.step(&at(0, 0), 1);
        assert_eq!((r.state, r.tripped), (State::Run, 0));
    }

    #[test]
    fn stalled_loop_does_not_shortcut_recovery() {
        let mut m = running();
        let mut i = at(0, 0);
        i.tps1_mv = 0;
        run(&mut m, &i, 3_000);
        assert_eq!(m.state(), State::IgnCut);
        m.step(&at(0, 0), 1);
        let r = m.step(&at(0, 0), 2_000); // one sample after a 2 s gap
        assert_eq!(r.state, State::IgnCut);
    }

    #[test]
    fn ignition_cut_recovers_the_same_way() {
        let mut m = running();
        let mut i = at(0, 0);
        i.tps1_mv = 0;
        run(&mut m, &i, 3_000);
        assert_eq!(m.state(), State::IgnCut);
        let r = run(&mut m, &at(0, 0), at_least(PARAMS.recovery_ms));
        assert_eq!((r.state, r.etb_cut, r.ign_cut), (State::Run, false, false));
    }

    #[test]
    fn throttle_off_target_for_more_than_one_second_trips() {
        let mut m = running();
        let i = at(200, 400); // 20 % off a 1:1 map
        let r = run(&mut m, &i, over(PARAMS.target_ms) - 1);
        assert_eq!(r.state, State::Run);
        assert_ne!(r.active & fault::TARGET, 0);
        let r = m.step(&i, 1);
        assert_eq!((r.state, r.tripped), (State::EtbCut, fault::TARGET));
    }

    #[test]
    fn vdda_failure_trips() {
        let mut m = running();
        let i = Inputs { vdda_ok: false, ..at(0, 0) };
        let r = run(&mut m, &i, over(PARAMS.implausibility_ms));
        assert_eq!(r.state, State::EtbCut);
        assert_eq!(r.tripped, fault::VDDA);
    }

    #[test]
    fn throttle_open_at_boot_cuts_ignition() {
        let mut m = Monitor::new(PARAMS, false);
        let r = run(&mut m, &at(0, 600), over(PARAMS.close_ms));
        assert_eq!((r.state, r.ign_cut), (State::IgnCut, true));
    }

    #[test]
    fn coarse_time_steps_add_up() {
        let mut m = running();
        let mut i = at(300, 300);
        i.apps1_mv = 0;
        let limit = PARAMS.implausibility_ms;
        assert_eq!(m.step(&i, 1).state, State::Run); // first sample: 0 ms
        assert_eq!(m.step(&i, limit).state, State::Run); // exactly the limit
        assert_eq!(m.step(&i, 1).state, State::EtbCut);
    }
}
