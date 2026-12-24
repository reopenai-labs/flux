use flux_core::{
    CivilDate, MAX_TASK_LINKS, MilestoneKey, NewProject, NewTask, PROJECT_COLORS, ProjectId,
    StageAction, StageId, StageKey, StageState, TaskFieldSlice, TaskLink, TaskPatch, TaskPriority,
    TaskStatus, UpdateStage, UpdateStageWait, WorkCalendar, fnv1a_64, unix_day_start,
};

use crate::{Database, ProjectRepository, StorageError, TaskRepository};
use rusqlite::params;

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

fn start_stage(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(task_id, &StageAction::Start { stage_id }, now)
}

fn complete_stage(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(
        task_id,
        &StageAction::Complete {
            stage_id,
            next_wait_reason: None,
        },
        now,
    )
}

fn complete_stage_with_reason(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    stage_id: StageId,
    reason: &str,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(
        task_id,
        &StageAction::Complete {
            stage_id,
            next_wait_reason: Some(reason.to_string()),
        },
        now,
    )
}

fn complete_and_start_stage(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    stage_id: StageId,
    next_stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(
        task_id,
        &StageAction::CompleteAndStart {
            stage_id,
            next_stage_id,
        },
        now,
    )
}

fn jump_to_stage(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    target_stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(
        task_id,
        &StageAction::JumpTo {
            target_stage_id,
            start_immediately: true,
        },
        now,
    )
}

fn jump_to_wait_stage(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    target_stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(
        task_id,
        &StageAction::JumpTo {
            target_stage_id,
            start_immediately: false,
        },
        now,
    )
}

fn setup_single_task(
    title: &str,
) -> Result<(TaskRepository, flux_core::Task), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Jump pipeline".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: title.into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    Ok((task_repo, task))
}

fn stage_by_key(
    task: &flux_core::Task,
    key: StageKey,
) -> Result<&flux_core::TaskStage, Box<dyn std::error::Error>> {
    task.stages
        .iter()
        .find(|stage| stage.stage_key == key)
        .ok_or_else(|| "missing stage".into())
}

fn delete_stage_action(
    repo: &TaskRepository,
    task_id: flux_core::TaskId,
    stage_id: StageId,
    now: i64,
) -> Result<flux_core::Task, crate::StorageError> {
    repo.apply_stage_action(task_id, &StageAction::Delete { stage_id }, now)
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
    })?;

    let start = CivilDate::parse_iso("2026-12-14").ok_or("valid date")?;
    let launch = start.add_days(6);
    let release_a = project_repo.create_release(project.id, "v1.0", Some(launch), "")?;
    let release_b = project_repo.create_release(project.id, "v1.1", Some(start.add_days(5)), "")?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Design Gantt".into(),
        priority: TaskPriority::P0,
        assignees: vec!["张三".into(), "李四".into()],
        release_id: Some(release_a.id),
        start_date: start,
        end_date: start.add_days(4),
        status: TaskStatus::InProgress,
    })?;
    assert_eq!(task.priority, TaskPriority::P0);
    assert_eq!(task.assignees, vec!["张三", "李四"]);
    assert_eq!(task.release_id, Some(release_a.id));
    assert_eq!(task.status, TaskStatus::Pending);
    assert_eq!(task.duration_workdays(&WorkCalendar::weekday_only()), 5);
    assert!(!task.is_release_overdue(release_a.release_date));
    assert_eq!(task.stages.len(), StageKey::ALL.len());
    assert_eq!(task.stages[0].stage_key, StageKey::Design);
    assert_eq!(task.stages[0].state(), StageState::NotStarted);
    assert_eq!(task.milestones.len(), MilestoneKey::ALL.len());

    let updated = task_repo.patch_task(
        task.id,
        &TaskPatch {
            title: Some("Implement Gantt".into()),
            priority: Some(TaskPriority::P2),
            assignees: Some(vec!["王五".into()]),
            release_id: Some(Some(release_b.id)),
            start_date: Some(start.add_days(1)),
            end_date: Some(start.add_days(7)),
            ..TaskPatch::default()
        },
    )?;
    assert_eq!(updated.title, "Implement Gantt");
    assert_eq!(updated.priority, TaskPriority::P2);
    assert_eq!(updated.assignees, vec!["王五"]);
    assert_eq!(updated.release_id, Some(release_b.id));
    assert_eq!(updated.status, TaskStatus::Pending);
    assert!(updated.is_release_overdue(release_b.release_date));
    assert_eq!(
        updated.release_overdue_days(release_b.release_date),
        Some(2)
    );
    assert_eq!(task_repo.list_by_project(project.id)?.len(), 1);

    let second = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Second Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Delivery".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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

    assert_eq!(task.stage_display_label(), "未开始");

    // Start design, complete and immediately start dev.
    let started = start_stage(&task_repo, task.id, design, 100)?;
    assert_eq!(started.stage_display_label(), "方案设计中");

    let moved = complete_and_start_stage(&task_repo, task.id, design, dev, day_ts(1))?;
    assert_eq!(moved.stage_display_label(), "开发中");
    let dev_stage = moved
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.started_date(), Some(day(1)));

    // Complete dev and leave integration waiting for the partner.
    let waiting =
        complete_stage_with_reason(&task_repo, task.id, dev, "等待支付网关组", day_ts(3))?;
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
    let resumed = start_stage(&task_repo, task.id, integration, day_ts(6))?;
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

    // Complete the remaining pre-release stages; Release is milestone-gated (ReadyToShip).
    let test = stage_id(StageKey::Test)?;
    let uat = stage_id(StageKey::Uat)?;
    let release = stage_id(StageKey::Release)?;
    complete_and_start_stage(&task_repo, task.id, integration, test, day_ts(8))?;
    complete_and_start_stage(&task_repo, task.id, test, uat, day_ts(10))?;
    let ready_to_ship = complete_and_start_stage(&task_repo, task.id, uat, release, day_ts(11))?;
    assert_eq!(ready_to_ship.stage_display_label(), "待上线");
    assert!(ready_to_ship.is_ready_for_release());
    assert!(start_stage(&task_repo, task.id, release, day_ts(12)).is_err());

    // Publishing the bound milestone atomically ships the task as 已上线.
    let v1 = project_repo.create_release(project.id, "v1.0", Some(day(12)), "")?;
    task_repo.patch_task(
        task.id,
        &flux_core::TaskPatch {
            release_id: Some(Some(v1.id)),
            ..flux_core::TaskPatch::default()
        },
    )?;
    project_repo.publish_release(
        project.id,
        v1.id,
        &crate::UnfinishedReleasePolicy::KeepBound,
    )?;
    let done = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == task.id)
        .ok_or("shipped task")?;
    assert!(done.is_pipeline_done());
    assert_eq!(done.stage_display_label(), "已上线");
    assert_eq!(done.status, TaskStatus::Done);
    assert_eq!(
        done.milestone(MilestoneKey::UatDelivery)
            .and_then(flux_core::TaskMilestone::actual_date),
        Some(day(10))
    );
    assert!(
        done.milestone(MilestoneKey::Release)
            .and_then(|m| m.actual_at)
            .is_some()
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Skip stages".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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
    let test = id_of(StageKey::Test)?;
    let uat = id_of(StageKey::Uat)?;
    let release = id_of(StageKey::Release)?;

    // Jump from pending design straight to test: design/dev/integration are skipped.
    let jumped = jump_to_stage(&task_repo, task.id, test, day_ts(1))?;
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
    let skipped = delete_stage_action(&task_repo, task.id, test, day_ts(2))?;
    assert_eq!(skipped.stage_display_label(), "未开始");
    assert_eq!(
        by_key(&skipped, StageKey::Test).map(|s| s.state()),
        Some(StageState::Skipped)
    );

    // Jumping to release completes UAT and enters ReadyToShip (never Release InProgress).
    start_stage(&task_repo, task.id, uat, day_ts(2))?;
    let jumped_release = jump_to_stage(&task_repo, task.id, release, day_ts(3))?;
    assert_eq!(jumped_release.stage_display_label(), "待上线");
    assert_eq!(
        by_key(&jumped_release, StageKey::Uat).map(|s| s.state()),
        Some(StageState::Done)
    );
    assert_eq!(
        by_key(&jumped_release, StageKey::Release).map(|s| s.state()),
        Some(StageState::Waiting)
    );

    // Deleting the final Release stage is forbidden (r5-P1-2): delivery must go through milestone publish.
    assert!(delete_stage_action(&task_repo, task.id, release, day_ts(4)).is_err());

    // Direct manual edit of Release stage timestamps is also forbidden (r5-P1-1).
    assert!(
        task_repo
            .update_stage(
                task.id,
                release,
                &UpdateStage {
                    started_at: Some(day_ts(4)),
                    completed_at: Some(day_ts(4)),
                    note: None,
                    assignees: Vec::new(),
                },
                day_ts(4),
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn in_progress_task_keeps_schedule_on_unbind_and_synthesizes_min_stage_start()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "ScheduleGuard".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let rel1 = project_repo.create_release(project.id, "v1.0", Some(day(10)), "")?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Started Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: Some(rel1.id),
        start_date: day(-3),
        end_date: day(10),
        status: TaskStatus::Pending,
    })?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let started = start_stage(&task_repo, task.id, design, day_ts(-2))?;
    assert_eq!(started.status, TaskStatus::InProgress);

    // Unbinding release on an already-started task must NOT wipe its schedule (v7-P1-1).
    let unbound = task_repo.patch_task(
        task.id,
        &TaskPatch {
            release_id: Some(None),
            ..TaskPatch::default()
        },
    )?;
    assert_eq!(unbound.release_id, None);
    assert_eq!(unbound.scheduled_dates(), Some((day(-3), day(10))));

    // Backlog task whose stage started earlier: binding a new release synthesizes min(today, earliest_started).
    let backlog = task_repo.create_backlog(&flux_core::NewBacklogTask {
        project_id: project.id,
        title: "Backlog With Progress".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
    })?;
    let b_design = stage_by_key(&backlog, StageKey::Design)?.id;
    let _ = start_stage(&task_repo, backlog.id, b_design, day_ts(-5))?;
    let rel2 = project_repo.create_release_and_bind_task(
        project.id,
        backlog.id,
        "v2.0",
        Some(day(7)),
        "",
    )?;
    let rebound = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == backlog.id)
        .ok_or("missing rebound task")?;
    assert_eq!(rebound.release_id, Some(rel2.id));
    let (s, e) = rebound
        .scheduled_dates()
        .ok_or("expected scheduled dates")?;
    assert!(s <= day(-5));
    assert_eq!(e, day(7));
    Ok(())
}

#[test]
fn restore_organization_rejects_cross_project_group_hijack()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let p1 = project_repo.create(&NewProject {
        name: "P1".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let p2 = project_repo.create(&NewProject {
        name: "P2".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[1],
        current_version: String::new(),
    })?;
    let t1 = task_repo.create(&NewTask {
        project_id: p1.id,
        title: "A".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(3),
        status: TaskStatus::Pending,
    })?;
    let t2 = task_repo.create(&NewTask {
        project_id: p1.id,
        title: "B".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(3),
        status: TaskStatus::Pending,
    })?;
    let g1 = task_repo.create_group(
        p1.id,
        "P1 Group",
        0x003b_82f6,
        &[t1.id, t2.id],
        &[t1.id, t2.id],
    )?;

    // Attempt to restore p1's group ID under p2 must be rejected (r7-P1-1).
    let mut forged = g1.clone();
    forged.project_id = p2.id;
    assert!(
        task_repo
            .restore_project_organization(p2.id, &[forged], &[])
            .is_err()
    );

    // Original group in p1 remains intact.
    let p1_groups = task_repo.list_groups_by_project(p1.id)?;
    assert_eq!(p1_groups.len(), 1);
    assert_eq!(p1_groups[0].project_id, p1.id);
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn phase2_storage_and_state_machine_regressions() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());

    // r4-P2-6: empty project name rejected.
    assert!(
        project_repo
            .create(&NewProject {
                name: "   ".into(),
                description: String::new(),
                color_hex: PROJECT_COLORS[0],
                current_version: String::new(),
            })
            .is_err()
    );

    let project = project_repo.create(&NewProject {
        name: "Phase2".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;

    // r6-P2-1: empty task title rejected on create & create_backlog.
    assert!(
        task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "  ".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: day(0),
                end_date: day(2),
                status: TaskStatus::Pending,
            })
            .is_err()
    );
    assert!(
        task_repo
            .create_backlog(&flux_core::NewBacklogTask {
                project_id: project.id,
                title: String::new(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
            })
            .is_err()
    );

    // r4-P2-5: add_member case-change cascades to assignees_json.
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Cascade".into(),
        priority: TaskPriority::P1,
        assignees: vec!["alice".into()],
        release_id: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;
    let _ = project_repo.add_member(project.id, "Alice")?;
    let reloaded = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == task.id)
        .ok_or("task missing")?;
    assert_eq!(reloaded.assignees, vec!["Alice".to_string()]);

    // r4-P2-4 & r7-P3-1: published release with shipped task cannot be unpublished via update_release,
    // cannot be moved to future date, and cannot be deleted.
    let rel = project_repo.create_release(project.id, "v1.0", Some(day(0)), "")?;
    let _ = task_repo.patch_task(
        task.id,
        &TaskPatch {
            release_id: Some(Some(rel.id)),
            ..TaskPatch::default()
        },
    )?;
    // Complete pre-release stages via jump to Release.
    let release_stage = stage_by_key(&reloaded, StageKey::Release)?.id;
    let _ = jump_to_stage(&task_repo, task.id, release_stage, day_ts(0))?;
    let _ = project_repo.publish_release(
        project.id,
        rel.id,
        &crate::UnfinishedReleasePolicy::KeepBound,
    )?;
    assert!(
        project_repo
            .update_release(project.id, rel.id, "v1.0", Some(day(0)), false, "")
            .is_err()
    );
    assert!(
        project_repo
            .update_release(
                project.id,
                rel.id,
                "v1.0",
                Some(flux_core::CivilDate::today().add_days(10)),
                true,
                "",
            )
            .is_err()
    );
    assert!(project_repo.delete_release(project.id, rel.id).is_err());

    // v8-P1-1: rollback on a shipped/published task is rejected.
    assert!(
        task_repo
            .apply_stage_action(
                task.id,
                &StageAction::RollbackTo {
                    target_stage_id: release_stage,
                },
                day_ts(1),
            )
            .is_err()
    );

    // r6-P2-3: migration 022 trigger blocks end_date < start_date at SQLite level.
    let bad_sql = db.with_connection(|conn| {
        conn.execute(
            "INSERT INTO gantt_tasks (project_id, title, start_date, end_date, sort_order)
             VALUES (?1, 'Bad', '2026-05-10', '2026-05-01', 99)",
            rusqlite::params![project.id.as_i64()],
        )
        .map_err(crate::StorageError::from)
    });
    assert!(bad_sql.is_err());
    Ok(())
}

#[test]
fn jump_to_wait_from_in_progress_marks_current_done_and_target_waiting()
-> Result<(), Box<dyn std::error::Error>> {
    let (task_repo, task) = setup_single_task("Jump wait from in progress")?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let test = stage_by_key(&task, StageKey::Test)?.id;
    let start = day_ts(1);
    let now = day_ts(2);

    start_stage(&task_repo, task.id, design, start)?;
    let jumped = jump_to_wait_stage(&task_repo, task.id, test, now)?;

    let design_stage = stage_by_key(&jumped, StageKey::Design)?;
    assert_eq!(design_stage.state(), StageState::Done);
    assert_eq!(design_stage.completed_at, Some(now));
    assert_eq!(
        stage_by_key(&jumped, StageKey::Dev)?.state(),
        StageState::Skipped
    );
    assert_eq!(
        stage_by_key(&jumped, StageKey::Integration)?.state(),
        StageState::Skipped
    );
    let test_stage = stage_by_key(&jumped, StageKey::Test)?;
    assert_eq!(test_stage.state(), StageState::Waiting);
    assert_eq!(test_stage.ready_at, Some(now));
    assert_eq!(test_stage.started_at, None);
    Ok(())
}

#[test]
fn jump_to_wait_from_waiting_inherits_previous_done_ready_at()
-> Result<(), Box<dyn std::error::Error>> {
    let (task_repo, task) = setup_single_task("Jump wait from waiting")?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let test = stage_by_key(&task, StageKey::Test)?.id;
    let design_done = day_ts(1);

    start_stage(&task_repo, task.id, design, day_ts(0))?;
    complete_stage(&task_repo, task.id, design, design_done)?;
    let jumped = jump_to_wait_stage(&task_repo, task.id, test, day_ts(3))?;

    assert_eq!(
        stage_by_key(&jumped, StageKey::Dev)?.state(),
        StageState::Skipped
    );
    assert_eq!(
        stage_by_key(&jumped, StageKey::Integration)?.state(),
        StageState::Skipped
    );
    let test_stage = stage_by_key(&jumped, StageKey::Test)?;
    assert_eq!(test_stage.state(), StageState::Waiting);
    assert_eq!(test_stage.ready_at, Some(design_done));
    assert_eq!(test_stage.started_at, None);
    Ok(())
}

#[test]
fn jump_to_wait_from_first_not_started_keeps_target_not_started()
-> Result<(), Box<dyn std::error::Error>> {
    let (task_repo, task) = setup_single_task("Jump wait from not started")?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let test = stage_by_key(&task, StageKey::Test)?.id;

    assert_eq!(task.stages[0].id, design);
    let jumped = jump_to_wait_stage(&task_repo, task.id, test, day_ts(1))?;

    assert_eq!(
        stage_by_key(&jumped, StageKey::Design)?.state(),
        StageState::Skipped
    );
    assert_eq!(
        stage_by_key(&jumped, StageKey::Dev)?.state(),
        StageState::Skipped
    );
    assert_eq!(
        stage_by_key(&jumped, StageKey::Integration)?.state(),
        StageState::Skipped
    );
    // v8.1 dual-source wait model: jumping with start_immediately=false from a
    // NotStarted pipeline explicitly enters Waiting on the target stage.
    let test_stage = stage_by_key(&jumped, StageKey::Test)?;
    assert_eq!(test_stage.state(), StageState::Waiting);
    assert_eq!(test_stage.ready_at, Some(day_ts(1)));
    assert_eq!(test_stage.started_at, None);
    assert_eq!(
        jumped.lifecycle(),
        flux_core::TaskLifecycle::WaitingForStage(StageKey::Test)
    );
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Rollback task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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
    let by_key = |task: &flux_core::Task, key: StageKey| {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .cloned()
    };

    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_and_start_stage(&task_repo, task.id, design, dev, day_ts(2))?;
    complete_and_start_stage(&task_repo, task.id, dev, integration, day_ts(3))?;
    complete_and_start_stage(&task_repo, task.id, integration, test, day_ts(4))?;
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

    // Reset the current integration stage: a previous stage is done, so it returns to Waiting.
    let reset = task_repo.apply_stage_action(
        task.id,
        &StageAction::ResetStage {
            stage_id: integration,
        },
        day_ts(5),
    )?;
    assert_eq!(reset.stage_display_label(), "等待联调");
    assert_eq!(
        by_key(&reset, StageKey::Integration).map(|s| s.state()),
        Some(StageState::Waiting)
    );
    assert_eq!(
        by_key(&reset, StageKey::Integration).and_then(|s| s.ready_date()),
        Some(day(3))
    );

    // Advance again to UAT, then roll back to test: UAT delivery milestone must be cleared.
    start_stage(&task_repo, task.id, integration, day_ts(6))?;
    complete_and_start_stage(&task_repo, task.id, integration, test, day_ts(7))?;
    complete_and_start_stage(&task_repo, task.id, test, uat, day_ts(8))?;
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

    // Ship via milestone, then roll back from 已上线 to test.
    complete_and_start_stage(&task_repo, task.id, test, uat, day_ts(10))?;
    complete_stage(&task_repo, task.id, uat, day_ts(11))?;
    let v_ship = project_repo.create_release(project.id, "v1.0-ship", Some(day(12)), "")?;
    task_repo.patch_task(
        task.id,
        &flux_core::TaskPatch {
            release_id: Some(Some(v_ship.id)),
            ..flux_core::TaskPatch::default()
        },
    )?;
    project_repo.publish_release(
        project.id,
        v_ship.id,
        &crate::UnfinishedReleasePolicy::KeepBound,
    )?;
    // v8-P1-1: published/shipped task cannot be rolled back directly.
    assert!(
        task_repo
            .apply_stage_action(
                task.id,
                &StageAction::RollbackTo {
                    target_stage_id: test,
                },
                day_ts(13),
            )
            .is_err()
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Edit task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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
    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_and_start_stage(&task_repo, task.id, design, dev, day_ts(2))?;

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
    let integration_stage = deleted
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Integration)
        .ok_or("integration stage")?;
    assert_eq!(integration_stage.state(), StageState::Waiting);
    assert_eq!(integration_stage.ready_date(), Some(day(2)));
    assert_eq!(deleted.stage_display_label(), "等待联调");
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;

    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_stage_with_reason(&task_repo, task.id, design, "等待环境就绪", day_ts(2))?;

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
    start_stage(&task_repo, task.id, dev, day_ts(5))?;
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    let integration = task.stages[2].id;

    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_stage_with_reason(&task_repo, task.id, design, "等待环境就绪", day_ts(2))?;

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
    start_stage(&task_repo, task.id, dev, day_ts(4))?;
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
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;

    // Completing backwards is invalid.
    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_stage(&task_repo, task.id, design, day_ts(1))?;
    let backwards = start_stage(&task_repo, task.id, design, day_ts(2));
    assert!(backwards.is_err());

    // Rolling back to the current stage is rejected.
    let rollback = task_repo.apply_stage_action(
        task.id,
        &StageAction::RollbackTo {
            target_stage_id: dev,
        },
        day_ts(2),
    );
    assert!(rollback.is_err());

    // Unknown task is rejected.
    let missing = complete_stage(&task_repo, flux_core::TaskId(9999), design, day_ts(1));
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
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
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
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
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
    start_stage(&task_repo, first.id, design, 100)?;
    let skipped = delete_stage_action(&task_repo, first.id, design, 200)?;
    let design_stage = skipped
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert!(design_stage.skipped);
    assert!(design_stage.started_at.is_none());
    assert_eq!(design_stage.active_calendar_days(day(5)), 0);
    assert!(start_stage(&task_repo, first.id, design, 300).is_err());
    assert!(complete_stage(&task_repo, first.id, design, 300).is_err());
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn explicit_stage_actions_transition_stages() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "Pipeline".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| -> Result<flux_core::Task, Box<dyn std::error::Error>> {
        Ok(task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(1),
            end_date: day(5),
            status: TaskStatus::Pending,
        })?)
    };
    let find_stage =
        |task: &flux_core::Task, key: StageKey| -> Result<StageId, Box<dyn std::error::Error>> {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .map(|stage| stage.id)
                .ok_or_else(|| "missing stage".into())
        };
    let stage_by_key = |task: &flux_core::Task,
                        key: StageKey|
     -> Result<flux_core::StageState, Box<dyn std::error::Error>> {
        Ok(task
            .stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .ok_or("missing stage")?
            .state())
    };

    // Jump straight from a fresh pipeline to a later stage in progress.
    let task = make_task("Jump")?;
    let test = find_stage(&task, StageKey::Test)?;
    let uat = find_stage(&task, StageKey::Uat)?;
    let release = find_stage(&task, StageKey::Release)?;
    let task = jump_to_stage(&task_repo, task.id, test, 100)?;
    for key in [StageKey::Design, StageKey::Dev, StageKey::Integration] {
        assert_eq!(stage_by_key(&task, key)?, StageState::Skipped);
    }
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::InProgress);
    assert_eq!(test_stage.started_at, Some(100));
    assert_eq!(test_stage.ready_at, None);
    assert_eq!(
        task.current_stage().map(|stage| stage.stage_key),
        Some(StageKey::Test)
    );

    // Completing the in-progress stage makes the next unskipped stage Waiting.
    let task = complete_stage(&task_repo, task.id, test, 200)?;
    let test_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Test)
        .ok_or("test stage")?;
    assert_eq!(test_stage.state(), StageState::Done);
    assert_eq!(test_stage.completed_at, Some(200));
    assert_eq!(
        task.milestone(MilestoneKey::UatDelivery)
            .and_then(|milestone| milestone.actual_at),
        Some(200)
    );
    let uat_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Uat)
        .ok_or("uat stage")?;
    assert_eq!(uat_stage.state(), StageState::Waiting);
    assert_eq!(uat_stage.ready_at, Some(200));
    assert_eq!(uat_stage.started_at, None);
    let release_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Release)
        .ok_or("release stage")?;
    assert_eq!(release_stage.state(), StageState::NotStarted);
    assert_eq!(release_stage.ready_at, None);

    // Starting a waiting stage keeps its wait anchor.
    let task = start_stage(&task_repo, task.id, uat, 300)?;
    let uat_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Uat)
        .ok_or("uat stage")?;
    assert_eq!(uat_stage.state(), StageState::InProgress);
    assert_eq!(uat_stage.started_at, Some(300));
    assert_eq!(uat_stage.ready_at, Some(200));

    let task = complete_stage(&task_repo, task.id, uat, 400)?;
    let release_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Release)
        .ok_or("release stage")?;
    assert_eq!(release_stage.state(), StageState::Waiting);
    assert_eq!(release_stage.ready_at, Some(400));
    assert_eq!(task.stage_display_label(), "待上线");

    // Direct Start/Complete on Release is rejected; shipping happens via milestone publication.
    assert!(start_stage(&task_repo, task.id, release, 500).is_err());
    assert!(complete_stage(&task_repo, task.id, release, 600).is_err());
    let rel = project_repo.create_release(project.id, "v1.0-exp", Some(day(2)), "")?;
    task_repo.patch_task(
        task.id,
        &flux_core::TaskPatch {
            release_id: Some(Some(rel.id)),
            ..flux_core::TaskPatch::default()
        },
    )?;
    project_repo.publish_release(
        project.id,
        rel.id,
        &crate::UnfinishedReleasePolicy::KeepBound,
    )?;
    let task = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == task.id)
        .ok_or("shipped task")?;
    assert!(task.is_pipeline_done());
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(task.stage_display_label(), "已上线");
    assert!(
        task.milestone(MilestoneKey::Release)
            .and_then(|milestone| milestone.actual_at)
            .is_some()
    );
    assert!(start_stage(&task_repo, task.id, release, 700).is_err());
    assert!(complete_stage(&task_repo, task.id, release, 700).is_err());
    assert!(jump_to_stage(&task_repo, task.id, release, 700).is_err());

    // CompleteAndStart hands off immediately with an anchored zero-day wait.
    let task = make_task("Flow")?;
    let design = find_stage(&task, StageKey::Design)?;
    let dev = find_stage(&task, StageKey::Dev)?;
    start_stage(&task_repo, task.id, design, 10)?;
    let task = complete_and_start_stage(&task_repo, task.id, design, dev, 20)?;
    let design_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.state(), StageState::Done);
    assert_eq!(design_stage.completed_at, Some(20));
    let dev_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::InProgress);
    assert_eq!(dev_stage.started_at, Some(20));
    assert_eq!(dev_stage.ready_at, Some(20));

    // Completing with a reason stores it on the next unstarted unskipped stage.
    let task = complete_stage_with_reason(&task_repo, task.id, dev, "等待联调资源", 30)?;
    let integration_stage = task
        .stages
        .iter()
        .find(|stage| stage.stage_key == StageKey::Integration)
        .ok_or("integration stage")?;
    assert_eq!(integration_stage.state(), StageState::Waiting);
    assert_eq!(integration_stage.ready_at, Some(30));
    assert_eq!(
        integration_stage.wait_reason.as_deref(),
        Some("等待联调资源")
    );
    assert_eq!(
        task.milestone(MilestoneKey::TestSubmit)
            .and_then(|milestone| milestone.actual_at),
        Some(30)
    );

    // CompleteAndStart rejects a non-adjacent target stage.
    let task = make_task("Adjacent")?;
    let design = find_stage(&task, StageKey::Design)?;
    let test = find_stage(&task, StageKey::Test)?;
    start_stage(&task_repo, task.id, design, 10)?;
    let invalid = complete_and_start_stage(&task_repo, task.id, design, test, 20);
    assert!(invalid.is_err());
    Ok(())
}

#[test]
fn reset_stage_returns_to_waiting_or_not_started() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Reset".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Reset".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(1),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    let reset = |stage_id: StageId, now: i64| {
        task_repo.apply_stage_action(task.id, &StageAction::ResetStage { stage_id }, now)
    };

    start_stage(&task_repo, task.id, design, 10)?;
    complete_stage(&task_repo, task.id, design, 20)?;
    start_stage(&task_repo, task.id, dev, 30)?;
    let reset_task = reset(dev, 40)?;
    let dev_stage = reset_task
        .stages
        .iter()
        .find(|stage| stage.id == dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::Waiting);
    assert_eq!(dev_stage.ready_at, Some(20));
    assert_eq!(dev_stage.started_at, None);
    assert_eq!(reset_task.stage_display_label(), "等待开发");
    assert!(reset(dev, 50).is_err());

    let first_stage_task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "First".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(1),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let first_design = first_stage_task.stages[0].id;
    start_stage(&task_repo, first_stage_task.id, first_design, 10)?;
    let reset_first = task_repo.apply_stage_action(
        first_stage_task.id,
        &StageAction::ResetStage {
            stage_id: first_design,
        },
        20,
    )?;
    let first_design_stage = reset_first
        .stages
        .iter()
        .find(|stage| stage.id == first_design)
        .ok_or("design stage")?;
    assert_eq!(first_design_stage.state(), StageState::NotStarted);
    assert_eq!(first_design_stage.ready_at, None);
    assert_eq!(first_design_stage.wait_reason, None);
    Ok(())
}

#[test]
fn update_stage_reconciles_anchor_and_rejects_out_of_order_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Order".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(5),
            status: TaskStatus::Pending,
        })
    };
    let task = make_task("Editor anchor")?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    start_stage(&task_repo, task.id, design, day_ts(1))?;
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
        .find(|stage| stage.id == dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::Waiting);
    assert_eq!(dev_stage.ready_date(), Some(day(3)));

    start_stage(&task_repo, task.id, dev, day_ts(4))?;
    let reopen = task_repo.update_stage(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: None,
            note: None,
            assignees: Vec::new(),
        },
        day_ts(5),
    );
    assert!(reopen.is_err());

    let out_of_order = make_task("Out of order")?;
    let second_design = out_of_order.stages[0].id;
    let second_dev = out_of_order.stages[1].id;
    let forward = task_repo.update_stage(
        out_of_order.id,
        second_dev,
        &UpdateStage {
            started_at: Some(noon(2)),
            completed_at: None,
            note: None,
            assignees: Vec::new(),
        },
        day_ts(4),
    );
    assert!(forward.is_err());
    let _ = second_design;
    Ok(())
}

#[test]
fn rollback_revives_skipped_anchor_and_delete_recomputes_neighbors()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Anchors".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(5),
            status: TaskStatus::Pending,
        })
    };
    let by_key = |task: &flux_core::Task, key: StageKey| {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .cloned()
    };
    let task = make_task("Revive")?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_stage(&task_repo, task.id, design, day_ts(2))?;
    let deleted = delete_stage_action(&task_repo, task.id, dev, day_ts(3))?;
    let integration = by_key(&deleted, StageKey::Integration).ok_or("integration stage")?;
    assert_eq!(integration.state(), StageState::Waiting);
    assert_eq!(integration.ready_date(), Some(day(2)));

    let revived = task_repo.apply_stage_action(
        task.id,
        &StageAction::RollbackTo {
            target_stage_id: dev,
        },
        day_ts(4),
    )?;
    let dev_stage = by_key(&revived, StageKey::Dev).ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::Waiting);
    assert_eq!(dev_stage.ready_date(), Some(day(2)));
    let integration = by_key(&revived, StageKey::Integration).ok_or("integration stage")?;
    assert_eq!(integration.state(), StageState::NotStarted);
    assert_eq!(integration.ready_date(), None);

    // Deleting the completed predecessor clears its successor's orphaned anchor.
    let orphan = delete_stage_action(&task_repo, task.id, design, day_ts(5))?;
    let dev_stage = by_key(&orphan, StageKey::Dev).ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::NotStarted);
    assert_eq!(dev_stage.ready_date(), None);
    assert_eq!(dev_stage.wait_reason, None);

    // Deleting an in-progress current stage with no previous Done leaves the next NotStarted.
    let task = make_task("Delete current")?;
    let design = task.stages[0].id;
    start_stage(&task_repo, task.id, design, day_ts(1))?;
    let deleted = delete_stage_action(&task_repo, task.id, design, day_ts(2))?;
    let dev_stage = by_key(&deleted, StageKey::Dev).ok_or("dev stage")?;
    assert_eq!(dev_stage.state(), StageState::NotStarted);
    assert_eq!(dev_stage.ready_date(), None);
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn backfill_repairs_dirty_wait_anchors_and_preserves_updated_at()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("flux.db");
    let (project_id, task_id) = {
        let db = Database::open(&path)?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db.clone());
        let project = project_repo.create(&NewProject {
            name: "Backfill".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Dirty".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        db.with_connection(|conn| {
            conn.execute(
                "UPDATE task_stages
                 SET completed_at = ?1, ready_at = ?2, wait_reason = 'stale'
                 WHERE task_id = ?3 AND sort_order = 0",
                params![day_ts(2), day_ts(1), task.id.as_i64()],
            )?;
            conn.execute(
                "UPDATE task_stages
                 SET ready_at = ?1, wait_reason = 'orphan'
                 WHERE task_id = ?2 AND sort_order = 2",
                params![day_ts(9), task.id.as_i64()],
            )?;
            conn.execute(
                "UPDATE task_milestones SET actual_at = 777
                 WHERE task_id = ?1 AND key = 'test_submit'",
                params![task.id.as_i64()],
            )?;
            conn.execute(
                "UPDATE gantt_tasks SET status = 'done', updated_at = 12345
                 WHERE id = ?1",
                params![task.id.as_i64()],
            )?;
            // Simulate reopening a database created before the one-time marker existed.
            conn.execute(
                "DELETE FROM app_meta WHERE key = 'stage_invariants_backfill_v1'",
                [],
            )?;
            Ok(())
        })?;
        (project.id, task.id)
    };

    let db = Database::open(&path)?;
    let task_repo = TaskRepository::new(db.clone());
    let task = task_repo.list_by_project(project_id)?.remove(0);
    let by_key = |key: StageKey| {
        task.stages
            .iter()
            .find(|stage| stage.stage_key == key)
            .cloned()
    };
    // Under the v8.1 dual-source wait model, an explicit ready_at on the first
    // stage (no preceding done stage) is preserved across backfill, while
    // orphaned anchors on post-active stages are still cleared.
    let design = by_key(StageKey::Design).ok_or("design stage")?;
    assert_eq!(design.ready_at, Some(day_ts(1)));
    assert_eq!(design.wait_reason.as_deref(), Some("stale"));
    let dev = by_key(StageKey::Dev).ok_or("dev stage")?;
    assert_eq!(dev.state(), StageState::Waiting);
    assert_eq!(dev.ready_date(), Some(day(2)));
    let integration = by_key(StageKey::Integration).ok_or("integration stage")?;
    assert_eq!(integration.state(), StageState::NotStarted);
    assert_eq!(integration.ready_at, None);
    assert_eq!(integration.wait_reason, None);
    assert_eq!(
        task.milestone(MilestoneKey::TestSubmit)
            .and_then(|milestone| milestone.actual_at),
        None
    );
    assert_eq!(task.status, TaskStatus::InProgress);
    let updated_at: i64 = db.with_connection(|conn| {
        let value = conn.query_row(
            "SELECT updated_at FROM gantt_tasks WHERE id = ?1",
            params![task_id.as_i64()],
            |row| row.get(0),
        )?;
        Ok(value)
    })?;
    assert_eq!(updated_at, 12345);

    let changes_before: i64 = db.with_connection(|conn| {
        let value = conn.query_row("SELECT total_changes()", [], |row| row.get(0))?;
        Ok(value)
    })?;
    db.with_transaction(|tx| crate::task_repo::backfill_stage_invariants(tx))?;
    let changes_after: i64 = db.with_connection(|conn| {
        let value = conn.query_row("SELECT total_changes()", [], |row| row.get(0))?;
        Ok(value)
    })?;
    assert_eq!(changes_before, changes_after);
    Ok(())
}

#[test]
fn delete_many_removes_tasks_and_prunes_undersized_groups() -> Result<(), Box<dyn std::error::Error>>
{
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "Batch delete".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(3),
            status: TaskStatus::Pending,
        })
    };
    let first = make_task("First")?;
    let second = make_task("Second")?;
    let third = make_task("Third")?;
    task_repo.create_group(
        project.id,
        "Group",
        flux_core::GROUP_COLORS[0],
        &[first.id, second.id],
        &[first.id, second.id, third.id],
    )?;
    task_repo.delete_many(&[first.id, second.id])?;
    let remaining = task_repo.list_by_project(project.id)?;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, third.id);
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
    let orphan_stages: i64 = db.with_connection(|conn| {
        let count = conn.query_row(
            "SELECT COUNT(*) FROM task_stages WHERE task_id IN (?1, ?2)",
            params![first.id.as_i64(), second.id.as_i64()],
            |row| row.get(0),
        )?;
        Ok(count)
    })?;
    assert_eq!(orphan_stages, 0);
    task_repo.delete_many(&[third.id])?;
    assert_eq!(task_repo.list_by_project(project.id)?.len(), 0);
    assert!(task_repo.delete_many(&[flux_core::TaskId(9999)]).is_err());
    Ok(())
}

#[test]
fn update_stage_with_wait_is_atomic_and_applies_both_fields()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "Atomic stage".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Atomic".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages[0].id;
    let dev = task.stages[1].id;
    let noon = |n: i64| unix_day_start(day(n)).saturating_add(43_200);

    // A stage without a wait record rejects the wait update; the stage edit rolls back too.
    let rejected = task_repo.update_stage_with_wait(
        task.id,
        design,
        &UpdateStage {
            started_at: Some(noon(1)),
            completed_at: None,
            note: Some("should roll back".into()),
            assignees: Vec::new(),
        },
        Some(&UpdateStageWait {
            reason: Some("no wait record".into()),
        }),
        day_ts(2),
    );
    assert!(rejected.is_err());
    let unchanged = task_repo.list_by_project(project.id)?.remove(0);
    let design_stage = unchanged
        .stages
        .iter()
        .find(|stage| stage.id == design)
        .ok_or("design stage")?;
    assert_eq!(design_stage.started_at, None);
    assert_eq!(design_stage.note, None);

    // A valid merged update applies both the stage fields and the wait reason together.
    start_stage(&task_repo, task.id, design, day_ts(1))?;
    complete_stage_with_reason(&task_repo, task.id, design, "old reason", day_ts(2))?;
    let updated = task_repo.update_stage_with_wait(
        task.id,
        dev,
        &UpdateStage {
            started_at: Some(noon(4)),
            completed_at: None,
            note: Some("合并更新".into()),
            assignees: Vec::new(),
        },
        Some(&UpdateStageWait {
            reason: Some("  等待联调  ".into()),
        }),
        day_ts(5),
    )?;
    let dev_stage = updated
        .stages
        .iter()
        .find(|stage| stage.id == dev)
        .ok_or("dev stage")?;
    assert_eq!(dev_stage.started_at, Some(noon(4)));
    assert_eq!(dev_stage.note.as_deref(), Some("合并更新"));
    assert_eq!(dev_stage.wait_reason.as_deref(), Some("等待联调"));
    Ok(())
}

#[test]
fn restore_task_snapshot_preserves_ids_after_update_and_delete()
-> Result<(), Box<dyn std::error::Error>> {
    let (repo, created) = setup_single_task("快照任务")?;
    let design = created.stages[0].id;
    let dev = created.stages[1].id;
    start_stage(&repo, created.id, design, day_ts(1))?;
    let snapshot = complete_and_start_stage(&repo, created.id, design, dev, day_ts(2))?;

    let changed = repo.patch_task(
        created.id,
        &TaskPatch {
            title: Some("改名任务".into()),
            priority: Some(TaskPriority::P0),
            assignees: Some(vec!["张三".into()]),
            start_date: Some(day(1)),
            end_date: Some(day(8)),
            ..TaskPatch::default()
        },
    )?;
    assert_ne!(changed, snapshot);

    repo.restore_task_snapshot(&snapshot)?;
    let restored = repo
        .list_by_project(created.project_id)?
        .into_iter()
        .find(|task| task.id == created.id)
        .ok_or("restored task")?;
    assert_eq!(restored, snapshot);
    assert_eq!(
        restored
            .stages
            .iter()
            .map(|stage| stage.id)
            .collect::<Vec<_>>(),
        snapshot
            .stages
            .iter()
            .map(|stage| stage.id)
            .collect::<Vec<_>>()
    );

    // Deleting the task and restoring the snapshot recreates it with the same keys.
    repo.delete(created.id)?;
    assert_eq!(
        repo.list_by_project(created.project_id)?,
        Vec::<flux_core::Task>::new()
    );
    repo.restore_task_snapshot(&snapshot)?;
    let recreated = repo
        .list_by_project(created.project_id)?
        .into_iter()
        .find(|task| task.id == created.id)
        .ok_or("recreated task")?;
    assert_eq!(recreated, snapshot);
    Ok(())
}

#[test]
fn restore_deleted_tasks_restores_groups_slots_and_overrides()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let calendar_repo = crate::CalendarRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "撤销删除".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| -> Result<flux_core::Task, crate::StorageError> {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(3),
            status: TaskStatus::Pending,
        })
    };
    let t1 = make_task("一")?;
    let t2 = make_task("二")?;
    let t3 = make_task("三")?;
    let group = task_repo.create_group(
        project.id,
        "分组",
        flux_core::GROUP_COLORS[1],
        &[t1.id, t2.id],
        &[t1.id, t2.id, t3.id],
    )?;
    let override_id = calendar_repo.add_override(
        Some(project.id),
        Some(t2.id),
        day(1),
        day(1),
        flux_core::OverrideEffect::Rest,
        "调休",
    )?;
    assert!(override_id > 0);

    let tasks_before = task_repo.list_by_project(project.id)?;
    let groups_before = task_repo.list_groups_by_project(project.id)?;
    let overrides_before = calendar_repo.load_overrides()?;
    let slots_before: Vec<crate::TaskOrderSlot> = tasks_before
        .iter()
        .map(|task| crate::TaskOrderSlot {
            task_id: task.id,
            group_id: task.group_id,
            sort_order: task.sort_order,
        })
        .collect();
    let deleted_tasks: Vec<flux_core::Task> = tasks_before
        .iter()
        .filter(|task| task.id == t1.id || task.id == t2.id)
        .cloned()
        .collect();

    task_repo.delete_many(&[t1.id, t2.id])?;
    assert_eq!(
        task_repo.list_groups_by_project(project.id)?,
        Vec::<flux_core::TaskGroup>::new()
    );
    assert_eq!(
        calendar_repo.load_overrides()?,
        Vec::<flux_core::WorkdayOverride>::new()
    );

    task_repo.restore_deleted_tasks(
        project.id,
        &deleted_tasks,
        &groups_before,
        &slots_before,
        &overrides_before,
    )?;
    assert_eq!(task_repo.list_by_project(project.id)?, tasks_before);
    assert_eq!(task_repo.list_groups_by_project(project.id)?, groups_before);
    assert_eq!(calendar_repo.load_overrides()?, overrides_before);
    let restored_group = task_repo
        .list_groups_by_project(project.id)?
        .into_iter()
        .find(|item| item.id == group.id)
        .ok_or("restored group")?;
    assert_eq!(restored_group.id, group.id);
    Ok(())
}

#[test]
fn restore_project_organization_and_group_meta_round_trip() -> Result<(), Box<dyn std::error::Error>>
{
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "撤销分组".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let make_task = |title: &str| -> Result<flux_core::Task, crate::StorageError> {
        task_repo.create(&NewTask {
            project_id: project.id,
            title: title.into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day(0),
            end_date: day(3),
            status: TaskStatus::Pending,
        })
    };
    let t1 = make_task("一")?;
    let t2 = make_task("二")?;
    let t3 = make_task("三")?;

    let tasks_before = task_repo.list_by_project(project.id)?;
    let groups_before = task_repo.list_groups_by_project(project.id)?;
    let slots_before: Vec<crate::TaskOrderSlot> = tasks_before
        .iter()
        .map(|task| crate::TaskOrderSlot {
            task_id: task.id,
            group_id: task.group_id,
            sort_order: task.sort_order,
        })
        .collect();

    let group = task_repo.create_group(
        project.id,
        "初始分组",
        flux_core::GROUP_COLORS[2],
        &[t1.id, t2.id],
        &[t1.id, t2.id, t3.id],
    )?;
    let tasks_after = task_repo.list_by_project(project.id)?;
    let groups_after = task_repo.list_groups_by_project(project.id)?;
    let slots_after: Vec<crate::TaskOrderSlot> = tasks_after
        .iter()
        .map(|task| crate::TaskOrderSlot {
            task_id: task.id,
            group_id: task.group_id,
            sort_order: task.sort_order,
        })
        .collect();

    task_repo.restore_project_organization(project.id, &groups_before, &slots_before)?;
    assert_eq!(task_repo.list_by_project(project.id)?, tasks_before);
    assert_eq!(
        task_repo.list_groups_by_project(project.id)?,
        Vec::<flux_core::TaskGroup>::new()
    );

    task_repo.restore_project_organization(project.id, &groups_after, &slots_after)?;
    assert_eq!(task_repo.list_by_project(project.id)?, tasks_after);
    assert_eq!(task_repo.list_groups_by_project(project.id)?, groups_after);

    task_repo.restore_group_meta(group.id, "重命名", 0x00AB_CDEF)?;
    let groups = task_repo.list_groups_by_project(project.id)?;
    assert_eq!(groups[0].name, "重命名");
    assert_eq!(groups[0].color_hex, 0x00AB_CDEF);
    // Larger explicit autoincrement-style ids remain usable after undo/redo.
    let t4 = make_task("四")?;
    assert!(t4.id.as_i64() > t3.id.as_i64());
    Ok(())
}

#[test]
fn patch_task_validates_and_round_trips_links() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "票据".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "任务".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;

    let patched = task_repo.patch_task(
        task.id,
        &TaskPatch {
            links: Some(vec![TaskLink {
                title: " PROJ-1 ".into(),
                url: " https://jira.example.com/browse/PROJ-1 ".into(),
            }]),
            ..TaskPatch::default()
        },
    )?;
    assert_eq!(
        patched.links,
        vec![TaskLink {
            title: "PROJ-1".into(),
            url: "https://jira.example.com/browse/PROJ-1".into(),
        }]
    );
    assert_eq!(patched.title, task.title);

    let empty_title = task_repo.patch_task(
        task.id,
        &TaskPatch {
            links: Some(vec![TaskLink {
                title: "   ".into(),
                url: "https://jira.example.com/browse/PROJ-2".into(),
            }]),
            ..TaskPatch::default()
        },
    );
    assert!(matches!(empty_title, Err(StorageError::InvalidData(_))));

    let invalid_url = task_repo.patch_task(
        task.id,
        &TaskPatch {
            links: Some(vec![TaskLink {
                title: "PROJ-2".into(),
                url: "javascript:alert(1)".into(),
            }]),
            ..TaskPatch::default()
        },
    );
    assert!(matches!(invalid_url, Err(StorageError::InvalidData(_))));

    let too_many: Vec<TaskLink> = (0..=MAX_TASK_LINKS)
        .map(|index| TaskLink {
            title: format!("T{index}"),
            url: format!("https://example.com/{index}"),
        })
        .collect();
    let overflow = task_repo.patch_task(
        task.id,
        &TaskPatch {
            links: Some(too_many),
            ..TaskPatch::default()
        },
    );
    assert!(matches!(overflow, Err(StorageError::InvalidData(_))));
    Ok(())
}

#[test]
fn patch_task_preserves_corrupted_links_raw() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "票据损坏".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "任务".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE gantt_tasks SET links_json = 'not-json' WHERE id = ?1",
            params![task.id.as_i64()],
        )?;
        Ok(())
    })?;
    let corrupted = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|item| item.id == task.id)
        .ok_or("task")?;
    assert_eq!(corrupted.links_raw_corrupted.as_deref(), Some("not-json"));
    let blocked = task_repo.patch_task(
        task.id,
        &TaskPatch {
            links: Some(Vec::new()),
            ..TaskPatch::default()
        },
    );
    assert!(matches!(blocked, Err(StorageError::InvalidData(_))));
    // Patching unrelated fields preserves the corrupted raw payload.
    let renamed = task_repo.patch_task(
        task.id,
        &TaskPatch {
            title: Some("新标题".into()),
            ..TaskPatch::default()
        },
    )?;
    assert_eq!(renamed.title, "新标题");
    assert_eq!(renamed.links_raw_corrupted.as_deref(), Some("not-json"));
    Ok(())
}

#[test]
fn toggle_checklist_range_checks_base_hash_and_marker() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "清单".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "任务".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(2),
        status: TaskStatus::Pending,
    })?;
    let description = "- [ ] one\n- [x] two\n";
    let task = task_repo.patch_task(
        task.id,
        &TaskPatch {
            description: Some(description.into()),
            ..TaskPatch::default()
        },
    )?;
    let first = description.find("[ ]").ok_or("marker")?;
    let base_hash = fnv1a_64(description.as_bytes());
    let toggled = task_repo.toggle_checklist_range(
        task.id,
        base_hash,
        description.len(),
        first..first + 3,
        true,
    )?;
    assert_eq!(toggled.description, "- [x] one\n- [x] two\n");

    let stale = task_repo.toggle_checklist_range(
        task.id,
        base_hash,
        description.len(),
        first..first + 3,
        false,
    );
    assert!(matches!(stale, Err(StorageError::Conflict(_))));

    let new_hash = fnv1a_64(toggled.description.as_bytes());
    let wrong_marker =
        task_repo.toggle_checklist_range(task.id, new_hash, toggled.description.len(), 0..3, false);
    assert!(matches!(wrong_marker, Err(StorageError::Conflict(_))));
    let bad_range =
        task_repo.toggle_checklist_range(task.id, new_hash, toggled.description.len(), 2..4, false);
    assert!(matches!(bad_range, Err(StorageError::Conflict(_))));
    Ok(())
}

#[test]
fn starting_stage_earlier_extends_task_start_date_without_shrinking()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "阶段".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "任务".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(3),
        end_date: day(8),
        status: TaskStatus::Pending,
    })?;
    let design = task.stages.first().ok_or("stage")?.id;
    let moved = start_stage(&task_repo, task.id, design, day_ts(1))?;
    assert_eq!(moved.start_date(), Some(day(1)));
    assert_eq!(moved.end_date(), Some(day(8)));

    let later_task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "后启动".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(1),
        end_date: day(6),
        status: TaskStatus::Pending,
    })?;
    let later_design = later_task.stages.first().ok_or("stage")?.id;
    let unchanged = start_stage(&task_repo, later_task.id, later_design, day_ts(4))?;
    assert_eq!(unchanged.start_date(), Some(day(1)));
    Ok(())
}

#[test]
fn batch_task_fields_round_trip_and_validate_project() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "批量".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;
    let release = project_repo.create_release(project.id, "v1.0", Some(day(10)), "")?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "任务".into(),
        priority: TaskPriority::P1,
        assignees: vec!["Alice".into()],
        release_id: Some(release.id),
        start_date: day(2),
        end_date: day(6),
        status: TaskStatus::Pending,
    })?;
    let before = TaskFieldSlice::from_task(&task);
    let design = task.stages.first().ok_or("stage")?.id;
    let mut after = before.clone();
    after.priority = TaskPriority::P0;
    after.assignees = vec!["Bob".into()];
    after.schedule = flux_core::TaskSchedule::Scheduled {
        start_date: day(0),
        end_date: day(4),
    };
    after.release_id = None;
    after.stage_planned_ends = vec![(design, Some(day(1)))];

    task_repo.apply_batch_task_fields(project.id, std::slice::from_ref(&after))?;
    let updated = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|item| item.id == task.id)
        .ok_or("updated task")?;
    assert_eq!(updated.priority, TaskPriority::P0);
    assert_eq!(updated.assignees, vec!["Bob"]);
    assert_eq!(updated.start_date(), Some(day(0)));
    assert_eq!(updated.end_date(), Some(day(4)));
    assert_eq!(updated.release_id, None);
    assert_eq!(
        updated
            .stages
            .iter()
            .find(|stage| stage.id == design)
            .and_then(|stage| stage.planned_end),
        Some(day(1))
    );
    assert!(
        project_repo
            .list_members(project.id)?
            .iter()
            .any(|member| member.name == "Bob")
    );

    // Restoring while the release still exists restores release_id without fallback.
    let fell_back =
        task_repo.restore_batch_task_fields(project.id, std::slice::from_ref(&before))?;
    assert!(!fell_back);
    let restored = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|item| item.id == task.id)
        .ok_or("restored task")?;
    assert_eq!(restored.release_id, Some(release.id));
    assert_eq!(TaskFieldSlice::from_task(&restored), before);

    // E3: deleting the release before undo gracefully degrades to release_id = None.
    project_repo.delete_release(project.id, release.id)?;
    let fell_back_after_delete =
        task_repo.restore_batch_task_fields(project.id, std::slice::from_ref(&before))?;
    assert!(fell_back_after_delete);
    let degraded = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|item| item.id == task.id)
        .ok_or("degraded task")?;
    assert_eq!(degraded.release_id, None);

    let wrong_project =
        task_repo.apply_batch_task_fields(ProjectId(999), std::slice::from_ref(&after));
    assert!(matches!(wrong_project, Err(StorageError::InvalidData(_))));
    Ok(())
}

#[test]
fn backlog_task_crud_schedule_transitions_and_check_constraint()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "需求池测试".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;

    let backlog = task_repo.create_backlog(&flux_core::NewBacklogTask {
        project_id: project.id,
        title: "待排期需求".into(),
        priority: TaskPriority::P0,
        assignees: vec!["张三".into()],
        release_id: None,
    })?;
    assert!(backlog.is_backlog());
    assert_eq!(backlog.scheduled_dates(), None);

    // Scheduling transitions Backlog -> Scheduled atomically.
    let scheduled = task_repo.patch_task(
        backlog.id,
        &TaskPatch {
            schedule: Some(flux_core::TaskSchedule::Scheduled {
                start_date: day(1),
                end_date: day(5),
            }),
            ..TaskPatch::default()
        },
    )?;
    assert!(scheduled.is_scheduled());
    assert_eq!(scheduled.scheduled_dates(), Some((day(1), day(5))));

    // Returning to Backlog clears both start_date and end_date atomically.
    let back_again = task_repo.patch_task(
        backlog.id,
        &TaskPatch {
            schedule: Some(flux_core::TaskSchedule::Backlog),
            ..TaskPatch::default()
        },
    )?;
    assert!(back_again.is_backlog());

    // Direct SQL attempting half-scheduled NULL/non-NULL is rejected by CHECK constraint.
    let half_res = db.with_transaction(|tx| {
        tx.execute(
            "UPDATE gantt_tasks SET start_date = '2026-05-01', end_date = NULL WHERE id = ?1",
            rusqlite::params![backlog.id.as_i64()],
        )?;
        Ok(())
    });
    assert!(half_res.is_err());

    // Binding a milestone automatically releases a Backlog task into Scheduled;
    // unbinding the milestone automatically returns it to Backlog.
    let release = project_repo.create_release(
        project.id,
        "v1.0",
        Some(flux_core::CivilDate::today().add_days(7)),
        "",
    )?;
    let released_from_backlog = task_repo.patch_task(
        backlog.id,
        &TaskPatch {
            release_id: Some(Some(release.id)),
            ..TaskPatch::default()
        },
    )?;
    assert!(!released_from_backlog.is_in_backlog());
    assert!(released_from_backlog.is_scheduled());
    assert_eq!(released_from_backlog.release_id, Some(release.id));

    let returned_to_backlog = task_repo.patch_task(
        backlog.id,
        &TaskPatch {
            release_id: Some(None),
            ..TaskPatch::default()
        },
    )?;
    assert!(returned_to_backlog.is_in_backlog());
    assert!(returned_to_backlog.is_backlog());
    assert_eq!(returned_to_backlog.release_id, None);
    Ok(())
}

#[test]
fn v81_dual_source_wait_model_and_clear_waiting_rules() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "WaitModel".into(),
        description: String::new(),
        color_hex: 0x0000_7AFF,
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Wait test".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(10),
        status: TaskStatus::Pending,
    })?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let dev = stage_by_key(&task, StageKey::Dev)?.id;

    // 1. MarkWaiting on NotStarted first stage transitions to Waiting.
    let waiting = task_repo.apply_stage_action(
        task.id,
        &StageAction::MarkWaiting { stage_id: design },
        day_ts(1),
    )?;
    assert_eq!(
        stage_by_key(&waiting, StageKey::Design)?.state(),
        StageState::Waiting
    );
    assert_eq!(
        waiting.lifecycle(),
        flux_core::TaskLifecycle::WaitingForStage(StageKey::Design)
    );

    // 2. ClearWaiting with no preceding Done stage returns to NotStarted.
    let cleared = task_repo.apply_stage_action(
        task.id,
        &StageAction::ClearWaiting { stage_id: design },
        day_ts(2),
    )?;
    assert_eq!(
        stage_by_key(&cleared, StageKey::Design)?.state(),
        StageState::NotStarted
    );
    assert_eq!(stage_by_key(&cleared, StageKey::Design)?.ready_at, None);

    // 3. Explicit wait preserved after Start & Complete (wait days kept).
    let waiting2 = task_repo.apply_stage_action(
        task.id,
        &StageAction::MarkWaiting { stage_id: design },
        day_ts(1),
    )?;
    assert_eq!(
        stage_by_key(&waiting2, StageKey::Design)?.ready_at,
        Some(day_ts(1))
    );
    let started = start_stage(&task_repo, task.id, design, day_ts(3))?;
    assert_eq!(
        stage_by_key(&started, StageKey::Design)?.ready_at,
        Some(day_ts(1))
    );
    let completed = complete_stage(&task_repo, task.id, design, day_ts(4))?;
    assert_eq!(
        stage_by_key(&completed, StageKey::Design)?.ready_at,
        Some(day_ts(1))
    );
    assert_eq!(
        stage_by_key(&completed, StageKey::Dev)?.state(),
        StageState::Waiting
    );
    assert_eq!(
        stage_by_key(&completed, StageKey::Dev)?.ready_at,
        Some(day_ts(4))
    );

    // 4. ClearWaiting is rejected when a preceding stage is Done.
    assert!(
        task_repo
            .apply_stage_action(
                task.id,
                &StageAction::ClearWaiting { stage_id: dev },
                day_ts(5)
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn v81_batch_reschedule_and_undo_with_skipped_stage_succeeds()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "BatchSkipped".into(),
        description: String::new(),
        color_hex: 0x0000_7AFF,
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Skipped stage task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(10),
        status: TaskStatus::Pending,
    })?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let dev = stage_by_key(&task, StageKey::Dev)?.id;
    // Skip Design, set planned_end on Dev.
    let task = delete_stage_action(&task_repo, task.id, design, day_ts(1))?;
    let task = task_repo.update_stage_plan(
        task.id,
        dev,
        &flux_core::UpdateStagePlan {
            planned_end: Some(day(5)),
        },
        day_ts(1),
    )?;
    let before = flux_core::TaskFieldSlice::from_task(&task);
    // Skipped stage must be excluded from TaskFieldSlice::from_task.
    assert!(
        !before
            .stage_planned_ends
            .iter()
            .any(|(id, _)| *id == design),
        "skipped stage must not be included in batch slice"
    );
    let mut after = before.clone();
    after.schedule = flux_core::TaskSchedule::Scheduled {
        start_date: day(2),
        end_date: day(12),
    };
    for (id, end) in &mut after.stage_planned_ends {
        if *id == dev {
            *end = Some(day(7));
        }
    }
    task_repo.apply_batch_task_fields(project.id, std::slice::from_ref(&after))?;
    let updated = task_repo.list_by_project(project.id)?.remove(0);
    assert_eq!(
        stage_by_key(&updated, StageKey::Dev)?.planned_end,
        Some(day(7))
    );

    // Batch undo restores original planned_end cleanly.
    task_repo.restore_batch_task_fields(project.id, std::slice::from_ref(&before))?;
    let restored = task_repo.list_by_project(project.id)?.remove(0);
    assert_eq!(
        stage_by_key(&restored, StageKey::Dev)?.planned_end,
        Some(day(5))
    );
    Ok(())
}

#[test]
fn v81_backlog_guard_rejects_tasks_with_started_stages_and_migration_blocks_p3()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db.clone());
    let project = project_repo.create(&NewProject {
        name: "Guards".into(),
        description: String::new(),
        color_hex: 0x0000_7AFF,
        current_version: String::new(),
    })?;
    let task = task_repo.create(&NewTask {
        project_id: project.id,
        title: "Started task".into(),
        priority: TaskPriority::P1,
        assignees: Vec::new(),
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let design = stage_by_key(&task, StageKey::Design)?.id;
    let _started = start_stage(&task_repo, task.id, design, day_ts(1))?;
    // Moving a task with a started stage to Backlog must be rejected.
    assert!(
        task_repo
            .patch_task(
                task.id,
                &TaskPatch {
                    schedule: Some(flux_core::TaskSchedule::Backlog),
                    ..TaskPatch::default()
                },
            )
            .is_err()
    );
    // Migration 023 trigger rejects P3 priority at SQLite level.
    let bad_p3 = db.with_connection(|conn| {
        conn.execute(
            "INSERT INTO gantt_tasks (project_id, title, priority, sort_order)
             VALUES (?1, 'Bad P3', 'P3', 99)",
            rusqlite::params![project.id.as_i64()],
        )?;
        Ok(())
    });
    assert!(bad_p3.is_err());
    Ok(())
}

#[test]
fn v9_stage_blocked_round_trip_and_undo_prunes_single_task_groups()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open_in_memory()?;
    let project_repo = ProjectRepository::new(db.clone());
    let task_repo = TaskRepository::new(db);
    let project = project_repo.create(&NewProject {
        name: "V9".into(),
        description: String::new(),
        color_hex: PROJECT_COLORS[0],
        current_version: String::new(),
    })?;

    let t1 = task_repo.create(&NewTask {
        project_id: project.id,
        title: "A".into(),
        priority: TaskPriority::P1,
        assignees: vec![],
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;
    let t2 = task_repo.create(&NewTask {
        project_id: project.id,
        title: "B".into(),
        priority: TaskPriority::P1,
        assignees: vec![],
        release_id: None,
        start_date: day(0),
        end_date: day(5),
        status: TaskStatus::Pending,
    })?;

    // 1. Stage Blocked state round-trip + ClearBlocked + Undo snapshot restore.
    let design = stage_by_key(&t1, StageKey::Design)?.id;
    let started = start_stage(&task_repo, t1.id, design, day_ts(1))?;
    let blocked = task_repo.apply_stage_action(
        t1.id,
        &StageAction::MarkBlocked {
            stage_id: design,
            reason: Some("等待后端接口".into()),
        },
        day_ts(2),
    )?;
    assert_eq!(
        stage_by_key(&blocked, StageKey::Design)?.state(),
        StageState::Blocked
    );
    assert_eq!(
        blocked.lifecycle(),
        flux_core::TaskLifecycle::Blocked(StageKey::Design)
    );
    assert_eq!(blocked.stage_display_label(), "阻塞 · 方案设计");

    let unblocked = task_repo.apply_stage_action(
        t1.id,
        &StageAction::ClearBlocked { stage_id: design },
        day_ts(3),
    )?;
    assert_eq!(
        stage_by_key(&unblocked, StageKey::Design)?.state(),
        StageState::InProgress
    );

    // Restoring the blocked snapshot via Undo preserves `blocked = true`.
    let _ = task_repo.restore_task_snapshot(&blocked)?;
    let restored = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == t1.id)
        .ok_or("restored task")?;
    assert_eq!(
        stage_by_key(&restored, StageKey::Design)?.state(),
        StageState::Blocked
    );
    let _ = task_repo.restore_task_snapshot(&started)?;

    // 2. Undo leaving a single-task group must automatically prune that undersized group.
    let group = task_repo.create_group(
        project.id,
        "G1",
        PROJECT_COLORS[1],
        &[t1.id, t2.id],
        &[t1.id, t2.id],
    )?;
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 1);
    // Simulate Undo restoring `t1` to its pre-group snapshot (`group_id = None`), leaving only `t2` in `group`.
    let mut t1_ungrouped = started;
    t1_ungrouped.group_id = None;
    let _ = task_repo.restore_task_snapshot(&t1_ungrouped)?;
    assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
    let t2_after = task_repo
        .list_by_project(project.id)?
        .into_iter()
        .find(|t| t.id == t2.id)
        .ok_or("t2")?;
    assert_eq!(t2_after.group_id, None);
    let _ = group;
    Ok(())
}
