# APPPD: SWD wiring and flashing procedure

Board: APPPD rev as in `apppd.kicad_pcb`, MCU STM32F072CB (`U2`). Firmware: `apppd-fw` in this folder.
Sheets referred to below are in `../assets/`:

| Sheet | What it shows |
|---|---|
| `apppd_iso.png` | 3D view of the board |
| `stlink20_to_j1.png` | One-picture wiring: ST-LINK/V2 20-pin connector (face on, pin 1 marked) to J1, colour coded |
| `flash_wiring.png` | Board callouts (J1, J5, SW1, SW2, TP7, TP9, J2, LED1) and the ST-LINK/V2 20-way ribbon to J1 |
| `swd_probe_points.png` | U2 close-up: where SWDIO, SWCLK and pin 1 are, with the continuity and voltage checks |
| `swd_pinout.png` | J1 pinout and wiring to the 32L476GDISCOVERY ST-LINK (CN4) |

## 1. What J1 is

J1 is a 1x4, 2.54 mm footprint on the top side, between C8 and C12, below U2. It has no NRST line.

| J1 pin | Signal | MCU | Pad |
|---|---|---|---|
| 1 | GND | VSS | square pad, nearest C8 |
| 2 | SWCLK | PA14, U2 pin 37 | round |
| 3 | SWDIO | PA13, U2 pin 34 | round |
| 4 | +3V3 | board 3.3 V rail | round, nearest C12 |

**U2 orientation.** U2 is rotated 180 degrees on the PCB: its pin 1 dot is at the **bottom-right** of the chip (next to the silkscreen triangle, near C7). Counting from there:

- Pin 34 (SWDIO) is on the **left edge, 3rd pin up from the bottom-left corner**.
- Pin 37 (SWCLK) is on the **bottom edge, the leftmost pin**.

Both SWD pins are at the bottom-left corner of U2, the corner nearest J1.

## 2. Tools

- ST-LINK/V2 (MB936) with its 20-way flat ribbon, or the ST-LINK/V2-1 on a 32L476GDISCOVERY.
- 1x4 2.54 mm male pin header, soldering iron, flux.
- Multimeter with continuity beep and a sharp probe tip (U2 is 0.5 mm pitch).
- Four female-female jumper wires (2.54 mm) if using the ribbon or CN4.
- USB-C cable for board power.
- PC: `probe-rs` (0.32 is installed), Rust with the `thumbv6m-none-eabi` target, STM32CubeProgrammer (`STM32_Programmer_CLI`) for diagnosis.

## 3. Bench safety

1. **Unplug J2** (harness) or connect a dummy harness. Flashed firmware drives the ETB kill (PB10) and ignition kill (PB11) FETs.
2. Power the board from **USB-C (J5) only**. The probe does not power the board: ST-LINK pin 1 / CN4 pin 1 only senses the target voltage.
3. Do not back-feed 3.3 V into J1.4 from anything. The AP2112K regulator (U1) has no reverse protection.

## 4. Fit the J1 header

The previous attempts pressed loose jumper wires into the bare J1 holes. That gives intermittent contact and matches the symptom ("Unable to get core ID" with the target voltage read correctly), so solder a header first.

1. Insert a 1x4 male header from the top side, long pins up.
2. Solder one end pin, check the header is square, then solder the other three. Use flux; keep the joints shiny and concave.
3. Inspect J1.2 and J1.3 for bridges.

## 5. Checks before connecting the probe

### 5.1 Continuity (board unpowered, USB unplugged)

Put the meter on the flat foot of the U2 pin, not the plastic body.

| From | To | Expect |
|---|---|---|
| J1.2 | U2 pin 37 (bottom edge, leftmost) | beep, under 1 ohm |
| J1.3 | U2 pin 34 (left edge, 3rd from bottom) | beep, under 1 ohm |
| J1.1 | TP9 (GND) | beep |
| J1.2 | J1.3 | **no** beep |
| J1.2 or J1.3 | GND | **no** beep |
| J1.4 | GND | no steady beep (a brief chirp while the caps charge is normal) |

If J1.2 or J1.3 does not reach U2, reflow the U2 pin and the J1 joint, then check again. A failure here explains the connection failure on its own.

### 5.2 Voltages (USB-C plugged in, probe not connected)

| Measure | Expect | Why |
|---|---|---|
| J1.4 to J1.1 | 3.25 to 3.35 V | 3.3 V rail |
| TP7 to TP9 | 3.25 to 3.35 V | same rail at the test points |
| J1.3 (SWDIO) to GND | about 3.3 V | PA13 has an internal pull-up after reset |
| J1.2 (SWCLK) to GND | about 0 V | PA14 has an internal pull-down after reset |

These SWD levels are the reset defaults (GPIOA_PUPDR reset value 0x24000000) and hold while the running code leaves PA13/PA14 alone, which the 2 Nov blink test does. SWDIO at 0 V, or SWCLK at 3.3 V, means a short, a wrong pin, or code that took over the pins (then use the BOOT0 method in section 9).

## 6. Wiring

Connect with the board **unpowered**. Keep the wires short (under 15 cm) and twist GND with SWCLK if possible.

### 6.1 ST-LINK/V2 (MB936), 20-way ribbon

From ST UM1075 Table 4. Use the 20-way JTAG/SWD flat ribbon from the kit (not the SWIM cables, they are for STM8). The red stripe is wire 1, and wire n is connector pin n.

| ST-LINK pin | Signal | To J1 |
|---|---|---|
| 1 | VAPP (target voltage sense) | J1.4 +3V3 |
| 7 | TMS / SWDIO | J1.3 SWDIO |
| 9 | TCK / SWCLK | J1.2 SWCLK |
| 20 | GND | J1.1 GND |
| 15 | NRST | leave open (J1 has none) |
| 19 | VDD 3.3 V | **leave open** |

Pin 20 is GND on both the standard and the ISOL variant (on ISOL, only 12, 18 and 20 are GND). Plug female-female jumpers into the ribbon's far-end socket at positions 1, 7, 9 and 20, as on `flash_wiring.png`. Pins 1 and 2 sit side by side at the red-stripe end; odd pins run along one row and even pins along the other. So pin 7 is the 4th hole and pin 9 the 5th in the pin-1 row, and pin 20 is the last hole of the other row, at the far end from the stripe. Check with the meter: positions 18 and 20 (GND on both variants) beep to each other.

### 6.2 32L476GDISCOVERY (ST-LINK/V2-1), CN4

From ST UM1879 Table 3.

| CN4 pin | Signal | To J1 |
|---|---|---|
| 1 | VDD_TARGET (sense) | J1.4 +3V3 |
| 2 | SWCLK | J1.2 SWCLK |
| 3 | GND | J1.1 GND |
| 4 | SWDIO | J1.3 SWDIO |
| 5 | NRST | leave open |
| 6 | SWO | leave open |

**Remove both CN3 jumpers** so the ST-LINK drives CN4 instead of the Discovery's own MCU.

## 7. Power-up order

1. Probe USB into the PC.
2. Wiring as section 6, board unpowered.
3. USB-C into J5. LED1 should show the current program (the 2 Nov blink test alternates red and green).
4. Connect test (section 8). Only flash once it passes.

## 8. Connect test

From any folder:

```
STM32_Programmer_CLI -l
STM32_Programmer_CLI -c port=SWD freq=100 mode=NORMAL
```

Pass: the second command prints the device ID `0x448` (STM32F07x) and the flash size. `-l` alone only proves the PC sees the probe; it does not touch the board.

Or with probe-rs:

```
probe-rs list
probe-rs info --protocol swd --speed 100
```

Pass: `probe-rs info` reports an ARM Cortex-M0 with a debug port. If it reports no core or an error, go to section 9 before trying to flash.

## 9. If it fails ("Unable to get core ID", no core found)

Try in this order. Stop at the first that works.

1. **Contact.** Header soldered (section 4)? Jumpers fully seated? Recheck section 5.1 with the wires plugged in, measuring from the probe end of each wire to the U2 pin.
2. **Discovery only:** both CN3 jumpers removed?
3. **Lower speed:** `freq=50`, then `freq=5`.
4. **Connect under reset by hand.** Hold SW1 (NRST), start `STM32_Programmer_CLI -c port=SWD freq=100 mode=UR`, release SW1 about half a second later.
5. **Boot into the ROM bootloader** so user code cannot touch the SWD pins: hold SW2 (BOOT0), tap SW1, release SW2, then run the connect test. LED1 stays dark in the bootloader.
6. **Swap test.** If all fail and section 5 passed, swap J1.2 and J1.3 once to rule out a ribbon mix-up, then swap back.
7. **Try the other probe** (ST-LINK/V2 vs the Discovery). If both fail with section 5 passing, the fault is on the board: check the U2 pin 34/37 solder joints under a magnifier, and VDDA (U2 pin 9) at 3.3 V.

## 10. Flash

Only after section 8 passes. In `firmware/apppd-fw`:

```
cargo run --release
```

This builds, flashes over SWD with `probe-rs run --chip STM32F072CB` (set in `.cargo/config.toml`) and streams the `defmt` log. If attach is flaky, hold SW1 while starting and release when probe-rs starts erasing.

Without the log, or to flash a build made earlier:

```
probe-rs download --chip STM32F072CB target/thumbv6m-none-eabi/release/apppd-fw
probe-rs verify --chip STM32F072CB target/thumbv6m-none-eabi/release/apppd-fw
probe-rs reset --chip STM32F072CB
```

Do not flash the race image (`--features race`) from this procedure. It needs `RACE-SIGNOFF.md` first.

## 11. What you should see

Log, first lines:

```
APPPD firmware 0.2 race=false started, VREFINT_CAL=<number>
```

then every 500 ms:

```
state=<n> pedal=<n> thr=<n> active=0x.... tripped=0x.... mV=[a1, a2, t1, t2] vdda=<mV>
```

| `state` | Meaning | LED1 |
|---|---|---|
| 0 | Init | the two colours alternate at 2 Hz |
| 1 | Run (ETB powered) | one colour, short 1 Hz blink |
| 2 | ETB cut | other colour, solid |
| 3 | ETB and ignition cut | other colour, 4 Hz blink |

On the bench with J2 unplugged all four inputs read 0 mV, so `active` shows the range bits (bits 0, 1, 3, 4: `0x001b`) and `vdda` reads about 3280. What happens next depends on how the board started:

- **Power-up (USB-C plugged in):** stays in state 0 with the ETB cut and the ignition left alone, LED1 alternating red/green. All sensors near 0 V is how the ECU looks when switched off, so this is by design (test `unpowered_sensors_after_power_on_keep_etb_cut_without_ignition_kill`). Seen on the bench 2026-12-04.
- **After `cargo run` / a debugger reset:** the log first warns `abnormal reset`, the board starts in state 2, then goes to state 3 (ignition cut) about 1.5 s later, LED1 fast-blinking one colour. A software reset counts as abnormal. Also seen 2026-12-04.

Both are correct behaviour, not faults.

Which LED1 colour is which channel is not confirmed yet: note it here once seen.

Fault bits (`active`, `tripped`):

| Bit | Mask | Fault |
|---|---|---|
| 0 | 0x0001 | APPS1 out of range |
| 1 | 0x0002 | APPS2 out of range |
| 2 | 0x0004 | APPS disagree |
| 3 | 0x0008 | TPS1 out of range |
| 4 | 0x0010 | TPS2 out of range |
| 5 | 0x0020 | TPS disagree |
| 6 | 0x0040 | throttle target mismatch |
| 7 | 0x0080 | VDDA untrusted |
| 8 | 0x0100 | throttle not closed |
| 9 | 0x0200 | abnormal reset |

## 12. After flashing

1. Note the probe used, the date and the first log line in the project log.
2. Continue with the bench tests in `RACE-SIGNOFF.md`.
