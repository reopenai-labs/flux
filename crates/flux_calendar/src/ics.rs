use std::collections::{HashMap, HashSet};

use flux_core::SimpleDate;

use crate::CalendarError;

/// One expanded calendar event occurrence (inclusive date range).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarOccurrence {
    pub uid: String,
    pub summary: String,
    pub start: SimpleDate,
    /// Inclusive end date (always `>= start`).
    pub end: SimpleDate,
    /// Vendor-specific day marker (e.g. Apple's `WORK-HOLIDAY` / `ALTERNATE-WORKDAY`).
    pub special_day: Option<String>,
}

/// Parses an iCalendar document and expands all event recurrences overlapping
/// the `[window_start, window_end]` date window.
pub fn parse_ics(
    text: &str,
    window_start: SimpleDate,
    window_end: SimpleDate,
) -> Result<Vec<CalendarOccurrence>, CalendarError> {
    if window_end < window_start {
        return Ok(Vec::new());
    }
    let events = parse_events(text);
    let mut master_summaries: HashMap<String, String> = HashMap::new();
    let mut overrides: HashMap<(String, i64), RawEvent> = HashMap::new();
    let mut cancelled_overrides: HashSet<(String, i64)> = HashSet::new();
    for event in &events {
        if let Some(recurrence_id) = event.recurrence_id {
            let key = (event.uid.clone(), recurrence_id.to_epoch_days());
            if event.cancelled {
                overrides.remove(&key);
                cancelled_overrides.insert(key);
            } else {
                overrides.insert(key, event.clone());
            }
        } else {
            master_summaries
                .entry(event.uid.clone())
                .or_insert_with(|| event.summary.clone());
        }
    }

    let mut occurrences = Vec::new();
    for event in &events {
        if event.recurrence_id.is_some() || event.cancelled {
            continue;
        }
        let accept_start = window_start.add_days(-event.end_offset);
        let mut starts = expand_event_dates(event, accept_start, window_end);
        starts.sort_unstable();
        starts.dedup();
        for start in starts {
            if event.exdates.contains(&start) {
                continue;
            }
            let key = (event.uid.clone(), start.to_epoch_days());
            if overrides.contains_key(&key) || cancelled_overrides.contains(&key) {
                continue;
            }
            let end = start.add_days(event.end_offset);
            if end < window_start || start > window_end {
                continue;
            }
            occurrences.push(CalendarOccurrence {
                uid: event.uid.clone(),
                summary: event.summary.clone(),
                start,
                end,
                special_day: event.special_day.clone(),
            });
        }
    }

    for ((uid, _original_day), event) in &overrides {
        let start = event.dtstart;
        let end = start.add_days(event.end_offset);
        if end < window_start || start > window_end {
            continue;
        }
        let summary = if event.summary.trim().is_empty() {
            master_summaries
                .get(uid)
                .cloned()
                .unwrap_or_else(|| "未命名日程".to_string())
        } else {
            event.summary.clone()
        };
        occurrences.push(CalendarOccurrence {
            uid: uid.clone(),
            summary,
            start,
            end,
            special_day: event.special_day.clone(),
        });
    }

    occurrences
        .sort_by_key(|occurrence| (occurrence.start, occurrence.end, occurrence.summary.clone()));
    Ok(occurrences)
}

#[derive(Debug, Clone)]
struct RawEvent {
    uid: String,
    summary: String,
    dtstart: SimpleDate,
    /// Inclusive end offset in days from `dtstart`.
    end_offset: i64,
    rrule: Option<RRule>,
    exdates: Vec<SimpleDate>,
    rdates: Vec<SimpleDate>,
    recurrence_id: Option<SimpleDate>,
    cancelled: bool,
    special_day: Option<String>,
}

type Prop = (String, HashMap<String, String>, String);

fn parse_events(text: &str) -> Vec<RawEvent> {
    let lines = unfold_lines(text);
    let mut events = Vec::new();
    let mut in_event = false;
    let mut block: Vec<Prop> = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            block.clear();
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event && let Some(event) = raw_event_from_block(&block) {
                events.push(event);
            }
            in_event = false;
            block.clear();
            continue;
        }
        if in_event {
            block.push(parse_property(&line));
        }
    }
    events
}

fn unfold_lines(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for raw in normalized.split('\n') {
        if let Some(rest) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
            }
        } else if !raw.is_empty() {
            lines.push(raw.to_string());
        }
    }
    lines
}

fn parse_property(line: &str) -> Prop {
    let (left, raw_value) = line.split_once(':').unwrap_or((line, ""));
    let mut parts = left.split(';');
    let name = parts.next().unwrap_or("").trim().to_ascii_uppercase();
    let mut params = HashMap::new();
    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            params.insert(
                key.trim().to_ascii_uppercase(),
                value.trim().trim_matches('"').to_ascii_uppercase(),
            );
        }
    }
    (name, params, unescape_text(raw_value.trim()))
}

fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn raw_event_from_block(block: &[Prop]) -> Option<RawEvent> {
    let mut uid = String::new();
    let mut summary = String::new();
    let mut dtstart_value: Option<(String, HashMap<String, String>)> = None;
    let mut dtend_value: Option<(String, HashMap<String, String>)> = None;
    let mut rrule_raw: Option<String> = None;
    let mut exdates = Vec::new();
    let mut rdates = Vec::new();
    let mut recurrence_id = None;
    let mut cancelled = false;
    let mut special_day: Option<String> = None;
    let mut duration_days: Option<i64> = None;

    for (name, params, value) in block {
        match name.as_str() {
            "UID" => uid.clone_from(value),
            "SUMMARY" => summary.clone_from(value),
            "DTSTART" => dtstart_value = Some((value.clone(), params.clone())),
            "DTEND" => dtend_value = Some((value.clone(), params.clone())),
            "RRULE" => rrule_raw = Some(value.clone()),
            "EXDATE" => {
                for token in value.split(',') {
                    if let Some(date) = parse_date_token(token) {
                        exdates.push(date);
                    }
                }
            }
            "RDATE" => {
                for token in value.split(',') {
                    if let Some(date) = parse_date_token(token) {
                        rdates.push(date);
                    }
                }
            }
            "RECURRENCE-ID" => recurrence_id = parse_date_token(value),
            "STATUS" => cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            "DURATION" => duration_days = parse_duration_days(value),
            "X-APPLE-SPECIAL-DAY" => {
                special_day = Some(value.trim().to_ascii_uppercase());
            }
            _ => {}
        }
    }

    let (start_value, start_params) = dtstart_value?;
    let dtstart = parse_date_token(&start_value)?;
    let end_offset = if let Some((end_value, end_params)) = dtend_value {
        if let Some(end_date) = parse_date_token(&end_value) {
            let diff = dtstart.days_between(end_date);
            if diff <= 0 {
                0
            } else {
                let exclusive = is_exclusive_end(&end_value, &end_params);
                if exclusive { diff - 1 } else { diff }
            }
        } else {
            0
        }
    } else if let Some(days) = duration_days {
        (days - 1).max(0)
    } else {
        0
    };
    let _ = start_params;
    if uid.trim().is_empty() {
        uid = format!(
            "flux-{}-{}-{}",
            dtstart.to_epoch_days(),
            summary.trim(),
            block.len()
        );
    }
    Some(RawEvent {
        uid: uid.trim().to_string(),
        summary: summary.trim().to_string(),
        dtstart,
        end_offset,
        rrule: rrule_raw.as_deref().and_then(parse_rrule),
        exdates,
        rdates,
        recurrence_id,
        cancelled,
        special_day,
    })
}

fn parse_date_token(value: &str) -> Option<SimpleDate> {
    let trimmed = value.trim();
    let date_part = trimmed.split('T').next()?;
    if date_part.len() != 8 {
        return None;
    }
    let year: i32 = date_part.get(0..4)?.parse().ok()?;
    let month: u8 = date_part.get(4..6)?.parse().ok()?;
    let day: u8 = date_part.get(6..8)?.parse().ok()?;
    SimpleDate::new(year, month, day)
}

fn is_exclusive_end(value: &str, params: &HashMap<String, String>) -> bool {
    if params.get("VALUE").is_some_and(|value| value == "DATE") {
        return true;
    }
    let Some((_, time)) = value.split_once('T') else {
        return true;
    };
    let digits: String = time.chars().take_while(char::is_ascii_digit).collect();
    digits.is_empty() || digits == "000000"
}

fn parse_duration_days(value: &str) -> Option<i64> {
    let trimmed = value.trim().to_ascii_uppercase();
    let rest = trimmed.strip_prefix('P')?;
    let days_part = rest.split('T').next().unwrap_or(rest);
    let number: String = days_part.chars().filter(char::is_ascii_digit).collect();
    if days_part.contains('D') {
        number.parse().ok().map(|days: i64| days.max(1))
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy)]
struct ByDay {
    ordinal: Option<i32>,
    weekday: u8,
}

#[derive(Debug, Clone)]
struct RRule {
    freq: Freq,
    interval: i64,
    count: Option<i64>,
    until: Option<SimpleDate>,
    by_month: Vec<u8>,
    by_month_day: Vec<i32>,
    by_day: Vec<ByDay>,
}

fn parse_rrule(raw: &str) -> Option<RRule> {
    let mut freq = None;
    let mut interval = 1_i64;
    let mut count = None;
    let mut until = None;
    let mut by_month = Vec::new();
    let mut by_month_day = Vec::new();
    let mut by_day = Vec::new();
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_uppercase();
        let value = value.trim().to_ascii_uppercase();
        match key.as_str() {
            "FREQ" => {
                freq = match value.as_str() {
                    "DAILY" => Some(Freq::Daily),
                    "WEEKLY" => Some(Freq::Weekly),
                    "MONTHLY" => Some(Freq::Monthly),
                    "YEARLY" => Some(Freq::Yearly),
                    _ => None,
                };
            }
            "INTERVAL" => interval = value.parse().ok().map_or(1, |v: i64| v.max(1)),
            "COUNT" => count = value.parse().ok(),
            "UNTIL" => until = parse_date_token(&value),
            "BYMONTH" => {
                for token in value.split(',') {
                    if let Ok(month) = token.parse::<u8>()
                        && (1..=12).contains(&month)
                    {
                        by_month.push(month);
                    }
                }
            }
            "BYMONTHDAY" => {
                for token in value.split(',') {
                    if let Ok(day) = token.parse::<i32>()
                        && day != 0
                        && (-31..=31).contains(&day)
                    {
                        by_month_day.push(day);
                    }
                }
            }
            "BYDAY" => {
                for token in value.split(',') {
                    if let Some(parsed) = parse_by_day(token.trim()) {
                        by_day.push(parsed);
                    }
                }
            }
            _ => {}
        }
    }
    Some(RRule {
        freq: freq?,
        interval,
        count,
        until,
        by_month,
        by_month_day,
        by_day,
    })
}

fn parse_by_day(token: &str) -> Option<ByDay> {
    if token.len() < 2 {
        return None;
    }
    let weekday_part = &token[token.len() - 2..];
    let weekday = match weekday_part {
        "MO" => 0,
        "TU" => 1,
        "WE" => 2,
        "TH" => 3,
        "FR" => 4,
        "SA" => 5,
        "SU" => 6,
        _ => return None,
    };
    let prefix = &token[..token.len() - 2];
    let ordinal = if prefix.is_empty() {
        None
    } else {
        Some(prefix.parse::<i32>().ok()?)
    };
    Some(ByDay { ordinal, weekday })
}

fn expand_event_dates(
    event: &RawEvent,
    accept_start: SimpleDate,
    accept_end: SimpleDate,
) -> Vec<SimpleDate> {
    let mut dates = if let Some(rule) = &event.rrule {
        expand_rrule(rule, event.dtstart, accept_start, accept_end)
    } else if event.dtstart <= accept_end && event.dtstart >= accept_start {
        vec![event.dtstart]
    } else {
        Vec::new()
    };
    for rdate in &event.rdates {
        if (accept_start..=accept_end).contains(rdate) {
            dates.push(*rdate);
        }
    }
    dates
}

fn expand_rrule(
    rule: &RRule,
    dtstart: SimpleDate,
    accept_start: SimpleDate,
    accept_end: SimpleDate,
) -> Vec<SimpleDate> {
    let max_generated = rule.count.unwrap_or(100_000).clamp(1, 100_000);
    if accept_end < dtstart {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut generated = 0_i64;

    // Advances the recurrence cursor: returns `true` when expansion must stop.
    let consider =
        |candidate: SimpleDate, generated: &mut i64, out: &mut Vec<SimpleDate>| -> bool {
            if candidate < dtstart {
                return false;
            }
            if let Some(until) = rule.until
                && candidate > until
            {
                return true;
            }
            if candidate > accept_end {
                return true;
            }
            *generated += 1;
            if candidate >= accept_start {
                out.push(candidate);
            }
            if let Some(count) = rule.count
                && *generated >= count
            {
                return true;
            }
            *generated >= max_generated
        };

    match rule.freq {
        Freq::Daily => {
            let mut cursor = dtstart;
            let mut iterations = 0_i64;
            while iterations < 100_000 {
                if cursor > accept_end {
                    break;
                }
                if daily_matches(rule, cursor) && consider(cursor, &mut generated, &mut out) {
                    break;
                }
                cursor = cursor.add_days(rule.interval);
                iterations += 1;
            }
        }
        Freq::Weekly => {
            let mut weekdays: Vec<u8> = rule.by_day.iter().map(|item| item.weekday).collect();
            if weekdays.is_empty() {
                weekdays.push(dtstart.weekday_monday_zero());
            }
            weekdays.sort_unstable();
            weekdays.dedup();
            let week_start = dtstart.add_days(-i64::from(dtstart.weekday_monday_zero()));
            let mut week = 0_i64;
            while week < 20_000 {
                let period_start =
                    week_start.add_days(week.saturating_mul(7).saturating_mul(rule.interval));
                if period_start > accept_end {
                    break;
                }
                for &weekday in &weekdays {
                    let candidate = period_start.add_days(i64::from(weekday));
                    if !rule.by_month.is_empty() && !rule.by_month.contains(&candidate.month()) {
                        continue;
                    }
                    if consider(candidate, &mut generated, &mut out) {
                        return out;
                    }
                }
                week += 1;
            }
        }
        Freq::Monthly => {
            let mut cursor = dtstart.first_of_month();
            let mut iterations = 0_i64;
            while iterations < 12_000 {
                if cursor > accept_end {
                    break;
                }
                if rule.by_month.is_empty() || rule.by_month.contains(&cursor.month()) {
                    let candidates = month_candidates(rule, cursor, Some(dtstart.day()));
                    for candidate in candidates {
                        if consider(candidate, &mut generated, &mut out) {
                            return out;
                        }
                    }
                }
                cursor = cursor.add_months(i32::try_from(rule.interval).unwrap_or(i32::MAX));
                iterations += 1;
            }
        }
        Freq::Yearly => {
            if rule.by_month.is_empty() && !rule.by_day.is_empty() {
                // Yearly ordinal weekday without BYMONTH (e.g. Thanksgiving-style rules
                // normally include BYMONTH; this covers rare year-wide BYDAY forms).
                let mut year = dtstart.year();
                let max_year = accept_end.year().saturating_add(1);
                while year <= max_year {
                    let mut candidates = Vec::new();
                    for by_day in &rule.by_day {
                        if let Some(ordinal) = by_day.ordinal {
                            if let Some(date) = nth_weekday_of_year(year, by_day.weekday, ordinal) {
                                candidates.push(date);
                            }
                        } else if let Some(year_start) = SimpleDate::new(year, 1, 1) {
                            for offset in 0..366 {
                                let date = year_start.add_days(offset);
                                if date.year() != year {
                                    break;
                                }
                                if date.weekday_monday_zero() == by_day.weekday {
                                    candidates.push(date);
                                }
                            }
                        }
                    }
                    candidates.sort_unstable();
                    for candidate in candidates {
                        if consider(candidate, &mut generated, &mut out) {
                            return out;
                        }
                    }
                    year = year.saturating_add(i32::try_from(rule.interval).unwrap_or(1));
                }
            } else {
                let months: Vec<u8> = if rule.by_month.is_empty() {
                    vec![dtstart.month()]
                } else {
                    rule.by_month.clone()
                };
                let mut year = dtstart.year();
                let max_year = accept_end.year().saturating_add(1);
                while year <= max_year {
                    for &month in &months {
                        let Some(month_start) = SimpleDate::new(year, month, 1) else {
                            continue;
                        };
                        let candidates = month_candidates(rule, month_start, Some(dtstart.day()));
                        for candidate in candidates {
                            if consider(candidate, &mut generated, &mut out) {
                                return out;
                            }
                        }
                    }
                    year = year.saturating_add(i32::try_from(rule.interval).unwrap_or(1));
                }
            }
        }
    }
    out
}

fn daily_matches(rule: &RRule, date: SimpleDate) -> bool {
    if !rule.by_month.is_empty() && !rule.by_month.contains(&date.month()) {
        return false;
    }
    if !rule.by_month_day.is_empty() && !matches_month_day(&rule.by_month_day, date) {
        return false;
    }
    if !rule.by_day.is_empty()
        && !rule
            .by_day
            .iter()
            .any(|item| item.weekday == date.weekday_monday_zero())
    {
        return false;
    }
    true
}

fn matches_month_day(by_month_day: &[i32], date: SimpleDate) -> bool {
    let days_in_month = i64::from(date.days_in_month());
    by_month_day.iter().any(|&day| {
        let resolved = if day > 0 {
            i64::from(day)
        } else {
            days_in_month + 1 + i64::from(day)
        };
        resolved == i64::from(date.day())
    })
}

fn month_candidates(
    rule: &RRule,
    month_start: SimpleDate,
    default_day: Option<u8>,
) -> Vec<SimpleDate> {
    let year = month_start.year();
    let month = month_start.month();
    let days_in_month = month_start.days_in_month();
    let mut dates = Vec::new();
    if !rule.by_month_day.is_empty() {
        for &day in &rule.by_month_day {
            let resolved = if day > 0 {
                day
            } else {
                i32::from(days_in_month) + 1 + day
            };
            if let Ok(day_u8) = u8::try_from(resolved)
                && day_u8 >= 1
                && day_u8 <= days_in_month
                && let Some(date) = SimpleDate::new(year, month, day_u8)
            {
                dates.push(date);
            }
        }
    } else if !rule.by_day.is_empty() {
        for by_day in &rule.by_day {
            if let Some(ordinal) = by_day.ordinal {
                if let Some(date) = nth_weekday_of_month(year, month, by_day.weekday, ordinal) {
                    dates.push(date);
                }
            } else {
                let mut day = 1;
                while day <= days_in_month {
                    if let Some(date) = SimpleDate::new(year, month, day)
                        && date.weekday_monday_zero() == by_day.weekday
                    {
                        dates.push(date);
                    }
                    day += 1;
                }
            }
        }
    } else if let Some(day) = default_day
        && day >= 1
        && day <= days_in_month
        && let Some(date) = SimpleDate::new(year, month, day)
    {
        dates.push(date);
    }
    dates.sort_unstable();
    dates.dedup();
    dates
}

fn nth_weekday_of_month(year: i32, month: u8, weekday: u8, ordinal: i32) -> Option<SimpleDate> {
    if ordinal == 0 {
        return None;
    }
    let first = SimpleDate::new(year, month, 1)?;
    let days_in_month = first.days_in_month();
    let first_wd = i64::from(first.weekday_monday_zero());
    let target = i64::from(weekday);
    let day = if ordinal > 0 {
        let offset = (target - first_wd).rem_euclid(7);
        1 + offset + i64::from(ordinal - 1) * 7
    } else {
        let last_day = i64::from(days_in_month);
        let last_wd = (first_wd + last_day - 1) % 7;
        let offset = (last_wd - target).rem_euclid(7);
        last_day - offset + i64::from(ordinal + 1) * 7
    };
    let day = u8::try_from(day).ok()?;
    if day == 0 || day > days_in_month {
        return None;
    }
    SimpleDate::new(year, month, day)
}

fn nth_weekday_of_year(year: i32, weekday: u8, ordinal: i32) -> Option<SimpleDate> {
    if ordinal == 0 {
        return None;
    }
    let year_start = SimpleDate::new(year, 1, 1)?;
    let first_wd = i64::from(year_start.weekday_monday_zero());
    let target = i64::from(weekday);
    let year_end = SimpleDate::new(year, 12, 31)?;
    let total_days = year_start.days_between(year_end) + 1;
    let offset = if ordinal > 0 {
        let first = (target - first_wd).rem_euclid(7);
        first + i64::from(ordinal - 1) * 7
    } else {
        let last_wd = (first_wd + total_days - 1) % 7;
        let last = total_days - 1 - (last_wd - target).rem_euclid(7);
        last + i64::from(ordinal + 1) * 7
    };
    if offset < 0 || offset >= total_days {
        return None;
    }
    Some(year_start.add_days(offset))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::parse_ics;
    use flux_core::SimpleDate;

    fn day(iso: &str) -> SimpleDate {
        SimpleDate::parse_iso(iso).expect("valid date")
    }

    #[test]
    fn parses_daily_and_monthly_rules() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:d\nSUMMARY:日会\n\
DTSTART;VALUE=DATE:20260105\nDTEND;VALUE=DATE:20260106\n\
RRULE:FREQ=DAILY;INTERVAL=2;COUNT=3\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-02-01")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![day("2026-01-05"), day("2026-01-07"), day("2026-01-09")]
        );

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:m\nSUMMARY:月会\n\
DTSTART;VALUE=DATE:20260131\nDTEND;VALUE=DATE:20260201\n\
RRULE:FREQ=MONTHLY;COUNT=3;BYMONTHDAY=-1\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-06-01")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![day("2026-01-31"), day("2026-02-28"), day("2026-03-31")]
        );
    }

    #[test]
    fn parses_weekly_byday_and_timed_duration() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:w\nSUMMARY:例会\n\
DTSTART;TZID=Asia/Shanghai:20261201T100000\nDTEND;TZID=Asia/Shanghai:20261201T113000\n\
RRULE:FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-11-01"), day("2026-12-31")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![
                day("2026-12-01"),
                day("2026-12-03"),
                day("2026-12-08"),
                day("2026-12-10"),
            ]
        );
        assert!(occurrences.iter().all(|o| o.start == o.end));
    }

    #[test]
    fn expands_yearly_until_and_duration() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:y\nSUMMARY:年假\n\
DTSTART;VALUE=DATE:20260101\nDURATION:P3D\n\
RRULE:FREQ=YEARLY;UNTIL=20280101\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2030-01-01")).expect("parse");
        let ranges: Vec<_> = occurrences.iter().map(|o| (o.start, o.end)).collect();
        assert_eq!(
            ranges,
            vec![
                (day("2026-01-01"), day("2026-01-03")),
                (day("2027-01-01"), day("2027-01-03")),
                (day("2028-01-01"), day("2028-01-03")),
            ]
        );
    }
}
