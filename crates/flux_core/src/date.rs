use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Lightweight calendar date (`YYYY-MM-DD`) with zero external dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimpleDate {
    year: i32,
    month: u8,
    day: u8,
}

impl SimpleDate {
    /// Creates a validated calendar date.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Returns today's date (UTC).
    pub fn today() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let days = i64::try_from(secs / 86_400).unwrap_or(0);
        Self::from_epoch_days(days)
    }

    /// Year component (e.g. `2026`).
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Month component (`1..=12`).
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Day-of-month component (`1..=31`).
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Converts this date to days since Unix epoch (`1970-01-01`).
    ///
    /// Uses Howard Hinnant's civil-to-days algorithm.
    pub fn to_epoch_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let d = i64::from(self.day);
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Converts days since Unix epoch (`1970-01-01`) to a `SimpleDate`.
    ///
    /// Uses Howard Hinnant's days-to-civil algorithm.
    pub fn from_epoch_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let year = i32::try_from(y + i64::from(m <= 2)).unwrap_or(1970);
        let month = u8::try_from(m).unwrap_or(1);
        let day = u8::try_from(d).unwrap_or(1);
        Self { year, month, day }
    }

    /// Returns a new date shifted by `delta` days.
    #[must_use]
    pub fn add_days(self, delta: i64) -> Self {
        Self::from_epoch_days(self.to_epoch_days().saturating_add(delta))
    }

    /// Returns the signed number of days from `self` to `other` (`other - self`).
    pub fn days_between(self, other: Self) -> i64 {
        other.to_epoch_days() - self.to_epoch_days()
    }

    /// Returns the day of week where `0 = Monday .. 6 = Sunday`.
    pub fn weekday_monday_zero(self) -> u8 {
        // 1970-01-01 was a Thursday (index 3 when Monday = 0).
        let idx = (self.to_epoch_days() + 3).rem_euclid(7);
        u8::try_from(idx).unwrap_or(0)
    }

    /// Returns `true` for Saturday and Sunday.
    pub fn is_weekend(self) -> bool {
        self.weekday_monday_zero() >= 5
    }

    /// Parses an ISO-8601 `YYYY-MM-DD` string.
    pub fn parse_iso(input: &str) -> Option<Self> {
        let mut parts = input.trim().split('-');
        let year: i32 = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(year, month, day)
    }

    /// Formats as `YYYY-MM-DD`.
    pub fn format_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Formats as `MM/DD`.
    pub fn format_short(self) -> String {
        format!("{:02}/{:02}", self.month, self.day)
    }

    /// Returns the first day of this date's month (`YYYY-MM-01`).
    #[must_use]
    pub const fn first_of_month(self) -> Self {
        Self {
            year: self.year,
            month: self.month,
            day: 1,
        }
    }

    /// Returns the number of days in this date's month (`28..=31`).
    pub const fn days_in_month(self) -> u8 {
        days_in_month(self.year, self.month)
    }

    /// Shifts this date by `delta_months`, clamping the day to the target month's length.
    #[must_use]
    pub fn add_months(self, delta_months: i32) -> Self {
        let total = self.year * 12 + i32::from(self.month - 1) + delta_months;
        let year = total.div_euclid(12);
        let month = u8::try_from(total.rem_euclid(12) + 1).unwrap_or(1);
        let max_day = days_in_month(year, month);
        Self {
            year,
            month,
            day: self.day.min(max_day),
        }
    }
}

impl fmt::Display for SimpleDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::SimpleDate;

    #[test]
    fn round_trip_epoch_days_and_arithmetic() -> Result<(), Box<dyn std::error::Error>> {
        let date = SimpleDate::parse_iso("2026-12-14").ok_or("valid date")?;
        assert_eq!(date.format_iso(), "2026-12-14");
        assert_eq!(date.format_short(), "12/14");
        assert_eq!(SimpleDate::from_epoch_days(date.to_epoch_days()), date);
        assert_eq!(date.weekday_monday_zero(), 0); // 2026-12-14 is Monday
        assert!(!date.is_weekend());
        assert!(date.add_days(5).is_weekend()); // Saturday

        let leap = SimpleDate::parse_iso("2024-02-28").ok_or("valid leap date")?;
        assert_eq!(leap.add_days(1).format_iso(), "2024-02-29");
        assert_eq!(leap.days_between(leap.add_days(10)), 10);
        assert!(SimpleDate::parse_iso("2025-02-29").is_none());

        let jan31 = SimpleDate::parse_iso("2026-01-31").ok_or("valid jan31")?;
        assert_eq!(jan31.add_months(1).format_iso(), "2026-02-28");
        assert_eq!(jan31.add_months(-1).format_iso(), "2025-12-31");
        assert_eq!(jan31.first_of_month().format_iso(), "2026-01-01");
        assert_eq!(jan31.days_in_month(), 31);
        Ok(())
    }
}
