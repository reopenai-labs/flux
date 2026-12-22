use super::WorkspaceView;
use super::undo::UndoOp;
use flux_config::AppConfig;
use flux_config::CalendarSubscription;
use flux_config::CalendarSubscriptionRole;
use flux_core::CivilDate;
use flux_core::OverrideEffect;
use flux_core::ProjectId;
use flux_core::Task;
use flux_core::TaskId;
use flux_core::WorkCalendar;
use flux_core::WorkScope;
use flux_core::WorkdayOverride;
use flux_core::now_unix_seconds;
use flux_core::unix_day_start;
use flux_ics::sync_subscription;
use flux_storage::CalendarSyncState;
use gpui::Context;
use gpui::Focusable;
use gpui::Window;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::error;

impl WorkspaceView {
    /// Returns the calendar scope used for a task (project + task overrides).
    pub(crate) fn scope_for_task(task: &Task) -> WorkScope {
        WorkScope::task(task.project_id, task.id)
    }

    /// Returns the calendar scope for a task id, falling back to the selected project.
    pub(crate) fn scope_for_task_id(&self, task_id: TaskId) -> WorkScope {
        self.tasks
            .iter()
            .find(|task| task.id == task_id)
            .map_or_else(
                || WorkScope::project(self.selected_project_id.unwrap_or(ProjectId(0))),
                |task| WorkScope::task(task.project_id, task.id),
            )
    }

    /// Reloads cached calendar events, overrides, and sync states from SQLite.
    pub(crate) fn reload_calendar(&mut self, cx: &mut Context<'_, Self>) {
        let cal_epoch = self.next_calendar_epoch();
        let repo = self.calendar_repo.clone();
        let config = self.config.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    let filtered = filter_calendar_events(events, &config);
                    let calendar = WorkCalendar::new(filtered, overrides.clone());
                    Ok::<_, flux_storage::StorageError>((calendar, overrides, sync_states))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.calendar_epoch != cal_epoch {
                    return;
                }
                match loaded {
                    Ok((calendar, overrides, sync_states)) => {
                        this.calendar = Arc::new(calendar);
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states =
                            filter_calendar_sync_states(sync_states, &this.config);
                        this.calendar_sync_version = this.calendar_sync_version.wrapping_add(1);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to reload calendar data");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn subscription_needs_sync(&self, subscription_id: &str, now: i64) -> bool {
        match self.calendar_sync_states.get(subscription_id) {
            None => true,
            Some(state) => {
                state.last_synced_at <= 0 || now.saturating_sub(state.last_synced_at) >= 86_400
            }
        }
    }

    /// Synchronizes enabled calendar subscriptions in the background.
    ///
    /// When `force` is `false`, only subscriptions that have never synced or
    /// whose cache is older than 24 hours are refreshed.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn sync_calendars(&mut self, force: bool, cx: &mut Context<'_, Self>) {
        if self.config.calendar_subscriptions.is_empty() {
            return;
        }
        if self.calendar_syncing {
            let pending_force = self.calendar_resync_pending.unwrap_or(false) || force;
            self.calendar_resync_pending = Some(pending_force);
            return;
        }
        let now = now_unix_seconds();
        let subscriptions: Vec<CalendarSubscription> = self
            .config
            .calendar_subscriptions
            .iter()
            .filter(|subscription| subscription.enabled)
            .filter(|subscription| force || self.subscription_needs_sync(&subscription.id, now))
            .cloned()
            .collect();
        if subscriptions.is_empty() {
            return;
        }
        self.calendar_syncing = true;
        let cal_epoch = self.next_calendar_epoch();
        let sync_epoch = self.calendar_sync_epoch;
        cx.notify();
        let repo = self.calendar_repo.clone();
        let today = CivilDate::today();
        let window_start =
            CivilDate::new(today.year() - 1, 1, 1).unwrap_or_else(|| today.add_days(-366));
        let window_end =
            CivilDate::new(today.year() + 2, 12, 31).unwrap_or_else(|| today.add_days(730));

        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_executor()
                .spawn(async move {
                    const MAX_CONCURRENT_SYNCS: usize = 4;
                    let worker_count = subscriptions.len().clamp(1, MAX_CONCURRENT_SYNCS);
                    let queue = std::sync::Mutex::new(subscriptions.into_iter());
                    let results = std::sync::Mutex::new(Vec::new());
                    std::thread::scope(|scope| {
                        for _ in 0..worker_count {
                            scope.spawn(|| {
                                loop {
                                    let next = {
                                        let mut guard = queue
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        guard.next()
                                    };
                                    let Some(subscription) = next else {
                                        break;
                                    };
                                    let snapshot = (
                                        subscription.id.clone(),
                                        subscription.url.trim().to_string(),
                                        subscription.role,
                                        subscription.work_keywords.clone(),
                                    );
                                    let result =
                                        sync_subscription(&subscription, window_start, window_end);
                                    results
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .push((snapshot, result));
                                }
                            });
                        }
                    });
                    results
                        .into_inner()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                })
                .await;

            let Ok((configured_ids, current_snapshots, sync_epoch_matches)) =
                this.update(cx, |this, _| {
                    let configured: HashSet<String> = this
                        .config
                        .calendar_subscriptions
                        .iter()
                        .map(|subscription| subscription.id.clone())
                        .collect();
                    let snapshots: std::collections::HashMap<
                        String,
                        (bool, String, CalendarSubscriptionRole, Vec<String>),
                    > = this
                        .config
                        .calendar_subscriptions
                        .iter()
                        .map(|subscription| {
                            (
                                subscription.id.clone(),
                                (
                                    subscription.enabled,
                                    subscription.url.trim().to_string(),
                                    subscription.role,
                                    subscription.work_keywords.clone(),
                                ),
                            )
                        })
                        .collect();
                    (
                        configured,
                        snapshots,
                        this.calendar_sync_epoch == sync_epoch,
                    )
                })
            else {
                return;
            };

            let mut needs_resync = false;
            let result = cx
                .background_executor()
                .spawn(async move {
                    for ((subscription_id, url, role, work_keywords), outcome) in fetched {
                        if !configured_ids.contains(&subscription_id) {
                            // Subscription was deleted while syncing; clean up cached rows.
                            if let Err(err) = repo.remove_subscription_events(&subscription_id) {
                                error!(error = %err, subscription = %subscription_id, "failed to clean removed calendar subscription");
                            }
                            continue;
                        }
                        let Some((enabled, cur_url, cur_role, cur_keywords)) =
                            current_snapshots.get(&subscription_id)
                        else {
                            continue;
                        };
                        if !*enabled {
                            // Subscription was disabled while syncing; preserve its cached rows.
                            continue;
                        }
                        if cur_url != &url || *cur_role != role || cur_keywords != &work_keywords {
                            // Subscription configuration changed mid-flight; discard stale result
                            // and schedule a fresh sync so the new URL is not suppressed for 24h.
                            needs_resync = true;
                            continue;
                        }
                        match outcome {
                            Ok(events) => {
                                if let Err(err) =
                                    repo.replace_subscription_events(&subscription_id, &events)
                                {
                                    error!(error = %err, subscription = %subscription_id, "failed to cache calendar events");
                                    let _ = repo.record_sync_error(
                                        &subscription_id,
                                        "保存日历数据失败，请稍后重试",
                                    );
                                } else if let Err(err) =
                                    repo.record_sync_success(&subscription_id, now)
                                {
                                    error!(error = %err, subscription = %subscription_id, "failed to record calendar sync state");
                                }
                            }
                            Err(err) => {
                                error!(error = %err, subscription = %subscription_id, "calendar subscription sync failed");
                                let user_message = err.user_message();
                                let _ = repo.record_sync_error(&subscription_id, &user_message);
                            }
                        }
                    }
                    if !sync_epoch_matches {
                        // A subscription was removed while this sync was in flight; remove any
                        // orphan rows that may have been written for subscriptions no longer present.
                        for subscription_id in repo.load_sync_states()?.into_keys() {
                            if !configured_ids.contains(&subscription_id) {
                                let _ = repo.remove_subscription_events(&subscription_id);
                            }
                        }
                    }
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    Ok::<_, flux_storage::StorageError>((
                        events,
                        overrides,
                        sync_states,
                        needs_resync,
                    ))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.calendar_syncing = false;
                if let Ok((_, _, _, true)) = &result {
                    this.calendar_resync_pending = Some(true);
                }
                if this.calendar_epoch == cal_epoch {
                    match result {
                        Ok((events, overrides, sync_states, _)) => {
                            let filtered = filter_calendar_events(events, &this.config);
                            let filtered_states =
                                filter_calendar_sync_states(sync_states, &this.config);
                            this.calendar = Arc::new(WorkCalendar::new(filtered, overrides.clone()));
                            this.calendar_overrides = overrides;
                            this.calendar_sync_states = filtered_states;
                            this.calendar_sync_version =
                                this.calendar_sync_version.wrapping_add(1);
                        }
                        Err(err) => {
                            error!(error = %err, "failed to reload calendar after sync");
                        }
                    }
                } else if result.is_ok() {
                    this.reload_calendar(cx);
                }
                if let Some(pending_force) = this.calendar_resync_pending.take() {
                    this.sync_calendars(pending_force, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_calendar_form(&mut self, cx: &mut Context<'_, Self>) {
        self.calendar_name_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.calendar_url_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.calendar_form_error = None;
    }

    /// Enters the inline add-calendar mode, clearing any edit state.
    pub(crate) fn begin_add_calendar(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.calendar_editing_id = None;
        self.calendar_adding = true;
        self.reset_calendar_form(cx);
        let focus_handle = self.calendar_name_input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        cx.notify();
    }

    /// Enters edit mode for an existing calendar subscription, prefilling the form.
    pub(crate) fn begin_edit_calendar_subscription(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.calendar_adding = false;
        let Some(subscription) = self
            .config
            .calendar_subscriptions
            .iter()
            .find(|subscription| subscription.id == id)
            .cloned()
        else {
            return;
        };
        self.calendar_name_input
            .update(cx, |input, cx| input.set_value(subscription.name, cx));
        self.calendar_url_input
            .update(cx, |input, cx| input.set_value(subscription.url, cx));
        self.calendar_editing_id = Some(id.to_string());
        self.calendar_form_error = None;
        let focus_handle = self.calendar_name_input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        cx.notify();
    }

    /// Cancels the current calendar add/edit mode without changing config.
    pub(crate) fn cancel_calendar_edit(&mut self, cx: &mut Context<'_, Self>) {
        let had_mode = self.calendar_editing_id.take().is_some() || self.calendar_adding;
        self.calendar_adding = false;
        self.reset_calendar_form(cx);
        if had_mode {
            cx.notify();
        }
    }

    /// Adds a calendar subscription, or saves the currently edited one.
    pub(crate) fn submit_calendar_form(&mut self, cx: &mut Context<'_, Self>) {
        let name = self.calendar_name_input.read(cx).value().trim().to_string();
        let url = self.calendar_url_input.read(cx).value().trim().to_string();
        if let Err(err) = flux_ics::validate_subscription_url(&url) {
            self.calendar_form_error = Some(err);
            cx.notify();
            return;
        }
        let name = if name.is_empty() {
            "未命名日历".to_string()
        } else {
            name
        };
        if let Some(editing_id) = self.calendar_editing_id.clone() {
            let Some(index) = self
                .config
                .calendar_subscriptions
                .iter()
                .position(|subscription| subscription.id == editing_id)
            else {
                self.calendar_editing_id = None;
                self.calendar_adding = false;
                self.reset_calendar_form(cx);
                self.calendar_form_error = Some("要编辑的日历不存在".into());
                cx.notify();
                return;
            };
            let old_url = self.config.calendar_subscriptions[index]
                .url
                .trim()
                .to_string();
            let url_changed = old_url != url;
            self.config.calendar_subscriptions[index].name = name;
            self.config.calendar_subscriptions[index]
                .url
                .clone_from(&url);
            self.calendar_editing_id = None;
            self.calendar_adding = false;
            self.reset_calendar_form(cx);
            self.persist_config(cx);
            if url_changed {
                self.refresh_edited_calendar_subscription(editing_id, cx);
            } else {
                cx.notify();
            }
            return;
        }
        let mut suffix = 0_u32;
        let mut id = format!("sub-{}", now_unix_seconds());
        while self
            .config
            .calendar_subscriptions
            .iter()
            .any(|subscription| subscription.id == id)
        {
            suffix = suffix.saturating_add(1);
            id = format!("sub-{}-{suffix}", now_unix_seconds());
        }
        self.config
            .calendar_subscriptions
            .push(CalendarSubscription::new(id, name, url));
        self.calendar_adding = false;
        self.reset_calendar_form(cx);
        self.persist_config(cx);
        self.sync_calendars(true, cx);
        cx.notify();
    }

    /// Clears cached data for an edited subscription and re-syncs it when enabled.
    fn refresh_edited_calendar_subscription(&mut self, id: String, cx: &mut Context<'_, Self>) {
        let cal_epoch = self.next_calendar_epoch();
        self.calendar_sync_states.remove(&id);
        self.calendar_sync_version = self.calendar_sync_version.wrapping_add(1);
        let repo = self.calendar_repo.clone();
        let enabled = self
            .config
            .calendar_subscriptions
            .iter()
            .any(|subscription| subscription.id == id && subscription.enabled);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    repo.remove_subscription_events(&id)?;
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    Ok::<_, flux_storage::StorageError>((events, overrides, sync_states))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.calendar_epoch != cal_epoch {
                    return;
                }
                match result {
                    Ok((events, overrides, sync_states)) => {
                        let filtered = filter_calendar_events(events, &this.config);
                        let filtered_states =
                            filter_calendar_sync_states(sync_states, &this.config);
                        this.calendar = Arc::new(WorkCalendar::new(filtered, overrides.clone()));
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = filtered_states;
                        this.calendar_sync_version = this.calendar_sync_version.wrapping_add(1);
                        if enabled {
                            this.sync_calendars(false, cx);
                        }
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to refresh edited calendar subscription");
                        this.status_message = Some("更新日历订阅失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Removes a calendar subscription and its cached events.
    pub(crate) fn remove_calendar_subscription(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        if self
            .config
            .calendar_subscriptions
            .iter()
            .any(|subscription| subscription.id == id && subscription.is_builtin())
        {
            return;
        }
        let id = id.to_string();
        self.config
            .calendar_subscriptions
            .retain(|subscription| subscription.id != id);
        if self.calendar_editing_id.as_deref() == Some(id.as_str()) {
            self.calendar_editing_id = None;
            self.calendar_adding = false;
            self.reset_calendar_form(cx);
        }
        self.calendar_sync_states.remove(&id);
        self.calendar_sync_version = self.calendar_sync_version.wrapping_add(1);
        self.calendar_sync_epoch = self.calendar_sync_epoch.wrapping_add(1);
        self.persist_config(cx);
        let cal_epoch = self.next_calendar_epoch();
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    repo.remove_subscription_events(&id)?;
                    let events = repo.load_events()?;
                    let overrides = repo.load_overrides()?;
                    let sync_states = repo.load_sync_states()?;
                    Ok::<_, flux_storage::StorageError>((events, overrides, sync_states))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.calendar_epoch != cal_epoch {
                    return;
                }
                match result {
                    Ok((events, overrides, sync_states)) => {
                        let filtered = filter_calendar_events(events, &this.config);
                        let filtered_states =
                            filter_calendar_sync_states(sync_states, &this.config);
                        this.calendar = Arc::new(WorkCalendar::new(filtered, overrides.clone()));
                        this.calendar_overrides = overrides;
                        this.calendar_sync_states = filtered_states;
                        this.calendar_sync_version = this.calendar_sync_version.wrapping_add(1);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to remove calendar subscription");
                        this.status_message = Some("删除日历订阅失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Enables or disables a calendar subscription.
    pub(crate) fn toggle_calendar_subscription(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        if let Some(subscription) = self
            .config
            .calendar_subscriptions
            .iter_mut()
            .find(|subscription| subscription.id == id)
        {
            subscription.enabled = !subscription.enabled;
            let enabled = subscription.enabled;
            self.persist_config(cx);
            self.reload_calendar(cx);
            if enabled {
                self.sync_calendars(false, cx);
            }
            cx.notify();
        }
    }

    /// Cycles the default event role of a subscription (rest → work → display).
    pub(crate) fn cycle_calendar_subscription_role(
        &mut self,
        id: &str,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(subscription) = self
            .config
            .calendar_subscriptions
            .iter_mut()
            .find(|subscription| subscription.id == id)
        {
            subscription.role = match subscription.role {
                CalendarSubscriptionRole::Rest => CalendarSubscriptionRole::Work,
                CalendarSubscriptionRole::Work => CalendarSubscriptionRole::Display,
                CalendarSubscriptionRole::Display => CalendarSubscriptionRole::Rest,
            };
            self.persist_config(cx);
            self.sync_calendars(true, cx);
            cx.notify();
        }
    }

    /// Saves a task-level manual workday override and refreshes the calendar.
    pub(crate) fn add_task_override(
        &mut self,
        task_id: TaskId,
        effect: OverrideEffect,
        start: CivilDate,
        end: CivilDate,
        note: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .map(|task| task.project_id)
            .or(self.selected_project_id)
        else {
            return;
        };
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
        self.set_date_cell_menu(None);
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let note_for_repo = note.clone();
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    repo.add_override(
                        Some(project_id),
                        Some(task_id),
                        start,
                        end,
                        effect,
                        &note_for_repo,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(id) => {
                        if this.selected_project_id == Some(project_id) {
                            let item = WorkdayOverride {
                                id,
                                project_id: Some(project_id),
                                task_id: Some(task_id),
                                start,
                                end,
                                effect,
                                note: note.trim().to_string(),
                            };
                            this.push_undo("添加工作日覆盖", UndoOp::AddWorkdayOverride { item });
                            this.status_message = None;
                        }
                        this.reload_calendar(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to add workday override");
                        if this.selected_project_id == Some(project_id) {
                            this.status_message = Some("保存工作日覆盖失败，请重试".into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Deletes a manual workday override and refreshes the calendar.
    pub(crate) fn delete_workday_override(&mut self, id: i64, cx: &mut Context<'_, Self>) {
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
        let origin_project_id = self.selected_project_id;
        let item = self
            .calendar_overrides
            .iter()
            .find(|item| item.id == id)
            .cloned();
        let repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { repo.delete_override(id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if this.selected_project_id == origin_project_id
                            && let Some(item) = item
                        {
                            this.push_undo(
                                "删除工作日覆盖",
                                UndoOp::DeleteWorkdayOverride { item },
                            );
                        }
                        this.reload_calendar(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to delete workday override");
                        if this.selected_project_id == origin_project_id {
                            this.status_message = Some("删除工作日覆盖失败，请重试".into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

pub(super) fn filter_calendar_events(
    events: Vec<flux_core::CalendarEventRange>,
    config: &AppConfig,
) -> Vec<flux_core::CalendarEventRange> {
    let enabled: HashSet<&str> = config
        .calendar_subscriptions
        .iter()
        .filter(|subscription| subscription.enabled)
        .map(|subscription| subscription.id.as_str())
        .collect();
    events
        .into_iter()
        .filter(|event| enabled.contains(event.subscription_id.as_str()))
        .collect()
}

pub(super) fn filter_calendar_sync_states(
    states: HashMap<String, CalendarSyncState>,
    config: &AppConfig,
) -> HashMap<String, CalendarSyncState> {
    let ids: HashSet<&str> = config
        .calendar_subscriptions
        .iter()
        .map(|subscription| subscription.id.as_str())
        .collect();
    states
        .into_iter()
        .filter(|(subscription_id, _)| ids.contains(subscription_id.as_str()))
        .collect()
}

pub(super) fn noon_timestamp(date: CivilDate) -> i64 {
    unix_day_start(date).saturating_add(43_200)
}
