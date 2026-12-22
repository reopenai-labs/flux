mod ics;

use std::io::Read;
use std::net::ToSocketAddrs as _;
use std::time::Duration;

use flux_config::{CalendarSubscription, CalendarSubscriptionRole};
use flux_core::{CalendarEventRange, CalendarEventRole, CivilDate};
use thiserror::Error;

pub use ics::CalendarOccurrence;
pub(crate) use ics::parse_ics;

/// Errors raised while fetching or parsing calendar subscriptions.
#[derive(Debug, Error)]
pub enum CalendarError {
    /// Network/domain/connection failure while fetching the calendar source.
    #[error("failed to fetch calendar source: {0}")]
    Network(String),
    /// The remote calendar source timed out.
    #[error("calendar source timed out: {0}")]
    Timeout(String),
    /// The server rejected the request with an HTTP error status.
    #[error("calendar source returned HTTP {status}")]
    HttpStatus { status: u16 },
    /// The configured local calendar file does not exist.
    #[error("calendar file not found: {0}")]
    NotFound(String),
    /// The calendar payload exceeds the supported size limit.
    #[error("calendar source exceeds 4 MiB limit")]
    TooLarge,
    /// The calendar content is not valid UTF-8 or cannot be interpreted.
    #[error("invalid calendar format: {0}")]
    InvalidFormat(String),
    /// Failed to parse the iCalendar payload.
    #[error("failed to parse ics: {0}")]
    Parse(String),
    /// Local filesystem error while reading the calendar file.
    #[error("calendar source I/O error: {0}")]
    Io(String),
}

impl CalendarError {
    /// User-facing Chinese hint for this error, safe to display directly in the UI.
    pub fn user_message(&self) -> String {
        match self {
            Self::Network(_) => "无法连接该日历地址，请检查网络或链接是否正确".into(),
            Self::Timeout(_) => "获取日历超时，请稍后重试".into(),
            Self::HttpStatus {
                status: 401 | 403 | 404,
            } => "日历地址不可访问，请检查订阅链接或权限".into(),
            Self::HttpStatus { .. } => "获取日历失败，请稍后重试".into(),
            Self::NotFound(_) => "找不到该本地日历文件，请检查路径".into(),
            Self::InvalidFormat(_) | Self::Parse(_) => {
                "日历文件格式无法识别，请确认是有效的 .ics 文件".into()
            }
            Self::TooLarge => "日历文件过大，无法导入".into(),
            Self::Io(_) => "无法读取该本地日历文件，请检查路径".into(),
        }
    }
}

const MAX_ICS_BYTES: usize = 4 * 1024 * 1024;
const MAX_HTTP_REDIRECTS: usize = 5;

/// Validates a user-entered calendar subscription source (HTTP(S)/webcal URL,
/// `file://` URI, or local `.ics` file path).
pub fn validate_subscription_url(source: &str) -> Result<(), String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("请填写日历订阅地址".into());
    }
    if trimmed.contains('\0') || trimmed.chars().any(char::is_control) {
        return Err("日历地址包含非法控制字符".into());
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.starts_with("http://")
        || lowered.starts_with("https://")
        || lowered.starts_with("webcal://")
    {
        let normalized = if lowered.starts_with("webcal://") {
            format!("https://{}", trimmed.get(9..).unwrap_or(""))
        } else {
            trimmed.to_string()
        };
        flux_core::validate_external_url(&normalized).map_err(|err| err.to_string())?;
        return Ok(());
    }
    if lowered.starts_with("file://") {
        let decoded =
            decode_file_uri(trimmed.get(7..).unwrap_or("")).map_err(|err| err.user_message())?;
        validate_local_ics_extension(&decoded).map_err(|err| err.user_message())?;
        return Ok(());
    }
    if trimmed.contains("://") {
        return Err("仅支持 https://、http://、webcal:// 或本地 .ics 文件".into());
    }
    validate_local_ics_extension(trimmed).map_err(|err| err.user_message())?;
    Ok(())
}

fn validate_local_ics_extension(path: &str) -> Result<(), CalendarError> {
    if path.contains('\0') {
        return Err(CalendarError::InvalidFormat(
            "local calendar path contains NUL byte".into(),
        ));
    }
    let is_ics = std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ics"));
    if !is_ics {
        return Err(CalendarError::InvalidFormat(format!(
            "{path}: local calendar source must be a .ics file"
        )));
    }
    Ok(())
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || a == 0 // 0.0.0.0/8 "this network"
                || (a == 100 && (b & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
                || (a == 192 && b == 0 && c == 0) // 192.0.0.0/24 IETF protocol assignments
                || (a == 192 && b == 0 && c == 2) // 192.0.2.0/24 TEST-NET-1
                || (a == 198 && (b == 18 || b == 19)) // 198.18.0.0/15 benchmarking
                || (a == 198 && b == 51 && c == 100) // 198.51.100.0/24 TEST-NET-2
                || (a == 203 && b == 0 && c == 113) // 203.0.113.0/24 TEST-NET-3
                || a >= 240 // 240.0.0.0/4 reserved
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(std::net::IpAddr::V4(mapped));
            }
            let segments = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (segments[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
                || (segments[0] == 0x2001 && segments[1] == 0x0db8) // 2001:db8::/32 documentation
                || (segments[0] == 0x0100 && segments[1] == 0 && segments[2] == 0 && segments[3] == 0) // 100::/64 discard
        }
    }
}

fn extract_host_and_port(url: &str) -> Result<(String, u16), CalendarError> {
    let lower = url.to_ascii_lowercase();
    let (rest, default_port) = if lower.starts_with("https://") {
        (&url[8..], 443_u16)
    } else if lower.starts_with("http://") {
        (&url[7..], 80_u16)
    } else {
        return Err(CalendarError::InvalidFormat(
            "only http:// and https:// URLs are allowed".into(),
        ));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(CalendarError::InvalidFormat("invalid URL authority".into()));
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(end) = bracketed.find(']') else {
            return Err(CalendarError::InvalidFormat("unclosed IPv6 host".into()));
        };
        let host = &bracketed[..end];
        let after = &bracketed[end + 1..];
        let port = if let Some(port_str) = after.strip_prefix(':') {
            port_str
                .parse::<u16>()
                .map_err(|_| CalendarError::InvalidFormat("invalid port".into()))?
        } else if after.is_empty() {
            default_port
        } else {
            return Err(CalendarError::InvalidFormat("invalid authority".into()));
        };
        return Ok((host.to_string(), port));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        let port = port_str
            .parse::<u16>()
            .map_err(|_| CalendarError::InvalidFormat("invalid port".into()))?;
        Ok((host.to_string(), port))
    } else {
        Ok((authority.to_string(), default_port))
    }
}

fn validate_remote_hop(url: &str) -> Result<Vec<std::net::SocketAddr>, CalendarError> {
    flux_core::validate_external_url(url)
        .map_err(|err| CalendarError::InvalidFormat(err.to_string()))?;
    let (host, port) = extract_host_and_port(url)?;
    let host_lower = host.to_ascii_lowercase();
    if host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host
            .rsplit('.')
            .next()
            .is_some_and(|label| label.eq_ignore_ascii_case("local"))
    {
        return Err(CalendarError::Network(
            "refusing to fetch calendar from local/loopback host".into(),
        ));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if is_disallowed_ip(ip) {
            return Err(CalendarError::Network(
                "refusing to fetch calendar from private or loopback IP".into(),
            ));
        }
        return Ok(vec![std::net::SocketAddr::new(ip, port)]);
    }
    let addrs = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|err| CalendarError::Network(err.to_string()))?;
    let mut validated = Vec::new();
    for addr in addrs {
        if is_disallowed_ip(addr.ip()) {
            return Err(CalendarError::Network(
                "refusing to fetch calendar resolving to private or loopback IP".into(),
            ));
        }
        validated.push(addr);
    }
    if validated.is_empty() {
        return Err(CalendarError::Network(
            "failed to resolve calendar host".into(),
        ));
    }
    Ok(validated)
}

fn resolve_redirect_url(base: &str, location: &str) -> Result<String, CalendarError> {
    let trimmed = location.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(CalendarError::InvalidFormat(
            "invalid redirect Location header".into(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("webcal://") {
        return Ok(format!("https://{}", trimmed.get(9..).unwrap_or("")));
    }
    let Some(scheme_end) = base.find("://") else {
        return Err(CalendarError::InvalidFormat("invalid base URL".into()));
    };
    let scheme = &base[..scheme_end];
    if let Some(rest) = trimmed.strip_prefix("//") {
        return Ok(format!("{scheme}://{rest}"));
    }
    let after_scheme = &base[scheme_end + 3..];
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let origin = &base[..scheme_end + 3 + authority_end];
    if trimmed.starts_with('/') {
        return Ok(format!("{origin}{trimmed}"));
    }
    if trimmed.starts_with('?') {
        let before_query = base.split(['?', '#']).next().unwrap_or(base);
        return Ok(format!("{before_query}{trimmed}"));
    }
    if trimmed.starts_with('#') {
        let before_fragment = base.split('#').next().unwrap_or(base);
        return Ok(format!("{before_fragment}{trimmed}"));
    }
    let base_path_and_rest = &after_scheme[authority_end..];
    let base_path = base_path_and_rest
        .split(['?', '#'])
        .next()
        .unwrap_or(base_path_and_rest);
    let dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    Ok(format!("{origin}{dir}{trimmed}"))
}

fn pinned_http_agent(addrs: Vec<std::net::SocketAddr>) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .user_agent("Flux Calendar/0.1")
        .resolver(move |_netloc: &str| Ok(addrs.clone()))
        .build()
}

fn fetch_http_with_safe_redirects(initial_url: &str) -> Result<Vec<u8>, CalendarError> {
    let mut current = initial_url.to_string();
    for _ in 0..=MAX_HTTP_REDIRECTS {
        let pinned_addrs = validate_remote_hop(&current)?;
        let response = pinned_http_agent(pinned_addrs)
            .get(&current)
            .call()
            .map_err(|err| classify_ureq_error(&err))?;
        let status = response.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(location) = response.header("location") else {
                return Err(CalendarError::HttpStatus { status });
            };
            current = resolve_redirect_url(&current, location)?;
            continue;
        }
        return read_limited(response.into_reader(), false);
    }
    Err(CalendarError::Network("too many HTTP redirects".into()))
}

fn read_limited(reader: impl Read, is_local: bool) -> Result<Vec<u8>, CalendarError> {
    let mut bytes = Vec::new();
    reader
        .take(u64::try_from(MAX_ICS_BYTES + 1).unwrap_or(u64::MAX))
        .read_to_end(&mut bytes)
        .map_err(|err| {
            if is_local {
                CalendarError::Io(err.to_string())
            } else {
                CalendarError::Network(err.to_string())
            }
        })?;
    if bytes.len() > MAX_ICS_BYTES {
        return Err(CalendarError::TooLarge);
    }
    Ok(bytes)
}

fn percent_decode(input: &str) -> Result<String, CalendarError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            )
        {
            let decoded = u8::try_from(high * 16 + low).unwrap_or(0);
            out.push(decoded);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|err| CalendarError::InvalidFormat(format!("invalid file URI encoding: {err}")))
}

fn decode_file_uri(rest: &str) -> Result<String, CalendarError> {
    let path_part = if rest.starts_with('/') {
        rest
    } else if let Some(after_host) = rest
        .get(..9)
        .filter(|prefix| prefix.eq_ignore_ascii_case("localhost"))
        .and_then(|_| rest.get(9..))
        .filter(|path| path.starts_with('/'))
    {
        after_host
    } else {
        return Err(CalendarError::InvalidFormat(
            "file:// URI must target localhost or an absolute local path".into(),
        ));
    };
    let decoded = percent_decode(path_part)?;
    if decoded.contains('\0') {
        return Err(CalendarError::InvalidFormat(
            "file:// URI contains NUL byte".into(),
        ));
    }
    Ok(decoded)
}

/// Fetches an `.ics` document from an HTTP(S)/webcal URL or a local file path.
pub(crate) fn fetch_ics_text(source: &str) -> Result<String, CalendarError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(CalendarError::Network("日历地址为空".into()));
    }
    let lowered = trimmed.to_ascii_lowercase();
    let normalized = if lowered.starts_with("webcal://") {
        format!("https://{}", trimmed.get(9..).unwrap_or(""))
    } else {
        trimmed.to_string()
    };
    let normalized_lower = normalized.to_ascii_lowercase();
    if normalized_lower.starts_with("http://") || normalized_lower.starts_with("https://") {
        let bytes = fetch_http_with_safe_redirects(&normalized)?;
        return String::from_utf8(bytes).map_err(|err| {
            CalendarError::InvalidFormat(format!("invalid UTF-8 calendar body: {err}"))
        });
    }
    let path = if lowered.starts_with("file://") {
        decode_file_uri(trimmed.get(7..).unwrap_or(""))?
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        match std::env::var("HOME") {
            Ok(home) => format!("{home}/{rest}"),
            Err(_) => trimmed.to_string(),
        }
    } else {
        trimmed.to_string()
    };
    validate_local_ics_extension(&path)?;
    let file = open_regular_file(&path)?;
    let bytes = read_limited(file, true)?;
    String::from_utf8(bytes)
        .map_err(|err| CalendarError::InvalidFormat(format!("{path}: invalid UTF-8: {err}")))
}

fn open_regular_file(path: &str) -> Result<std::fs::File, CalendarError> {
    let open_result = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)
        }
        #[cfg(not(unix))]
        {
            std::fs::File::open(path)
        }
    };
    let file = open_result.map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            CalendarError::NotFound(path.to_string())
        } else {
            CalendarError::Io(format!("{path}: {err}"))
        }
    })?;
    let metadata = file
        .metadata()
        .map_err(|err| CalendarError::Io(format!("{path}: {err}")))?;
    if !metadata.is_file() {
        return Err(CalendarError::Io(format!("{path}: not a regular file")));
    }
    Ok(file)
}

fn classify_ureq_error(err: &ureq::Error) -> CalendarError {
    match err {
        ureq::Error::Status(status, _) => CalendarError::HttpStatus { status: *status },
        ureq::Error::Transport(transport) => {
            let detail = transport.to_string();
            let kind = transport.kind();
            if kind == ureq::ErrorKind::Io {
                if let Some(io_err) = std::error::Error::source(transport)
                    .and_then(|source| source.downcast_ref::<std::io::Error>())
                    && io_err.kind() == std::io::ErrorKind::TimedOut
                {
                    return CalendarError::Timeout(detail);
                }
                if detail.to_ascii_lowercase().contains("timed out")
                    || detail.to_ascii_lowercase().contains("timeout")
                {
                    return CalendarError::Timeout(detail);
                }
            }
            CalendarError::Network(detail)
        }
    }
}

/// Parses a subscription's `.ics` content, expands recurrences inside the
/// window, and classifies each occurrence into a calendar event range.
pub(crate) fn parse_subscription(
    subscription: &CalendarSubscription,
    ics_text: &str,
    window_start: CivilDate,
    window_end: CivilDate,
) -> Result<Vec<CalendarEventRange>, CalendarError> {
    let occurrences = parse_ics(ics_text, window_start, window_end)?;
    Ok(classify_occurrences(subscription, &occurrences))
}

/// Classifies raw occurrences using the subscription role and keyword rules.
pub(crate) fn classify_occurrences(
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
    window_start: CivilDate,
    window_end: CivilDate,
) -> Result<Vec<CalendarEventRange>, CalendarError> {
    let text = fetch_ics_text(&subscription.url)?;
    parse_subscription(subscription, &text, window_start, window_end)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use flux_config::{CalendarSubscription, CalendarSubscriptionRole};
    use flux_core::{CalendarEventRole, CivilDate};

    use super::{classify_occurrences, fetch_ics_text, parse_subscription};
    use crate::ics::parse_ics;

    fn day(iso: &str) -> CivilDate {
        CivilDate::parse_iso(iso).expect("valid date")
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

    #[cfg(unix)]
    #[test]
    fn rejects_fifo_without_blocking() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let fifo_path = temp.path().join("calendar.ics");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()?;
        assert!(status.success(), "mkfifo failed");
        let err = fetch_ics_text(fifo_path.to_string_lossy().as_ref())
            .expect_err("FIFO must be rejected without blocking");
        assert!(matches!(err, super::CalendarError::Io(_)));
        Ok(())
    }

    #[test]
    fn resolves_query_and_fragment_redirects_preserving_path() {
        let query =
            super::resolve_redirect_url("https://example.com/cal/feed.ics?old=1", "?token=2")
                .expect("query redirect");
        assert_eq!(query, "https://example.com/cal/feed.ics?token=2");

        let frag = super::resolve_redirect_url("https://example.com/cal/feed.ics?a=1#old", "#sec")
            .expect("fragment redirect");
        assert_eq!(frag, "https://example.com/cal/feed.ics?a=1#sec");

        assert!(
            super::resolve_redirect_url("https://example.com/cal/feed.ics", "bad\r\nheader")
                .is_err()
        );
    }

    #[test]
    fn rejects_reserved_ips_and_backslash_authority() {
        assert!(super::is_disallowed_ip("0.1.2.3".parse().expect("ip")));
        assert!(super::is_disallowed_ip("100.64.0.1".parse().expect("ip")));
        assert!(super::is_disallowed_ip("198.51.100.1".parse().expect("ip")));
        assert!(super::is_disallowed_ip("2001:db8::1".parse().expect("ip")));
        assert!(!super::is_disallowed_ip(
            "93.184.216.34".parse().expect("ip")
        ));
        assert!(super::extract_host_and_port("https://example.com\\@evil.com/a.ics").is_err());
    }
}
