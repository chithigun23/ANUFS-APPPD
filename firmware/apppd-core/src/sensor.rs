//! Sensor voltage to travel, and pair agreement.

/// Calibration of one analogue position sensor, in sensor-side millivolts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorCal {
    /// Voltage at 0 % travel.
    pub zero_mv: u32,
    /// Voltage at 100 % travel. May be below `zero_mv` (falling sensor).
    pub full_mv: u32,
    /// Lowest valid voltage. Below this the sensor or its wiring has failed.
    pub min_mv: u32,
    /// Highest valid voltage.
    pub max_mv: u32,
}

impl SensorCal {
    /// Travel in permille (0..=1000), or `None` if the voltage is outside the
    /// valid band (open circuit, short, or sensor failure).
    pub fn travel(&self, mv: u32) -> Option<u16> {
        if mv < self.min_mv || mv > self.max_mv {
            return None;
        }
        let num = (mv as i64 - self.zero_mv as i64) * 1_000;
        let den = self.full_mv as i64 - self.zero_mv as i64;
        if den == 0 {
            return None;
        }
        Some((num / den).clamp(0, 1_000) as u16)
    }
}

/// Result of comparing two redundant sensors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// Mean travel when both are valid and agree.
    pub value: Option<u16>,
    /// The larger of the two travels when both are valid, agreeing or not.
    /// Use this for "closed" / "released" decisions, never the mean.
    pub max: Option<u16>,
    pub a_out_of_range: bool,
    pub b_out_of_range: bool,
    /// Both valid but more than `tolerance` apart.
    pub disagree: bool,
}

impl Pair {
    pub fn implausible(&self) -> bool {
        self.a_out_of_range || self.b_out_of_range || self.disagree
    }
}

pub fn pair(a: Option<u16>, b: Option<u16>, tolerance: u16) -> Pair {
    let mut p = Pair { value: None, max: None, a_out_of_range: a.is_none(), b_out_of_range: b.is_none(), disagree: false };
    if let (Some(x), Some(y)) = (a, b) {
        p.max = Some(x.max(y));
        if x.abs_diff(y) > tolerance {
            p.disagree = true;
        } else {
            // Widened: `x + y` overflows u16 for travels above 32767 (found
            // by Kani; travels are 0..=1000 in practice).
            p.value = Some(((u32::from(x) + u32::from(y)) / 2) as u16);
        }
    }
    p
}

/// Piecewise-linear lookup in an ascending `(x, y)` table, clamped at the ends.
pub fn interpolate(table: &[(u16, u16)], x: u16) -> u16 {
    let (first, last) = match (table.first(), table.last()) {
        (Some(f), Some(l)) => (*f, *l),
        _ => return x,
    };
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for w in table.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x >= x0 && x <= x1 {
            // 64-bit: (y1 - y0) * (x - x0) can reach 65535^2, past i32::MAX.
            // `span` is never 0 here (proved by Kani, `interpolate_*`).
            let span = i64::from(x1) - i64::from(x0);
            let y = i64::from(y0) + (i64::from(y1) - i64::from(y0)) * (i64::from(x) - i64::from(x0)) / span;
            return y as u16;
        }
    }
    last.1
}

#[cfg(test)]
mod tests {
    use super::*;

    const RISING: SensorCal = SensorCal { zero_mv: 1_000, full_mv: 4_000, min_mv: 500, max_mv: 4_500 };
    const FALLING: SensorCal = SensorCal { zero_mv: 4_000, full_mv: 1_000, min_mv: 500, max_mv: 4_500 };

    #[test]
    fn travel_rising_and_falling() {
        assert_eq!(RISING.travel(1_000), Some(0));
        assert_eq!(RISING.travel(2_500), Some(500));
        assert_eq!(RISING.travel(4_000), Some(1_000));
        assert_eq!(FALLING.travel(4_000), Some(0));
        assert_eq!(FALLING.travel(1_000), Some(1_000));
        // Inside the band but past the end points clamps.
        assert_eq!(RISING.travel(700), Some(0));
        assert_eq!(RISING.travel(4_300), Some(1_000));
    }

    #[test]
    fn out_of_band_is_failure() {
        assert_eq!(RISING.travel(0), None); // open circuit via pull-down
        assert_eq!(RISING.travel(499), None);
        assert_eq!(RISING.travel(4_501), None); // short to supply
    }

    #[test]
    fn pair_agreement() {
        assert_eq!(pair(Some(400), Some(500), 100).value, Some(450));
        assert_eq!(pair(Some(400), Some(500), 100).max, Some(500));
        assert_eq!(pair(Some(400), Some(900), 100).max, Some(900));
        assert_eq!(pair(None, Some(900), 100).max, None);
        assert!(!pair(Some(400), Some(500), 100).implausible());
        let p = pair(Some(400), Some(501), 100);
        assert!(p.disagree && p.value.is_none());
        let p = pair(None, Some(500), 100);
        assert!(p.a_out_of_range && p.implausible() && p.value.is_none());
    }

    /// Every 3-point table with coordinates 0..=6, in any order (duplicates
    /// and descending included), at every x 0..=7: never panics, and for
    /// ascending tables the result stays within the table's y range.
    #[test]
    fn interpolation_exhaustive_small_tables() {
        let r = 0..=6u16;
        for x0 in r.clone() { for y0 in r.clone() { for x1 in r.clone() {
        for y1 in r.clone() { for x2 in r.clone() { for y2 in r.clone() {
            let t = [(x0, y0), (x1, y1), (x2, y2)];
            for n in 0..=3 {
                let table = &t[..n];
                for x in 0..=7 {
                    let y = interpolate(table, x);
                    if n > 0 && table.windows(2).all(|w| w[0].0 < w[1].0) {
                        let lo = table.iter().map(|e| e.1).min().unwrap();
                        let hi = table.iter().map(|e| e.1).max().unwrap();
                        assert!(y >= lo && y <= hi, "{table:?} {x}");
                    }
                }
            }
        }}}}}}
    }

    #[test]
    fn interpolation() {
        let t = [(0, 0), (500, 200), (1_000, 1_000)];
        assert_eq!(interpolate(&t, 0), 0);
        assert_eq!(interpolate(&t, 250), 100);
        assert_eq!(interpolate(&t, 500), 200);
        assert_eq!(interpolate(&t, 750), 600);
        assert_eq!(interpolate(&t, 1_000), 1_000);
        assert_eq!(interpolate(&[(100, 50), (900, 950)], 0), 50);
        assert_eq!(interpolate(&[(100, 50), (900, 950)], 1_000), 950);
    }
}
