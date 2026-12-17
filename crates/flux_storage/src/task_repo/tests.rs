use flux_core::{
    CivilDate, MilestoneKey, NewProject, NewTask, PROJECT_COLORS, ProjectId, StageAction, StageId,
    StageKey, StageState, TaskPriority, TaskStatus, UpdateStage, UpdateStageWait, UpdateTask,
    WorkCalendar, unix_day_start,
};

use crate::{Database, ProjectRepository, TaskRepository};

trait TaskTestExt {
    fn milestone(&self, key: MilestoneKey) -> Option<&flux_core::TaskMilestone>;
    fn is_pipeline_done(&self) -> bool;
}

impl TaskTestExt for flux_core::Task {
    fn milestone(&self, key: MilestoneKey) -> Option<&flux_core::TaskMilestone> {
        self.milestones
            .iter()
            .find(|milestone| milestone.key == key)
    }

    fn is_pipeline_done(&self) -> bool {
        !self.stages.is_empty()
            && self
                .stages
                .iter()
                .all(|stage| matches!(stage.state(), StageState::Done | StageState::Skipped))
    }
}

fn day(n: i64) -> CivilDate {
    CivilDate::from_epoch_days(20_000 + n)
}

fn day_ts(n: i64) -> i64 {
    unix_day_start(day(n))
}

#[test]
fn crud_tasks_with_full_fields_and_cascade_delete() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());

    let project = project_repo.create(&NewProject {
        name: "Roadmap".into(),
        description: "Q1".into(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;

    let start = CivilDate::parse_iso("2026-12-14").ok_or("valid date")?;
    let launch = start.add_days(6);
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Design Gantt".into(),
        priority: TaskPriority::P0,
        assignees: vec!["张三".into(), "李四".into()],
        remarks: vec!["支付网关".into(), "安全评审".into()],
        expected_launch_date: Some(launch),
        start_date: start,
        end_date: start.add_days(4),
        status: TaskStatus::InProgress,
    })?;
    assert_eq!(task.priority, TaskPriority::P0);
    assert_eq!(task.assignees, vec!["张三", "李四"]);
    assert_eq!(task.remarks, vec!["支付网关", "安全评审"]);
    assert_eq!(task.expected_launch_date, Some(launch));
    assert_eq!(task.status, TaskStatus::Pending);
    assert_eq!(task.duration_workdays(&WorkCalendar::weekday_only()), 5);
    assert!(!task.is_launch_at_risk());
    assert_eq!(task.stages.len(), StageKey::ALL.len());
    assert_eq!(task.stages[0].stage_key, StageKey::Design);
    assert_eq!(task.stages[0].state(), StageState::NotStarted);
    assert_eq!(task.milestones.len(), MilestoneKey::ALL.len());

    let updated = task_repo.update(
        task.id,
        &UpdateTask {
            title: "Implement Gantt".into(),
            priority: TaskPriority::P2,
            assignees: vec!["王五".into()],
            remarks: vec!["第三方SDK".into()],
            expected_launch_date: Some(start.add_days(5)),
            start_date: start.add_days(1),
            end_date: start.add_days(7),
            status: TaskStatus::Uat,
        },
    )?;
    assert_eq!(updated.title, "Implement Gantt");
    assert_eq!(updated.priority, TaskPriority::P2);
    assert_eq!(updated.assignees, vec!["王五"]);
    assert_eq!(updated.remarks, vec!["第三方SDK"]);
    assert_eq!(updated.status, TaskStatus::Pending);
    assert!(updated.is_launch_at_risk());
    assert_eq!(task_repo.list_by_project(project.id)?.len(), 1);

    let second = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Second Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: start,
        end_date: start.add_days(2),
        status: TaskStatus::Pending,
    })?;
    task_repo.reorder(project.id, &[second.id, task.id])?;
    let reordered = task_repo.list_by_project(project.id)?;
    assert_eq!(reordered[0].id, second.id);
    assert_eq!(reordered[1].id, task.id);
    assert_eq!(reordered[0].stages.len(), StageKey::ALL.len());

    project_repo.delete(project.id)?;
    assert_eq!(task_repo.list_by_project(project.id)?.len(), 0);
    let remaining_stages: i64 = db.with_connection(|conn| {
        let count = conn.query_row("SELECT COUNT(*) FROM task_stages", [], |row| row.get(0))?;
        Ok(count)
    })?;
    assert_eq!(remaining_stages, 0);
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn pipeline_actions_record_waits_events_and_milestones() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());

    let project = project_repo.create(&NewProject {
        name: "Pipeline".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Delivery".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: vec!["支付网关组".into()],
        expected_launch_date: Some(day(12)),
        start_date: day(0),
        end_date: day(10),
        status: TaskStatus::Pending,
    })?;
    let stage_id = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
            .ok_or_else(|| "missing stage".into())
    };
    let design = stage_id(StageKey::Design)?;
    let dev = stage_id(StageKey::Dev)?;
    let integration = stage_id(StageKey::Integration)?;

    assert_eq!(task.stage_display_label(), "待方案设计");

    // Start design, complete and immediately start dev.
    let started =
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 100)?;
    assert_eq!(started.stage_display_label(), "方案设计中");

    let moved = task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: design,
            next_stage_id: dev,
        },
        day_ts(1),
    )?;
    assert_eq!(moved.stage_display_label(), "开发中");
    let dev_stage = moved
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.started_date(), Some(day(1)));

    // Complete dev and leave integration waiting for the partner.
    let waiting = task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndWait {
            stage_id: dev,
            next_stage_id: integration,
            reason: Some("等待支付网关组".into()),
        },
        day_ts(3),
    )?;
    assert_eq!(waiting.stage_display_label(), "等待联调");
    let integration_stage = waiting
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Integration)
        .ok_or("integration stage")?;
    assert_eq!(integration_stage.state(), StageState::Waiting);
    assert_eq!(integration_stage.ready_date(), Some(day(3)));
    assert_eq!(
        integration_stage.wait_reason.as_deref(),
        Some("等待支付网关组")
    );
    assert_eq!(
        integration_stage.wait_workdays(day(6), &WorkCalendar::weekday_only(), ProjectId(1)),
        3
    );
    assert_eq!(
        waiting
            .milestone(MilestoneKey::TestSubmit)
            .and_then(flux_core::TaskMilestone::actual_date),
        Some(day(3))
    );

    // Start integration on day 6: wait closes.
    let resumed = task_repo.apply_stage_action(
        task.id,
        &StageAction::Start {
            stage_id: integration,
        },
        day_ts(6),
    )?;
    let integration_stage = resumed
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Integration)
        .ok_or("integration stage")?;
    assert_eq!(integration_stage.state(), StageState::InProgress);
    assert_eq!(integration_stage.started_date(), Some(day(6)));
    // Ready on day 3, started on day 6: only days 4 and 5 were waiting days.
    assert_eq!(
        integration_stage.wait_workdays(day(6), &WorkCalendar::weekday_only(), ProjectId(1)),
        2
    );

    // Complete the remaining stages through release.
    let test = stage_id(StageKey::Test)?;
    let uat = stage_id(StageKey::Uat)?;
    let release = stage_id(StageKey::Release)?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: integration,
            next_stage_id: test,
        },
        day_ts(8),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: test,
            next_stage_id: uat,
        },
        day_ts(10),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: uat,
            next_stage_id: release,
        },
        day_ts(11),
    )?;
    let done = task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteFinal { stage_id: release },
        day_ts(12),
    )?;
    assert!(done.is_pipeline_done());
    assert_eq!(done.stage_display_label(), "已上线");
    assert_eq!(done.status, TaskStatus::Done);
    assert_eq!(
        done.milestone(MilestoneKey::UatDelivery)
            .and_then(flux_core::TaskMilestone::actual_date),
        Some(day(10))
    );
    assert_eq!(
        done.milestone(MilestoneKey::Release)
            .and_then(|m| m.actual_at),
        Some(day_ts(12))
    );

    // List reload keeps stages and milestones wired up.
    let listed = task_repo.list_by_project(project.id)?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].stages.len(), StageKey::ALL.len());
    assert!(listed[0].is_pipeline_done());
    Ok(())
}

#[test]
fn skip_and_jump_to_later_stages() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Skip".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Skip stages".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
            .ok_or_else(|| "missing stage".into())
    };
    let design = id_of(StageKey::Design)?;
    let test = id_of(StageKey::Test)?;
    let uat = id_of(StageKey::Uat)?;
    let release = id_of(StageKey::Release)?;

    // Jump from pending design straight to test: design/dev/integration are skipped.
    let jumped = task_repo.apply_stage_action(
        task.id,
        &StageAction::JumpTo {
            stage_id: design,
            target_stage_id: test,
        },
        day_ts(1),
    )?;
    assert_eq!(jumped.stage_display_label(), "测试中");
    let by_key = |task: &flux_core::Task, key: StageKey| {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .cloned()
    };
    assert_eq!(
        by_key(&jumped, StageKey::Design).map(|s| s.state()),
        Some(StageState::Skipped)
    );
    assert_eq!(
        by_key(&jumped, StageKey::Dev).map(|s| s.state()),
        Some(StageState::Skipped)
    );
    assert_eq!(
        by_key(&jumped, StageKey::Integration).map(|s| s.state()),
        Some(StageState::Skipped)
    );
    assert_eq!(
        by_key(&jumped, StageKey::Test).map(|s| s.state()),
        Some(StageState::InProgress)
    );

    // Skip an in-progress stage without completing it.
    let skipped =
        task_repo.apply_stage_action(task.id, &StageAction::Skip { stage_id: test }, day_ts(2))?;
    assert_eq!(skipped.stage_display_label(), "待UAT");
    assert_eq!(
        by_key(&skipped, StageKey::Test).map(|s| s.state()),
        Some(StageState::Skipped)
    );

    // Jump from a later stage completes current in-progress stages when needed and starts target.
    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: uat }, day_ts(2))?;
    let jumped_release = task_repo.apply_stage_action(
        task.id,
        &StageAction::JumpTo {
            stage_id: uat,
            target_stage_id: release,
        },
        day_ts(3),
    )?;
    assert_eq!(jumped_release.stage_display_label(), "上线中");
    assert_eq!(
        by_key(&jumped_release, StageKey::Uat).map(|s| s.state()),
        Some(StageState::Done)
    );
    assert_eq!(
        by_key(&jumped_release, StageKey::Release).map(|s| s.state()),
        Some(StageState::InProgress)
    );

    // Skipping the final release stage finishes the pipeline as 已完成 (not 已上线).
    let finished = task_repo.apply_stage_action(
        task.id,
        &StageAction::Skip { stage_id: release },
        day_ts(4),
    )?;
    assert_eq!(finished.stage_display_label(), "已完成");
    assert!(finished.is_pipeline_done());
    assert_eq!(finished.status, TaskStatus::Done);
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn rollback_and_reset_stage_restores_previous_states() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Rollback".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Rollback task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
            .ok_or_else(|| "missing stage".into())
    };
    let design = id_of(StageKey::Design)?;
    let dev = id_of(StageKey::Dev)?;
    let integration = id_of(StageKey::Integration)?;
    let test = id_of(StageKey::Test)?;
    let uat = id_of(StageKey::Uat)?;
    let release = id_of(StageKey::Release)?;
    let by_key = |task: &flux_core::Task, key: StageKey| {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .cloned()
    };

    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, day_ts(1))?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: design,
            next_stage_id: dev,
        },
        day_ts(2),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: dev,
            next_stage_id: integration,
        },
        day_ts(3),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: integration,
            next_stage_id: test,
        },
        day_ts(4),
    )?;
    let testing = task_repo.list_by_project(project.id)?.remove(0);
    assert_eq!(testing.stage_display_label(), "测试中");
    assert!(
        testing
            .milestone(MilestoneKey::TestSubmit)
            .and_then(|m| m.actual_at)
            .is_some()
    );

    // Roll back from testing to integration: integration reopens in progress, test is cleared.
    let rolled = task_repo.apply_stage_action(
        task.id,
        &StageAction::RollbackTo {
            target_stage_id: integration,
        },
        day_ts(5),
    )?;
    assert_eq!(rolled.stage_display_label(), "联调中");
    assert_eq!(
        by_key(&rolled, StageKey::Integration).map(|s| s.state()),
        Some(StageState::InProgress)
    );
    assert_eq!(
        by_key(&rolled, StageKey::Test).map(|s| s.state()),
        Some(StageState::NotStarted)
    );
    assert!(
        by_key(&rolled, StageKey::Test)
            .and_then(|s| s.started_at)
            .is_none()
    );
    assert!(
        rolled
            .milestone(MilestoneKey::TestSubmit)
            .and_then(|m| m.actual_at)
            .is_some()
    );

    // Reset the current integration stage back to not-started.
    let reset = task_repo.apply_stage_action(
        task.id,
        &StageAction::ResetStage {
            stage_id: integration,
        },
        day_ts(5),
    )?;
    assert_eq!(reset.stage_display_label(), "待联调");
    assert_eq!(
        by_key(&reset, StageKey::Integration).map(|s| s.state()),
        Some(StageState::NotStarted)
    );

    // Advance again to UAT, then roll back to test: UAT delivery milestone must be cleared.
    task_repo.apply_stage_action(
        task.id,
        &StageAction::Start {
            stage_id: integration,
        },
        day_ts(6),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: integration,
            next_stage_id: test,
        },
        day_ts(7),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: test,
            next_stage_id: uat,
        },
        day_ts(8),
    )?;
    let rolled_test = task_repo.apply_stage_action(
        task.id,
        &StageAction::RollbackTo {
            target_stage_id: test,
        },
        day_ts(9),
    )?;
    assert_eq!(rolled_test.stage_display_label(), "测试中");
    assert_eq!(
        by_key(&rolled_test, StageKey::Uat).map(|s| s.state()),
        Some(StageState::NotStarted)
    );
    assert!(
        rolled_test
            .milestone(MilestoneKey::UatDelivery)
            .and_then(|m| m.actual_at)
            .is_none()
    );

    // Complete everything, then roll back from 已上线 to test.
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: test,
            next_stage_id: uat,
        },
        day_ts(10),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: uat,
            next_stage_id: release,
        },
        day_ts(11),
    )?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteFinal { stage_id: release },
        day_ts(12),
    )?;
    let rolled_from_done = task_repo.apply_stage_action(
        task.id,
        &StageAction::RollbackTo {
            target_stage_id: test,
        },
        day_ts(13),
    )?;
    assert_eq!(rolled_from_done.stage_display_label(), "测试中");
    assert_eq!(
        by_key(&rolled_from_done, StageKey::Release).map(|s| s.state()),
        Some(StageState::NotStarted)
    );
    assert!(
        rolled_from_done
            .milestone(MilestoneKey::Release)
            .and_then(|m| m.actual_at)
            .is_none()
    );
    assert!(
        rolled_from_done
            .milestone(MilestoneKey::UatDelivery)
            .and_then(|m| m.actual_at)
            .is_none()
    );
    assert!(
        rolled_from_done
            .milestone(MilestoneKey::TestSubmit)
            .and_then(|m| m.actual_at)
            .is_some()
    );
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn update_stage_dates_and_delete_stage() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Edit".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Edit task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
            .ok_or_else(|| "missing stage".into())
    };
    let design = id_of(StageKey::Design)?;
    let dev = id_of(StageKey::Dev)?;
    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, day_ts(1))?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: design,
            next_stage_id: dev,
        },
        day_ts(2),
    )?;

    let noon = |n: i64| unix_day_start(day(n)).saturating_add(43_200);
    let edited = task_repo.update_stage(
        task.id,
        dev,
        &UpdateStage {
            started_at: Some(noon(2)),
            completed_at: Some(noon(5)),
            note: Some("延后两天".into()),
            assignees: vec!["张三".into(), "李四".into()],
        },
        day_ts(6),
    )?;
    let dev_stage = edited
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.started_at, Some(noon(2)));
    assert_eq!(dev_stage.completed_at, Some(noon(5)));
    assert_eq!(dev_stage.note.as_deref(), Some("延后两天"));
    assert_eq!(dev_stage.assignees, vec!["张三", "李四"]);
    assert_eq!(edited.assignees, vec!["张三", "李四"]);
    assert_eq!(
        edited
            .milestone(MilestoneKey::TestSubmit)
            .and_then(|m| m.actual_at),
        Some(noon(5))
    );

    // Adding another stage assignee merges without duplicating existing task assignees.
    let merged = task_repo.update_stage(
        task.id,
        dev,
        &UpdateStage {
            started_at: Some(noon(2)),
            completed_at: Some(noon(5)),
            note: Some("延后两天".into()),
            assignees: vec!["张三".into(), "王五".into()],
        },
        day_ts(6),
    )?;
    assert_eq!(merged.assignees, vec!["张三", "李四", "王五"]);

    // Clearing stage assignees keeps existing task assignees intact.
    let reopened = task_repo.update_stage(
        task.id,
        dev,
        &UpdateStage {
            started_at: Some(noon(2)),
            completed_at: None,
            note: None,
            assignees: Vec::new(),
        },
        day_ts(7),
    )?;
    assert_eq!(reopened.assignees, vec!["张三", "李四", "王五"]);
    assert_eq!(
        reopened
            .milestone(MilestoneKey::TestSubmit)
            .and_then(|m| m.actual_at),
        None
    );

    // Delete removes the stage from the flow even when it was in progress.
    let deleted =
        task_repo.apply_stage_action(task.id, &StageAction::Delete { stage_id: dev }, day_ts(8))?;
    let dev_stage = deleted
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::Skipped);
    assert_eq!(deleted.stage_display_label(), "待联调");
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn editing_stage_completion_resyncs_next_stage_wait_anchor()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Wait anchor".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;

    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, day_ts(1))?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndWait {
            stage_id: design,
            next_stage_id: dev,
            reason: Some("等待环境就绪".into()),
        },
        day_ts(2),
    )?;

    let noon = |n: i64| unix_day_start(day(n)).saturating_add(43_200);
    let edited = task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: Some(noon(3)),
            note: None,
            assignees: Vec::new(),
        },
        day_ts(4),
    )?;
    let dev_stage = edited
        .stages
        .iter()
        .find(|s| s.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.ready_date(), Some(day(3)));
    assert_eq!(dev_stage.state(), StageState::Waiting);

    // Reopening the completed stage clears the waiting successor's wait state.
    let reopened = task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: None,
            note: None,
            assignees: Vec::new(),
        },
        day_ts(4),
    )?;
    let dev_stage = reopened
        .stages
        .iter()
        .find(|s| s.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.ready_date(), None);
    assert_eq!(dev_stage.state(), StageState::NotStarted);
    assert_eq!(dev_stage.wait_reason, None);

    // Re-complete design, then backdate/forward-date its completion after dev started.
    task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: Some(noon(3)),
            note: None,
            assignees: Vec::new(),
        },
        day_ts(4),
    )?;
    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: dev }, day_ts(5))?;
    let resynced = task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: Some(noon(4)),
            note: None,
            assignees: Vec::new(),
        },
        day_ts(5),
    )?;
    let dev_stage = resynced
        .stages
        .iter()
        .find(|s| s.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.ready_date(), Some(day(4)));
    assert_eq!(
        dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
        0
    );

    let resynced = task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: Some(noon(3)),
            note: None,
            assignees: Vec::new(),
        },
        day_ts(5),
    )?;
    let dev_stage = resynced
        .stages
        .iter()
        .find(|s| s.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.ready_date(), Some(day(3)));
    assert_eq!(
        dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
        1
    );
    Ok(())
}

#[test]
fn stage_expected_delivery_can_be_set_updated_and_cleared() -> Result<(), Box<dyn std::error::Error>>
{
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Expected".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    assert_eq!(task.stages[0].planned_end, None);

    let updated = task_repo.update_stage_plan(
        task.id,
        design,
        &flux_core::UpdateStagePlan {
            planned_end: Some(day(4)),
        },
        day_ts(1),
    )?;
    assert_eq!(updated.stages[0].planned_end, Some(day(4)));

    let moved = task_repo.update_stage_plan(
        task.id,
        design,
        &flux_core::UpdateStagePlan {
            planned_end: Some(day(6)),
        },
        day_ts(2),
    )?;
    assert_eq!(moved.stages[0].planned_end, Some(day(6)));

    let cleared = task_repo.update_stage_plan(
        task.id,
        design,
        &flux_core::UpdateStagePlan { planned_end: None },
        day_ts(3),
    )?;
    assert_eq!(cleared.stages[0].planned_end, None);
    Ok(())
}

#[test]
fn wait_info_can_be_updated_before_and_after_wait_ends() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Wait info".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    let integration = task.stages[2].id;

    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, day_ts(1))?;
    task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndWait {
            stage_id: design,
            next_stage_id: dev,
            reason: Some("等待环境就绪".into()),
        },
        day_ts(2),
    )?;

    // Edit while still waiting.
    let waiting = task_repo.update_stage_wait(
        task.id,
        dev,
        &UpdateStageWait {
            reason: Some("  等支付网关组联调环境  ".into()),
        },
        day_ts(3),
    )?;
    let dev_stage = waiting
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(
        dev_stage.wait_reason.as_deref(),
        Some("等支付网关组联调环境")
    );
    assert_eq!(dev_stage.ready_date(), Some(day(2)));
    assert_eq!(dev_stage.state(), StageState::Waiting);

    // Wait has ended; the historical wait info stays editable.
    task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: dev }, day_ts(4))?;
    let edited = task_repo.update_stage_wait(
        task.id,
        dev,
        &UpdateStageWait {
            reason: Some("等待发布窗口".into()),
        },
        day_ts(5),
    )?;
    let dev_stage = edited
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.wait_reason.as_deref(), Some("等待发布窗口"));
    assert_eq!(dev_stage.started_date(), Some(day(4)));
    assert_eq!(
        dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
        1
    );

    // A stage without a wait record cannot be edited through this path.
    let rejected = task_repo.update_stage_wait(
        task.id,
        integration,
        &UpdateStageWait {
            reason: Some("其他原因".into()),
        },
        day_ts(5),
    );
    assert!(rejected.is_err());
    Ok(())
}

#[test]
fn invalid_transitions_are_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Guards".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;

    // Completing backwards is invalid.
    let result = task_repo.apply_stage_action(
        task.id,
        &StageAction::CompleteAndStart {
            stage_id: dev,
            next_stage_id: design,
        },
        day_ts(1),
    );
    assert!(result.is_err());

    // Unknown task is rejected.
    let missing = task_repo.apply_stage_action(
        flux_core::TaskId(9999),
        &StageAction::CompleteFinal { stage_id: design },
        day_ts(1),
    );
    assert!(missing.is_err());
    Ok(())
}

#[test]
fn task_groups_crud_reorder_and_auto_prune() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);

    let project = project_repo.create(&NewProject {
        name: "Groups".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            end_date: day(3),
            status: TaskStatus::Pending,
        })
    };
    let web = make_task("Web 端")?;
    let solo = make_task("独立任务")?;
    let app = make_task("App 端")?;

    let group = task_repo.create_group(
        project.id,
        "支付改版",
        flux_core::GROUP_COLORS[1],
        &[web.id, app.id],
        &[web.id, app.id, solo.id],
    )?;
    assert_eq!(group.name, "支付改版");
    assert_eq!(group.color_hex, flux_core::GROUP_COLORS[1]);

    let tasks = task_repo.list_by_project(project.id)?;
    assert_eq!(tasks[0].id, web.id);
    assert_eq!(tasks[0].group_id, Some(group.id));
    assert_eq!(tasks[1].id, app.id);
    assert_eq!(tasks[1].group_id, Some(group.id));
    assert_eq!(tasks[2].id, solo.id);
    assert_eq!(tasks[2].group_id, None);

    let renamed = task_repo.rename_group(group.id, "订单支付 2.0")?;
    assert_eq!(renamed.name, "订单支付 2.0");
    let recolored = task_repo.update_group_color(group.id, flux_core::GROUP_COLORS[3])?;
    assert_eq!(recolored.color_hex, flux_core::GROUP_COLORS[3]);

    // Removing one task from a 2-task group leaves < 2 tasks and dissolves the group.
    task_repo.set_task_group_and_reorder(project.id, web.id, None, &[web.id, app.id, solo.id])?;
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
    let after_auto_dissolve = task_repo.list_by_project(project.id)?;
    assert!(after_auto_dissolve.iter().all(|t| t.group_id.is_none()));

    // Creating and dissolving a group keeps all tasks intact.
    let group2 = task_repo.create_group(
        project.id,
        "搜索优化",
        flux_core::GROUP_COLORS[0],
        &[web.id, solo.id],
        &[web.id, solo.id, app.id],
    )?;
    task_repo.dissolve_group(group2.id)?;
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
    let after_dissolve = task_repo.list_by_project(project.id)?;
    assert_eq!(after_dissolve.len(), 3);
    assert!(after_dissolve.iter().all(|t| t.group_id.is_none()));
    Ok(())
}

#[test]
fn group_requires_two_project_tasks_and_skipped_stages_are_locked()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Guards".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            end_date: day(2),
            status: TaskStatus::Pending,
        })
    };
    let first = make_task("First")?;
    let second = make_task("Second")?;

    assert!(
        task_repo
            .create_group(
                project.id,
                "Solo",
                flux_core::GROUP_COLORS[0],
                &[first.id],
                &[first.id, second.id],
            )
            .is_err()
    );
    assert!(
        task_repo
            .create_group(
                project.id,
                "Duplicate",
                flux_core::GROUP_COLORS[0],
                &[first.id, first.id],
                &[first.id, second.id],
            )
            .is_err()
    );
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);

    let design = first
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Design)
        .map(|stage| stage.id)
        .ok_or("design stage")?;
    let started =
        task_repo.apply_stage_action(first.id, &StageAction::Start { stage_id: design }, 100)?;
    let skipped =
        task_repo.apply_stage_action(first.id, &StageAction::Skip { stage_id: design }, 200)?;
    let design_stage = skipped
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert!(design_stage.skipped);
    assert!(design_stage.started_at.is_none());
    assert_eq!(design_stage.active_calendar_days(day(5)), 0);
    assert!(
        task_repo
            .apply_stage_action(first.id, &StageAction::Start { stage_id: design }, 300)
            .is_err()
    );
    assert!(
        task_repo
            .apply_stage_action(
                first.id,
                &StageAction::CompleteFinal { stage_id: design },
                300,
            )
            .is_err()
    );
    let _ = started;
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn set_stage_state_transitions_any_current_or_future_stage()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "Pipeline".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let make_task = |title: &str| -> Result<flux_core::Task, Box<dyn std::error::Error>> {
        Ok(task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: day(1),
            end_date: day(5),
            status: TaskStatus::Pending,
        })?)
    };
    let find_stage = |task: &flux_core::Task, key: StageKey| -> Option<StageId> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
    };

    // Jump straight from a fresh pipeline to a later stage in progress.
    let task = make_task("Jump")?;
    let test = find_stage(&task, StageKey::Test).ok_or("test stage")?;
    let release = find_stage(&task, StageKey::Release).ok_or("release stage")?;
    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: test,
            state: StageState::InProgress,
        },
        100,
    )?;
    for key in [StageKey::Design, StageKey::Dev, StageKey::Integration] {
        let stage = task
            .stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .ok_or("stage")?;
        assert_eq!(stage.state(), StageState::Skipped);
    }
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::InProgress);
    assert_eq!(test_stage.started_at, Some(100));
    assert_eq!(
        task.current_stage().map(|stage| stage.stage_key),
        Some(StageKey::Test)
    );

    // Complete the in-progress stage and park the next stage in Waiting.
    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: release,
            state: StageState::Waiting,
        },
        200,
    )?;
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::Done);
    assert_eq!(test_stage.completed_at, Some(200));
    let release_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Release)
        .ok_or("release stage")?;
    assert_eq!(release_stage.state(), StageState::Waiting);
    assert_eq!(release_stage.ready_at, Some(200));
    assert_eq!(release_stage.started_at, None);

    // Finish the waiting release stage directly.
    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: release,
            state: StageState::Done,
        },
        300,
    )?;
    assert!(task.is_pipeline_done());
    assert!(task.current_stage().is_none());
    assert!(
        task_repo
            .apply_stage_action(
                task.id,
                &StageAction::SetStageState {
                    stage_id: test,
                    state: StageState::NotStarted,
                },
                400,
            )
            .is_err()
    );

    // Complete the current stage and mark a later stage Done in one action.
    let task = make_task("Skip to done")?;
    let design = find_stage(&task, StageKey::Design).ok_or("design stage")?;
    let test = find_stage(&task, StageKey::Test).ok_or("test stage")?;
    let task =
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 10)?;
    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: test,
            state: StageState::Done,
        },
        20,
    )?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::Done);
    assert_eq!(design_stage.completed_at, Some(20));
    for key in [StageKey::Dev, StageKey::Integration] {
        let stage = task
            .stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .ok_or("stage")?;
        assert_eq!(stage.state(), StageState::Skipped);
    }
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::Done);
    assert_eq!(test_stage.completed_at, Some(20));
    assert_eq!(
        task.milestone(MilestoneKey::UatDelivery)
            .and_then(|milestone| milestone.actual_at),
        Some(20)
    );
    assert_eq!(
        task.current_stage().map(|stage| stage.stage_key),
        Some(StageKey::Uat)
    );
    Ok(())
}

#[test]
fn set_stage_state_supports_all_current_stage_states() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "States".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "States".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(1),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Design)
        .map(|stage| stage.id)
        .ok_or("design stage")?;
    let dev = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .map(|stage| stage.id)
        .ok_or("dev stage")?;
    let set_state = |state: StageState, now: i64| {
        task_repo.apply_stage_action(
            task.id,
            &StageAction::SetStageState {
                stage_id: design,
                state,
            },
            now,
        )
    };

    let task = set_state(StageState::Waiting, 10)?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::Waiting);
    assert_eq!(design_stage.ready_at, Some(10));
    assert_eq!(design_stage.started_at, None);

    let task = set_state(StageState::InProgress, 20)?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::InProgress);
    assert_eq!(design_stage.started_at, Some(20));
    assert_eq!(design_stage.ready_at, Some(10));

    let task = set_state(StageState::Done, 30)?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::Done);
    assert_eq!(design_stage.completed_at, Some(30));
    assert_eq!(task.current_stage().map(|stage| stage.id), Some(dev));

    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: dev,
            state: StageState::Waiting,
        },
        40,
    )?;
    let dev_stage = task
        .stages
        .iter()
        .find(|stage| stage.id == dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::Waiting);
    assert_eq!(dev_stage.ready_at, Some(40));
    assert_eq!(dev_stage.started_at, None);
    Ok(())
}

#[test]
fn set_stage_state_not_started_after_completion_enters_waiting()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "Merged pre-start".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
        next_version: String::new(),
        next_release_date: None,
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Merged pre-start".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        remarks: Vec::new(),
        expected_launch_date: None,
        start_date: day(1),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let find_stage = |task: &flux_core::Task, key: StageKey| -> Option<StageId> {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .map(|stage| stage.id)
    };
    let design = find_stage(&task, StageKey::Design).ok_or("design stage")?;
    let test = find_stage(&task, StageKey::Test).ok_or("test stage")?;
    let task =
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 10)?;
    let task = task_repo.apply_stage_action(
        task.id,
        &StageAction::SetStageState {
            stage_id: test,
            state: StageState::NotStarted,
        },
        20,
    )?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::Done);
    for key in [StageKey::Dev, StageKey::Integration] {
        let stage = task
            .stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .ok_or("stage")?;
        assert_eq!(stage.state(), StageState::Skipped);
    }
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::Waiting);
    assert_eq!(test_stage.ready_at, Some(20));
    assert_eq!(test_stage.started_at, None);
    Ok(())
}
