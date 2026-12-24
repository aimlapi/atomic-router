//! Spend budget period math (`[limits] budget_usd` / `budget_period`, D141).

use std::fmt;
use std::str::FromStr;

/// The budget window: UTC calendar day, UTC calendar month, or every retained record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetPeriod {
    Day,
    Month,
    Total,
}

impl BudgetPeriod {
    pub const ALL: [BudgetPeriod; 3] =
        [BudgetPeriod::Day, BudgetPeriod::Month, BudgetPeriod::Total];

    pub const fn as_str(self) -> &'static str {
        match self {
            BudgetPeriod::Day => "day",
            BudgetPeriod::Month => "month",
            BudgetPeriod::Total => "total",
        }
    }
}

impl fmt::Display for BudgetPeriod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BudgetPeriod {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|period| period.as_str() == value)
            .ok_or_else(|| {
                format!("unknown budget period: {value:?} (expected day, month or total)")
            })
    }
}

const DAY_MS: i64 = 86_400_000;

/// Start of the period containing `now_ms` in unix milliseconds: the current UTC calendar
/// day, the current UTC calendar month, or `0` for [`BudgetPeriod::Total`].
pub fn window_start_ms(period: BudgetPeriod, now_ms: i64) -> i64 {
    match period {
        BudgetPeriod::Day => now_ms.div_euclid(DAY_MS) * DAY_MS,
        BudgetPeriod::Month => {
            let (year, month, _) = civil_from_days(now_ms.div_euclid(DAY_MS));
            days_from_civil(year, month, 1) * DAY_MS
        }
        BudgetPeriod::Total => 0,
    }
}

/// Days since 1970-01-01 from a proleptic Gregorian civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u64;
    let month_prime = if month > 2 { month - 3 } else { month + 9 } as u64;
    let day_of_year = (153 * month_prime + 2) / 5 + day as u64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era as i64 - 719_468
}

/// Proleptic Gregorian civil date `(year, month, day)` from days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_round_trip() {
        for period in BudgetPeriod::ALL {
            assert_eq!(period.as_str().parse::<BudgetPeriod>().unwrap(), period);
        }
        assert!("week".parse::<BudgetPeriod>().is_err());
    }

    #[test]
    fn day_boundary_is_utc_midnight() {
        // 2026-12-24T12:34:56Z = 1_798_110_896_000 ms.
        let now = 1_798_110_896_000;
        assert_eq!(window_start_ms(BudgetPeriod::Day, now), 1_798_070_400_000);
        // Exactly midnight is its own start.
        assert_eq!(
            window_start_ms(BudgetPeriod::Day, 1_798_070_400_000),
            1_798_070_400_000
        );
        // 1 ms before midnight stays in the previous day.
        assert_eq!(
            window_start_ms(BudgetPeriod::Day, 1_798_070_399_999),
            1_798_070_400_000 - DAY_MS
        );
    }

    #[test]
    fn month_boundary_is_utc_first() {
        // 2026-12-24T00:00:00Z -> 2026-12-01T00:00:00Z.
        let dec24 = 1_798_070_400_000;
        assert_eq!(
            window_start_ms(BudgetPeriod::Month, dec24),
            1_796_083_200_000
        );
        // 2026-01-15T00:00:00Z -> 2026-01-01T00:00:00Z.
        let jan15 = days_from_civil(2026, 1, 15) * DAY_MS;
        assert_eq!(
            window_start_ms(BudgetPeriod::Month, jan15),
            days_from_civil(2026, 1, 1) * DAY_MS
        );
        // Leap day 2024-02-29 belongs to February 2024.
        let leap = days_from_civil(2024, 2, 29) * DAY_MS;
        assert_eq!(
            window_start_ms(BudgetPeriod::Month, leap),
            days_from_civil(2024, 2, 1) * DAY_MS
        );
        // Epoch and pre-epoch.
        assert_eq!(window_start_ms(BudgetPeriod::Month, 0), 0);
        assert_eq!(
            window_start_ms(BudgetPeriod::Month, -1),
            days_from_civil(1969, 12, 1) * DAY_MS
        );
    }

    #[test]
    fn total_starts_at_zero() {
        assert_eq!(window_start_ms(BudgetPeriod::Total, 1_798_110_896_000), 0);
    }
}
