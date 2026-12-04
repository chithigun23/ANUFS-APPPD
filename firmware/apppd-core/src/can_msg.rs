//! CAN status frames. All values little-endian. IDs are `config::CAN_BASE_ID`
//! plus the offsets below.
//!
//! | Offset | Bytes | Content |
//! |---|---|---|
//! | +0 STATUS | 0-1 | pedal travel, permille, `0xFFFF` = invalid |
//! |           | 2-3 | throttle position, permille, `0xFFFF` = invalid |
//! |           | 4-5 | active fault bits (`monitor::fault`) |
//! |           | 6-7 | tripped fault bits |
//! | +1 STATE  | 0   | state (0 Init, 1 Run, 2 EtbCut, 3 IgnCut) |
//! |           | 1   | bit0 ETB kill, bit1 IGN kill, bit2 CAN transceiver FAULT pin level, bit3 race build |
//! |           | 2   | rolling counter |
//! |           | 3   | reset cause (0 power-on/other, 1 watchdog) |
//! |           | 4-5 | VDDA, mV |
//! |           | 6-7 | firmware version major, minor |
//! | +2 RAW    | 0-7 | APPS1, APPS2, TPS1, TPS2 sensor-side mV |

use crate::monitor::Report;

pub const STATUS_OFFSET: u16 = 0;
pub const STATE_OFFSET: u16 = 1;
pub const RAW_OFFSET: u16 = 2;

const INVALID: u16 = 0xFFFF;

pub fn status(r: &Report) -> [u8; 8] {
    let mut d = [0u8; 8];
    d[0..2].copy_from_slice(&r.pedal.unwrap_or(INVALID).to_le_bytes());
    d[2..4].copy_from_slice(&r.throttle.unwrap_or(INVALID).to_le_bytes());
    d[4..6].copy_from_slice(&r.active.to_le_bytes());
    d[6..8].copy_from_slice(&r.tripped.to_le_bytes());
    d
}

/// Build identity sent in the STATE frame, so the car can show which image
/// is flashed.
#[derive(Clone, Copy, Debug)]
pub struct Build {
    pub version: [u8; 2],
    pub race: bool,
}

pub fn state(r: &Report, counter: u8, can_fault_pin: bool, watchdog_reset: bool, vdda_mv: u32, build: Build) -> [u8; 8] {
    let mut d = [0u8; 8];
    d[0] = r.state as u8;
    d[1] = u8::from(r.etb_cut)
        | (u8::from(r.ign_cut) << 1)
        | (u8::from(can_fault_pin) << 2)
        | (u8::from(build.race) << 3);
    d[2] = counter;
    d[3] = u8::from(watchdog_reset);
    d[4..6].copy_from_slice(&sat16(vdda_mv).to_le_bytes());
    d[6..8].copy_from_slice(&build.version);
    d
}

pub fn raw(sensor_mv: [u32; 4]) -> [u8; 8] {
    let mut d = [0u8; 8];
    for (k, v) in sensor_mv.iter().enumerate() {
        d[2 * k..2 * k + 2].copy_from_slice(&sat16(*v).to_le_bytes());
    }
    d
}

fn sat16(v: u32) -> u16 {
    v.min(u32::from(u16::MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::State;

    #[test]
    fn encodes() {
        let r = Report {
            state: State::IgnCut,
            etb_cut: true,
            ign_cut: true,
            pedal: Some(0x0123),
            throttle: None,
            active: 0x0008,
            tripped: 0x0108,
        };
        assert_eq!(status(&r), [0x23, 0x01, 0xFF, 0xFF, 0x08, 0x00, 0x08, 0x01]);
        let b = Build { version: [1, 2], race: true };
        assert_eq!(state(&r, 7, true, true, 3_300, b), [3, 0b1111, 7, 1, 0xE4, 0x0C, 1, 2]);
        assert_eq!(raw([1, 0x0203, 70_000, 0]), [1, 0, 3, 2, 0xFF, 0xFF, 0, 0]);
    }
}
