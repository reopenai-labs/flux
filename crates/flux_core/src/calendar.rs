use std::collections::{BTreeMap, HashMap};

use crate::{CivilDate, ProjectId, TaskId};

/// Resolution scope used when querying a [`WorkCalendar`].
///
/// Project-scoped queries (timeline backdrops, calendar track) pass only a
/// project id; task-specific statistics pass both the project and task id so
/// task-level manual overrides can take precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorkScope {
    pub project_id: ProjectId,
    pub task_id: Option<TaskId>,
}

impl WorkScope {
    /// Scope for project-wide queries (no task-level overrides applied).
    pub const fn project(project_id: ProjectId) -> Self {
        Self {
            project_id,
            task_id: None,
        }
    }

    /// Scope for a single task inside its project.
    pub const fn task(project_id: ProjectId, task_id: TaskId) -> Self {
        Self {
            project_id,
            task_id: Some(task_id),
        }
    }
}

/// Semantic role assigned to a synced calendar event occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalendarEventRole {
    /// Day is a rest day (public holiday / company holiday).
    Rest,
    /// Day is a working day (make-up workday / adjusted schedule).
    Work,
    /// Display-only event that does not affect workday classification.
    Display,
}

impl CalendarEventRole {
    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Work => "work",
            Self::Display => "display",
        }
    }

    /// Parses a stored role string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "rest" => Some(Self::Rest),
            "work" => Some(Self::Work),
            "display" => Some(Self::Display),
            _ => None,
        }
    }
}

/// A calendar event occurrence expanded to an inclusive local date range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEventRange {
    pub subscription_id: String,
    pub summary: String,
    pub start: CivilDate,
    /// Inclusive end date (always `>= start`).
    pub end: CivilDate,
    pub role: CalendarEventRole,
}

/// Effect of a manual workday override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverrideEffect {
    /// Turns a rest day into a working day (overtime / make-up work).
    Work,
    /// Turns a working day into a rest day (company shutdown / team rest).
    Rest,
}

impl OverrideEffect {
    /// Canonical storage identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Rest => "rest",
        }
    }

    /// Parses a stored effect string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "work" => Some(Self::Work),
            "rest" => Some(Self::Rest),
            _ => None,
        }
    }
}

/// A manual override applied to an inclusive date range.
///
/// `task_id = Some(_)` is a task-level override (highest priority),
/// `project_id = Some(_)` with no task is project-level, and both `None` is a
/// global override. Scope priority is task > project > global; ties inside a
/// scope are resolved in favor of the newest record (largest `id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkdayOverride {
    pub id: i64,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    pub start: CivilDate,
    /// Inclusive end date (always `>= start`).
    pub end: CivilDate,
    pub effect: OverrideEffect,
    pub note: String,
}

impl WorkdayOverride {
    fn scope_rank(&self, scope: WorkScope) -> Option<u8> {
        if let Some(task_id) = self.task_id {
            (self.project_id == Some(scope.project_id) && scope.task_id == Some(task_id))
                .then_some(3)
        } else if let Some(project_id) = self.project_id {
            (project_id == scope.project_id).then_some(2)
        } else {
            Some(1)
        }
    }

    fn covers(&self, date: CivilDate) -> bool {
        self.start <= date && date <= self.end
    }

    fn display_name(&self) -> &str {
        let trimmed = self.note.trim();
        if trimmed.is_empty() {
            match self.effect {
                OverrideEffect::Work => "加班",
                OverrideEffect::Rest => "休息",
            }
        } else {
            trimmed
        }
    }
}

/// Classification of a single calendar day within a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayKind {
    /// Regular working day (Monday–Friday by default).
    Workday,
    /// Regular weekend day.
    Weekend,
    /// Rest day from a subscribed holiday calendar.
    Holiday { name: String, source: String },
    /// Make-up working day from a subscribed calendar (e.g. 调休补班).
    MakeupWorkday { name: String, source: String },
    /// Rest day turned into a working day by a manual override.
    Overtime { name: String },
    /// Working day turned into a rest day by a manual override.
    ManualRest { name: String },
}

impl DayKind {
    /// Short Chinese label used in tooltips and detail panels.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Workday => "工作日",
            Self::Weekend => "周末",
            Self::Holiday { .. } => "节假日",
            Self::MakeupWorkday { .. } => "调休补班",
            Self::Overtime { .. } => "加班日",
            Self::ManualRest { .. } => "休息日",
        }
    }
}

/// Kind of a contiguous calendar span shown in the timeline footer track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalendarSpanKind {
    Holiday,
    MakeupWorkday,
    Overtime,
    ManualRest,
    /// Display-only calendar event.
    Event,
}

/// A contiguous range of days with the same calendar classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarSpan {
    pub start: CivilDate,
    /// Inclusive end date.
    pub end: CivilDate,
    pub kind: CalendarSpanKind,
    pub name: String,
    /// Subscription id when sourced from a calendar subscription.
    pub source: String,
}

impl CalendarSpan {
    /// Number of calendar days in this span (inclusive).
    pub fn calendar_days(&self) -> i64 {
        self.start.days_between(self.end) + 1
    }
}

#[derive(Debug, Clone)]
struct EventEntry {
    role: CalendarEventRole,
    summary: String,
    subscription_id: String,
}

#[derive(Debug, Clone, Default)]
struct DayEntries {
    events: Vec<usize>,
    overrides: Vec<usize>,
}

enum KindRef<'a> {
    Workday,
    Weekend,
    Holiday(&'a str, &'a str),
    MakeupWorkday(&'a str, &'a str),
    Overtime(&'a str),
    ManualRest(&'a str),
}

/// Resolved work calendar combining subscribed calendar events with manual
/// workday overrides.
///
/// The calendar is immutable after construction and query-only; it performs no
/// IO and is safe to share across UI rendering paths.
#[derive(Debug, Clone, Default)]
pub struct WorkCalendar {
    days: BTreeMap<i64, DayEntries>,
    events: Vec<EventEntry>,
    overrides: Vec<WorkdayOverride>,
}

/// Hard upper bound (10 years) on the number of days a single event or override
/// range may expand into, preventing runaway memory/CPU for malformed feeds.
const MAX_RANGE_DAYS: i64 = 3_660;

fn bounded_end_day(start_day: i64, end_day: i64) -> i64 {
    let max_end = start_day.saturating_add(MAX_RANGE_DAYS - 1);
    end_day.min(max_end)
}

impl WorkCalendar {
    /// Builds a calendar from expanded subscription events and manual overrides.
    pub fn new(
        events: impl IntoIterator<Item = CalendarEventRange>,
        overrides: impl IntoIterator<Item = WorkdayOverride>,
    ) -> Self {
        let mut days: BTreeMap<i64, DayEntries> = BTreeMap::new();
        let mut stored_events: Vec<EventEntry> = Vec::new();
        for event in events {
            let start = event.start.min(event.end);
            let end = event.end.max(event.start);
            let start_day = start.to_epoch_days();
            let end_day = bounded_end_day(start_day, end.to_epoch_days());
            let event_index = stored_events.len();
            stored_events.push(EventEntry {
                role: event.role,
                summary: event.summary,
                subscription_id: event.subscription_id,
            });
            for day in start_day..=end_day {
                days.entry(day).or_default().events.push(event_index);
            }
        }
        let mut stored_overrides: Vec<WorkdayOverride> = Vec::new();
        for override_item in overrides {
            let start = override_item.start.min(override_item.end);
            let end = override_item.end.max(override_item.start);
            let mut normalized = override_item;
            normalized.start = start;
            normalized.end = end;
            let start_day = start.to_epoch_days();
            let end_day = bounded_end_day(start_day, end.to_epoch_days());
            let override_index = stored_overrides.len();
            stored_overrides.push(normalized);
            for day in start_day..=end_day {
                days.entry(day).or_default().overrides.push(override_index);
            }
        }
        Self {
            days,
            events: stored_events,
            overrides: stored_overrides,
        }
    }

    /// A calendar with only the default Monday–Friday workweek rule.
    pub fn weekday_only() -> Self {
        Self::default()
    }

    fn effective_override_in<'a>(
        entries: &'a DayEntries,
        overrides: &'a [WorkdayOverride],
        date: CivilDate,
        scope: WorkScope,
    ) -> Option<&'a WorkdayOverride> {
        entries
            .overrides
            .iter()
            .filter_map(|&index| {
                let item = overrides.get(index)?;
                item.covers(date)
                    .then(|| item.scope_rank(scope).map(|rank| (rank, item.id, item)))
                    .flatten()
            })
            .max_by_key(|(rank, id, _)| (*rank, *id))
            .map(|(_, _, item)| item)
    }

    fn effective_override(&self, date: CivilDate, scope: WorkScope) -> Option<&WorkdayOverride> {
        let entries = self.days.get(&date.to_epoch_days())?;
        Self::effective_override_in(entries, &self.overrides, date, scope)
    }

    fn resolve_with_entries<'a>(
        &'a self,
        entries: Option<&'a DayEntries>,
        date: CivilDate,
        scope: WorkScope,
    ) -> KindRef<'a> {
        if let Some(entries) = entries {
            if let Some(manual) = Self::effective_override_in(entries, &self.overrides, date, scope)
            {
                return match manual.effect {
                    OverrideEffect::Work => KindRef::Overtime(manual.display_name()),
                    OverrideEffect::Rest => KindRef::ManualRest(manual.display_name()),
                };
            }
            // When multiple subscriptions define events on the same day, resolve
            // deterministically by lexicographically smallest `subscription_id`.
            let work = entries
                .events
                .iter()
                .filter_map(|&index| self.events.get(index))
                .filter(|event| event.role == CalendarEventRole::Work)
                .min_by(|left, right| left.subscription_id.cmp(&right.subscription_id));
            if let Some(work) = work {
                return KindRef::MakeupWorkday(&work.summary, &work.subscription_id);
            }
            let rest = entries
                .events
                .iter()
                .filter_map(|&index| self.events.get(index))
                .filter(|event| event.role == CalendarEventRole::Rest)
                .min_by(|left, right| left.subscription_id.cmp(&right.subscription_id));
            if let Some(rest) = rest {
                return KindRef::Holiday(&rest.summary, &rest.subscription_id);
            }
        }
        if date.is_weekend() {
            KindRef::Weekend
        } else {
            KindRef::Workday
        }
    }

    fn resolve(&self, date: CivilDate, scope: WorkScope) -> KindRef<'_> {
        let entries = self.days.get(&date.to_epoch_days());
        self.resolve_with_entries(entries, date, scope)
    }

    fn resolved_kind_is_workday(
        &self,
        entries: &DayEntries,
        date: CivilDate,
        scope: WorkScope,
    ) -> bool {
        matches!(
            self.resolve_with_entries(Some(entries), date, scope),
            KindRef::Workday | KindRef::MakeupWorkday(..) | KindRef::Overtime(_)
        )
    }

    /// Returns the resolved day classification for `date` within `scope`.
    pub fn day_kind(&self, date: CivilDate, scope: WorkScope) -> DayKind {
        match self.resolve(date, scope) {
            KindRef::Workday => DayKind::Workday,
            KindRef::Weekend => DayKind::Weekend,
            KindRef::Holiday(name, source) => DayKind::Holiday {
                name: name.to_string(),
                source: source.to_string(),
            },
            KindRef::MakeupWorkday(name, source) => DayKind::MakeupWorkday {
                name: name.to_string(),
                source: source.to_string(),
            },
            KindRef::Overtime(name) => DayKind::Overtime {
                name: name.to_string(),
            },
            KindRef::ManualRest(name) => DayKind::ManualRest {
                name: name.to_string(),
            },
        }
    }

    /// Returns whether `date` is a working day within `scope`.
    pub fn is_workday(&self, date: CivilDate, scope: WorkScope) -> bool {
        matches!(
            self.resolve(date, scope),
            KindRef::Workday | KindRef::MakeupWorkday(..) | KindRef::Overtime(_)
        )
    }

    /// Returns the effective manual override covering `date` in `scope`, if any.
    pub fn override_at(&self, date: CivilDate, scope: WorkScope) -> Option<&WorkdayOverride> {
        self.effective_override(date, scope)
    }

    /// Number of working days in the inclusive range `[start, end]`.
    pub fn workdays_inclusive(&self, start: CivilDate, end: CivilDate, scope: WorkScope) -> i64 {
        if end < start {
            return 0;
        }
        let lo = start.to_epoch_days();
        let hi = end.to_epoch_days();
        // Start from the O(1) weekday count and adjust only days carrying
        // calendar events or manual overrides.
        let mut count = start.workdays_inclusive(end);
        for (&day, entries) in self.days.range(lo..=hi) {
            let date = CivilDate::from_epoch_days(day);
            let actual_workday = self.resolved_kind_is_workday(entries, date, scope);
            let default_workday = !date.is_weekend();
            match (default_workday, actual_workday) {
                (false, true) => count += 1,
                (true, false) => count -= 1,
                _ => {}
            }
        }
        count.max(0)
    }

    /// Number of working days in the half-open interval `(start, end]`.
    ///
    /// Returns `0` when `end <= start`.
    pub fn workdays_after(&self, start: CivilDate, end: CivilDate, scope: WorkScope) -> i64 {
        if end <= start {
            return 0;
        }
        self.workdays_inclusive(start.add_days(1), end, scope)
    }

    /// First working day on or after `date`.
    pub fn next_workday_on_or_after(&self, date: CivilDate, scope: WorkScope) -> CivilDate {
        let mut cursor = date;
        for _ in 0..4000 {
            if self.is_workday(cursor, scope) {
                return cursor;
            }
            cursor = cursor.add_days(1);
        }
        cursor
    }

    /// Last working day on or before `date`.
    pub fn prev_workday_on_or_before(&self, date: CivilDate, scope: WorkScope) -> CivilDate {
        let mut cursor = date;
        for _ in 0..4000 {
            if self.is_workday(cursor, scope) {
                return cursor;
            }
            cursor = cursor.add_days(-1);
        }
        cursor
    }

    /// Snaps `date` to a working day in the direction of `reference`.
    ///
    /// Dates earlier than `reference` snap backwards to the previous working
    /// day; dates later than `reference` snap forwards to the next working
    /// day. This keeps drag/resize gestures responsive when crossing a long
    /// holiday or weekend instead of sticking at the original date.
    pub fn snap_near_reference(
        &self,
        date: CivilDate,
        reference: CivilDate,
        scope: WorkScope,
    ) -> CivilDate {
        match date.cmp(&reference) {
            std::cmp::Ordering::Less => self.prev_workday_on_or_before(date, scope),
            std::cmp::Ordering::Greater => self.next_workday_on_or_after(date, scope),
            std::cmp::Ordering::Equal => reference,
        }
    }

    /// Moves `date` by `delta` working days.
    ///
    /// Positive values advance to the `delta`-th working day strictly after
    /// `date`; negative values move backwards; `0` returns `date` unchanged.
    pub fn shift_workdays(&self, date: CivilDate, delta: i64, scope: WorkScope) -> CivilDate {
        const MAX_SCAN_DAYS: i64 = 36_600;
        let mut cursor = date;
        let mut remaining = delta;
        let mut scanned = 0_i64;
        while remaining != 0 && scanned < MAX_SCAN_DAYS {
            let current_day = cursor.to_epoch_days();
            if (remaining > 5 || (remaining == 5 && !cursor.is_weekend()))
                && self
                    .days
                    .range(current_day + 1..=current_day + 7)
                    .next()
                    .is_none()
            {
                cursor = cursor.add_days(7);
                remaining -= 5;
                scanned += 7;
                continue;
            }
            if (remaining < -5 || (remaining == -5 && !cursor.is_weekend()))
                && self
                    .days
                    .range((current_day - 7)..current_day)
                    .next()
                    .is_none()
            {
                cursor = cursor.add_days(-7);
                remaining += 5;
                scanned += 7;
                continue;
            }
            let step = if remaining > 0 { 1 } else { -1 };
            cursor = cursor.add_days(step);
            scanned += 1;
            if self.is_workday(cursor, scope) {
                remaining -= step;
            }
        }
        cursor
    }

    /// Merged contiguous holiday / override spans overlapping `[start, end]`.
    pub fn spans_in(
        &self,
        start: CivilDate,
        end: CivilDate,
        scope: WorkScope,
    ) -> Vec<CalendarSpan> {
        if end < start {
            return Vec::new();
        }
        let lo = start.to_epoch_days();
        let hi = end.to_epoch_days();
        let mut spans: Vec<CalendarSpan> = Vec::new();
        for (&epoch_day, entries) in self.days.range(lo..=hi) {
            let day = CivilDate::from_epoch_days(epoch_day);
            let candidate = match self.resolve_with_entries(Some(entries), day, scope) {
                KindRef::Holiday(name, source) => Some((
                    CalendarSpanKind::Holiday,
                    name.to_string(),
                    source.to_string(),
                )),
                KindRef::MakeupWorkday(name, source) => Some((
                    CalendarSpanKind::MakeupWorkday,
                    name.to_string(),
                    source.to_string(),
                )),
                KindRef::Overtime(name) => {
                    Some((CalendarSpanKind::Overtime, name.to_string(), String::new()))
                }
                KindRef::ManualRest(name) => Some((
                    CalendarSpanKind::ManualRest,
                    name.to_string(),
                    String::new(),
                )),
                KindRef::Workday | KindRef::Weekend => None,
            };
            if let Some((kind, name, source)) = candidate {
                let can_extend = spans.last().is_some_and(|last| {
                    last.kind == kind
                        && last.name == name
                        && last.source == source
                        && last.end.add_days(1) == day
                });
                if can_extend {
                    if let Some(last) = spans.last_mut() {
                        last.end = day;
                    }
                } else {
                    spans.push(CalendarSpan {
                        start: day,
                        end: day,
                        kind,
                        name,
                        source,
                    });
                }
            }
        }
        spans
    }

    /// Merged contiguous display-only event spans overlapping `[start, end]`.
    pub fn event_spans_in(
        &self,
        start: CivilDate,
        end: CivilDate,
        scope: WorkScope,
    ) -> Vec<CalendarSpan> {
        if end < start {
            return Vec::new();
        }
        let lo = start.to_epoch_days();
        let hi = end.to_epoch_days();
        let mut spans: Vec<CalendarSpan> = Vec::new();
        let mut span_index: HashMap<(String, String), usize> = HashMap::new();
        for (&epoch_day, entries) in self.days.range(lo..=hi) {
            let day = CivilDate::from_epoch_days(epoch_day);
            // Skip display events on days where a manual/holiday kind wins
            // the footer track to avoid clutter; the day itself is still
            // represented by the primary span.
            let has_primary = !matches!(
                self.resolve_with_entries(Some(entries), day, scope),
                KindRef::Workday | KindRef::Weekend
            );
            if has_primary {
                continue;
            }
            for &event_index in &entries.events {
                let Some(event) = self.events.get(event_index) else {
                    continue;
                };
                if event.role != CalendarEventRole::Display {
                    continue;
                }
                let key = (event.summary.clone(), event.subscription_id.clone());
                if let Some(&index) = span_index.get(&key) {
                    let span = &mut spans[index];
                    if span.end.add_days(1) == day {
                        span.end = day;
                        continue;
                    }
                    if span.end >= day {
                        continue;
                    }
                }
                let new_index = spans.len();
                spans.push(CalendarSpan {
                    start: day,
                    end: day,
                    kind: CalendarSpanKind::Event,
                    name: event.summary.clone(),
                    source: event.subscription_id.clone(),
                });
                span_index.insert(key, new_index);
            }
        }
        spans
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{
        CalendarEventRange, CalendarEventRole, CalendarSpanKind, DayKind, OverrideEffect,
        WorkCalendar, WorkScope, WorkdayOverride,
    };
    use crate::{CivilDate, ProjectId, TaskId};

    fn day(iso: &str) -> CivilDate {
        CivilDate::parse_iso(iso).expect("valid date")
    }

    fn scope() -> WorkScope {
        WorkScope::task(ProjectId(1), TaskId(1))
    }

    fn override_item(
        id: i64,
        project: Option<i64>,
        task: Option<i64>,
        start: &str,
        end: &str,
        effect: OverrideEffect,
        note: &str,
    ) -> WorkdayOverride {
        WorkdayOverride {
            id,
            project_id: project.map(ProjectId),
            task_id: task.map(TaskId),
            start: day(start),
            end: day(end),
            effect,
            note: note.to_string(),
        }
    }

    #[test]
    fn weekday_only_matches_weekend_rule() {
        let calendar = WorkCalendar::weekday_only();
        // 2026-12-18 is Friday, 2026-12-21 is Monday.
        assert!(calendar.is_workday(day("2026-12-18"), scope()));
        assert!(!calendar.is_workday(day("2026-12-19"), scope()));
        assert_eq!(
            calendar.workdays_inclusive(day("2026-12-18"), day("2026-12-21"), scope()),
            2
        );
        assert_eq!(
            calendar.workdays_after(day("2026-12-18"), day("2026-12-21"), scope()),
            1
        );
    }

    #[test]
    fn subscription_holiday_and_makeup_events_apply() {
        let events = vec![
            CalendarEventRange {
                subscription_id: "cn".into(),
                summary: "国庆节".into(),
                start: day("2026-10-01"),
                end: day("2026-10-07"),
                role: CalendarEventRole::Rest,
            },
            CalendarEventRange {
                subscription_id: "cn".into(),
                summary: "调休上班".into(),
                start: day("2026-10-10"),
                end: day("2026-10-10"),
                role: CalendarEventRole::Work,
            },
            CalendarEventRange {
                subscription_id: "cn".into(),
                summary: "公司纪念日".into(),
                start: day("2026-10-12"),
                end: day("2026-10-12"),
                role: CalendarEventRole::Display,
            },
        ];
        let calendar = WorkCalendar::new(events, Vec::new());
        assert_eq!(
            calendar.day_kind(day("2026-10-01"), scope()),
            DayKind::Holiday {
                name: "国庆节".into(),
                source: "cn".into()
            }
        );
        assert!(!calendar.is_workday(day("2026-10-05"), scope()));
        assert!(calendar.is_workday(day("2026-10-10"), scope())); // Saturday make-up workday
        assert!(matches!(
            calendar.day_kind(day("2026-10-12"), scope()),
            DayKind::Workday
        ));
        let spans = calendar.spans_in(day("2026-09-30"), day("2026-10-11"), scope());
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].kind, CalendarSpanKind::Holiday);
        assert_eq!(spans[0].start, day("2026-10-01"));
        assert_eq!(spans[0].end, day("2026-10-07"));
        assert_eq!(spans[1].kind, CalendarSpanKind::MakeupWorkday);
        let display = calendar.event_spans_in(day("2026-10-12"), day("2026-10-12"), scope());
        assert_eq!(display.len(), 1);
        assert_eq!(display[0].name, "公司纪念日");
    }

    #[test]
    fn overrides_use_task_project_global_priority() {
        let overrides = vec![
            override_item(
                1,
                Some(1),
                None,
                "2026-10-03",
                "2026-10-03",
                OverrideEffect::Work,
                "项目加班",
            ),
            override_item(
                2,
                None,
                None,
                "2026-10-04",
                "2026-10-04",
                OverrideEffect::Rest,
                "",
            ),
            override_item(
                3,
                Some(1),
                Some(1),
                "2026-10-04",
                "2026-10-04",
                OverrideEffect::Work,
                "任务加班",
            ),
        ];
        let events = vec![CalendarEventRange {
            subscription_id: "cn".into(),
            summary: "国庆节".into(),
            start: day("2026-10-01"),
            end: day("2026-10-07"),
            role: CalendarEventRole::Rest,
        }];
        let calendar = WorkCalendar::new(events, overrides);
        let task_scope = scope();
        let project_scope = WorkScope::project(ProjectId(1));
        let other_project = WorkScope::project(ProjectId(2));

        // Project-level overtime turns a holiday into a workday.
        assert!(calendar.is_workday(day("2026-10-03"), project_scope));
        assert_eq!(
            calendar.day_kind(day("2026-10-03"), task_scope),
            DayKind::Overtime {
                name: "项目加班".into()
            }
        );
        // Global rest override does not affect regular workdays elsewhere.
        assert!(!calendar.is_workday(day("2026-10-04"), project_scope));
        // Task-level override wins over global rest.
        assert!(calendar.is_workday(day("2026-10-04"), task_scope));
        // Project-level override does not leak into another project.
        assert!(!calendar.is_workday(day("2026-10-03"), other_project));
        // Task-level overtime only applies to that task, not the whole project.
        let isolated = WorkCalendar::new(
            vec![CalendarEventRange {
                subscription_id: "cn".into(),
                summary: "国庆节".into(),
                start: day("2026-10-01"),
                end: day("2026-10-07"),
                role: CalendarEventRole::Rest,
            }],
            vec![override_item(
                10,
                Some(1),
                Some(1),
                "2026-10-05",
                "2026-10-05",
                OverrideEffect::Work,
                "单任务加班",
            )],
        );
        assert!(isolated.is_workday(day("2026-10-05"), task_scope));
        assert!(!isolated.is_workday(day("2026-10-05"), project_scope));
        // Regular Saturday can be turned into a workday via override range.
        let weekend_overrides = vec![override_item(
            9,
            Some(1),
            None,
            "2026-12-19",
            "2026-12-20",
            OverrideEffect::Work,
            "周末加班",
        )];
        let weekend_cal = WorkCalendar::new(Vec::new(), weekend_overrides);
        assert_eq!(
            weekend_cal.day_kind(day("2026-12-20"), project_scope),
            DayKind::Overtime {
                name: "周末加班".into()
            }
        );
    }

    #[test]
    fn snapping_and_shifting_skip_non_workdays() {
        let events = vec![CalendarEventRange {
            subscription_id: "cn".into(),
            summary: "假期".into(),
            start: day("2026-12-21"),
            end: day("2026-12-22"),
            role: CalendarEventRole::Rest,
        }];
        let calendar = WorkCalendar::new(events, Vec::new());
        // 2026-12-18 Friday, 19-20 weekend, 21-22 holiday, 23 Wednesday.
        assert_eq!(
            calendar.next_workday_on_or_after(day("2026-12-19"), scope()),
            day("2026-12-23")
        );
        assert_eq!(
            calendar.prev_workday_on_or_before(day("2026-12-22"), scope()),
            day("2026-12-18")
        );
        assert_eq!(
            calendar.shift_workdays(day("2026-12-18"), 1, scope()),
            day("2026-12-23")
        );
        assert_eq!(
            calendar.shift_workdays(day("2026-12-23"), -2, scope()),
            day("2026-12-17")
        );
        // Dragging earlier across the holiday weekend snaps backwards to the
        // previous working day instead of sticking on the original date.
        assert_eq!(
            calendar.snap_near_reference(day("2026-12-20"), day("2026-12-23"), scope()),
            day("2026-12-18")
        );
        assert_eq!(
            calendar.snap_near_reference(day("2026-12-20"), day("2026-12-18"), scope()),
            day("2026-12-23")
        );
        assert_eq!(
            calendar.workdays_inclusive(day("2026-12-18"), day("2026-12-23"), scope()),
            2
        );
    }

    #[test]
    fn workdays_inclusive_adjusts_for_partial_holiday_and_overtime() {
        let events = vec![CalendarEventRange {
            subscription_id: "cn".into(),
            summary: "假期".into(),
            start: day("2026-12-21"),
            end: day("2026-12-21"),
            role: CalendarEventRole::Rest,
        }];
        let overrides = vec![override_item(
            1,
            Some(1),
            None,
            "2026-12-19",
            "2026-12-19",
            OverrideEffect::Work,
            "周末加班",
        )];
        let calendar = WorkCalendar::new(events, overrides);
        let project_scope = WorkScope::project(ProjectId(1));
        // Fri 18th + Mon 21st(holiday) + Sat 19th(overtime) => 2 workdays.
        assert_eq!(
            calendar.workdays_inclusive(day("2026-12-18"), day("2026-12-21"), project_scope),
            2
        );
        assert_eq!(
            calendar
                .spans_in(day("2026-12-18"), day("2026-12-22"), project_scope)
                .len(),
            2
        );
    }
    #[test]
    fn shift_workdays_from_weekend_lands_on_workday_for_multiples_of_five() {
        let calendar = WorkCalendar::weekday_only();
        let scope = scope();
        for (start, delta, expected) in [
            ("2026-05-02", 5, "2026-05-08"),
            ("2026-05-03", -5, "2026-04-27"),
            ("2026-05-02", 10, "2026-05-15"),
            ("2026-05-03", -10, "2026-04-20"),
        ] {
            let result = calendar.shift_workdays(day(start), delta, scope);
            assert_eq!(result, day(expected), "{start} {delta}");
            assert!(calendar.is_workday(result, scope), "{start} {delta}");
        }
    }
    #[test]
    fn oversized_event_and_override_ranges_are_clamped() {
        let events = vec![CalendarEventRange {
            subscription_id: "bad".into(),
            summary: "超长假期".into(),
            start: day("2000-01-01"),
            end: day("2100-01-01"),
            role: CalendarEventRole::Rest,
        }];
        let calendar = WorkCalendar::new(events, Vec::new());
        assert_eq!(
            calendar.day_kind(day("2000-01-01"), scope()),
            DayKind::Holiday {
                name: "超长假期".into(),
                source: "bad".into(),
            }
        );
        assert_eq!(
            calendar.day_kind(day("2015-01-01"), scope()),
            DayKind::Workday
        );

        let overrides = vec![override_item(
            1,
            None,
            None,
            "2000-01-01",
            "2100-01-01",
            OverrideEffect::Rest,
            "超长",
        )];
        let calendar = WorkCalendar::new(Vec::new(), overrides);
        assert_eq!(
            calendar.day_kind(day("2000-01-01"), scope()),
            DayKind::ManualRest {
                name: "超长".into()
            }
        );
        assert_eq!(
            calendar.day_kind(day("2015-01-01"), scope()),
            DayKind::Workday
        );
    }
}
