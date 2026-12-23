use std::collections::{HashMap, HashSet};

use flux_core::CivilDate;

use crate::CalendarError;

/// Global upper bound on expanded occurrences returned by a single `parse_ics` call.
const MAX_TOTAL_OCCURRENCES: usize = 50_000;
/// Shared RRULE iteration budget across all events in a single `parse_ics` call.
const MAX_TOTAL_RRULE_ITERATIONS: usize = 500_000;

/// One expanded calendar event occurrence (inclusive date range).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarOccurrence {
    pub uid: String,
    pub summary: String,
    pub start: CivilDate,
    /// Inclusive end date (always `>= start`).
    pub end: CivilDate,
    /// Vendor-specific day marker (e.g. Apple's `WORK-HOLIDAY` / `ALTERNATE-WORKDAY`).
    pub special_day: Option<String>,
}

/// Parses an iCalendar document and expands all event recurrences overlapping
/// the `[window_start, window_end]` date window.
#[allow(clippy::too_many_lines)]
pub fn parse_ics(
    text: &str,
    window_start: CivilDate,
    window_end: CivilDate,
) -> Result<Vec<CalendarOccurrence>, CalendarError> {
    let first_line = text
        .split(['\r', '\n'])
        .map(str::trim)
        .find(|line| !line.is_empty());
    let has_header = first_line.is_some_and(|line| {
        line.trim_start_matches('\u{feff}')
            .eq_ignore_ascii_case("BEGIN:VCALENDAR")
    });
    if !has_header {
        return Err(CalendarError::Parse("missing BEGIN:VCALENDAR".into()));
    }
    if window_end < window_start {
        return Ok(Vec::new());
    }
    let events = parse_events(text);
    let mut master_summaries: HashMap<String, String> = HashMap::new();
    let mut overrides: HashMap<(String, OccurrenceKey), RawEvent> = HashMap::new();
    let mut cancelled_overrides: HashSet<(String, OccurrenceKey)> = HashSet::new();
    for event in &events {
        if let Some(recurrence_id) = event.recurrence_id {
            let key = (event.uid.clone(), recurrence_id);
            if event.cancelled {
                overrides.remove(&key);
                cancelled_overrides.insert(key);
            } else {
                cancelled_overrides.remove(&key);
                overrides.insert(key, event.clone());
            }
        } else {
            master_summaries
                .entry(event.uid.clone())
                .or_insert_with(|| event.summary.clone());
        }
    }

    let mut occurrences = Vec::new();
    let mut remaining_rrule_budget = MAX_TOTAL_RRULE_ITERATIONS;
    for event in &events {
        if event.recurrence_id.is_some() || event.cancelled {
            continue;
        }
        let accept_start = window_start.add_days(-event.end_offset);
        let mut instances =
            expand_event_instances(event, accept_start, window_end, &mut remaining_rrule_budget)?;
        instances.sort_unstable();
        instances.dedup();
        for (start, inst_key) in instances {
            if occurrences.len() >= MAX_TOTAL_OCCURRENCES {
                return Err(CalendarError::InvalidFormat(
                    "calendar recurrence expansion exceeded maximum occurrence limit".into(),
                ));
            }
            if event.exdates.contains(&inst_key)
                || event.exdates.contains(&OccurrenceKey::DateOnly(start))
            {
                continue;
            }
            let key = (event.uid.clone(), inst_key);
            let date_key = (event.uid.clone(), OccurrenceKey::DateOnly(start));
            if overrides.contains_key(&key)
                || cancelled_overrides.contains(&key)
                || overrides.contains_key(&date_key)
                || cancelled_overrides.contains(&date_key)
            {
                continue;
            }
            let end = start.add_days(event.end_offset);
            if end < window_start || start > window_end {
                continue;
            }
            occurrences.push(CalendarOccurrence {
                uid: event.uid.clone(),
                summary: event.summary.clone(),
                start: start.max(window_start),
                end: end.min(window_end),
                special_day: event.special_day.clone(),
            });
        }
    }

    for ((uid, _original_key), event) in &overrides {
        if occurrences.len() >= MAX_TOTAL_OCCURRENCES {
            return Err(CalendarError::InvalidFormat(
                "calendar recurrence expansion exceeded maximum occurrence limit".into(),
            ));
        }
        let start = event.dtstart;
        let end = start.add_days(event.end_offset);
        if end < window_start || start > window_end {
            continue;
        }
        let start = start.max(window_start);
        let end = end.min(window_end);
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

    occurrences.sort_by(|left, right| {
        (left.start, left.end, left.summary.as_str()).cmp(&(
            right.start,
            right.end,
            right.summary.as_str(),
        ))
    });
    Ok(occurrences)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum OccurrenceKey {
    DateOnly(CivilDate),
    Floating(CivilDate, u32),
    UtcInstant(i64),
}

fn occurrence_key_from_parts(
    source_date: CivilDate,
    source_seconds: u32,
    source_tz: &EventTimeZone,
    is_date_only: bool,
) -> OccurrenceKey {
    if is_date_only {
        OccurrenceKey::DateOnly(source_date)
    } else if let Some(utc) = source_instance_to_utc(source_date, source_seconds, source_tz) {
        OccurrenceKey::UtcInstant(utc)
    } else {
        OccurrenceKey::Floating(source_date, source_seconds)
    }
}

fn occurrence_key_from_parsed(parsed: &ParsedDateTime) -> OccurrenceKey {
    occurrence_key_from_parts(
        parsed.source_date,
        parsed.source_seconds,
        &parsed.source_tz,
        parsed.is_date_only,
    )
}

#[derive(Debug, Clone)]
enum EventTimeZone {
    Floating,
    Utc,
    Tzid(String),
}

#[derive(Debug, Clone)]
struct RawEvent {
    uid: String,
    summary: String,
    dtstart: CivilDate,
    source_dtstart: CivilDate,
    source_seconds: u32,
    source_tz: EventTimeZone,
    is_date_only: bool,
    /// Inclusive end offset in days from `dtstart`.
    end_offset: i64,
    rrule: Option<RRule>,
    exdates: HashSet<OccurrenceKey>,
    rdates: Vec<(CivilDate, OccurrenceKey)>,
    recurrence_id: Option<OccurrenceKey>,
    cancelled: bool,
    special_day: Option<String>,
}

type Prop = (String, HashMap<String, String>, String);

fn parse_events(text: &str) -> Vec<RawEvent> {
    let lines = unfold_lines(text);
    let mut events = Vec::new();
    let mut in_event = false;
    let mut nested_depth: usize = 0;
    let mut block: Vec<Prop> = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            if in_event {
                nested_depth += 1;
            } else {
                in_event = true;
                nested_depth = 0;
                block.clear();
            }
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if nested_depth > 0 {
                    nested_depth -= 1;
                } else {
                    if let Some(event) = raw_event_from_block(&block) {
                        events.push(event);
                    }
                    in_event = false;
                    block.clear();
                }
            }
            continue;
        }
        if !in_event {
            continue;
        }
        if has_prefix_ignore_ascii_case(trimmed, "BEGIN:") {
            nested_depth += 1;
            continue;
        }
        if has_prefix_ignore_ascii_case(trimmed, "END:") {
            nested_depth = nested_depth.saturating_sub(1);
            continue;
        }
        if nested_depth == 0 {
            block.push(parse_property(&line));
        }
    }
    events
}

fn has_prefix_ignore_ascii_case(line: &str, prefix: &str) -> bool {
    line.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn unfold_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split(['\n', '\r']) {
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

fn find_unquoted(line: &str, target: char) -> Option<usize> {
    let mut in_quotes = false;
    for (index, ch) in line.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == target && !in_quotes {
            return Some(index);
        }
    }
    None
}

fn parse_property(line: &str) -> Prop {
    let (left, raw_value) = match find_unquoted(line, ':') {
        Some(index) => line.split_at(index),
        None => (line, ""),
    };
    let raw_value = raw_value.strip_prefix(':').unwrap_or(raw_value);
    let (name_part, params_part) = match find_unquoted(left, ';') {
        Some(index) => (&left[..index], Some(&left[index + 1..])),
        None => (left, None),
    };
    let name = name_part.trim().to_ascii_uppercase();
    let mut params = HashMap::new();
    let mut remaining = params_part;
    while let Some(segment) = remaining {
        let (part, next) = match find_unquoted(segment, ';') {
            Some(index) => (&segment[..index], Some(&segment[index + 1..])),
            None => (segment, None),
        };
        if let Some((key, value)) = part.split_once('=') {
            params.insert(
                key.trim().to_ascii_uppercase(),
                value.trim().trim_matches('"').to_string(),
            );
        }
        remaining = next;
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

#[derive(Debug, Clone)]
struct ParsedDateTime {
    date: CivilDate,
    seconds_of_day: u32,
    source_date: CivilDate,
    source_seconds: u32,
    source_tz: EventTimeZone,
    is_date_only: bool,
}

fn convert_source_to_local(
    date: CivilDate,
    seconds_of_day: u32,
    tz: &EventTimeZone,
) -> (CivilDate, u32) {
    match tz {
        EventTimeZone::Floating => (date, seconds_of_day),
        EventTimeZone::Utc => convert_utc_to_local(date, seconds_of_day),
        EventTimeZone::Tzid(tzid) => convert_tz_to_local(date, seconds_of_day, tzid),
    }
}

fn parse_event_time(value: &str, params: &HashMap<String, String>) -> Option<ParsedDateTime> {
    let trimmed = value.trim();
    let (date_part, time_part) = match trimmed.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (trimmed, None),
    };
    if date_part.len() != 8 {
        return None;
    }
    let year: i32 = date_part.get(0..4)?.parse().ok()?;
    let month: u8 = date_part.get(4..6)?.parse().ok()?;
    let day: u8 = date_part.get(6..8)?.parse().ok()?;
    let date = CivilDate::new(year, month, day)?;
    let is_date_value = params
        .get("VALUE")
        .is_some_and(|value| value.eq_ignore_ascii_case("DATE"));
    let Some(time_part) = time_part else {
        return Some(ParsedDateTime {
            date,
            seconds_of_day: 0,
            source_date: date,
            source_seconds: 0,
            source_tz: EventTimeZone::Floating,
            is_date_only: true,
        });
    };
    if is_date_value || time_part.is_empty() {
        return Some(ParsedDateTime {
            date,
            seconds_of_day: 0,
            source_date: date,
            source_seconds: 0,
            source_tz: EventTimeZone::Floating,
            is_date_only: true,
        });
    }
    let trimmed_time = time_part.trim();
    let (digits, is_utc) = if let Some(stripped) = trimmed_time
        .strip_suffix('Z')
        .or_else(|| trimmed_time.strip_suffix('z'))
    {
        (stripped, true)
    } else {
        (trimmed_time, false)
    };
    if !digits.is_ascii() {
        return None;
    }
    let (hour, minute, second) = parse_hms(digits)?;
    let (source_date, source_seconds) = if hour == 24 {
        (date.add_days(1), 0_u32)
    } else {
        // RFC 5545 permits a leap second (`:60`); clamp it so civil-time conversion
        // stays valid instead of rolling 23:59:60 into an out-of-range hour.
        let secs = u32::from(hour) * 3_600 + u32::from(minute) * 60 + u32::from(second.min(59));
        (date, secs)
    };
    let source_tz = if is_utc {
        EventTimeZone::Utc
    } else if let Some(tzid) = params.get("TZID") {
        EventTimeZone::Tzid(tzid.clone())
    } else {
        EventTimeZone::Floating
    };
    let (local_date, local_seconds) =
        convert_source_to_local(source_date, source_seconds, &source_tz);
    Some(ParsedDateTime {
        date: local_date,
        seconds_of_day: local_seconds,
        source_date,
        source_seconds,
        source_tz,
        is_date_only: false,
    })
}

fn parse_hms(digits: &str) -> Option<(u8, u8, u8)> {
    let (hour, minute, second): (u8, u8, u8) = match digits.len() {
        6 => (
            digits.get(0..2)?.parse().ok()?,
            digits.get(2..4)?.parse().ok()?,
            digits.get(4..6)?.parse().ok()?,
        ),
        4 => (
            digits.get(0..2)?.parse().ok()?,
            digits.get(2..4)?.parse().ok()?,
            0,
        ),
        _ => return None,
    };
    if hour == 24 && minute == 0 && second == 0 {
        return Some((24, 0, 0));
    }
    if hour >= 24 || minute >= 60 || second > 60 {
        return None;
    }
    Some((hour, minute, second))
}

fn convert_utc_to_local(date: CivilDate, seconds_of_day: u32) -> (CivilDate, u32) {
    let utc_epoch = date
        .to_epoch_days()
        .saturating_mul(86_400)
        .saturating_add(i64::from(seconds_of_day));
    flux_core::date::local_date_time_from_unix(utc_epoch)
}

fn convert_tz_to_local(date: CivilDate, seconds_of_day: u32, tzid: &str) -> (CivilDate, u32) {
    let trimmed = tzid.trim().trim_matches('"');
    if let Some(datetime) = civil_datetime_from_parts(date, seconds_of_day)
        && let Ok(time_zone) = jiff::tz::TimeZone::get(trimmed)
        && let Ok(zoned) = time_zone.to_zoned(datetime)
    {
        return flux_core::date::local_date_time_from_unix(zoned.timestamp().as_second());
    }
    let Some(offset) = tzid_offset_seconds(trimmed) else {
        return (date, seconds_of_day);
    };
    let naive_epoch = date
        .to_epoch_days()
        .saturating_mul(86_400)
        .saturating_add(i64::from(seconds_of_day));
    flux_core::date::local_date_time_from_unix(naive_epoch.saturating_sub(offset))
}

fn civil_datetime_from_parts(
    date: CivilDate,
    seconds_of_day: u32,
) -> Option<jiff::civil::DateTime> {
    let hour = i8::try_from(seconds_of_day / 3_600).ok()?;
    let minute = i8::try_from((seconds_of_day % 3_600) / 60).ok()?;
    let second = i8::try_from(seconds_of_day % 60).ok()?;
    jiff::civil::DateTime::new(
        i16::try_from(date.year()).ok()?,
        i8::try_from(date.month()).ok()?,
        i8::try_from(date.day()).ok()?,
        hour,
        minute,
        second,
        0,
    )
    .ok()
}

fn tzid_offset_seconds(tzid: &str) -> Option<i64> {
    let normalized = tzid.trim().trim_matches('"').to_ascii_uppercase();
    let minutes: i64 = match normalized.as_str() {
        "UTC" | "GMT" | "ETC/UTC" | "ETC/GMT" | "Z" => 0,
        "ASIA/SHANGHAI" | "ASIA/CHONGQING" | "ASIA/HARBIN" | "ASIA/HONG_KONG" | "ASIA/MACAU"
        | "ASIA/TAIPEI" | "ASIA/SINGAPORE" | "ASIA/KUALA_LUMPUR" | "ASIA/MANILA"
        | "ASIA/BRUNEI" => 8 * 60,
        "ASIA/TOKYO" | "ASIA/SEOUL" => 9 * 60,
        "ASIA/BANGKOK" | "ASIA/JAKARTA" | "ASIA/HO_CHI_MINH" => 7 * 60,
        "ASIA/KOLKATA" | "ASIA/CALCUTTA" | "ASIA/COLOMBO" => 5 * 60 + 30,
        "ASIA/KARACHI" => 5 * 60,
        "ASIA/KABUL" => 4 * 60 + 30,
        "ASIA/DUBAI" | "ASIA/MUSCAT" => 4 * 60,
        "ASIA/TEHRAN" => 3 * 60 + 30,
        _ => return None,
    };
    Some(minutes * 60)
}

fn raw_event_from_block(block: &[Prop]) -> Option<RawEvent> {
    let mut uid = String::new();
    let mut summary = String::new();
    let mut dtstart_time: Option<ParsedDateTime> = None;
    let mut dtend_time: Option<ParsedDateTime> = None;
    let mut rrule_raw: Option<(String, HashMap<String, String>)> = None;
    let mut exdates: HashSet<OccurrenceKey> = HashSet::new();
    let mut rdates: Vec<(CivilDate, OccurrenceKey)> = Vec::new();
    let mut recurrence_id: Option<OccurrenceKey> = None;
    let mut cancelled = false;
    let mut special_day: Option<String> = None;
    let mut duration_seconds: Option<i64> = None;

    for (name, params, value) in block {
        match name.as_str() {
            "UID" => uid.clone_from(value),
            "SUMMARY" => summary.clone_from(value),
            "DTSTART" => dtstart_time = parse_event_time(value, params),
            "DTEND" => dtend_time = parse_event_time(value, params),
            "RRULE" => rrule_raw = Some((value.clone(), params.clone())),
            "EXDATE" => {
                for token in value.split(',') {
                    if let Some(parsed) = parse_event_time(token, params) {
                        exdates.insert(occurrence_key_from_parsed(&parsed));
                    }
                }
            }
            "RDATE" => {
                for token in value.split(',') {
                    if let Some(parsed) = parse_event_time(token, params) {
                        let key = occurrence_key_from_parsed(&parsed);
                        rdates.push((parsed.date, key));
                    }
                }
            }
            "RECURRENCE-ID" => {
                recurrence_id = parse_event_time(value, params)
                    .map(|parsed| occurrence_key_from_parsed(&parsed));
            }
            "STATUS" => cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            "DURATION" => duration_seconds = parse_duration_seconds(value),
            "X-APPLE-SPECIAL-DAY" => {
                special_day = Some(value.trim().to_ascii_uppercase());
            }
            _ => {}
        }
    }

    let start = dtstart_time?;
    let dtstart = start.date;
    let end_offset = if let Some(end) = dtend_time {
        let diff = dtstart.days_between(end.date);
        if diff <= 0 {
            0
        } else {
            let exclusive = end.is_date_only || end.seconds_of_day == 0;
            if exclusive { diff - 1 } else { diff }
        }
    } else if let Some(dur_secs) = duration_seconds {
        if dur_secs <= 0 {
            0
        } else if start.is_date_only {
            let days = dur_secs.saturating_add(86_399) / 86_400;
            (days - 1).max(0)
        } else {
            let total_secs = i64::from(start.seconds_of_day).saturating_add(dur_secs);
            let day_span = total_secs / 86_400;
            let rem_secs = total_secs % 86_400;
            if rem_secs == 0 {
                (day_span - 1).max(0)
            } else {
                day_span.max(0)
            }
        }
    } else {
        0
    };
    if uid.trim().is_empty() {
        uid = fallback_event_uid(&start, end_offset, summary.trim(), block);
    }
    let rrule = rrule_raw
        .as_ref()
        .and_then(|(raw, params)| parse_rrule(raw, params, &start.source_tz));
    Some(RawEvent {
        uid: uid.trim().to_string(),
        summary: summary.trim().to_string(),
        dtstart,
        source_dtstart: start.source_date,
        source_seconds: start.source_seconds,
        source_tz: start.source_tz,
        is_date_only: start.is_date_only,
        end_offset,
        rrule,
        exdates,
        rdates,
        recurrence_id,
        cancelled,
        special_day,
    })
}

fn fallback_event_uid(
    start: &ParsedDateTime,
    end_offset: i64,
    summary: &str,
    block: &[Prop],
) -> String {
    let mut hash = flux_core::FNV1A_64_OFFSET_BASIS;
    match occurrence_key_from_parsed(start) {
        OccurrenceKey::DateOnly(d) => {
            hash = flux_core::fnv1a_64_feed(hash, b"D");
            hash = flux_core::fnv1a_64_feed(hash, &d.to_epoch_days().to_le_bytes());
        }
        OccurrenceKey::Floating(d, secs) => {
            hash = flux_core::fnv1a_64_feed(hash, b"F");
            hash = flux_core::fnv1a_64_feed(hash, &d.to_epoch_days().to_le_bytes());
            hash = flux_core::fnv1a_64_feed(hash, &secs.to_le_bytes());
        }
        OccurrenceKey::UtcInstant(ts) => {
            hash = flux_core::fnv1a_64_feed(hash, b"U");
            hash = flux_core::fnv1a_64_feed(hash, &ts.to_le_bytes());
        }
    }
    hash = flux_core::fnv1a_64_feed(hash, b"\0");
    hash = flux_core::fnv1a_64_feed(hash, &end_offset.to_le_bytes());
    hash = flux_core::fnv1a_64_feed(hash, b"\0");
    hash = flux_core::fnv1a_64_feed(hash, summary.as_bytes());
    hash = flux_core::fnv1a_64_feed(hash, b"\0");
    for (name, params, value) in block {
        hash = flux_core::fnv1a_64_feed(hash, name.trim().as_bytes());
        hash = flux_core::fnv1a_64_feed(hash, b";");
        let mut sorted_params: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        sorted_params.sort_unstable();
        for (k, v) in sorted_params {
            hash = flux_core::fnv1a_64_feed(hash, k.as_bytes());
            hash = flux_core::fnv1a_64_feed(hash, b"=");
            hash = flux_core::fnv1a_64_feed(hash, v.trim().as_bytes());
            hash = flux_core::fnv1a_64_feed(hash, b";");
        }
        hash = flux_core::fnv1a_64_feed(hash, b":");
        hash = flux_core::fnv1a_64_feed(hash, value.trim().as_bytes());
        hash = flux_core::fnv1a_64_feed(hash, b"\n");
    }
    format!("flux-{hash:016x}")
}

fn parse_duration_seconds(value: &str) -> Option<i64> {
    let owned = value.trim().to_ascii_uppercase();
    let trimmed = owned.strip_prefix('+').unwrap_or(&owned);
    let rest = trimmed.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (rest, None),
    };
    let mut total_seconds: i64 = 0;
    let mut digits = String::new();
    let mut recognized = false;
    for ch in date_part.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if ch == 'W' || ch == 'D' {
            let number: i64 = digits.parse().ok()?;
            digits.clear();
            let days = if ch == 'W' {
                number.saturating_mul(7)
            } else {
                number
            };
            total_seconds = total_seconds.saturating_add(days.saturating_mul(86_400));
            recognized = true;
        } else {
            digits.clear();
        }
    }
    if let Some(time) = time_part {
        digits.clear();
        for ch in time.chars() {
            if ch.is_ascii_digit() {
                digits.push(ch);
            } else if matches!(ch, 'H' | 'M' | 'S') {
                let number: i64 = digits.parse().ok()?;
                digits.clear();
                let mult = match ch {
                    'H' => 3_600,
                    'M' => 60,
                    _ => 1,
                };
                total_seconds = total_seconds.saturating_add(number.saturating_mul(mult));
                recognized = true;
            } else {
                digits.clear();
            }
        }
    }
    if !recognized {
        return None;
    }
    Some(total_seconds)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UntilBound {
    /// Date-only `UNTIL=YYYYMMDD`.
    Date(CivilDate),
    /// UTC timestamp `UNTIL=YYYYMMDDTHHMMSSZ` (epoch seconds).
    UtcTimestamp(i64),
    /// Floating local date-time `UNTIL=YYYYMMDDTHHMMSS`.
    FloatingDateTime {
        date: CivilDate,
        seconds_of_day: u32,
    },
}

#[derive(Debug, Clone)]
struct RRule {
    freq: Freq,
    interval: i64,
    count: Option<i64>,
    until: Option<UntilBound>,
    wkst: u8,
    by_month: Vec<u8>,
    by_month_day: Vec<i32>,
    by_day: Vec<ByDay>,
}

fn parse_until_bound(
    value: &str,
    rrule_params: &HashMap<String, String>,
    dtstart_tz: &EventTimeZone,
) -> Option<UntilBound> {
    let parsed = parse_event_time(value, rrule_params)?;
    if parsed.is_date_only {
        return Some(UntilBound::Date(parsed.source_date));
    }
    match &parsed.source_tz {
        EventTimeZone::Utc => {
            let utc_epoch = parsed
                .source_date
                .to_epoch_days()
                .saturating_mul(86_400)
                .saturating_add(i64::from(parsed.source_seconds));
            Some(UntilBound::UtcTimestamp(utc_epoch))
        }
        EventTimeZone::Tzid(_) => {
            if let Some(utc_epoch) =
                source_instance_to_utc(parsed.source_date, parsed.source_seconds, &parsed.source_tz)
            {
                Some(UntilBound::UtcTimestamp(utc_epoch))
            } else {
                Some(UntilBound::FloatingDateTime {
                    date: parsed.source_date,
                    seconds_of_day: parsed.source_seconds,
                })
            }
        }
        EventTimeZone::Floating => {
            if matches!(dtstart_tz, EventTimeZone::Tzid(_))
                && let Some(utc_epoch) =
                    source_instance_to_utc(parsed.source_date, parsed.source_seconds, dtstart_tz)
            {
                return Some(UntilBound::UtcTimestamp(utc_epoch));
            }
            Some(UntilBound::FloatingDateTime {
                date: parsed.source_date,
                seconds_of_day: parsed.source_seconds,
            })
        }
    }
}

fn source_instance_to_utc(date: CivilDate, seconds_of_day: u32, tz: &EventTimeZone) -> Option<i64> {
    match tz {
        EventTimeZone::Utc => Some(
            date.to_epoch_days()
                .saturating_mul(86_400)
                .saturating_add(i64::from(seconds_of_day)),
        ),
        EventTimeZone::Tzid(tzid) => {
            let trimmed = tzid.trim().trim_matches('"');
            if let Some(datetime) = civil_datetime_from_parts(date, seconds_of_day)
                && let Ok(time_zone) = jiff::tz::TimeZone::get(trimmed)
                && let Ok(zoned) = time_zone.to_zoned(datetime)
            {
                return Some(zoned.timestamp().as_second());
            }
            let offset = tzid_offset_seconds(trimmed)?;
            let naive_epoch = date
                .to_epoch_days()
                .saturating_mul(86_400)
                .saturating_add(i64::from(seconds_of_day));
            Some(naive_epoch.saturating_sub(offset))
        }
        EventTimeZone::Floating => {
            let naive_epoch = date
                .to_epoch_days()
                .saturating_mul(86_400)
                .saturating_add(i64::from(seconds_of_day));
            let offset = flux_core::date::local_offset_seconds(naive_epoch);
            Some(naive_epoch.saturating_sub(offset))
        }
    }
}

fn parse_weekday_code(code: &str) -> Option<u8> {
    match code {
        "MO" => Some(0),
        "TU" => Some(1),
        "WE" => Some(2),
        "TH" => Some(3),
        "FR" => Some(4),
        "SA" => Some(5),
        "SU" => Some(6),
        _ => None,
    }
}

fn parse_rrule(
    raw: &str,
    rrule_params: &HashMap<String, String>,
    dtstart_tz: &EventTimeZone,
) -> Option<RRule> {
    let mut freq = None;
    let mut interval = 1_i64;
    let mut count = None;
    let mut until = None;
    let mut wkst = 0_u8;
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
            "INTERVAL" => interval = value.parse().ok().map_or(1, |v: i64| v.clamp(1, 10_000)),
            "COUNT" => count = value.parse().ok(),
            "UNTIL" => until = parse_until_bound(&value, rrule_params, dtstart_tz),
            "WKST" => {
                if let Some(day) = parse_weekday_code(&value) {
                    wkst = day;
                }
            }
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
    by_month.sort_unstable();
    by_month.dedup();
    Some(RRule {
        freq: freq?,
        interval,
        count,
        until,
        wkst,
        by_month,
        by_month_day,
        by_day,
    })
}

fn parse_by_day(token: &str) -> Option<ByDay> {
    if !token.is_ascii() || token.len() < 2 {
        return None;
    }
    let weekday_part = token.get(token.len() - 2..)?;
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
    let prefix = token.get(..token.len() - 2)?;
    let ordinal = if prefix.is_empty() {
        None
    } else {
        let parsed: i32 = prefix.parse().ok()?;
        if parsed == 0 || !(-53..=53).contains(&parsed) {
            return None;
        }
        Some(parsed)
    };
    Some(ByDay { ordinal, weekday })
}

fn expand_event_instances(
    event: &RawEvent,
    accept_start: CivilDate,
    accept_end: CivilDate,
    remaining_budget: &mut usize,
) -> Result<Vec<(CivilDate, OccurrenceKey)>, CalendarError> {
    let mut instances = if let Some(rule) = &event.rrule {
        if !event.is_date_only && !matches!(event.source_tz, EventTimeZone::Floating) {
            // Expand in the event's source timezone first, then convert each instance
            // individually to local civil date so DST transitions never shift instances by ±1 day.
            let expanded_source = expand_rrule(
                rule,
                event.source_dtstart,
                event.source_seconds,
                &event.source_tz,
                accept_start.add_days(-1),
                accept_end.add_days(1),
                remaining_budget,
            )?;
            expanded_source
                .into_iter()
                .filter_map(|src_date| {
                    let local_date =
                        convert_source_to_local(src_date, event.source_seconds, &event.source_tz).0;
                    if local_date >= accept_start && local_date <= accept_end {
                        let key = occurrence_key_from_parts(
                            src_date,
                            event.source_seconds,
                            &event.source_tz,
                            false,
                        );
                        Some((local_date, key))
                    } else {
                        None
                    }
                })
                .collect()
        } else {
            expand_rrule(
                rule,
                event.dtstart,
                event.source_seconds,
                &EventTimeZone::Floating,
                accept_start,
                accept_end,
                remaining_budget,
            )?
            .into_iter()
            .map(|local_date| {
                let key = occurrence_key_from_parts(
                    local_date,
                    event.source_seconds,
                    &EventTimeZone::Floating,
                    event.is_date_only,
                );
                (local_date, key)
            })
            .collect()
        }
    } else if event.dtstart <= accept_end && event.dtstart >= accept_start {
        let key = occurrence_key_from_parts(
            event.source_dtstart,
            event.source_seconds,
            &event.source_tz,
            event.is_date_only,
        );
        vec![(event.dtstart, key)]
    } else {
        Vec::new()
    };
    for &(local_date, key) in &event.rdates {
        if (accept_start..=accept_end).contains(&local_date) {
            instances.push((local_date, key));
        }
    }
    Ok(instances)
}

fn expand_rrule(
    rule: &RRule,
    dtstart: CivilDate,
    source_seconds: u32,
    source_tz: &EventTimeZone,
    accept_start: CivilDate,
    accept_end: CivilDate,
    remaining_budget: &mut usize,
) -> Result<Vec<CivilDate>, CalendarError> {
    if rule.count.is_some_and(|count| count <= 0) || accept_end < dtstart {
        return Ok(Vec::new());
    }
    let max_generated = rule.count.unwrap_or(100_000).clamp(1, 100_000);
    let mut expander = RruleExpander {
        rule,
        dtstart,
        source_seconds,
        source_tz,
        accept_start,
        accept_end,
        max_generated,
        generated: 0,
        remaining_budget,
        budget_exhausted: false,
        out: Vec::new(),
    };
    expander.expand();
    if expander.budget_exhausted {
        return Err(CalendarError::InvalidFormat(
            "calendar RRULE expansion exceeded iteration budget".into(),
        ));
    }
    Ok(expander.out)
}

struct RruleExpander<'a> {
    rule: &'a RRule,
    dtstart: CivilDate,
    source_seconds: u32,
    source_tz: &'a EventTimeZone,
    accept_start: CivilDate,
    accept_end: CivilDate,
    max_generated: i64,
    generated: i64,
    remaining_budget: &'a mut usize,
    budget_exhausted: bool,
    out: Vec<CivilDate>,
}

impl RruleExpander<'_> {
    fn exceeds_until(&self, candidate: CivilDate) -> bool {
        let Some(until) = self.rule.until else {
            return false;
        };
        match until {
            UntilBound::Date(until_date) => candidate > until_date,
            UntilBound::UtcTimestamp(until_utc) => {
                if let Some(instance_utc) =
                    source_instance_to_utc(candidate, self.source_seconds, self.source_tz)
                {
                    instance_utc > until_utc
                } else {
                    let until_date = convert_utc_to_local(
                        CivilDate::from_epoch_days(until_utc.div_euclid(86_400)),
                        u32::try_from(until_utc.rem_euclid(86_400)).unwrap_or(0),
                    )
                    .0;
                    candidate > until_date
                }
            }
            UntilBound::FloatingDateTime {
                date,
                seconds_of_day,
            } => (candidate, self.source_seconds) > (date, seconds_of_day),
        }
    }

    fn consume_iteration(&mut self) -> bool {
        if *self.remaining_budget == 0 {
            self.budget_exhausted = true;
            return false;
        }
        *self.remaining_budget -= 1;
        true
    }
    // Advances the recurrence cursor: returns `true` when expansion must stop.
    fn consider(&mut self, candidate: CivilDate) -> bool {
        if candidate < self.dtstart {
            return false;
        }
        if self.exceeds_until(candidate) {
            return true;
        }
        if candidate > self.accept_end {
            return true;
        }
        self.generated += 1;
        if candidate >= self.accept_start {
            self.out.push(candidate);
        }
        if let Some(count) = self.rule.count
            && self.generated >= count
        {
            return true;
        }
        self.generated >= self.max_generated
    }

    fn expand(&mut self) {
        match self.rule.freq {
            Freq::Daily => self.expand_daily(),
            Freq::Weekly => self.expand_weekly(),
            Freq::Monthly => self.expand_monthly(),
            Freq::Yearly => self.expand_yearly(),
        }
    }

    fn expand_daily(&mut self) {
        let mut cursor = self.dtstart;
        if self.rule.count.is_none() && cursor < self.accept_start {
            let delta = cursor.days_between(self.accept_start);
            let steps = delta / self.rule.interval;
            if steps > 0 {
                cursor = cursor.add_days(steps.saturating_mul(self.rule.interval));
            }
        }
        let mut iterations = 0_i64;
        while iterations < 100_000 {
            if !self.consume_iteration() {
                break;
            }
            if cursor > self.accept_end {
                break;
            }
            if daily_matches(self.rule, cursor) && self.consider(cursor) {
                break;
            }
            cursor = cursor.add_days(self.rule.interval);
            iterations += 1;
        }
    }

    fn expand_weekly(&mut self) {
        let wkst = self.rule.wkst;
        let mut offsets: Vec<u8> = self
            .rule
            .by_day
            .iter()
            .filter(|item| item.ordinal.is_none())
            .map(|item| (item.weekday + 7 - wkst) % 7)
            .collect();
        if offsets.is_empty() {
            offsets.push((self.dtstart.weekday_monday_zero() + 7 - wkst) % 7);
        }
        offsets.sort_unstable();
        offsets.dedup();
        let dtstart_offset = i64::from((self.dtstart.weekday_monday_zero() + 7 - wkst) % 7);
        let week_start = self.dtstart.add_days(-dtstart_offset);
        let period_days = 7_i64.saturating_mul(self.rule.interval);
        let mut week = if self.rule.count.is_none() && week_start < self.accept_start {
            let diff = week_start.days_between(self.accept_start);
            if diff >= period_days {
                (diff / period_days).saturating_sub(1)
            } else {
                0_i64
            }
        } else {
            0_i64
        };
        let mut iterations = 0_i64;
        while iterations < 20_000 {
            if !self.consume_iteration() {
                break;
            }
            let period_start = week_start.add_days(week.saturating_mul(period_days));
            if period_start > self.accept_end {
                break;
            }
            for &offset in &offsets {
                let candidate = period_start.add_days(i64::from(offset));
                if !self.rule.by_month.is_empty()
                    && !self.rule.by_month.contains(&candidate.month())
                {
                    continue;
                }
                if !self.rule.by_month_day.is_empty()
                    && !matches_month_day(&self.rule.by_month_day, candidate)
                {
                    continue;
                }
                if self.consider(candidate) {
                    return;
                }
            }
            week += 1;
            iterations += 1;
        }
    }

    fn expand_monthly(&mut self) {
        let mut cursor = self.dtstart.first_of_month();
        let step_months = i32::try_from(self.rule.interval).unwrap_or(i32::MAX).max(1);
        if self.rule.count.is_none() && cursor < self.accept_start.first_of_month() {
            let months_diff = (self.accept_start.year() - cursor.year())
                .saturating_mul(12)
                .saturating_add(i32::from(self.accept_start.month()) - i32::from(cursor.month()));
            let steps = months_diff / step_months;
            if steps > 0 {
                cursor = cursor.add_months(steps.saturating_mul(step_months));
            }
        }
        let mut iterations = 0_i64;
        while iterations < 12_000 {
            if !self.consume_iteration() {
                break;
            }
            if cursor > self.accept_end {
                break;
            }
            if self.rule.by_month.is_empty() || self.rule.by_month.contains(&cursor.month()) {
                let candidates = month_candidates(self.rule, cursor, Some(self.dtstart.day()));
                for candidate in candidates {
                    if self.consider(candidate) {
                        return;
                    }
                }
            }
            cursor = cursor.add_months(step_months);
            iterations += 1;
        }
    }

    fn expand_yearly(&mut self) {
        if self.rule.by_month.is_empty() && !self.rule.by_day.is_empty() {
            self.expand_yearly_by_weekday();
        } else {
            self.expand_yearly_by_month();
        }
    }

    fn expand_yearly_by_weekday(&mut self) {
        // Yearly ordinal weekday without BYMONTH (e.g. Thanksgiving-style rules
        // normally include BYMONTH; this covers rare year-wide BYDAY forms).
        let mut year = self.dtstart.year();
        let max_year = self.accept_end.year().saturating_add(1);
        let step = i32::try_from(self.rule.interval).unwrap_or(i32::MAX).max(1);
        if self.rule.count.is_none() && year < self.accept_start.year() {
            let steps = (self.accept_start.year() - year) / step;
            year = year.saturating_add(steps.saturating_mul(step));
        }
        let mut iterations = 0_i64;
        while year <= max_year && iterations < 12_000 {
            if !self.consume_iteration() {
                break;
            }
            let mut candidates = Vec::new();
            for by_day in &self.rule.by_day {
                if let Some(ordinal) = by_day.ordinal {
                    if let Some(date) = nth_weekday_of_year(year, by_day.weekday, ordinal) {
                        candidates.push(date);
                    }
                } else if let Some(year_start) = CivilDate::new(year, 1, 1) {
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
            candidates.dedup();
            for candidate in candidates {
                if self.consider(candidate) {
                    return;
                }
            }
            let Some(next_year) = year.checked_add(step) else {
                break;
            };
            year = next_year;
            iterations += 1;
        }
    }

    fn expand_yearly_by_month(&mut self) {
        let months: Vec<u8> = if self.rule.by_month.is_empty() {
            vec![self.dtstart.month()]
        } else {
            self.rule.by_month.clone()
        };
        let mut year = self.dtstart.year();
        let max_year = self.accept_end.year().saturating_add(1);
        let step = i32::try_from(self.rule.interval).unwrap_or(i32::MAX).max(1);
        if self.rule.count.is_none() && year < self.accept_start.year() {
            let steps = (self.accept_start.year() - year) / step;
            year = year.saturating_add(steps.saturating_mul(step));
        }
        let mut iterations = 0_i64;
        while year <= max_year && iterations < 12_000 {
            if !self.consume_iteration() {
                break;
            }
            let mut candidates: Vec<CivilDate> = months
                .iter()
                .filter_map(|&month| CivilDate::new(year, month, 1))
                .flat_map(|month_start| {
                    month_candidates(self.rule, month_start, Some(self.dtstart.day()))
                })
                .collect();
            candidates.sort_unstable();
            candidates.dedup();
            for candidate in candidates {
                if self.consider(candidate) {
                    return;
                }
            }
            let Some(next_year) = year.checked_add(step) else {
                break;
            };
            year = next_year;
            iterations += 1;
        }
    }
}

fn daily_matches(rule: &RRule, date: CivilDate) -> bool {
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

fn matches_month_day(by_month_day: &[i32], date: CivilDate) -> bool {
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
    month_start: CivilDate,
    default_day: Option<u8>,
) -> Vec<CivilDate> {
    let year = month_start.year();
    let month = month_start.month();
    let days_in_month = month_start.days_in_month();
    let mut by_month_day_dates = Vec::new();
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
                && let Some(date) = CivilDate::new(year, month, day_u8)
            {
                by_month_day_dates.push(date);
            }
        }
        by_month_day_dates.sort_unstable();
        by_month_day_dates.dedup();
    }
    let mut by_day_dates = Vec::new();
    if !rule.by_day.is_empty() {
        for by_day in &rule.by_day {
            if let Some(ordinal) = by_day.ordinal {
                if let Some(date) = nth_weekday_of_month(year, month, by_day.weekday, ordinal) {
                    by_day_dates.push(date);
                }
            } else {
                let mut day = 1;
                while day <= days_in_month {
                    if let Some(date) = CivilDate::new(year, month, day)
                        && date.weekday_monday_zero() == by_day.weekday
                    {
                        by_day_dates.push(date);
                    }
                    day += 1;
                }
            }
        }
        by_day_dates.sort_unstable();
        by_day_dates.dedup();
    }
    let mut dates = match (rule.by_month_day.is_empty(), rule.by_day.is_empty()) {
        (false, false) => by_month_day_dates
            .into_iter()
            .filter(|date| by_day_dates.contains(date))
            .collect(),
        (false, true) => by_month_day_dates,
        (true, false) => by_day_dates,
        (true, true) => {
            let mut dates = Vec::new();
            if let Some(day) = default_day
                && day >= 1
                && day <= days_in_month
                && let Some(date) = CivilDate::new(year, month, day)
            {
                dates.push(date);
            }
            dates
        }
    };
    dates.sort_unstable();
    dates.dedup();
    dates
}

fn nth_weekday_of_month(year: i32, month: u8, weekday: u8, ordinal: i32) -> Option<CivilDate> {
    if ordinal == 0 {
        return None;
    }
    let first = CivilDate::new(year, month, 1)?;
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
    CivilDate::new(year, month, day)
}

fn nth_weekday_of_year(year: i32, weekday: u8, ordinal: i32) -> Option<CivilDate> {
    if ordinal == 0 {
        return None;
    }
    let year_start = CivilDate::new(year, 1, 1)?;
    let first_wd = i64::from(year_start.weekday_monday_zero());
    let target = i64::from(weekday);
    let year_end = CivilDate::new(year, 12, 31)?;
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
    use super::{convert_tz_to_local, parse_hms, parse_ics, parse_property};
    use flux_core::CivilDate;

    fn day(iso: &str) -> CivilDate {
        CivilDate::parse_iso(iso).expect("valid date")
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

    #[test]
    fn handles_non_ascii_byday_valarm_and_quoted_params() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:bad\nSUMMARY:Bad rule\n\
DTSTART;VALUE=DATE:20260101\nRRULE:FREQ=WEEKLY;BYDAY=2周\nEND:VEVENT\nEND:VCALENDAR\n";
        assert!(parse_ics(ics, day("2026-01-01"), day("2026-12-31")).is_ok());

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:alarm\nSUMMARY:Real Event\n\
DTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:20260102\n\
BEGIN:VALARM\nACTION:DISPLAY\nSUMMARY:Alarm\nDURATION:PT15M\nEND:VALARM\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-01-05")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].summary, "Real Event");
        assert_eq!(occurrences[0].start, day("2026-01-01"));
        assert_eq!(occurrences[0].end, day("2026-01-01"));

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:quoted\nSUMMARY:Quoted\n\
DTSTART;TZID=\"UTC+08:00\":20261001T000000\nDTEND;TZID=\"UTC+08:00\":20261002T000000\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-10-01"), day("2026-10-05")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].start, day("2026-10-01"));
        assert_eq!(occurrences[0].end, day("2026-10-01"));
    }

    #[test]
    fn fixes_rrule_intersection_and_duration_and_count_edges() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:inter\nSUMMARY:Friday first week\n\
DTSTART;VALUE=DATE:20260101\n\
RRULE:FREQ=MONTHLY;BYMONTHDAY=1,2,3,4,5,6,7;BYDAY=MO;COUNT=2\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-12-31")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(starts, vec![day("2026-01-05"), day("2026-02-02")]);

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:year\nSUMMARY:Unsorted months\n\
DTSTART;VALUE=DATE:20260501\n\
RRULE:FREQ=YEARLY;BYMONTH=10,5;COUNT=1\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-07-01")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].start, day("2026-05-01"));

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:zero\nSUMMARY:Never\n\
DTSTART;VALUE=DATE:20260101\nRRULE:FREQ=DAILY;COUNT=0\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-12-31")).expect("parse");
        assert_eq!(occurrences.len(), 0);

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:week\nSUMMARY:Week long\n\
DTSTART;VALUE=DATE:20260101\nDURATION:+P1W\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-01-15")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].end, day("2026-01-07"));
    }

    #[test]
    fn clamps_oversized_event_ranges_to_the_sync_window() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:long\nSUMMARY:超长\n\
DTSTART;VALUE=DATE:20000101\nDTEND;VALUE=DATE:21000101\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-01-10")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].start, day("2026-01-01"));
        assert_eq!(occurrences[0].end, day("2026-01-10"));
    }

    #[test]
    fn rejects_documents_without_vcalendar_header() {
        let result = parse_ics(
            "<html>not calendar</html>",
            day("2026-01-01"),
            day("2026-01-02"),
        );
        assert!(matches!(result, Err(crate::CalendarError::Parse(_))));
    }
    #[test]
    fn converts_iana_tzid_with_dst_to_local_date() {
        let winter_date = day("2026-01-15");
        let winter_utc = winter_date.to_epoch_days() * 86_400 + 5 * 3_600 + 30 * 60;
        assert_eq!(
            convert_tz_to_local(winter_date, 30 * 60, "America/New_York"),
            flux_core::date::local_date_time_from_unix(winter_utc)
        );
        let summer_date = day("2026-07-15");
        let summer_utc = summer_date.to_epoch_days() * 86_400 + 4 * 3_600 + 30 * 60;
        assert_eq!(
            convert_tz_to_local(summer_date, 30 * 60, "America/New_York"),
            flux_core::date::local_date_time_from_unix(summer_utc)
        );
        assert!(parse_hms("246000").is_none());
        assert!(parse_hms("235900").is_some());
        assert!(parse_hms("9999").is_none());
    }

    #[test]
    fn preserves_tzid_case_and_handles_leap_second_end_to_end() {
        let (name, params, _) =
            parse_property("DTSTART;TZID=America/New_York;VALUE=date-time:20260115T003000");
        assert_eq!(name, "DTSTART");
        assert_eq!(
            params.get("TZID").map(String::as_str),
            Some("America/New_York")
        );
        assert_eq!(params.get("VALUE").map(String::as_str), Some("date-time"));

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:mixed\nSUMMARY:Mixed TZ\n\
DTSTART;TZID=America/New_York:20260115T003000\n\
DTEND;TZID=America/New_York:20260115T013000\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-02-01")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        let expected = convert_tz_to_local(day("2026-01-15"), 30 * 60, "America/New_York").0;
        assert_eq!(occurrences[0].start, expected);

        let leap = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:leap\nSUMMARY:Leap\n\
DTSTART;TZID=America/New_York:20260115T235960\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(leap, day("2026-01-01"), day("2026-02-01")).expect("parse");
        assert_eq!(occurrences.len(), 1);
        let expected = convert_tz_to_local(
            day("2026-01-15"),
            23 * 3_600 + 59 * 60 + 59,
            "America/New_York",
        )
        .0;
        assert_eq!(occurrences[0].start, expected);
    }

    #[test]
    fn fallback_uid_hashes_normalized_content_without_colliding() {
        let ics = "BEGIN:VCALENDAR\n\
BEGIN:VEVENT\nSUMMARY:会议\nDTSTART;VALUE=DATE:20260601\nLOCATION:Room A\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:会议\nDTSTART;VALUE=DATE:20260601\nLOCATION:Room B\nEND:VEVENT\n\
END:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-12-31")).expect("parse");
        assert_eq!(occurrences.len(), 2);
        assert_ne!(occurrences[0].uid, occurrences[1].uid);
        assert!(occurrences[0].uid.starts_with("flux-"));
        assert!(occurrences[1].uid.starts_with("flux-"));
    }

    #[test]
    fn rrule_until_utc_respects_source_timezone_across_midnight() {
        // UTC+8 (Asia/Shanghai): event at 01:00 CST = 17:00Z previous day.
        // Instances: Mar 1 01:00 CST (Feb 28 17:00Z), Mar 2 01:00 CST (Mar 1 17:00Z), Mar 3 01:00 CST (Mar 2 17:00Z).
        // UNTIL=20260301T170000Z should include Mar 1 and Mar 2 (CST), and exclude Mar 3 (CST).
        let ics_shanghai = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:cst-until\nSUMMARY:CST\n\
DTSTART;TZID=Asia/Shanghai:20260301T010000\n\
DTEND;TZID=Asia/Shanghai:20260301T020000\n\
RRULE:FREQ=DAILY;UNTIL=20260301T170000Z\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occ_cst =
            parse_ics(ics_shanghai, day("2026-02-25"), day("2026-03-10")).expect("parse cst");
        assert_eq!(occ_cst.len(), 2);

        // UTC-5 (America/New_York): event at 22:00 EST = 03:00Z next day.
        // Instances: Jan 1 22:00 EST (Jan 2 03:00Z), Jan 2 22:00 EST (Jan 3 03:00Z), Jan 3 22:00 EST (Jan 4 03:00Z).
        // UNTIL=20260103T030000Z should include Jan 1 and Jan 2 (EST), and exclude Jan 3 (EST).
        let ics_ny = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:est-until\nSUMMARY:EST\n\
DTSTART;TZID=America/New_York:20260101T220000\n\
DTEND;TZID=America/New_York:20260101T230000\n\
RRULE:FREQ=DAILY;UNTIL=20260103T030000Z\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occ_ny = parse_ics(ics_ny, day("2025-12-30"), day("2026-01-10")).expect("parse est");
        assert_eq!(occ_ny.len(), 2);
    }

    #[test]
    fn duration_timed_event_crosses_midnight_into_next_day() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:overnight-dur\nSUMMARY:Overnight\n\
DTSTART:20260501T230000\n\
DURATION:PT2H\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occ = parse_ics(ics, day("2026-05-01"), day("2026-05-05")).expect("parse");
        assert_eq!(occ.len(), 1);
        assert_eq!(occ[0].start, day("2026-05-01"));
        assert_eq!(occ[0].end, day("2026-05-02"));
    }

    #[test]
    fn rrule_exdate_and_until_preserve_tzid_instant_identity() {
        // Daily event in America/New_York at 22:00 EST (03:00Z next day).
        // EXDATE is given in UTC (matching Jan 2 22:00 EST = Jan 3 03:00Z).
        // UNTIL is given in America/New_York local time (Jan 3 22:00 EST = Jan 4 03:00Z).
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:ny-exdate-until\nSUMMARY:NY\n\
DTSTART;TZID=America/New_York:20260101T220000\n\
DTEND;TZID=America/New_York:20260101T230000\n\
RRULE:FREQ=DAILY;UNTIL=20260103T220000\n\
EXDATE:20260103T030000Z\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occ = parse_ics(ics, day("2025-12-30"), day("2026-01-10")).expect("parse");
        // Jan 1 and Jan 3 EST remain; Jan 2 EST (20260103T030000Z) is excluded.
        assert_eq!(occ.len(), 2);
    }
}
