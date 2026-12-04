//! Every tunable in one place. Values marked MEASURE are placeholders: measure
//! them on the car and edit this file before relying on the board.
//!
//! Rule references are to the Formula SAE Rules 2026 V1.0. The 2026 local
//! (Australasian) addendum only changes the ETC paperwork (IC.4.2), not the
//! limits below.

use crate::monitor::Params;
use crate::sensor::SensorCal;

/// Race gate. `cargo build --release --features race` refuses to build while
/// this is `false`. Set it to `true` only after every MEASURE value below has
/// been measured on the car, CAN bit rate and IDs are agreed, and the bench
/// sign-off in `RACE-SIGNOFF.md` has passed with this exact file.
pub const RACE_CONFIG_CONFIRMED: bool = false;

/// Control loop period. Every sensor is sampled once per loop.
pub const LOOP_PERIOD_MS: u64 = 1;

// ---------------------------------------------------------------- hardware --

/// Input divider on every sensor channel (schematic: 100k series `R29`-`R32`,
/// 150k to GND `R38`-`R41`). ADC pin voltage = sensor voltage * 150 / 250.
pub const DIV_R_TOP_OHM: u32 = 100_000;
pub const DIV_R_BOT_OHM: u32 = 150_000;

/// VDDA outside this window makes every ADC reading untrusted.
pub const VDDA_MIN_MV: u32 = 3_000;
pub const VDDA_MAX_MV: u32 = 3_600;

// ----------------------------------------------------------------- sensors --
//
// `zero_mv` / `full_mv`: sensor voltage at 0 % and 100 % travel (MEASURE).
// `min_mv` / `max_mv`: valid band. A reading outside it is a sensor or wiring
// failure (T.4.2.10, IC.4.4.8 give <0.5 V or >4.5 V as the example). Keep the
// band just outside the 0 % / 100 % voltages so normal travel never trips it.
// The 150k pull-down on each input makes an open circuit read 0 V, which is
// below every band (T.4.2.10 / IC.4.4.8 pull-down requirement).
//
// ESTIMATES. Travel voltages taken from the 2025 Arduino plausibility monitor
// (github.com/s0Appy/Throttle-Position-Plausibility-System, labelled there
// "voltages from ECU"): every sensor 0.5 V to 4.5 V, the second of each pair
// inverted. They are round numbers, not measurements. Bands add 200 mV each
// side so a sensor that really sits at 0.5 V does not trip.
//
// T.4.2.3 (2026): above 10 % pedal travel each APPS output must differ by at
// least 10 % from the other, and "opposite slope sensors that do not meet this
// requirement will not be permitted". The mirror-image APPS pair below crosses
// at 50 % travel (both 2.5 V), so if the real pedal is like this it fails
// tech inspection. Check the real pedal sensors.

/// APPS1 (main) on `J2` pin 5 -> `PA0`. Estimate, MEASURE.
pub const APPS1: SensorCal = SensorCal { zero_mv: 500, full_mv: 4_500, min_mv: 300, max_mv: 4_700 };
/// APPS2 (track, inverted) on `J2` pin 6 -> `PA1`. Estimate, MEASURE.
pub const APPS2: SensorCal = SensorCal { zero_mv: 4_500, full_mv: 500, min_mv: 300, max_mv: 4_700 };
/// TPS1 (main) on `J2` pin 7 -> `PA2`. Estimate, MEASURE.
pub const TPS1: SensorCal = SensorCal { zero_mv: 500, full_mv: 4_500, min_mv: 300, max_mv: 4_700 };
/// TPS2 (track, inverted) on `J2` pin 8 -> `PA3`. Estimate, MEASURE.
pub const TPS2: SensorCal = SensorCal { zero_mv: 4_500, full_mv: 500, min_mv: 300, max_mv: 4_700 };

// ------------------------------------------------------------ plausibility --

/// T.4.2.4 (APPS) and IC.4.4.3 (TPS): more than 10 % travel between the two
/// sensors of a pair is an implausibility. Permille of travel.
pub const PAIR_TOLERANCE_PERMILLE: u16 = 100;
/// T.4.2.5 (APPS) and IC.4.4.4 (TPS): an implausibility that persists for
/// more than 100 ms shuts down power to the electronic throttle.
///
/// Set below 100 ms on purpose. Each input has a 100 nF capacitor
/// (`C28`-`C31`) that, with the sensor unplugged, discharges through the 150k
/// pull-down (15 ms time constant). A sensor sitting near 4.4 V takes about
/// 34 ms to fall below a 0.45 V band edge, so 60 ms here keeps unplug-to-kill
/// under 100 ms. Measure unplug-to-kill on the bench with the real bands.
pub const IMPLAUSIBILITY_TIME_MS: u32 = 60;

/// IC.4.7.2: throttle position more than 10 % from the expected target for
/// more than 1 s shuts down the electronic throttle.
///
/// The APPPD does not receive the ECU's throttle target. It estimates it from
/// the pedal with `PEDAL_TO_THROTTLE_MAP`, which MUST match the ECU's pedal
/// map, or this check will cut the throttle in normal driving. Set to `false`
/// if the ECU performs this check itself.
pub const TARGET_CHECK_ENABLED: bool = true;
pub const TARGET_TOLERANCE_PERMILLE: u16 = 100;
pub const TARGET_TIME_MS: u32 = 1_000;
/// (pedal permille, throttle permille), ascending pedal. MEASURE from the ECU
/// calibration. 1:1 for now, the same assumption as the 2025 Arduino monitor.
pub const PEDAL_TO_THROTTLE_MAP: &[(u16, u16)] = &[(0, 0), (1_000, 1_000)];

/// IC.4.7.1b / IC.4.7.2b: after the electronic throttle is shut down the
/// throttle has 1 s to close, otherwise the ignition is shut down too.
pub const THROTTLE_CLOSE_TIME_MS: u32 = 1_000;
/// Throttle at or below this is "at or below the unpowered default position"
/// (IC.4.7.3). Compared against the higher of the two TPS readings. Estimate:
/// 10 %, the recovery threshold in the 2025 Arduino monitor. MEASURE the
/// unpowered rest position (ETB unplugged) and add a small margin.
pub const THROTTLE_DEFAULT_MAX_PERMILLE: u16 = 100;
/// The throttle counts as closed for the 1 s escalation only after reading
/// closed continuously for this long, so a throttle bouncing around the
/// threshold cannot keep postponing the ignition kill.
pub const THROTTLE_CLOSED_CONFIRM_MS: u32 = 100;
/// All four sensors below this (sensor-side mV) means they are unpowered
/// (ECU off), not failed. Used only straight after a power-on reset.
pub const SENSORS_UNPOWERED_MAX_MV: u32 = 300;
/// IC.4.7.3: shutdown stays active until the throttle has been at or below the
/// unpowered default position for 1 s or longer.
pub const RECOVERY_TIME_MS: u32 = 1_000;
/// Also require the pedal released before re-enabling the throttle. Not a
/// rule for IC cars; stops the throttle snapping open on recovery.
pub const RECOVERY_REQUIRES_PEDAL_RELEASE: bool = true;
pub const PEDAL_RELEASED_MAX_PERMILLE: u16 = 50;

// --------------------------------------------------------------------- CAN --

/// Bus bit rate. Not yet confirmed for the ANUFS bus.
pub const CAN_BITRATE: u32 = 500_000;
/// Base standard ID for the three status frames (base, base+1, base+2).
/// Placeholder: agree the IDs with the ECU / logger configuration.
pub const CAN_BASE_ID: u16 = 0x6A0;
pub const CAN_STATUS_PERIOD_MS: u64 = 10;
pub const CAN_RAW_PERIOD_MS: u64 = 100;

// ---------------------------------------------------------------- watchdog --

/// IWDG timeout, computed by embassy from a nominal 40 kHz LSI. The LSI
/// tolerance is wide (check the STM32F072 datasheet), so measure the real
/// timeout on the bench if it matters.
pub const WATCHDOG_TIMEOUT_US: u32 = 50_000;

/// Monitor parameters built from the constants above.
pub const PARAMS: Params = Params {
    apps1: APPS1,
    apps2: APPS2,
    tps1: TPS1,
    tps2: TPS2,
    pair_tolerance: PAIR_TOLERANCE_PERMILLE,
    implausibility_ms: IMPLAUSIBILITY_TIME_MS,
    target_check: TARGET_CHECK_ENABLED,
    target_tolerance: TARGET_TOLERANCE_PERMILLE,
    target_ms: TARGET_TIME_MS,
    pedal_map: PEDAL_TO_THROTTLE_MAP,
    close_ms: THROTTLE_CLOSE_TIME_MS,
    throttle_default_max: THROTTLE_DEFAULT_MAX_PERMILLE,
    closed_confirm_ms: THROTTLE_CLOSED_CONFIRM_MS,
    unpowered_max_mv: SENSORS_UNPOWERED_MAX_MV,
    recovery_ms: RECOVERY_TIME_MS,
    recovery_requires_pedal_release: RECOVERY_REQUIRES_PEDAL_RELEASE,
    pedal_released_max: PEDAL_RELEASED_MAX_PERMILLE,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibrations_are_sane() {
        for s in [APPS1, APPS2, TPS1, TPS2] {
            assert_ne!(s.zero_mv, s.full_mv);
            assert!(s.min_mv < s.max_mv);
            let (lo, hi) = (s.zero_mv.min(s.full_mv), s.zero_mv.max(s.full_mv));
            assert!(s.min_mv < lo && hi < s.max_mv, "valid band must enclose 0..100 %");
            // Must be measurable: ADC full scale is about 3.3 V / 0.6 = 5.5 V.
            assert!(s.max_mv < 5_400);
        }
    }

    #[test]
    fn pedal_map_is_ascending_and_in_range() {
        assert!(PEDAL_TO_THROTTLE_MAP.len() >= 2);
        for w in PEDAL_TO_THROTTLE_MAP.windows(2) {
            assert!(w[0].0 < w[1].0);
        }
        for &(p, t) in PEDAL_TO_THROTTLE_MAP {
            assert!(p <= 1_000 && t <= 1_000);
        }
    }
}
