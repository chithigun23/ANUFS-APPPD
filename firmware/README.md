# APPPD firmware

Rust firmware for the APPPD board (STM32F072CB). Same stack as GearPositionSTM: `embassy-stm32`, `probe-rs`, `defmt`.

| Crate | What it holds | Target |
|---|---|---|
| `apppd-core` | All decisions: sensor scaling, plausibility checks, kill state machine, CAN encoding, LED patterns, every tunable (`src/config.rs`) | PC tests and the MCU |
| `apppd-fw` | Hardware only: clocks, ADC, GPIO, CAN, watchdog | `thumbv6m-none-eabi` |

## Build, test, flash

```
cd apppd-core
cargo test
cd ../apppd-fw
cargo build --release
cargo run --release
```

`cargo run` flashes over SWD on `J1` with `probe-rs` and streams `defmt` logs. `J1` has no NRST pin, so if the probe cannot attach, hold `SW1` while starting. The USB DFU fallback (hold `SW2` BOOT0, tap `SW1`) needs a `.bin`; make it with `cargo objcopy` or the `arm-none-eabi-objcopy` that ships with STM32CubeIDE.

### Race image

The race image is the same code built with `--features race`. It differs in two ways: it refuses to build until `RACE_CONFIG_CONFIRMED = true` in `apppd-core/src/config.rs`, and RTT logging never blocks (a probe that attached and then disconnected could otherwise stall the loop and trip the watchdog). It reports itself on CAN (base+1 byte 1 bit 3, version in bytes 6-7).

Only set `RACE_CONFIG_CONFIRMED` after `RACE-SIGNOFF.md` has passed. Then:

```
cd apppd-fw
cargo build --release --features race
probe-rs download --chip STM32F072CB target/thumbv6m-none-eabi/release/apppd-fw
probe-rs verify --chip STM32F072CB target/thumbv6m-none-eabi/release/apppd-fw
probe-rs reset --chip STM32F072CB
```

Unplug the probe and power-cycle before driving.

**Bench safety:** high on `PB10`/`PB11` pulls `ETB_IN`/`IGN_IN` to GND. Bench test with `J2` unplugged or on a dummy harness, never on the car first.

## Formal verification

`apppd-core` is checked with the Kani model checker (`apppd-core/src/proofs.rs`, run `cargo kani` in WSL or Linux). The kill state machine is proved by induction for any input, any time step and runs of any length. Results, what is and is not covered: `FORMAL-VERIFICATION.md`. Re-run after any change to `config.rs`.

## What the firmware does (FSAE 2026 rules)

Loop: 1 ms. Each loop reads APPS1, APPS2, TPS1, TPS2 and VREFINT, then runs `apppd_core::monitor`.

| Check | Rule | Action |
|---|---|---|
| APPS1 vs APPS2 differ by more than 10 % travel, or either out of its valid voltage band (open or short circuit) | T.4.2.4, T.4.2.5, T.4.2.9, T.4.2.10 | ETB kill after more than 60 ms (see below) |
| TPS1 vs TPS2 the same | IC.4.4.3, IC.4.4.4, IC.4.4.7, IC.4.4.8 | ETB kill after more than 60 ms |
| Throttle more than 10 % from the pedal-derived target | IC.4.7.2a | ETB kill after more than 1 s |
| Throttle not confirmed closed within 1 s of an ETB kill | IC.4.7.1b, IC.4.7.2b | Ignition kill as well |
| Recovery: all checks pass, throttle at or below its unpowered default position, pedal released, for 1 s | IC.4.7.3 | Both kills released |
| VDDA outside 3.0 to 3.6 V | none (ADC trust) | Treated as all sensors failed |

- **60 ms, not 100 ms:** each input has a 100 nF capacitor that discharges through the 150k pull-down when a sensor is unplugged (15 ms time constant). It takes about 34 ms to fall out of the valid band, so 60 ms keeps unplug-to-kill under the 100 ms limit. Measure it on the bench.
- **"Closed" and "released"** use the higher of the two sensors, never the mean, and the throttle must read closed for 100 ms before it counts, so a bouncing throttle cannot postpone the ignition kill.
- **Timers** count from the first sample that sees the condition. One good sample resets an implausibility timer, which is what the rules say ("persists for more than"); a chattering fault that clears for 1 ms every 60 ms would not trip. Not changed.

### Resets

- **Before clock setup** the firmware drives the ETB kill on and starts the watchdog, so a dead crystal gives an ETB kill and a reset loop, not an unsupervised throttle.
- **Power-on reset:** starts in Init with the ETB kill on. It releases after 1 s of healthy signals. If all four sensors read near 0 V (ECU off) it waits without cutting the ignition. Any other reading that does not confirm the throttle closed cuts the ignition after 1 s, exactly as after a trip.
- **Watchdog, software or low-power reset:** the previous state is unknown, so it starts as if just tripped (ETB kill on, ignition kill after 1 s unless the throttle is confirmed closed).
- **Panic, hard fault or unexpected interrupt:** the handler drives the ETB kill straight away, then waits for the watchdog (50 ms), which restarts the board as above.
- Between the reset itself and the first instructions (microseconds) both kill outputs are released by the 100k gate pull-downs. A gate pull-up on `Q2` instead would close that gap in hardware.

Not handled here:
- The brake vs throttle check (IC.4.7.1a) needs a brake signal the APPPD does not have, so it stays with the ECU, and so does the 1 s close-or-kill follow-up to an ECU-initiated cut.
- The BSPD (IC.4.8) is a separate non-programmable board by rule.
- IC.4.7.1b and IC.4.7.2b require shutting down **fuel flow and ignition**. Confirm that pulling `IGN_IN` low also stops the injectors.

## Before using it on the car

Work through `RACE-SIGNOFF.md`. Values marked MEASURE in `apppd-core/src/config.rs` are placeholders:

1. Each sensor's voltage at 0 % and 100 % travel, and its valid band.
2. The throttle's unpowered rest position (`THROTTLE_DEFAULT_MAX_PERMILLE`).
3. The ECU's pedal-to-throttle map (`PEDAL_TO_THROTTLE_MAP`). If it does not match, the target check cuts the throttle in normal driving. Set `TARGET_CHECK_ENABLED = false` if the ECU performs IC.4.7.2 itself.
4. CAN bit rate and IDs (`CAN_BITRATE`, `CAN_BASE_ID`): placeholders until the bus spec is agreed.
5. The ETB is cut for at least 1 s at every key-on. Check the ECU does not log an ETB fault if it runs a self-test sweep in that time.

## CAN frames

See `apppd-core/src/can_msg.rs`. Base ID + 0: pedal, throttle, active and tripped faults (10 ms). Base + 1: state, kill outputs, race-build flag, counter, reset cause, VDDA, firmware version (10 ms). Base + 2: raw sensor mV (100 ms).

## Hardware notes found while writing this

- Every sensor input has a 100k / 150k divider (ratio 0.6) before the `TLV9062` buffer, so a 5 V sensor reads 3.0 V at the pin and an open input reads 0 V.
- Test point labels do not match the nets: `TP1` "TPS1" and `TP2` "TPS2" are on the APPS1/APPS2 paths (`U5`), and `TP3`/`TP4` "BPS" are on TPS1/TPS2 (`U7`).
- `S` has a 10k pull-down (normal mode, which the firmware also drives) and `FAULT` a 10k pull-up. The `FAULT` level is reported raw on CAN; its meaning is not confirmed. Which colour each `LED1` channel is has not been checked.
