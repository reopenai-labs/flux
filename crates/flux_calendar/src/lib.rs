mod ics;

use std::io::Read as _;
use std::time::Duration;

use flux_config::{CalendarSubscription, CalendarSubscriptionRole};
use flux_core::{CalendarEventRange, CalendarEventRole, SimpleDate};
use thiserror::Error;

pub use ics::{CalendarOccurrence, parse_ics};

/// Errors raised while fetching or parsing calendar subscriptions.
#[derive(Debug, Error)]
pub enum CalendarError {
    /// Failed to read the calendar source.
    #[error("failed to fetch calendar source: {0}")]
    Fetch(String),
    /// Failed to parse the iCalendar payload.
    #[error("failed to parse ics: {0}")]
    Parse(String),
}

/// Fetches an `.ics` document from an HTTP(S)/webcal URL or a local file path.
pub fn fetch_ics_text(source: &str) -> Result<String, CalendarError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(CalendarError::Fetch("日历地址为空".into()));
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("webcal://") {
        format!("https://{rest}")
    } else {
        trimmed.to_string()
    };
    if normalized.starts_with("http://") || normalized.starts_with("https://") {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(20))
            .user_agent("Flux Calendar/0.1")
            .build();
        let response = agent
            .get(&normalized)
            .call()
            .map_err(|err| CalendarError::Fetch(err.to_string()))?;
        let mut body = String::new();
        let mut reader = response.into_reader().take(4 * 1024 * 1024);
        reader
            .read_to_string(&mut body)
            .map_err(|err| CalendarError::Fetch(err.to_string()))?;
        return Ok(body);
    }
    let path = if let Some(rest) = trimmed.strip_prefix("file://") {
        rest.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        match std::env::var("HOME") {
            Ok(home) => format!("{home}/{rest}"),
            Err(_) => trimmed.to_string(),
        }
    } else {
        trimmed.to_string()
    };
    std::fs::read_to_string(&path).map_err(|err| CalendarError::Fetch(format!("{path}: {err}")))
}

/// Parses a subscription's `.ics` content, expands recurrences inside the
/// window, and classifies each occurrence into a calendar event range.
pub fn parse_subscription(
    subscription: &CalendarSubscription,
    ics_text: &str,
    window_start: SimpleDate,
    window_end: SimpleDate,
) -> Result<Vec<CalendarEventRange>, CalendarError> {
    let occurrences = parse_ics(ics_text, window_start, window_end)?;
    Ok(classify_occurrences(subscription, &occurrences))
}

/// Classifies raw occurrences using the subscription role and keyword rules.
pub fn classify_occurrences(
    subscription: &CalendarSubscription,
    occurrences: &[CalendarOccurrence],
) -> Vec<CalendarEventRange> {
    let mut ranges = Vec::with_capacity(occurrences.len());
    // Some rich feeds (e.g. Apple/iCloud Chinese holidays) mix real
    // WORK-HOLIDAY / ALTERNATE-WORKDAY entries with informational cultural
    // events (solar terms, festivals). When the feed carries that metadata,
    // unflagged entries are ignored unless the subscription is display-only.
    let has_special_day_metadata = occurrences
        .iter()
        .any(|occurrence| occurrence.special_day.is_some());
    for occurrence in occurrences {
        let summary = occurrence.summary.trim();
        let is_work_keyword = subscription
            .work_keywords
            .iter()
            .filter(|keyword| !keyword.trim().is_empty())
            .any(|keyword| summary.contains(keyword.trim()));
        let role = match occurrence.special_day.as_deref() {
            Some("WORK-HOLIDAY") => Some(CalendarEventRole::Rest),
            Some("ALTERNATE-WORKDAY") => Some(CalendarEventRole::Work),
            _ => {
                if is_work_keyword {
                    Some(CalendarEventRole::Work)
                } else if has_special_day_metadata {
                    (subscription.role == CalendarSubscriptionRole::Display)
                        .then_some(CalendarEventRole::Display)
                } else {
                    Some(match subscription.role {
                        CalendarSubscriptionRole::Rest => CalendarEventRole::Rest,
                        CalendarSubscriptionRole::Work => CalendarEventRole::Work,
                        CalendarSubscriptionRole::Display => CalendarEventRole::Display,
                    })
                }
            }
        };
        let Some(role) = role else {
            continue;
        };
        let start = occurrence.start.min(occurrence.end);
        let end = occurrence.end.max(occurrence.start);
        let cleaned = clean_summary(summary);
        ranges.push(CalendarEventRange {
            subscription_id: subscription.id.clone(),
            summary: if cleaned.is_empty() {
                "未命名日程".to_string()
            } else {
                cleaned
            },
            start,
            end,
            role,
        });
    }
    ranges
}

fn clean_summary(summary: &str) -> String {
    let trimmed = summary.trim();
    for suffix in ["（休）", "(休)", "（班）", "(班)", "（调休）", "(调休)"] {
        if let Some(stripped) = trimmed.strip_suffix(suffix) {
            return stripped.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Fetches, parses, and classifies a subscription within the given date window.
pub fn sync_subscription(
    subscription: &CalendarSubscription,
    window_start: SimpleDate,
    window_end: SimpleDate,
) -> Result<Vec<CalendarEventRange>, CalendarError> {
    let text = fetch_ics_text(&subscription.url)?;
    parse_subscription(subscription, &text, window_start, window_end)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use flux_config::{CalendarSubscription, CalendarSubscriptionRole};
    use flux_core::{CalendarEventRole, SimpleDate};

    use super::{classify_occurrences, fetch_ics_text, parse_subscription};
    use crate::ics::parse_ics;

    fn day(iso: &str) -> SimpleDate {
        SimpleDate::parse_iso(iso).expect("valid date")
    }

    #[test]
    fn parses_holiday_feed_with_makeup_keywords() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:national-day-2026\r\n\
SUMMARY:国庆节\r\n\
DTSTART;VALUE=DATE:20261001\r\n\
DTEND;VALUE=DATE:20261008\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:makeup-20261010\r\n\
SUMMARY:调休上班\r\n\
DTSTART;VALUE=DATE:20261010\r\n\
DTEND;VALUE=DATE:20261011\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let subscription = CalendarSubscription::new("cn", "中国节假日", "local.ics");
        let ranges = parse_subscription(&subscription, ics, day("2026-01-01"), day("2026-12-31"))
            .expect("parse ok");
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0].summary, "国庆节");
        assert_eq!(ranges[0].start, day("2026-10-01"));
        assert_eq!(ranges[0].end, day("2026-10-07"));
        assert_eq!(ranges[0].role, CalendarEventRole::Rest);
        assert_eq!(ranges[1].summary, "调休上班");
        assert_eq!(ranges[1].start, day("2026-10-10"));
        assert_eq!(ranges[1].end, day("2026-10-10"));
        assert_eq!(ranges[1].role, CalendarEventRole::Work);
    }

    #[test]
    fn expands_yearly_and_exdate_rules() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:new-year\nSUMMARY:元旦\n\
DTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:20260102\n\
RRULE:FREQ=YEARLY;COUNT=3\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2030-12-31")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![day("2026-01-01"), day("2027-01-01"), day("2028-01-01")]
        );

        let ics_ex = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:x\nSUMMARY:测试\n\
DTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:20260102\n\
RRULE:FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=1\nEXDATE;VALUE=DATE:20270101\n\
END:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics_ex, day("2026-01-01"), day("2028-12-31")).expect("parse");
        let starts: Vec<_> = occurrences.iter().map(|o| o.start).collect();
        assert_eq!(starts, vec![day("2026-01-01"), day("2028-01-01")]);
    }

    #[test]
    fn expands_nth_weekday_and_handles_line_folding() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:thanks\n\
SUMMARY:Thanksgi\n ving Day\nDTSTART;VALUE=DATE:20251127\nDTEND;VALUE=DATE:20251128\n\
RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=4TH\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2027-12-31")).expect("parse");
        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences[0].summary, "Thanksgiving Day");
        assert_eq!(occurrences[0].start, day("2026-11-26"));
        assert_eq!(occurrences[1].start, day("2027-11-25"));
    }

    #[test]
    fn handles_cancelled_and_recurrence_overrides() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:weekly\nSUMMARY:周会\n\
DTSTART:20261201T100000\nDTEND:20261201T110000\nRRULE:FREQ=WEEKLY;COUNT=3\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:weekly\nRECURRENCE-ID:20261208T100000\nSUMMARY:周会（改期）\n\
DTSTART:20261209T100000\nDTEND:20261209T110000\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:weekly\nRECURRENCE-ID:20261215T100000\n\
DTSTART:20261215T100000\nDTEND:20261215T110000\nSTATUS:CANCELLED\nEND:VEVENT\nEND:VCALENDAR\n";
        let occurrences = parse_ics(ics, day("2026-01-01"), day("2026-12-31")).expect("parse");
        let dates: Vec<_> = occurrences
            .iter()
            .map(|o| (o.start, o.summary.as_str()))
            .collect();
        assert_eq!(
            dates,
            vec![
                (day("2026-12-01"), "周会"),
                (day("2026-12-09"), "周会（改期）"),
            ]
        );
    }

    #[test]
    fn classify_respects_display_role_and_keywords() {
        let subscription = CalendarSubscription {
            id: "s".into(),
            name: "display".into(),
            url: "local.ics".into(),
            enabled: true,
            role: CalendarSubscriptionRole::Display,
            work_keywords: vec!["班".into()],
        };
        let occurrences = parse_ics(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nSUMMARY:活动\n\
DTSTART;VALUE=DATE:20260501\nDTEND;VALUE=DATE:20260503\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:b\nSUMMARY:补班\nDTSTART;VALUE=DATE:20260509\nDTEND;VALUE=DATE:20260510\n\
END:VEVENT\nEND:VCALENDAR\n",
            day("2026-01-01"),
            day("2026-12-31"),
        )
        .expect("parse");
        let ranges = classify_occurrences(&subscription, &occurrences);
        assert_eq!(ranges[0].role, CalendarEventRole::Display);
        assert_eq!(ranges[0].end, day("2026-05-02"));
        assert_eq!(ranges[1].role, CalendarEventRole::Work);
    }

    #[test]
    fn classifies_apple_special_day_metadata_and_ignores_info_events() {
        let ics = "BEGIN:VCALENDAR\n\
BEGIN:VEVENT\nUID:rest\nSUMMARY:春节（休）\nDTSTART;VALUE=DATE:20260215\n\
DTEND;VALUE=DATE:20260224\nX-APPLE-SPECIAL-DAY:WORK-HOLIDAY\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:work\nSUMMARY:春节（班）\nDTSTART;VALUE=DATE:20260214\n\
X-APPLE-SPECIAL-DAY:ALTERNATE-WORKDAY\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:info\nSUMMARY:立春\nDTSTART;VALUE=DATE:20260204\nEND:VEVENT\n\
END:VCALENDAR\n";
        let subscription = CalendarSubscription::new("cn", "中国节假日", "local.ics");
        let ranges = parse_subscription(&subscription, ics, day("2026-01-01"), day("2026-12-31"))
            .expect("parse ok");
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0].role, CalendarEventRole::Work);
        assert_eq!(ranges[0].start, day("2026-02-14"));
        assert_eq!(ranges[1].role, CalendarEventRole::Rest);
        assert_eq!(ranges[1].start, day("2026-02-15"));
        assert_eq!(ranges[1].end, day("2026-02-23"));
        assert_eq!(ranges[0].summary, "春节");
        assert_eq!(ranges[1].summary, "春节");
        assert!(ranges.iter().all(|range| range.summary != "立春"));
    }

    #[test]
    fn fetches_local_ics_file() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("holidays.ics");
        std::fs::write(&path, "BEGIN:VCALENDAR\nEND:VCALENDAR\n")?;
        let text = fetch_ics_text(path.to_string_lossy().as_ref())?;
        assert!(text.contains("VCALENDAR"));
        Ok(())
    }
}
