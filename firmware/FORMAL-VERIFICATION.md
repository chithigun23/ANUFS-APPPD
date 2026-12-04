# APPPD firmware: formal verification report

Date: 2026-12-04. Code: `apppd-core` in this folder, uncommitted working tree on top of `55698d3`.

## Summary

The decision logic of the APPPD firmware (`apppd-core`: sensor scaling, plausibility checks, the ETB/ignition kill state machine, CAN encoding, LED patterns) was checked with the Kani model checker. Kani proves a property for **every** possible input, not a sample, and on the way checks every arithmetic overflow, division by zero, out-of-bounds index and `unwrap`.

**Result: all 18 proofs pass, and all 32 unit tests pass.**

Kani found one real defect, an overflow in the sensor pair average, which is now fixed. A second overflow of the same kind in the pedal-map interpolation was found while fixing the first and is also fixed. Neither could occur with the current configuration (all travels are 0 to 1000), but both would have panicked if the code were reused with larger values. A panic would cut the ETB and reset the board.

## Tools

| Tool | Version |
|---|---|
| Kani Rust Verifier | 0.68.0 |
| CBMC (solver back end) | 6.11.0 |
| Host | WSL 2, Debian 13, Rust 1.100.1 for setup (Kani uses its own pinned nightly) |

## Method

The monitor is proved by induction, so the result covers runs of any length:

1. An invariant `inv` describes the monitor's internal timers: every stopped timer reads 0, and the recovery timer never runs unless the throttle-closed timer is running and ahead of it.
2. `monitor_new_satisfies_invariant`: the invariant holds at power-on and after a watchdog/software reset.
3. The `monitor_step_*` proofs start from **any** internal state satisfying the invariant (which includes every state the real board can reach, and many it cannot), apply **any** four sensor voltages, **any** VDDA verdict and **any** time step, and prove that the invariant still holds and that the safety properties below hold for that step.

Steps 2 and 3 together mean the properties hold on every step of every possible run. A separate bounded check (`monitor_first_steps_from_power_on`) runs the real start-up for 4 steps with arbitrary inputs as a cross-check that the induction did not assume too much.

All monitor proofs use the real `config::PARAMS`, so they must be re-run whenever `config.rs` changes (including when measured calibrations replace the current estimates).

## What is proved

| # | Property | Rule | Proof |
|---|---|---|---|
| 1 | No panic, overflow or division by zero anywhere in one monitor step, for any input and any state | | all `monitor_step_*` |
| 2 | ETB powered only in `Run`; ignition kill only in `IgnCut`; an ignition kill always comes with an ETB kill | | `monitor_step_outputs_and_timers` |
| 3 | Each implausibility timer runs exactly while its pair is implausible (out of band, more than 10 % apart, or VDDA untrusted) and is credited the full real time step | T.4.2.4, IC.4.4.3 | `monitor_step_outputs_and_timers` |
| 4 | Once an APPS, TPS or throttle-target timer is past its limit, the ETB is cut on that same step, and the ETB is never powered while any such timer is past its limit | T.4.2.5, IC.4.4.4, IC.4.7.2a | `monitor_step_trips_on_persistent_fault` |
| 5 | After an ETB cut (or at start-up), if the throttle is not confirmed closed for longer than 1 s, the ignition is cut too | IC.4.7.1b, IC.4.7.2b | `monitor_step_escalates_to_ignition_cut` |
| 6 | The ETB is re-enabled only on a sample with no active fault, both TPS at or below the default position, both APPS released, and after the recovery timer reached 1 s. That timer is credited at most 2 ms per step and only for consecutive healthy samples | IC.4.7.3 | `monitor_step_recovery_gate`, `monitor_step_outputs_and_timers` |
| 7 | `IgnCut` is never left except by recovery; `Run` is only entered by recovery; the cause of a shutdown is never forgotten while shut down | | `monitor_step_outputs_and_timers`, `monitor_step_recovery_gate` |
| 8 | Neither start state powers the ETB | | `monitor_new_satisfies_invariant`, `monitor_first_steps_from_power_on` |
| 9 | Sensor voltage to travel, for each configured sensor and any voltage: result 0 to 1000, failure exactly outside the valid band, monotonic in voltage | T.4.2.10, IC.4.4.8 | `sensor_travel_apps1/apps2/tps1/tps2` |
| 10 | Same for any calibration at all: never panics, result 0 to 1000, failure exactly outside the band | | `sensor_travel_any_calibration` |
| 11 | Pair check for any two travels and any tolerance: implausible exactly when a sensor failed or they disagree; the "max" used for closed/released is the higher of the two | | `sensor_pair_spec` |
| 12 | Configured pedal-to-throttle map for any pedal value: never panics, result within the map | | `interpolate_config_map` |
| 13 | Interpolation for any table of up to 3 points in any order (duplicates and descending included): never divides by zero; ascending tables stay within their y range | | `interpolate_any_table` (coordinates 0 to 15; full range timed out) |
| 14 | ADC count to millivolts for any count and any VDDA (even garbage): no overflow | | `cal_sensor_mv_never_overflows` |
| 15 | VDDA from VREFINT: no overflow or division by zero; trusted window exactly 3.0 to 3.6 V | | `cal_vdda_spec` |
| 16 | CAN frames for any report decode back to the values encoded | | `can_frames_round_trip` |
| 17 | LED pattern never panics, for any state and uptime | | `led_pattern_never_panics` |

Two exhaustive unit tests (`cargo test`) complete the picture where the solver was slow:
- `sensor_mv_monotonic_exhaustive`: every ADC count (0 to 4095) at every VDDA in the trusted window (3000 to 3600 mV), 2.46 million cases: a higher count never gives a lower voltage.
- `interpolation_exhaustive_small_tables`: every 3-point table with coordinates 0 to 6 in any order, at every x from 0 to 7.

## Results

| Proof | Result | Time |
|---|---|---|
| monitor_new_satisfies_invariant | SUCCESSFUL | 1 s |
| monitor_step_outputs_and_timers | SUCCESSFUL | 47 s |
| monitor_step_trips_on_persistent_fault | SUCCESSFUL | 3 s |
| monitor_step_escalates_to_ignition_cut | SUCCESSFUL | 7 s |
| monitor_step_recovery_gate | SUCCESSFUL | 9 s |
| monitor_first_steps_from_power_on | SUCCESSFUL | 13 s |
| sensor_travel_apps1 | SUCCESSFUL | 5 s |
| sensor_travel_apps2 | SUCCESSFUL | 4 s |
| sensor_travel_tps1 | SUCCESSFUL | 4 s |
| sensor_travel_tps2 | SUCCESSFUL | 4 s |
| sensor_travel_any_calibration | SUCCESSFUL | 2 s |
| sensor_pair_spec | SUCCESSFUL (FAILED before the fix) | 2 s |
| interpolate_config_map | SUCCESSFUL | 4 s |
| interpolate_any_table | SUCCESSFUL (coordinates 0 to 15) | 11 s |
| cal_sensor_mv_never_overflows | SUCCESSFUL | 2 s |
| cal_vdda_spec | SUCCESSFUL | 1 s |
| can_frames_round_trip | SUCCESSFUL | 5 s |
| led_pattern_never_panics | SUCCESSFUL | 1 s |

Unit tests: 32 passed.

## Defects found and fixed

1. **`sensor::pair`, average overflow (found by Kani).** `(x + y) / 2` on two `u16` travels overflows when the sum exceeds 65535. Counterexample: any two travels whose sum is above 65535. Fixed by adding in `u32`. Not reachable with the current code (travels are clamped to 0 to 1000) but a latent panic.
2. **`sensor::interpolate`, product overflow (found during the fix).** `(y1 - y0) * (x - x0)` in `i32` can reach 65535 squared, past `i32::MAX`. Fixed by using `i64`. Not reachable with the current 0 to 1000 map.

Proof attempts that timed out and were reshaped: `travel` for an arbitrary calibration with a monotonicity check (two divisions by unknown values), `interpolate` over full-range tables, and `sensor_mv` monotonicity. They were replaced by per-sensor proofs against the real configuration, a narrower generic proof, and the exhaustive unit tests above.

## What this does NOT cover

- **The hardware layer** (`apppd-fw`): clock setup, ADC driver, GPIO, CAN driver, watchdog, the panic and fault handlers, the 1 ms loop timing. These are checked by review and must be checked on the bench (`RACE-SIGNOFF.md`).
- **The embassy framework, the Rust compiler and the chip.** Kani checks the Rust source on a PC model, not the ARM machine code.
- **Real time.** The proofs show the timers count the time steps they are given. That the steps add up to real milliseconds depends on the 1 ms loop and the timer driver, which is a bench measurement (unplug-to-kill time).
- **Whether the properties are the right ones.** The proofs show the code does what the properties say. Whether those properties capture the FSAE rules is a judgement, written down in the table above for review.
- **Calibration.** The sensor values are still estimates. The proofs hold for whatever values are in `config.rs`; re-run them after changing it.
- **Hardware fail-safety.** The kill outputs are released (ETB powered) when the MCU is unpowered or held in reset, because of the 100k gate pull-downs. No software proof can change that.

## How to re-run

In WSL or Linux with Kani installed:

```
cd firmware/apppd-core
cargo kani
```

The whole set takes about 2 to 3 minutes; `monitor_step_outputs_and_timers` is the longest (about 50 s). One harness: `cargo kani --harness proofs::monitor_step_recovery_gate --exact`.

The proofs live in `apppd-core/src/proofs.rs` and are compiled only under Kani (`#[cfg(kani)]`), so they do not affect the firmware.
