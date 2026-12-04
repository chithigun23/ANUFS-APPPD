//! Formal proofs with the Kani model checker. Run on Linux or WSL:
//! `cargo kani` in `apppd-core`.
//!
//! Each `#[kani::proof]` is checked for EVERY value of its `kani::any()`
//! inputs, not a sample. Kani also checks every arithmetic overflow, slice
//! index, division by zero and `unwrap` on the way.
//!
//! The monitor is proved by induction:
//! - `inv` is a property of the monitor's internal state.
//! - `monitor_new_*` proves it holds at power-on and after an abnormal reset.
//! - `monitor_step_*` starts from ANY state satisfying `inv` (so also every
//!   state the real board can reach), applies ANY input and ANY time step,
//!   and proves `inv` still holds plus the safety properties for that step.
//! So the properties hold on every step of every possible run.
//!
//! All monitor proofs use the real `config::PARAMS`. Re-run after changing
//! `config.rs`.

use crate::cal;
use crate::can_msg::{self, Build};
use crate::config::PARAMS;
use crate::led;
use crate::monitor::{Inputs, Monitor, Persist, Report, State, MAX_RECOVERY_STEP_MS};
use crate::sensor::{interpolate, pair, SensorCal};

// ------------------------------------------------------------- generators --

fn any_state() -> State {
    match kani::any::<u8>() % 4 {
        0 => State::Init,
        1 => State::Run,
        2 => State::EtbCut,
        _ => State::IgnCut,
    }
}

fn any_persist() -> Persist {
    Persist { on: kani::any(), ms: kani::any() }
}

fn any_inputs() -> Inputs {
    Inputs {
        apps1_mv: kani::any(),
        apps2_mv: kani::any(),
        tps1_mv: kani::any(),
        tps2_mv: kani::any(),
        vdda_ok: kani::any(),
    }
}

/// A monitor in an arbitrary internal state, assumed to satisfy `inv`.
fn any_monitor() -> Monitor {
    let m = Monitor {
        p: PARAMS,
        state: any_state(),
        apps: any_persist(),
        tps: any_persist(),
        target: any_persist(),
        closed: any_persist(),
        open: any_persist(),
        healthy: any_persist(),
        tripped: kani::any(),
    };
    kani::assume(inv(&m));
    m
}

// ---------------------------------------------------- invariant and specs --

fn persist_ok(p: Persist) -> bool {
    p.on || p.ms == 0
}

/// Inductive invariant of the monitor.
fn inv(m: &Monitor) -> bool {
    persist_ok(m.apps)
        && persist_ok(m.tps)
        && persist_ok(m.target)
        && persist_ok(m.closed)
        && persist_ok(m.open)
        && persist_ok(m.healthy)
        // A healthy sample always has the throttle closed, and the healthy
        // timer is credited no more than the closed timer.
        && (!m.healthy.on || (m.closed.on && m.closed.ms >= m.healthy.ms))
}

/// Travel of both sensors of a pair, if both are inside their bands.
fn travels(a: SensorCal, b: SensorCal, amv: u32, bmv: u32) -> Option<(u16, u16)> {
    match (a.travel(amv), b.travel(bmv)) {
        (Some(x), Some(y)) => Some((x, y)),
        _ => None,
    }
}

/// Spec: the pair is plausible (both in band and within tolerance).
fn pair_plausible(a: SensorCal, b: SensorCal, amv: u32, bmv: u32) -> bool {
    matches!(travels(a, b, amv, bmv), Some((x, y)) if x.abs_diff(y) <= PARAMS.pair_tolerance)
}

fn apps_bad(i: &Inputs) -> bool {
    !i.vdda_ok || !pair_plausible(PARAMS.apps1, PARAMS.apps2, i.apps1_mv, i.apps2_mv)
}

fn tps_bad(i: &Inputs) -> bool {
    !i.vdda_ok || !pair_plausible(PARAMS.tps1, PARAMS.tps2, i.tps1_mv, i.tps2_mv)
}

/// Spec of a sample good enough to count toward recovery (IC.4.7.3): ADC
/// trusted, both pairs plausible, throttle at or below its default position
/// by BOTH sensors, pedal released by BOTH sensors.
fn healthy_sample(i: &Inputs) -> bool {
    let p = PARAMS;
    if apps_bad(i) || tps_bad(i) {
        return false;
    }
    let (t1, t2) = travels(p.tps1, p.tps2, i.tps1_mv, i.tps2_mv).unwrap();
    let (a1, a2) = travels(p.apps1, p.apps2, i.apps1_mv, i.apps2_mv).unwrap();
    t1 <= p.throttle_default_max
        && t2 <= p.throttle_default_max
        && (!p.recovery_requires_pedal_release || (a1 <= p.pedal_released_max && a2 <= p.pedal_released_max))
}

/// Spec of the timer update: on iff the condition holds this sample; a new
/// run starts at 0; a continuing run gains exactly `credit` (saturating).
fn timer_follows(old: Persist, new: Persist, cond: bool, credit: u32) -> bool {
    new.on == cond
        && match (cond, old.on) {
            (false, _) => new.ms == 0,
            (true, false) => new.ms == 0,
            (true, true) => new.ms == old.ms.saturating_add(credit),
        }
}

// ------------------------------------------------------------ the monitor --

#[kani::proof]
fn monitor_new_satisfies_invariant() {
    let abnormal: bool = kani::any();
    let m = Monitor::new(PARAMS, abnormal);
    assert!(inv(&m));
    // Neither start state powers the ETB.
    assert!(m.state == if abnormal { State::EtbCut } else { State::Init });
}

/// Outputs, invariant and timer bookkeeping for one step from any state.
#[kani::proof]
fn monitor_step_outputs_and_timers() {
    let mut m = any_monitor();
    let old = m.state;
    let (o_apps, o_tps, o_healthy) = (m.apps, m.tps, m.healthy);
    let i = any_inputs();
    let dt: u32 = kani::any();

    let r: Report = m.step(&i, dt);

    // The invariant is inductive.
    assert!(inv(&m));
    // Outputs follow the state exactly: the ETB is powered only in Run, and
    // an ignition kill always comes with an ETB kill.
    assert!(r.state == m.state);
    assert!(r.etb_cut == (r.state != State::Run));
    assert!(r.ign_cut == (r.state == State::IgnCut));
    assert!(!r.ign_cut || r.etb_cut);
    // Implausibility timers measure real time: they run exactly while the
    // spec condition holds and are credited the full step.
    assert!(timer_follows(o_apps, m.apps, apps_bad(&i), dt));
    assert!(timer_follows(o_tps, m.tps, tps_bad(&i), dt));
    // The recovery timer is credited at most MAX_RECOVERY_STEP_MS per step and
    // only for healthy samples.
    assert!(timer_follows(o_healthy, m.healthy, healthy_sample(&i), dt.min(MAX_RECOVERY_STEP_MS)));
    // Allowed transitions. Run is entered only from a cut or Init state via
    // recovery (checked below); IgnCut is never left except to Run.
    match old {
        State::Run => assert!(matches!(r.state, State::Run | State::EtbCut)),
        State::Init => assert!(matches!(r.state, State::Init | State::IgnCut | State::Run)),
        State::EtbCut => assert!(matches!(r.state, State::EtbCut | State::IgnCut | State::Run)),
        State::IgnCut => assert!(matches!(r.state, State::IgnCut | State::Run)),
    }
}

/// T.4.2.5, IC.4.4.4, IC.4.7.2a: once an implausibility timer is past its
/// limit, the ETB is cut on that same step.
#[kani::proof]
fn monitor_step_trips_on_persistent_fault() {
    let mut m = any_monitor();
    let old = m.state;
    let i = any_inputs();
    let dt: u32 = kani::any();
    let r = m.step(&i, dt);

    let p = PARAMS;
    let fault_past_limit = (m.apps.on && m.apps.ms > p.implausibility_ms)
        || (m.tps.on && m.tps.ms > p.implausibility_ms)
        || (m.target.on && m.target.ms > p.target_ms);
    if old == State::Run && fault_past_limit {
        assert!(r.state == State::EtbCut && r.etb_cut);
        assert!(r.tripped != 0);
    }
    // A fault past its limit can never coexist with the ETB powered.
    if fault_past_limit {
        assert!(r.etb_cut);
    }
}

/// IC.4.7.1b, IC.4.7.2b: throttle not confirmed closed for longer than
/// close_ms after an ETB cut (or at start-up) cuts the ignition too.
#[kani::proof]
fn monitor_step_escalates_to_ignition_cut() {
    let mut m = any_monitor();
    let old = m.state;
    let o_open = m.open;
    let i = any_inputs();
    let dt: u32 = kani::any();
    let r = m.step(&i, dt);

    let p = PARAMS;
    if old == State::EtbCut {
        // The "not closed" timer runs exactly while closure is unconfirmed.
        let confirmed = m.closed.on && m.closed.ms >= p.closed_confirm_ms;
        assert!(timer_follows(o_open, m.open, !confirmed, dt));
    }
    if matches!(old, State::Init | State::EtbCut) && m.open.on && m.open.ms > p.close_ms {
        assert!(r.state == State::IgnCut && r.ign_cut && r.etb_cut);
    }
}

/// IC.4.7.3: the ETB is only re-enabled after recovery_ms of continuously
/// healthy samples (throttle at or below default by both sensors, pedal
/// released, no fault), and never while a fault is active.
#[kani::proof]
fn monitor_step_recovery_gate() {
    let mut m = any_monitor();
    let old = m.state;
    let old_tripped = m.tripped;
    let i = any_inputs();
    let dt: u32 = kani::any();
    let r = m.step(&i, dt);

    if old != State::Run && r.state == State::Run {
        assert!(healthy_sample(&i));
        assert!(r.active == 0);
        assert!(m.healthy.on && m.healthy.ms >= PARAMS.recovery_ms);
        assert!(r.tripped == 0);
    }
    // While shut down, the record of what caused it is never lost.
    if old != State::Run && r.state != State::Run {
        assert!(old_tripped & !r.tripped == 0);
    }
}

/// End-to-end check of the first steps after power-on with arbitrary inputs,
/// as a cross-check that the inductive proofs did not assume too much.
#[kani::proof]
#[kani::unwind(5)]
fn monitor_first_steps_from_power_on() {
    let mut m = Monitor::new(PARAMS, kani::any());
    for _ in 0..4 {
        let r = m.step(&any_inputs(), kani::any());
        assert!(inv(&m));
        assert!(r.etb_cut == (r.state != State::Run));
        // Recovery needs 1 s at 2 ms credit per step: impossible in 4 steps.
        assert!(r.state != State::Run);
    }
}

// --------------------------------------------------- sensors and scaling --

/// `travel` spec for one calibration: never panics, stays within 0..=1000,
/// fails exactly outside the valid band, and is monotonic in the voltage.
fn travel_spec(c: SensorCal) {
    let (v1, v2): (u32, u32) = (kani::any(), kani::any());
    kani::assume(v1 <= v2);
    let (t1, t2) = (c.travel(v1), c.travel(v2));
    assert!(t1.is_none() == (v1 < c.min_mv || v1 > c.max_mv));
    if let (Some(a), Some(b)) = (t1, t2) {
        assert!(a <= 1_000 && b <= 1_000);
        if c.full_mv > c.zero_mv {
            assert!(a <= b);
        } else {
            assert!(a >= b);
        }
    }
}

#[kani::proof]
fn sensor_travel_apps1() {
    travel_spec(PARAMS.apps1);
}

#[kani::proof]
fn sensor_travel_apps2() {
    travel_spec(PARAMS.apps2);
}

#[kani::proof]
fn sensor_travel_tps1() {
    travel_spec(PARAMS.tps1);
}

#[kani::proof]
fn sensor_travel_tps2() {
    travel_spec(PARAMS.tps2);
}

/// `travel` for ANY calibration and voltage (not just the configured ones):
/// never panics and stays within 0..=1000.
#[kani::proof]
fn sensor_travel_any_calibration() {
    let c = SensorCal { zero_mv: kani::any(), full_mv: kani::any(), min_mv: kani::any(), max_mv: kani::any() };
    let v: u32 = kani::any();
    let t = c.travel(v);
    assert!(t.is_none() || t.unwrap() <= 1_000);
    if c.zero_mv != c.full_mv {
        assert!(t.is_none() == (v < c.min_mv || v > c.max_mv));
    }
}

/// `pair` for ANY two travels and tolerance: never panics, reports an
/// implausibility exactly when a sensor failed or they disagree, and the
/// "max" used for closed/released is never below either sensor.
#[kani::proof]
fn sensor_pair_spec() {
    let (a, b): (Option<u16>, Option<u16>) = (kani::any(), kani::any());
    let tol: u16 = kani::any();
    let p = pair(a, b, tol);
    let expect_bad = match (a, b) {
        (Some(x), Some(y)) => x.abs_diff(y) > tol,
        _ => true,
    };
    assert!(p.implausible() == expect_bad);
    assert!(p.value.is_some() == !expect_bad);
    if let (Some(x), Some(y)) = (a, b) {
        assert!(p.max == Some(x.max(y)));
        if let Some(v) = p.value {
            assert!(v >= x.min(y) && v <= x.max(y));
        }
    } else {
        assert!(p.max.is_none());
    }
}

/// The configured pedal map for ANY pedal value: never panics, result
/// within the map's range.
#[kani::proof]
#[kani::unwind(8)]
fn interpolate_config_map() {
    let t = PARAMS.pedal_map;
    let y = interpolate(t, kani::any());
    let lo = t.iter().map(|e| e.1).min().unwrap();
    let hi = t.iter().map(|e| e.1).max().unwrap();
    assert!(y >= lo && y <= hi);
}

/// `interpolate` for ANY table of up to 3 points in ANY order (coordinates
/// 0..=15, so the solver finishes) and ANY x: never panics (no division by zero); with ascending
/// x the result stays within the table's y range.
#[kani::proof]
#[kani::unwind(4)]
fn interpolate_any_table() {
    let n: usize = kani::any();
    kani::assume(n <= 3);
    let t: [(u16, u16); 3] = kani::any();
    for e in &t {
        kani::assume(e.0 <= 15 && e.1 <= 15);
    }
    let table = &t[..n];
    let x: u16 = kani::any();
    let y = interpolate(table, x);
    let ascending = table.windows(2).all(|w| w[0].0 < w[1].0);
    if n > 0 && ascending {
        let lo = table.iter().map(|e| e.1).min().unwrap();
        let hi = table.iter().map(|e| e.1).max().unwrap();
        assert!(y >= lo && y <= hi);
    }
}

/// ADC scaling for ANY raw count and ANY VDDA (even garbage): no overflow
/// or panic. Monotonicity over the real ADC range is checked exhaustively
/// by the `sensor_mv_monotonic_exhaustive` unit test.
#[kani::proof]
fn cal_sensor_mv_never_overflows() {
    let _ = cal::sensor_mv(kani::any(), kani::any());
}

/// VDDA from VREFINT for ANY reading and calibration: no overflow or
/// division by zero; the trust window is exactly 3.0 to 3.6 V.
#[kani::proof]
fn cal_vdda_spec() {
    let _ = cal::vdda_mv(kani::any(), kani::any());
    let v: Option<u32> = kani::any();
    assert!(cal::vdda_ok(v) == matches!(v, Some(x) if (3_000..=3_600).contains(&x)));
}

// ------------------------------------------------------------ CAN and LED --

/// CAN frames for ANY report decode back to the values they encode.
#[kani::proof]
fn can_frames_round_trip() {
    let r = Report {
        state: any_state(),
        etb_cut: kani::any(),
        ign_cut: kani::any(),
        pedal: kani::any(),
        throttle: kani::any(),
        active: kani::any(),
        tripped: kani::any(),
    };
    let s = can_msg::status(&r);
    let le = |i: usize| u16::from_le_bytes([s[i], s[i + 1]]);
    assert!(le(0) == r.pedal.unwrap_or(0xFFFF));
    assert!(le(2) == r.throttle.unwrap_or(0xFFFF));
    assert!(le(4) == r.active && le(6) == r.tripped);

    let (counter, fault_pin, wd, vdda): (u8, bool, bool, u32) = (kani::any(), kani::any(), kani::any(), kani::any());
    let b = Build { version: kani::any(), race: kani::any() };
    let st = can_msg::state(&r, counter, fault_pin, wd, vdda, b);
    assert!(st[0] == r.state as u8);
    assert!((st[1] & 1 != 0) == r.etb_cut && (st[1] & 2 != 0) == r.ign_cut);
    assert!((st[1] & 4 != 0) == fault_pin && (st[1] & 8 != 0) == b.race);
    assert!(st[2] == counter && st[3] == u8::from(wd));
    assert!(u16::from_le_bytes([st[4], st[5]]) == vdda.min(0xFFFF) as u16);
    assert!([st[6], st[7]] == b.version);

    let mv: [u32; 4] = kani::any();
    let raw = can_msg::raw(mv);
    for k in 0..4 {
        assert!(u16::from_le_bytes([raw[2 * k], raw[2 * k + 1]]) == mv[k].min(0xFFFF) as u16);
    }
}

#[kani::proof]
fn led_pattern_never_panics() {
    let _ = led::pattern(any_state(), kani::any());
}
