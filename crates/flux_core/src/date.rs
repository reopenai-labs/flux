use std::fmt;

/// Lightweight calendar date (`YYYY-MM-DD`) in the system's local timezone.
///
/// Date ranges in Flux are inclusive on both ends: a start date is the day work
/// begins and an end date is the day work finishes, so `[d, d]` is one day and
/// `days_between(start, end) + 1` is the inclusive day count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Smallest supported year (inclusive).
    pub const MIN_YEAR: i32 = -9999;
    /// Largest supported year (inclusive).
    pub const MAX_YEAR: i32 = 9999;

    /// Creates a validated calendar date.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(Self::MIN_YEAR..=Self::MAX_YEAR).contains(&year) {
            return None;
        }
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Returns today's date in the system's local timezone.
    pub fn today() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| i64::try_from(duration.as_secs()).unwrap_or(0));
        local_date_from_timestamp(now)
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

    /// Converts days since Unix epoch (`1970-01-01`) to a `CivilDate`.
    ///
    /// Uses Howard Hinnant's days-to-civil algorithm.
    pub fn from_epoch_days(days: i64) -> Self {
        let min_days = Self {
            year: Self::MIN_YEAR,
            month: 1,
            day: 1,
        }
        .to_epoch_days();
        let max_days = Self {
            year: Self::MAX_YEAR,
            month: 12,
            day: 31,
        }
        .to_epoch_days();
        let days = days.clamp(min_days, max_days);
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

    /// Returns the number of workdays (Monday–Friday) in `[self, other]`, inclusive.
    ///
    /// Weekends are excluded; no public-holiday calendar is applied. Returns `0`
    /// when `other < self`.
    pub fn workdays_inclusive(self, other: Self) -> i64 {
        let start = self.to_epoch_days();
        let end = other.to_epoch_days();
        if end < start {
            return 0;
        }
        let total = end - start + 1;
        let full_weeks = total / 7;
        let remainder = total % 7;
        let start_weekday = i64::from(self.weekday_monday_zero());
        let mut count = full_weeks * 5;
        for offset in 0..remainder {
            if (start_weekday + offset) % 7 < 5 {
                count += 1;
            }
        }
        count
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
        let total = i64::from(self.year) * 12 + i64::from(self.month - 1) + i64::from(delta_months);
        let min_total = i64::from(Self::MIN_YEAR) * 12;
        let max_total = i64::from(Self::MAX_YEAR) * 12 + 11;
        let total = total.clamp(min_total, max_total);
        let year = i32::try_from(total.div_euclid(12)).unwrap_or(1970);
        let month = u8::try_from(total.rem_euclid(12) + 1).unwrap_or(1);
        let max_day = days_in_month(year, month);
        Self {
            year,
            month,
            day: self.day.min(max_day),
        }
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn civil_from_jiff(date: jiff::civil::Date) -> CivilDate {
    let year = i32::from(date.year());
    let month = u8::try_from(date.month()).unwrap_or(1);
    let day = u8::try_from(date.day()).unwrap_or(1);
    CivilDate::new(year, month, day).unwrap_or_else(|| CivilDate::from_epoch_days(0))
}

fn system_time_zone() -> &'static jiff::tz::TimeZone {
    static TZ: std::sync::OnceLock<jiff::tz::TimeZone> = std::sync::OnceLock::new();
    TZ.get_or_init(jiff::tz::TimeZone::system)
}

fn local_offset_seconds_in_tz(unix_timestamp: i64, tz: &jiff::tz::TimeZone) -> i64 {
    jiff::Timestamp::from_second(unix_timestamp)
        .map_or(0, |timestamp| i64::from(tz.to_offset(timestamp).seconds()))
}

fn local_date_from_timestamp_in_tz(seconds: i64, tz: &jiff::tz::TimeZone) -> CivilDate {
    jiff::Timestamp::from_second(seconds).map_or_else(
        |_| CivilDate::from_epoch_days(0),
        |timestamp| civil_from_jiff(tz.to_datetime(timestamp).date()),
    )
}

/// Local UTC offset in seconds at the given Unix timestamp.
pub fn local_offset_seconds(unix_timestamp: i64) -> i64 {
    local_offset_seconds_in_tz(unix_timestamp, system_time_zone())
}

/// Converts a Unix timestamp (seconds) to the local calendar date containing it.
pub(crate) fn local_date_from_timestamp(seconds: i64) -> CivilDate {
    local_date_from_timestamp_in_tz(seconds, system_time_zone())
}

/// Converts a Unix timestamp to its local calendar date and seconds-of-day.
pub fn local_date_time_from_unix(seconds: i64) -> (CivilDate, u32) {
    let offset = local_offset_seconds_in_tz(seconds, system_time_zone());
    let local = seconds.saturating_add(offset);
    let date = CivilDate::from_epoch_days(local.div_euclid(86_400));
    let seconds_of_day = u32::try_from(local.rem_euclid(86_400)).unwrap_or(0);
    (date, seconds_of_day)
}

/// Returns a Unix timestamp at the start of `date` in the local timezone.
pub(crate) fn local_day_start_timestamp(date: CivilDate) -> i64 {
    let base = date.to_epoch_days().saturating_mul(86_400);
    let tz = system_time_zone();
    // The local date is monotonic in the timestamp; search a two-day margin around
    // UTC midnight for the first instant whose local date is `date`. Binary search
    // handles arbitrary offsets including 30-minute DST transitions.
    let mut lo = base.saturating_sub(2 * 86_400);
    let mut hi = base.saturating_add(2 * 86_400);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let mid_date = local_date_from_timestamp_in_tz(mid, tz);
        if mid_date < date {
            lo = mid.saturating_add(1);
        } else {
            hi = mid;
        }
    }
    lo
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
    use super::CivilDate;

    #[test]
    fn round_trip_epoch_days_and_arithmetic() -> Result<(), Box<dyn std::error::Error>> {
        let date = CivilDate::parse_iso("2026-12-14").ok_or("valid date")?;
        assert_eq!(date.format_iso(), "2026-12-14");
        assert_eq!(date.format_short(), "12/14");
        assert_eq!(CivilDate::from_epoch_days(date.to_epoch_days()), date);
        assert_eq!(date.weekday_monday_zero(), 0); // 2026-12-14 is Monday
        assert!(!date.is_weekend());
        assert!(date.add_days(5).is_weekend()); // Saturday

        let leap = CivilDate::parse_iso("2024-02-28").ok_or("valid leap date")?;
        assert_eq!(leap.add_days(1).format_iso(), "2024-02-29");
        assert_eq!(leap.days_between(leap.add_days(10)), 10);

        // 2026-12-18 is Friday, 2026-12-21 is Monday.
        let friday = CivilDate::parse_iso("2026-12-18").ok_or("valid friday")?;
        let monday = CivilDate::parse_iso("2026-12-21").ok_or("valid monday")?;
        assert_eq!(friday.workdays_inclusive(monday), 2);
        assert_eq!(friday.add_days(1).workdays_inclusive(friday.add_days(2)), 0);
        assert_eq!(monday.workdays_inclusive(friday), 0);
        assert!(CivilDate::parse_iso("2025-02-29").is_none());

        let jan31 = CivilDate::parse_iso("2026-01-31").ok_or("valid jan31")?;
        assert_eq!(jan31.add_months(1).format_iso(), "2026-02-28");
        assert_eq!(jan31.add_months(-1).format_iso(), "2025-12-31");
        assert_eq!(jan31.first_of_month().format_iso(), "2026-01-01");
        assert_eq!(jan31.days_in_month(), 31);
        Ok(())
    }

    #[test]
    fn local_day_boundaries_cover_the_whole_local_calendar_day()
    -> Result<(), Box<dyn std::error::Error>> {
        let date = CivilDate::parse_iso("2026-07-15").ok_or("valid date")?;
        let start = super::local_day_start_timestamp(date);
        let next_start = super::local_day_start_timestamp(date.add_days(1));
        assert!(next_start > start);
        assert_eq!(super::local_date_from_timestamp(start), date);
        assert_eq!(super::local_date_from_timestamp(next_start - 1), date);
        assert_eq!(
            super::local_date_from_timestamp(next_start),
            date.add_days(1)
        );
        Ok(())
    }

    #[test]
    fn rejects_extreme_years_and_clamps_month_arithmetic() -> Result<(), Box<dyn std::error::Error>>
    {
        assert!(CivilDate::parse_iso("999999999-01-01").is_none());
        let max = CivilDate::parse_iso("9999-12-31").ok_or("valid max date")?;
        assert_eq!(max.add_months(i32::MAX).year(), CivilDate::MAX_YEAR);
        assert_eq!(max.add_months(i32::MAX).month(), 12);
        assert_eq!(max.add_months(1).format_iso(), "9999-12-31");
        let min = CivilDate::new(CivilDate::MIN_YEAR, 1, 1).ok_or("valid min date")?;
        assert_eq!(min.add_months(i32::MIN).year(), CivilDate::MIN_YEAR);
        assert_eq!(min.add_months(i32::MIN).month(), 1);
        assert_eq!(min.add_months(-1).year(), CivilDate::MIN_YEAR);
        assert_eq!(min.add_months(-1).month(), 1);
        // from_epoch_days clamps far-out values instead of overflowing.
        assert!(CivilDate::from_epoch_days(i64::MAX).year() <= CivilDate::MAX_YEAR);
        assert!(CivilDate::from_epoch_days(i64::MIN).year() >= CivilDate::MIN_YEAR);
        Ok(())
    }
}
