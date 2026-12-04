//! ADC counts to millivolts.

use crate::config::{DIV_R_BOT_OHM, DIV_R_TOP_OHM, VDDA_MAX_MV, VDDA_MIN_MV};

/// VREFINT_CAL is measured by ST at VDDA = 3.3 V (STM32F072 datasheet).
pub const VREFINT_CAL_VDDA_MV: u32 = 3_300;
pub const ADC_FULL_SCALE: u32 = 4_095;

/// VDDA in mV from a VREFINT reading and the factory calibration value.
/// Returns `None` for a zero reading (VREFINT not enabled or broken).
pub fn vdda_mv(vrefint_raw: u16, vrefint_cal: u16) -> Option<u32> {
    if vrefint_raw == 0 {
        return None;
    }
    Some(VREFINT_CAL_VDDA_MV * u32::from(vrefint_cal) / u32::from(vrefint_raw))
}

pub fn vdda_ok(vdda_mv: Option<u32>) -> bool {
    matches!(vdda_mv, Some(v) if (VDDA_MIN_MV..=VDDA_MAX_MV).contains(&v))
}

/// Sensor-side voltage (at the harness connector) from a raw ADC count.
/// 64-bit so a garbage VDDA (tiny VREFINT reading) cannot overflow.
pub fn sensor_mv(raw: u16, vdda_mv: u32) -> u32 {
    let pin_mv = u64::from(raw) * u64::from(vdda_mv) / u64::from(ADC_FULL_SCALE);
    let mv = pin_mv * u64::from(DIV_R_TOP_OHM + DIV_R_BOT_OHM) / u64::from(DIV_R_BOT_OHM);
    mv.min(u64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdda_from_vrefint() {
        assert_eq!(vdda_mv(1_500, 1_500), Some(3_300));
        assert_eq!(vdda_mv(1_650, 1_500), Some(3_000));
        assert_eq!(vdda_mv(0, 1_500), None);
        assert!(vdda_ok(Some(3_300)));
        assert!(!vdda_ok(Some(2_900)));
        assert!(!vdda_ok(None));
    }

    #[test]
    fn divider_scaling() {
        // 5.0 V sensor -> 3.0 V pin -> 3723 counts at 3.3 V VDDA.
        let mv = sensor_mv(3_723, 3_300);
        assert!((4_990..=5_010).contains(&mv), "{mv}");
        assert_eq!(sensor_mv(0, 3_300), 0);
        // Full scale is about 5.5 V at the connector.
        assert!((5_490..=5_510).contains(&sensor_mv(4_095, 3_300)));
        // VREFINT reading of 1 gives an absurd VDDA; must not overflow.
        let absurd = vdda_mv(1, 1_500).unwrap();
        let _ = sensor_mv(4_095, absurd);
    }

    /// Every raw count at every VDDA in the trusted window: a higher count
    /// never gives a lower voltage. Exhaustive, so a proof for this domain.
    #[test]
    fn sensor_mv_monotonic_exhaustive() {
        for vdda in VDDA_MIN_MV..=VDDA_MAX_MV {
            let mut prev = 0;
            for raw in 0..=ADC_FULL_SCALE as u16 {
                let mv = sensor_mv(raw, vdda);
                assert!(mv >= prev, "raw {raw} vdda {vdda}");
                prev = mv;
            }
        }
    }
}
