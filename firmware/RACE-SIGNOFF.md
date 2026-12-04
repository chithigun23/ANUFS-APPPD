# APPPD race sign-off

Fill this in on the car (or the car harness on the bench) before setting `RACE_CONFIG_CONFIRMED = true` and building the race image. Redo it after any change to `apppd-core/src/config.rs` or the firmware.

Tools: ST-Link on `J1`, multimeter, a CAN tool on the bus (or `probe-rs` logs), a stopwatch or scope for timings. Logs below come from `cargo run --release` (non-race build); the `mV=[...]` field is APPS1, APPS2, TPS1, TPS2 at the sensor side.

Date: ________  Firmware commit: ________  Done by: ________

## 1. Calibration (edit `config.rs`)

| Item | Value measured | Written to `config.rs` |
|---|---|---|
| APPS1 mV, pedal released / fully pressed | | [ ] |
| APPS2 mV, pedal released / fully pressed | | [ ] |
| TPS1 mV, throttle closed / wide open | | [ ] |
| TPS2 mV, throttle closed / wide open | | [ ] |
| Valid bands (`min_mv`/`max_mv`) sit just outside the travel, inside 0.5 to 4.5 V where the sensor allows | | [ ] |
| APPS1 and APPS2 differ by 10 % of output or more above 10 % travel (T.4.2.3) | | [ ] |
| Throttle unpowered rest position, permille (ETB unplugged), plus margin, into `THROTTLE_DEFAULT_MAX_PERMILLE` | | [ ] |
| ECU pedal-to-throttle map into `PEDAL_TO_THROTTLE_MAP`, or `TARGET_CHECK_ENABLED = false` if the ECU does IC.4.7.2 | | [ ] |
| CAN bit rate and base ID agreed with the ECU / logger setup | | [ ] |

Then re-run `cargo test` in `apppd-core` (the calibration tests check the bands enclose the travel).

## 2. Normal operation

- [ ] Key on, ECU on: LED alternates (Init) for about 1 s, then the 1 Hz heartbeat (Run). ETB powered.
- [ ] Sweep the pedal slowly through full travel 3 times: stays in Run, no fault bits.
- [ ] Engine running or ETB powered, blip the throttle hard 10 times: stays in Run (target check does not false-trip).
- [ ] CAN tool sees base+0 and base+1 every 10 ms and base+2 every 100 ms. Base+1 byte 6-7 shows the firmware version.

## 3. Fault response (each must trip; measure the time)

Limit for 3a to 3c: ETB power cut within 100 ms of the fault (T.4.2.5, IC.4.4.4).

| Test | ETB cut? | Time (ms) | Ignition cut after 1 s with throttle held open? | Recovers after 1 s at rest? |
|---|---|---|---|---|
| 3a Unplug APPS1 | | | | |
| 3a Unplug APPS2 | | | | |
| 3a Unplug TPS1 | | | | |
| 3a Unplug TPS2 | | | | |
| 3b Short APPS1 signal to sensor 5 V | | | | |
| 3b Short each other signal to 5 V | | | | |
| 3c Short each signal to GND | | | | |
| 3d Hold the throttle more than 10 % away from target for over 1 s (IC.4.7.2a) | | | | |

- [ ] After an ETB cut with the throttle released, the ignition is **not** cut and the car recovers 1 s after the fault clears, pedal released (IC.4.7.3).
- [ ] After an ETB cut with the throttle held open, ignition **and fuel** stop within 1 s (IC.4.7.1b / IC.4.7.2b). Confirm the injectors stop, not just the coils.

## 4. Resets and power

- [ ] Power-cycle with the ECU off, then ECU on: no ignition cut while the sensors read 0 V; normal start once powered.
- [ ] Force a watchdog reset (e.g. pause the core with the probe for over 50 ms): board restarts with ETB cut, base+1 byte 3 = 1, recovers after 1 s at rest.
- [ ] Unplug the probe, power-cycle: board runs without the probe attached.

## 5. Flash the race image

1. Set `RACE_CONFIG_CONFIRMED = true` in `config.rs`, commit, note the commit hash above.
2. `cargo build --release --features race`
3. Flash, check and reset (see README, "Race image").
4. Power-cycle. CAN base+1 byte 1 bit 3 = 1 (race build) and bytes 6-7 = the version.
5. Repeat one test from 3a on the race image.

Signed off: ________
