use super::TimelineScale;
use super::WorkspaceView;
use crate::Theme;
use crate::actions::AutoFitColumns;
use crate::actions::FocusSearch;
use crate::actions::JumpToToday;
use crate::actions::MinimizeWindow;
use crate::actions::NewProjectAction;
use crate::actions::NewTaskAction;
use crate::actions::OpenSettings;
use crate::actions::RedoAction;
use crate::actions::TimelineDayAction;
use crate::actions::TimelineMonthAction;
use crate::actions::TimelineWeekAction;
use crate::actions::ToggleCalendarOnly;
use crate::actions::ToggleColAssignee;
use crate::actions::ToggleColEndDate;
use crate::actions::ToggleColExpectedLaunch;
use crate::actions::ToggleColPriority;
use crate::actions::ToggleColStage;
use crate::actions::ToggleColStartDate;
use crate::actions::ToggleInspectorRailLabels;
use crate::actions::ToggleProjectInspector;
use crate::actions::ToggleReleasesInspector;
use crate::actions::ToggleSidebar;
use crate::actions::ToggleTaskInspector;
use crate::actions::UndoAction;
use crate::actions::ZoomWindow;
use crate::gantt::render_confirm_dialog;
use crate::gantt::render_gantt;
use gpui::App;
use gpui::Context;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::Render;
use gpui::Window;
use gpui::div;
use gpui::prelude::*;

impl Render for WorkspaceView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        if self.last_synced_theme_mode.is_none() {
            self.sync_sidebar_material(window);
        }
        let drag_cursor = self.active_drag.map(|drag| match drag {
            super::ActiveDrag::InspectorDescHeightResize { .. } => gpui::CursorStyle::ResizeUpDown,
            super::ActiveDrag::TaskBar(bar)
                if matches!(
                    bar.mode,
                    super::BarDragMode::ResizeStart | super::BarDragMode::ResizeEnd
                ) =>
            {
                gpui::CursorStyle::ResizeLeftRight
            }
            super::ActiveDrag::TaskBar(_)
            | super::ActiveDrag::StageSegment(_)
            | super::ActiveDrag::TimelinePan { .. } => gpui::CursorStyle::ClosedHand,
            super::ActiveDrag::SidebarResize { .. }
            | super::ActiveDrag::SplitResize { .. }
            | super::ActiveDrag::InspectorResize { .. }
            | super::ActiveDrag::ColumnResize(_)
            | super::ActiveDrag::ExpectedMarker(_)
            | super::ActiveDrag::TransparencySlider
            | super::ActiveDrag::TableScrollbar { .. }
            | super::ActiveDrag::TimelineScrollbar { .. } => gpui::CursorStyle::ResizeLeftRight,
        });
        div()
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .when_some(drag_cursor, gpui::Styled::cursor)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.recording_shortcut_id.is_some() {
                    this.on_root_key_down(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::on_root_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.dismiss_overlays(cx);
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewProjectAction, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.sidebar_visible = true;
                this.persist_ui_state(cx);
                this.open_create_project_form(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTaskAction, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.begin_new_task(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_sidebar(cx);
                window.focus(&this.focus_handle, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleProjectInspector, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_inspector_tab(super::InspectorTab::Project, cx);
                window.focus(&this.focus_handle, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleReleasesInspector, window, cx| {
                    if !this.can_handle_workspace_action() {
                        return;
                    }
                    this.toggle_inspector_tab(super::InspectorTab::Releases, cx);
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleTaskInspector, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_inspector_tab(super::InspectorTab::Task, cx);
                window.focus(&this.focus_handle, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleInspectorRailLabels, _window, cx| {
                    if !this.can_handle_workspace_action() {
                        return;
                    }
                    this.toggle_inspector_rail_labels(cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleCalendarOnly, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_calendar_only(cx);
            }))
            .on_action(cx.listener(|this, _: &AutoFitColumns, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.auto_fit_column_widths(cx);
            }))
            .on_action(cx.listener(|this, _: &UndoAction, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.handle_undo(cx);
            }))
            .on_action(cx.listener(|this, _: &RedoAction, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.handle_redo(cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                let handle = this.search_input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }))
            .on_action(cx.listener(|this, _: &JumpToToday, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.jump_timeline_to_today(cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineDayAction, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.set_timeline_scale(TimelineScale::Day, cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineWeekAction, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.set_timeline_scale(TimelineScale::Week, cx);
            }))
            .on_action(cx.listener(|this, _: &TimelineMonthAction, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.set_timeline_scale(TimelineScale::Month, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColPriority, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(1, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColAssignee, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(2, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColStage, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(3, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleColExpectedLaunch, _window, cx| {
                    if !this.can_handle_workspace_action() {
                        return;
                    }
                    this.toggle_column_visibility(4, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleColStartDate, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(5, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleColEndDate, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(6, cx);
            }))
            .on_action(cx.listener(|_this, _: &MinimizeWindow, window, _cx| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_this, _: &ZoomWindow, window, _cx| {
                window.zoom_window();
            }))
            .when(self.settings_open, |el| {
                el.child(self.settings_view.clone())
            })
            .when(!self.settings_open, |el| {
                el.when(self.sidebar_visible, |el| {
                    el.child(self.sidebar_view.clone())
                })
                .child(render_gantt(self, window, cx))
                .child(self.hover_card_view.clone())
                .when(self.has_dismissible_popover(), |el| {
                    el.child(
                        gpui::deferred(
                            div()
                                .id("popover-dismiss-backdrop")
                                .absolute()
                                .inset_0()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _event, window, cx| {
                                        cx.stop_propagation();
                                        if !this.close_nested_date_picker_only() {
                                            this.clear_all_popovers();
                                            this.inspector_color_picker_open = false;
                                            this.inspector_group_picker_open = false;
                                            window.focus(&this.focus_handle, cx);
                                        }
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, _event, window, cx| {
                                        cx.stop_propagation();
                                        if !this.close_nested_date_picker_only() {
                                            this.clear_all_popovers();
                                            this.inspector_color_picker_open = false;
                                            this.inspector_group_picker_open = false;
                                            window.focus(&this.focus_handle, cx);
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                        .with_priority(1),
                    )
                })
                .when_some(self.confirm_dialog(), |el, dialog| {
                    el.child(render_confirm_dialog(dialog, self.confirm_focus, theme, cx))
                })
            })
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::WorkspaceView;
    use crate::Theme;
    use crate::workspace::{ConfirmButton, DropdownKind};
    use flux_config::{AppConfig, AppState, CalendarSubscription};
    use flux_core::{AppPaths, NewProject, NewTask, StageAction, TaskPriority, TaskStatus};
    use flux_storage::Database;
    use gpui::{TestAppContext, VisualTestContext, point, px};
    use std::path::PathBuf;

    fn test_config_without_subscriptions() -> AppConfig {
        let mut config = AppConfig::default();
        config.calendar_subscriptions.clear();
        config
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn workspace_view_constructs_and_draws_child_views(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&flux_core::NewProject {
                name: "测试项目".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let task = task_repo
            .create(&flux_core::NewTask {
                project_id: project.id,
                title: "测试任务".into(),
                priority: flux_core::TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: flux_core::TaskStatus::Pending,
            })
            .expect("task created");
        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-workspace-view"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        let draw_root = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
        };
        draw_root(&mut visual);
        visual.run_until_parked();
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.open_create_project_form(window, cx);
                assert!(view.project_form().is_some());
                view.begin_task_cell_edit(
                    task.id,
                    crate::workspace::EditableField::Title,
                    window,
                    cx,
                );
                assert!(view.project_form().is_some());
                assert!(view.active_cell_edit().is_some());
                view.cancel_cell_edit(cx);
                view.request_delete_project(project.id, window, cx);
                assert!(view.project_form().is_some());
                assert!(view.confirm_dialog().is_some());
                assert_eq!(view.confirm_focus, ConfirmButton::Cancel);
                view.open_settings(window, cx);
                assert!(!view.settings_open);
                view.cancel_confirm_dialog(cx);
                assert!(view.project_form().is_some());
                assert!(view.confirm_dialog().is_none());
                view.close_project_form(cx);

                let stage_id = task.stages.first().expect("seeded stage").id;
                view.open_stage_editor(task.id, stage_id, window, cx);
                assert!(view.stage_editor().is_some());
                view.request_delete_stage_from_editor(window, cx);
                assert!(view.stage_editor().is_some());
                assert!(view.confirm_dialog().is_some());
                assert_eq!(view.confirm_focus, ConfirmButton::Cancel);
                view.cancel_confirm_dialog(cx);
                assert!(view.stage_editor().is_some());
                assert!(view.confirm_dialog().is_none());
                view.close_stage_editor(cx);

                view.toggle_dropdown(
                    task.id,
                    crate::workspace::DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
            });
        });
        draw_root(&mut visual);
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                view.set_active_dropdown(None);
            });
        });
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.hovered_timeline_task = Some(task.id);
                view.hover_anchor = point(px(300.0), px(200.0));
                cx.notify();
            });
        });
        draw_root(&mut visual);
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.settings_open = true;
                view.settings_tab = crate::settings::SettingsTab::Calendar;
                cx.notify();
            });
        });
        draw_root(&mut visual);
        visual.run_until_parked();
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn stage_popover_renders_all_states_and_keyboard_navigation(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "阶段弹层测试".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let default_release = project_repo
            .create_release(
                project.id,
                "v0.1",
                Some(flux_core::CivilDate::today().add_days(10)),
                "",
            )
            .expect("default release");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: Some(default_release.id),
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };

        let in_progress = make_task("进行中");
        let in_progress_design = in_progress.stages[0].id;
        task_repo
            .apply_stage_action(
                in_progress.id,
                &StageAction::Start {
                    stage_id: in_progress_design,
                },
                100,
            )
            .expect("start design");

        let waiting = make_task("等待中");
        let waiting_design = waiting.stages[0].id;
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Start {
                    stage_id: waiting_design,
                },
                100,
            )
            .expect("start design");
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Complete {
                    stage_id: waiting_design,
                    next_wait_reason: Some("等待环境".into()),
                },
                200,
            )
            .expect("complete design");

        let done_task = make_task("已完成");
        task_repo
            .apply_stage_action(
                done_task.id,
                &StageAction::JumpTo {
                    target_stage_id: done_task.stages[5].id,
                    start_immediately: false,
                },
                100,
            )
            .expect("jump to ready to ship");
        let done_release_rec = project_repo
            .create_release(
                project.id,
                "v1.0.0",
                Some(flux_core::CivilDate::today()),
                "",
            )
            .expect("create release");
        task_repo
            .patch_task(
                done_task.id,
                &flux_core::TaskPatch {
                    release_id: Some(Some(done_release_rec.id)),
                    ..flux_core::TaskPatch::default()
                },
            )
            .expect("bind release");
        project_repo
            .publish_release(
                project.id,
                done_release_rec.id,
                &flux_storage::UnfinishedReleasePolicy::KeepBound,
            )
            .expect("publish release");

        let skipped_task = make_task("全跳过");
        for stage in skipped_task
            .stages
            .iter()
            .filter(|s| s.stage_key != flux_core::StageKey::Release)
        {
            task_repo
                .apply_stage_action(
                    skipped_task.id,
                    &StageAction::Delete { stage_id: stage.id },
                    100,
                )
                .expect("delete stage");
        }
        let empty_task = make_task("未初始化");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-stage-popover"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        let draw_root = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
        };
        draw_root(&mut visual);
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                if let Some(task) = view.tasks.iter_mut().find(|task| task.id == empty_task.id) {
                    task.stages.clear();
                }
                cx.notify();
            });
        });

        for task_id in [
            in_progress.id,
            waiting.id,
            done_task.id,
            skipped_task.id,
            empty_task.id,
        ] {
            visual.update(|window, cx| {
                root.update(cx, |view, cx| {
                    view.toggle_dropdown(
                        task_id,
                        DropdownKind::Stage,
                        point(px(240.0), px(120.0)),
                        window,
                        cx,
                    );
                });
            });
            draw_root(&mut visual);
            visual.run_until_parked();
            visual.update(|_window, cx| {
                root.update(cx, |view, _cx| {
                    let task = view
                        .tasks
                        .iter()
                        .find(|task| task.id == task_id)
                        .expect("task loaded");
                    let actions = WorkspaceView::stage_popover_actions(task);
                    if task_id == empty_task.id {
                        assert_eq!(
                            actions,
                            vec![crate::workspace::StagePopoverAction::Initialize]
                        );
                    } else if task_id == done_task.id {
                        assert!(actions.iter().all(|action| matches!(
                            action,
                            crate::workspace::StagePopoverAction::RollbackTo { .. }
                        )));
                        assert_eq!(actions.len(), task.stages.len());
                    } else if task_id == skipped_task.id {
                        assert!(actions.iter().all(|action| matches!(
                            action,
                            crate::workspace::StagePopoverAction::RollbackTo { .. }
                        )));
                        assert_eq!(actions.len(), task.stages.len() - 1);
                    } else {
                        assert!(matches!(
                            actions.first(),
                            Some(
                                crate::workspace::StagePopoverAction::Start { .. }
                                    | crate::workspace::StagePopoverAction::Complete { .. }
                            )
                        ));
                    }
                });
            });
            visual.simulate_keystrokes("escape");
            visual.update(|_window, cx| {
                root.update(cx, |view, _cx| {
                    assert!(view.active_dropdown().is_none());
                });
            });
        }

        // Keyboard focus traversal, inline reason mode and Escape fallback.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    in_progress.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
            });
        });
        draw_root(&mut visual);
        visual.run_until_parked();
        visual.simulate_keystrokes("right");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.stage_popover_state.focus_index, 1);
            });
        });
        visual.simulate_keystrokes("right");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.stage_popover_state.focus_index, 2);
            });
        });
        visual.simulate_keystrokes("enter");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.inline_reason.is_some());
                assert!(view.active_dropdown().is_some());
            });
        });
        draw_root(&mut visual);
        visual.run_until_parked();
        visual.simulate_keystrokes("escape");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.inline_reason.is_none());
                assert!(view.active_dropdown().is_some());
                assert_eq!(view.stage_popover_state.focus_index, 0);
            });
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.active_dropdown().is_none());
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn stage_popover_confirmation_copy_matches_state(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "确认文案".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: None,
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let in_progress = make_task("进行中");
        let in_progress_design = in_progress.stages[0].id;
        task_repo
            .apply_stage_action(
                in_progress.id,
                &StageAction::Start {
                    stage_id: in_progress_design,
                },
                100,
            )
            .expect("start design");

        let waiting = make_task("等待中");
        let waiting_design = waiting.stages[0].id;
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Start {
                    stage_id: waiting_design,
                },
                100,
            )
            .expect("start design");
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Complete {
                    stage_id: waiting_design,
                    next_wait_reason: None,
                },
                200,
            )
            .expect("complete design");
        let dev_progress = make_task("开发中");
        let dev_progress_design = dev_progress.stages[0].id;
        let dev_progress_dev = dev_progress.stages[1].id;
        task_repo
            .apply_stage_action(
                dev_progress.id,
                &StageAction::Start {
                    stage_id: dev_progress_design,
                },
                100,
            )
            .expect("start design");
        task_repo
            .apply_stage_action(
                dev_progress.id,
                &StageAction::Complete {
                    stage_id: dev_progress_design,
                    next_wait_reason: None,
                },
                200,
            )
            .expect("complete design");
        task_repo
            .apply_stage_action(
                dev_progress.id,
                &StageAction::Start {
                    stage_id: dev_progress_dev,
                },
                300,
            )
            .expect("start dev");

        let done_task = make_task("已完成");
        let done_design = done_task.stages[0].id;
        task_repo
            .apply_stage_action(
                done_task.id,
                &StageAction::JumpTo {
                    target_stage_id: done_task.stages[5].id,
                    start_immediately: false,
                },
                100,
            )
            .expect("jump to ready to ship");
        let done_release_rec = project_repo
            .create_release(
                project.id,
                "v1.0.0",
                Some(flux_core::CivilDate::today()),
                "",
            )
            .expect("create release");
        task_repo
            .patch_task(
                done_task.id,
                &flux_core::TaskPatch {
                    release_id: Some(Some(done_release_rec.id)),
                    ..flux_core::TaskPatch::default()
                },
            )
            .expect("bind release");
        project_repo
            .publish_release(
                project.id,
                done_release_rec.id,
                &flux_storage::UnfinishedReleasePolicy::KeepBound,
            )
            .expect("publish release");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-stage-confirm"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    in_progress.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    in_progress.id,
                    crate::workspace::StagePopoverAction::ResetStage {
                        stage_id: in_progress_design,
                    },
                    window,
                    cx,
                );
                assert!(view.active_dropdown().is_some());
                assert!(view.confirm_dialog().is_none());
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("reset inline confirm");
                assert_eq!(confirm.title, "重置「方案设计」为未开始？");
                assert_eq!(confirm.message, "当前进度将被清空。");
                assert_eq!(confirm.confirm_label, "重置为未开始");
                assert!(!confirm.confirm_focused);
                view.cancel_stage_popover_confirm(cx);
                view.close_stage_popover(window, cx);

                view.toggle_dropdown(
                    dev_progress.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    dev_progress.id,
                    crate::workspace::StagePopoverAction::ResetStage {
                        stage_id: dev_progress_dev,
                    },
                    window,
                    cx,
                );
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("withdraw inline confirm");
                assert_eq!(confirm.title, "撤回「开发」开始？");
                assert_eq!(confirm.message, "将清空开始日期并恢复为等待中。");
                assert_eq!(confirm.confirm_label, "撤回开始");
                view.cancel_stage_popover_confirm(cx);
                view.close_stage_popover(window, cx);

                view.toggle_dropdown(
                    waiting.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    waiting.id,
                    crate::workspace::StagePopoverAction::RollbackTo {
                        target_stage_id: waiting_design,
                    },
                    window,
                    cx,
                );
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("rollback inline confirm");
                assert_eq!(confirm.title, "回退到「方案设计」？");
                assert_eq!(confirm.message, "将清空后续阶段「开发」的进度");
                assert_eq!(confirm.confirm_label, "回退阶段");
                view.cancel_stage_popover_confirm(cx);
                view.close_stage_popover(window, cx);

                view.toggle_dropdown(
                    done_task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    done_task.id,
                    crate::workspace::StagePopoverAction::RollbackTo {
                        target_stage_id: done_design,
                    },
                    window,
                    cx,
                );
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("restore inline confirm");
                assert_eq!(confirm.title, "恢复「方案设计」？");
                assert!(confirm.message.contains("上线"));
                assert_eq!(confirm.confirm_label, "恢复阶段");
                view.cancel_stage_popover_confirm(cx);
                view.close_stage_popover(window, cx);
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn confirm_dialog_keyboard_navigation(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "键盘确认".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let task = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "键盘确认".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task created");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-confirm-keyboard"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        let open_delete = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                root.update(cx, |view, cx| {
                    view.request_delete_task(task.id, window, cx);
                    assert_eq!(view.confirm_focus, ConfirmButton::Cancel);
                });
            });
        };

        open_delete(&mut visual);
        visual.simulate_keystrokes("right");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.confirm_focus, ConfirmButton::Confirm);
            });
        });
        visual.simulate_keystrokes("right");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.confirm_focus, ConfirmButton::Cancel);
            });
        });
        visual.simulate_keystrokes("left");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.confirm_focus, ConfirmButton::Confirm);
            });
        });
        visual.simulate_keystrokes("tab");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.confirm_focus, ConfirmButton::Cancel);
            });
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.confirm_dialog().is_none());
                assert!(view.tasks.iter().any(|candidate| candidate.id == task.id));
            });
        });

        // Enter on the default Cancel focus cancels without deleting the task.
        open_delete(&mut visual);
        visual.simulate_keystrokes("enter");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.confirm_dialog().is_none());
                assert!(view.tasks.iter().any(|candidate| candidate.id == task.id));
            });
        });

        // Moving to Confirm and pressing Enter executes the destructive action.
        open_delete(&mut visual);
        visual.simulate_keystrokes("right");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.confirm_dialog().is_none());
                assert_eq!(view.confirm_focus, ConfirmButton::Confirm);
                assert!(view.tasks.iter().all(|candidate| candidate.id != task.id));
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn stage_popover_offers_skip_for_non_terminal_current_stage(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "跳过阶段".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let task = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "跳过测试".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task created");
        for stage in task
            .stages
            .iter()
            .skip(1)
            .filter(|s| s.stage_key != flux_core::StageKey::Release)
        {
            task_repo
                .apply_stage_action(task.id, &StageAction::Delete { stage_id: stage.id }, 100)
                .expect("skip later stage");
        }
        let last_stage_task = task_repo
            .list_by_project(project.id)
            .expect("tasks loaded")
            .remove(0);
        let last_actions = WorkspaceView::stage_popover_actions(&last_stage_task);
        assert!(
            last_actions
                .iter()
                .any(|action| matches!(action, crate::workspace::StagePopoverAction::Start { .. }))
        );

        let full_task = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "完整流水线".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task created");
        let actions = WorkspaceView::stage_popover_actions(&full_task);
        assert!(matches!(
            actions.first(),
            Some(crate::workspace::StagePopoverAction::Start { .. })
        ));
        assert!(matches!(
            actions.get(1),
            Some(crate::workspace::StagePopoverAction::Skip { .. })
        ));

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-stage-skip"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    full_task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
            });
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("right");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.confirm_dialog().is_none());
                let updated = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == full_task.id)
                    .expect("task reloaded");
                assert_eq!(updated.stages[0].state(), flux_core::StageState::Skipped);
                assert_eq!(
                    updated.current_stage().map(|stage| stage.stage_key),
                    Some(flux_core::StageKey::Dev)
                );
            });
        });
    }

    #[gpui::test]
    fn multi_select_delete_confirmation_lists_selected_count(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "批量删除".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: None,
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let first = make_task("First");
        let second = make_task("Second");
        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-multi-delete"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            root.update(cx, |view, cx| {
                view.selected_task_ids = vec![first.id, second.id];
                view.request_delete_selected_tasks(window, cx);
                let dialog = view.confirm_dialog().expect("delete confirm");
                assert_eq!(dialog.title, "删除任务");
                assert!(dialog.message.contains("选中的 2 个任务"));
                assert_eq!(dialog.confirm_label, "删除 2 个任务");
                match &dialog.action {
                    crate::workspace::ConfirmAction::DeleteTasks(ids) => {
                        assert_eq!(ids, &vec![first.id, second.id]);
                    }
                    _ => panic!("expected DeleteTasks confirmation"),
                }
                view.cancel_confirm_dialog(cx);
            });
        });
    }

    #[gpui::test]
    fn calendar_subscription_can_be_edited_and_cancelled(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let config = AppConfig {
            calendar_subscriptions: vec![CalendarSubscription::new(
                "test-sub",
                "原标题",
                "/tmp/flux-test-missing-calendar.ics",
            )],
            ..AppConfig::default()
        };
        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-calendar-edit"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(db, paths, config, AppState::default(), cx)
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            root.update(cx, |view, cx| {
                view.begin_edit_calendar_subscription("test-sub", window, cx);
                assert_eq!(view.calendar_editing_id.as_deref(), Some("test-sub"));
                assert_eq!(view.calendar_name_input.read(cx).value(), "原标题");
                assert_eq!(
                    view.calendar_url_input.read(cx).value(),
                    "/tmp/flux-test-missing-calendar.ics"
                );
                view.calendar_name_input
                    .update(cx, |input, cx| input.set_value("新标题", cx));
                view.calendar_url_input.update(cx, |input, cx| {
                    input.set_value("/tmp/flux-test-missing-calendar-new.ics", cx);
                });
                view.submit_calendar_form(cx);
                assert!(view.calendar_editing_id.is_none());
                assert_eq!(view.config.calendar_subscriptions.len(), 1);
                let edited = &view.config.calendar_subscriptions[0];
                assert_eq!(edited.id, "test-sub");
                assert_eq!(edited.name, "新标题");
                assert_eq!(edited.url, "/tmp/flux-test-missing-calendar-new.ics");
                assert!(edited.enabled);
                assert_eq!(view.calendar_name_input.read(cx).value(), "");

                view.begin_edit_calendar_subscription("test-sub", window, cx);
                assert_eq!(view.calendar_name_input.read(cx).value(), "新标题");
                assert!(!view.calendar_adding);

                // Opening the add form cancels edit mode and clears the inputs.
                view.begin_add_calendar(window, cx);
                assert!(view.calendar_editing_id.is_none());
                assert!(view.calendar_adding);
                assert_eq!(view.calendar_name_input.read(cx).value(), "");
                assert_eq!(view.calendar_url_input.read(cx).value(), "");
                assert!(view.calendar_form_error.is_none());

                view.settings_open = true;
                view.settings_tab = crate::settings::SettingsTab::Calendar;
                cx.notify();
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // Submit the inline add form; it collapses and appends a new subscription.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.calendar_name_input
                    .update(cx, |input, cx| input.set_value("新日历", cx));
                view.calendar_url_input.update(cx, |input, cx| {
                    input.set_value("/tmp/flux-test-added-calendar.ics", cx);
                });
                view.submit_calendar_form(cx);
                assert!(!view.calendar_adding);
                assert!(view.calendar_editing_id.is_none());
                assert_eq!(view.config.calendar_subscriptions.len(), 2);
                assert_eq!(view.config.calendar_subscriptions[1].name, "新日历");
                assert_eq!(view.calendar_name_input.read(cx).value(), "");
                assert_eq!(view.calendar_url_input.read(cx).value(), "");

                // Editing another card flips mutually exclusive modes cleanly.
                view.begin_edit_calendar_subscription("test-sub", window, cx);
                assert!(!view.calendar_adding);
                assert_eq!(view.calendar_editing_id.as_deref(), Some("test-sub"));
                view.cancel_calendar_edit(cx);
                assert!(!view.calendar_adding);
                assert!(view.calendar_editing_id.is_none());
                assert_eq!(view.calendar_name_input.read(cx).value(), "");
                cx.notify();
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn group_rename_invalidates_gantt_filter_cache(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "分组缓存".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let default_release = project_repo
            .create_release(
                project.id,
                "v0.1",
                Some(flux_core::CivilDate::today().add_days(10)),
                "",
            )
            .expect("default release");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: Some(default_release.id),
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let first = make_task("任务一");
        let second = make_task("任务二");
        let group = task_repo
            .create_group(
                project.id,
                "旧分组",
                flux_core::GROUP_COLORS[0],
                &[first.id, second.id],
                &[first.id, second.id],
            )
            .expect("group created");
        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-group-filter-cache"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();

        let today = flux_core::CivilDate::today();
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.search_query = "旧分组".into();
                view.bump_filter_version();
                view.ensure_gantt_cache(today);
                assert_eq!(
                    view.derived_gantt_cache
                        .as_ref()
                        .expect("gantt cache")
                        .visible_task_indices,
                    vec![0, 1]
                );

                let filter_version = view.filter_version;
                view.begin_rename_group(group.id, window, cx);
                let input = view
                    .group_name_edit()
                    .expect("group name editor")
                    .input
                    .clone();
                input.update(cx, |input, cx| input.set_value("新分组", cx));
                view.commit_group_name_edit(cx);
                assert_ne!(view.filter_version, filter_version);

                // Old query no longer matches immediately without touching the filter state.
                view.ensure_gantt_cache(today);
                assert_eq!(
                    view.derived_gantt_cache
                        .as_ref()
                        .expect("gantt cache")
                        .visible_task_indices,
                    Vec::<usize>::new()
                );

                // New query matches the renamed group.
                view.search_query = "新分组".into();
                view.bump_filter_version();
                view.ensure_gantt_cache(today);
                assert_eq!(
                    view.derived_gantt_cache
                        .as_ref()
                        .expect("gantt cache")
                        .visible_task_indices,
                    vec![0, 1]
                );
            });
        });
        visual.run_until_parked();
    }
    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn stage_jump_popover_is_direct(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "跳转直达".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let task = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "跳转任务".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task created");
        let design = task.stages[0].id;
        let dev = task.stages[1].id;
        let integration = task.stages[2].id;
        let test = task.stages[3].id;
        task_repo
            .apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 100)
            .expect("start design");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-stage-jump-direct"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // Open the popover and use keyboard navigation:
        // down to Integration, right to toggle to "等待", enter to jump directly.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                cx.notify();
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("down");
        visual.simulate_keystrokes("down");
        visual.simulate_keystrokes("down");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.stage_popover_state.focus_index, 3);
                assert!(view.stage_popover_state.keyboard_jump_start);
            });
        });
        visual.simulate_keystrokes("right");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(!view.stage_popover_state.keyboard_jump_start);
            });
        });
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.confirm_dialog().is_none());
                let updated = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == task.id)
                    .expect("task reloaded");
                let state_of = |id: flux_core::StageId| {
                    updated
                        .stages
                        .iter()
                        .find(|stage| stage.id == id)
                        .map(flux_core::TaskStage::state)
                };
                assert_eq!(state_of(design), Some(flux_core::StageState::Done));
                assert_eq!(state_of(dev), Some(flux_core::StageState::Skipped));
                assert_eq!(state_of(integration), Some(flux_core::StageState::Waiting));
            });
        });

        // Direct JumpTo with start_immediately=true persists without a confirm dialog.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    task.id,
                    crate::workspace::StagePopoverAction::JumpTo {
                        target_stage_id: test,
                        start_immediately: true,
                    },
                    window,
                    cx,
                );
                assert!(view.confirm_dialog().is_none());
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                let updated = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == task.id)
                    .expect("task reloaded");
                let state_of = |id: flux_core::StageId| {
                    updated
                        .stages
                        .iter()
                        .find(|stage| stage.id == id)
                        .map(flux_core::TaskStage::state)
                };
                assert_eq!(state_of(design), Some(flux_core::StageState::Done));
                assert_eq!(state_of(dev), Some(flux_core::StageState::Skipped));
                assert_eq!(state_of(integration), Some(flux_core::StageState::Skipped));
                assert_eq!(state_of(test), Some(flux_core::StageState::InProgress));
            });
        });
    }
    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn stage_popover_inline_confirm_keyboard_and_execution(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "原地确认".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: None,
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let reset_task = make_task("重置任务");
        let reset_design = reset_task.stages[0].id;
        task_repo
            .apply_stage_action(
                reset_task.id,
                &StageAction::Start {
                    stage_id: reset_design,
                },
                100,
            )
            .expect("start design");
        let rollback_task = make_task("回退任务");
        let rollback_design = rollback_task.stages[0].id;
        task_repo
            .apply_stage_action(
                rollback_task.id,
                &StageAction::Start {
                    stage_id: rollback_design,
                },
                100,
            )
            .expect("start design");
        task_repo
            .apply_stage_action(
                rollback_task.id,
                &StageAction::Complete {
                    stage_id: rollback_design,
                    next_wait_reason: None,
                },
                200,
            )
            .expect("complete design");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-inline-confirm"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // Reset confirm: opens inline, Escape returns to the stage list.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    reset_task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    reset_task.id,
                    crate::workspace::StagePopoverAction::ResetStage {
                        stage_id: reset_design,
                    },
                    window,
                    cx,
                );
                assert!(view.confirm_dialog().is_none());
                assert!(view.active_dropdown().is_some());
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("inline reset confirm");
                assert!(!confirm.confirm_focused);
                assert_eq!(confirm.title, "重置「方案设计」为未开始？");
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("escape");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.confirm.is_none());
                assert!(view.active_dropdown().is_some());
                assert!(view.confirm_dialog().is_none());
            });
        });

        // Reopen inline confirm, toggle focus with Tab/Right, then Enter executes reset.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.trigger_stage_popover_action(
                    reset_task.id,
                    crate::workspace::StagePopoverAction::ResetStage {
                        stage_id: reset_design,
                    },
                    window,
                    cx,
                );
            });
        });
        visual.simulate_keystrokes("tab");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(
                    view.stage_popover_state
                        .confirm
                        .as_ref()
                        .is_some_and(|confirm| confirm.confirm_focused)
                );
            });
        });
        visual.simulate_keystrokes("tab");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(
                    view.stage_popover_state
                        .confirm
                        .as_ref()
                        .is_some_and(|confirm| !confirm.confirm_focused)
                );
            });
        });
        visual.simulate_keystrokes("right");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.confirm.is_none());
                assert!(view.active_dropdown().is_none());
                assert!(view.confirm_dialog().is_none());
                let updated = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == reset_task.id)
                    .expect("reset task reloaded");
                let stage = updated
                    .stages
                    .iter()
                    .find(|stage| stage.id == reset_design)
                    .expect("reset design stage");
                assert_eq!(stage.state(), flux_core::StageState::NotStarted);
                assert_eq!(stage.started_at, None);
            });
        });

        // Rollback confirm follows the same inline flow and executes rollback.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.toggle_dropdown(
                    rollback_task.id,
                    DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    window,
                    cx,
                );
                view.trigger_stage_popover_action(
                    rollback_task.id,
                    crate::workspace::StagePopoverAction::RollbackTo {
                        target_stage_id: rollback_design,
                    },
                    window,
                    cx,
                );
                assert!(view.confirm_dialog().is_none());
                assert!(view.active_dropdown().is_some());
                let confirm = view
                    .stage_popover_state
                    .confirm
                    .as_ref()
                    .expect("inline rollback confirm");
                assert!(!confirm.confirm_focused);
                assert_eq!(confirm.title, "回退到「方案设计」？");
                assert_eq!(confirm.confirm_label, "回退阶段");
            });
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.confirm.is_none());
                assert!(view.active_dropdown().is_some());
            });
        });
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.trigger_stage_popover_action(
                    rollback_task.id,
                    crate::workspace::StagePopoverAction::RollbackTo {
                        target_stage_id: rollback_design,
                    },
                    window,
                    cx,
                );
            });
        });
        visual.simulate_keystrokes("right");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert!(view.stage_popover_state.confirm.is_none());
                assert!(view.active_dropdown().is_none());
                let updated = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == rollback_task.id)
                    .expect("rollback task reloaded");
                let design = updated
                    .stages
                    .iter()
                    .find(|stage| stage.id == rollback_design)
                    .expect("rollback design stage");
                assert_eq!(design.state(), flux_core::StageState::InProgress);
                assert_eq!(design.completed_at, None);
                let dev = updated
                    .stages
                    .iter()
                    .find(|stage| stage.stage_key == flux_core::StageKey::Dev)
                    .expect("dev stage");
                assert_eq!(dev.state(), flux_core::StageState::NotStarted);
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn undo_redo_restores_edits_deletions_and_respects_text_input_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::light());
            crate::actions::register_keybindings(cx, &std::collections::BTreeMap::new());
        });
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "撤销重做".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let task = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "撤销测试任务".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task created");
        let design = task.stages[0].id;
        let dev = task.stages[1].id;
        task_repo
            .apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 100)
            .expect("design started");
        let started = task_repo
            .apply_stage_action(
                task.id,
                &StageAction::CompleteAndStart {
                    stage_id: design,
                    next_stage_id: dev,
                },
                200,
            )
            .expect("stage progressed");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-undo-redo"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        let focus_root = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                root.update(cx, |view, cx| {
                    window.focus(&view.focus_handle, cx);
                });
            });
        };

        // Priority edit via the async task write path.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.select_task_priority(task.id, TaskPriority::P0, cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].priority, TaskPriority::P0);
            });
        });

        // While an inline TextInput is focused, Cmd+Z consumes the text edit locally
        // and must not trigger workspace-level undo.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.begin_task_cell_edit(
                    task.id,
                    crate::workspace::EditableField::Title,
                    window,
                    cx,
                );
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("x");
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                assert_eq!(
                    view.tasks[0].priority,
                    TaskPriority::P0,
                    "workspace undo must not run while TextInput consumes Cmd+Z"
                );
                let edit = view.active_cell_edit().expect("cell edit remains active");
                assert_eq!(edit.input.read(cx).value(), task.title);
            });
            root.update(cx, WorkspaceView::cancel_cell_edit);
        });

        // Workspace-level Cmd+Z / Cmd+Shift+Z undo and redo the priority change.
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].priority, TaskPriority::P1);
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].priority, TaskPriority::P0);
            });
        });

        // Delete undo restores the task with its original stage ids and pipeline state.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.delete_tasks(vec![task.id], cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks, Vec::<flux_core::Task>::new());
            });
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                let restored = view
                    .tasks
                    .iter()
                    .find(|candidate| candidate.id == task.id)
                    .expect("restored task");
                let mut expected = started.clone();
                expected.priority = TaskPriority::P0;
                assert_eq!(*restored, expected);
            });
        });
        // A second undo walks back to the priority edit on the restored task id.
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].id, task.id);
                assert_eq!(view.tasks[0].priority, TaskPriority::P1);
                assert_eq!(view.tasks[0].stages[0].id, design);
                assert_eq!(view.tasks[0].stages[1].id, dev);
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].priority, TaskPriority::P0);
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks, Vec::<flux_core::Task>::new());
            });
        });

        // Create undo removes the task; redo re-inserts it with the same id.
        let payload = NewTask {
            project_id: project.id,
            title: "新建撤销任务".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: flux_core::CivilDate::today(),
            end_date: flux_core::CivilDate::today().add_days(2),
            status: TaskStatus::Pending,
        };
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.create_task_async(project.id, payload, "新建任务", cx);
            });
        });
        visual.run_until_parked();
        let created_id = visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks.len(), 1);
                view.tasks[0].id
            })
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks, Vec::<flux_core::Task>::new());
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.tasks[0].id, created_id);
                assert_eq!(view.tasks[0].stages.len(), 6);
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn undo_redo_restores_stage_group_and_calendar_changes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::light());
            crate::actions::register_keybindings(cx, &std::collections::BTreeMap::new());
        });
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "撤销阶段分组".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: None,
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let t1 = make_task("一");
        let t2 = make_task("二");
        let group = task_repo
            .create_group(
                project.id,
                "研发分组",
                0x000D_9488,
                &[t1.id, t2.id],
                &[t1.id, t2.id],
            )
            .expect("group created");
        let design = t1.stages[0].id;

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-undo-stage-group"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        let focus_root = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                root.update(cx, |view, cx| {
                    window.focus(&view.focus_handle, cx);
                });
            });
        };

        // Stage write undo/redo restores stage state with the original stage id.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.apply_stage_action_async(t1.id, StageAction::Start { stage_id: design }, cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                let task = view
                    .tasks
                    .iter()
                    .find(|task| task.id == t1.id)
                    .expect("task loaded");
                let stage = task
                    .stages
                    .iter()
                    .find(|stage| stage.id == design)
                    .expect("design stage");
                assert_eq!(stage.state(), flux_core::StageState::InProgress);
            });
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                let task = view
                    .tasks
                    .iter()
                    .find(|task| task.id == t1.id)
                    .expect("task loaded");
                let stage = task
                    .stages
                    .iter()
                    .find(|stage| stage.id == design)
                    .expect("design stage");
                assert_eq!(stage.state(), flux_core::StageState::NotStarted);
                assert_eq!(stage.started_at, None);
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                let task = view
                    .tasks
                    .iter()
                    .find(|task| task.id == t1.id)
                    .expect("task loaded");
                let stage = task
                    .stages
                    .iter()
                    .find(|stage| stage.id == design)
                    .expect("design stage");
                assert_eq!(stage.state(), flux_core::StageState::InProgress);
            });
        });

        // Dissolving a group can be undone and redone with its original id, name and members.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.dissolve_group(group.id, cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.task_groups, Vec::<flux_core::TaskGroup>::new());
                assert!(view.tasks.iter().all(|task| task.group_id.is_none()));
            });
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.task_groups, vec![group.clone()]);
                assert_eq!(view.tasks[0].group_id, Some(group.id));
                assert_eq!(view.tasks[1].group_id, Some(group.id));
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.task_groups, Vec::<flux_core::TaskGroup>::new());
            });
        });

        // Workday override add/delete undo and redo.
        let today = flux_core::CivilDate::today();
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.add_task_override(
                    t1.id,
                    flux_core::OverrideEffect::Rest,
                    today,
                    today,
                    "调休".into(),
                    cx,
                );
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.calendar_overrides.len(), 1);
            });
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(
                    view.calendar_overrides,
                    Vec::<flux_core::WorkdayOverride>::new()
                );
            });
        });
        visual.simulate_keystrokes("cmd-shift-z");
        visual.run_until_parked();
        let override_id = visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.calendar_overrides.len(), 1);
                view.calendar_overrides[0].id
            })
        });
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.delete_workday_override(override_id, cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(
                    view.calendar_overrides,
                    Vec::<flux_core::WorkdayOverride>::new()
                );
            });
        });
        focus_root(&mut visual);
        visual.simulate_keystrokes("cmd-z");
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, _cx| {
                assert_eq!(view.calendar_overrides.len(), 1);
                assert_eq!(view.calendar_overrides[0].id, override_id);
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn progress_bar_quick_filters_and_tooltip(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "底栏快捷筛选".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let default_release = project_repo
            .create_release(
                project.id,
                "v0.1",
                Some(flux_core::CivilDate::today().add_days(10)),
                "",
            )
            .expect("default release");
        let make_task = |title: &str| {
            task_repo
                .create(&NewTask {
                    project_id: project.id,
                    title: title.into(),
                    priority: TaskPriority::P1,
                    assignees: Vec::new(),
                    release_id: Some(default_release.id),
                    start_date: flux_core::CivilDate::today(),
                    end_date: flux_core::CivilDate::today().add_days(3),
                    status: TaskStatus::Pending,
                })
                .expect("task created")
        };
        let not_started = make_task("未开始");
        let in_progress = make_task("进行中");
        let waiting = make_task("等待");
        let done = make_task("已上线");
        let delayed = make_task("延期");
        let today = flux_core::CivilDate::today();
        let overdue_release = project_repo
            .create_release(project.id, "v0.9", Some(today), "")
            .expect("release created");
        task_repo
            .patch_task(
                delayed.id,
                &flux_core::TaskPatch {
                    release_id: Some(Some(overdue_release.id)),
                    start_date: Some(today),
                    end_date: Some(today.add_days(3)),
                    ..flux_core::TaskPatch::default()
                },
            )
            .expect("delayed task updated");

        let design = in_progress.stages[0].id;
        task_repo
            .apply_stage_action(
                in_progress.id,
                &StageAction::Start { stage_id: design },
                100,
            )
            .expect("start in-progress");
        let waiting_design = waiting.stages[0].id;
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Start {
                    stage_id: waiting_design,
                },
                100,
            )
            .expect("start waiting");
        task_repo
            .apply_stage_action(
                waiting.id,
                &StageAction::Complete {
                    stage_id: waiting_design,
                    next_wait_reason: None,
                },
                200,
            )
            .expect("complete waiting design");
        let mut now = 100_i64;
        for (idx, stage) in done.stages.iter().enumerate() {
            if idx == 0 {
                task_repo
                    .apply_stage_action(done.id, &StageAction::Start { stage_id: stage.id }, now)
                    .expect("start done stage");
            }
            now += 100;
            if let Some(next) = done.stages.get(idx + 1) {
                task_repo
                    .apply_stage_action(
                        done.id,
                        &StageAction::CompleteAndStart {
                            stage_id: stage.id,
                            next_stage_id: next.id,
                        },
                        now,
                    )
                    .expect("complete done stage");
            } else {
                let done_release_rec = project_repo
                    .create_release(
                        project.id,
                        "v1.0.0",
                        Some(flux_core::CivilDate::today()),
                        "",
                    )
                    .expect("create release");
                task_repo
                    .patch_task(
                        done.id,
                        &flux_core::TaskPatch {
                            release_id: Some(Some(done_release_rec.id)),
                            ..flux_core::TaskPatch::default()
                        },
                    )
                    .expect("bind release");
                project_repo
                    .publish_release(
                        project.id,
                        done_release_rec.id,
                        &flux_storage::UnfinishedReleasePolicy::KeepBound,
                    )
                    .expect("publish release");
            }
            now += 100;
        }

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-progress-bar"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        let visible_ids = |view: &WorkspaceView| -> Vec<flux_core::TaskId> {
            view.visible_tasks()
                .into_iter()
                .map(|task| task.id)
                .collect()
        };

        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                let max_scroll_y = f32::from(view.task_v_scroll.max_offset().y);
                assert!(
                    max_scroll_y.abs() < 0.5,
                    "filler rows must not create vertical scroll: {max_scroll_y}"
                );
                let stats = view
                    .derived_gantt_cache
                    .as_ref()
                    .expect("gantt cache")
                    .status_bar_stats;
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::DoneReleased.index()],
                    1
                );
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::Waiting.index()],
                    1
                );
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::Design.index()],
                    1
                );
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::Dev.index()],
                    1
                );
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::NotStarted.index()],
                    2
                );
                assert_eq!(
                    stats.bucket_counts[crate::gantt::ProgressBucket::Delayed.index()],
                    1
                );

                // Clicking a progress block toggles the exact bucket filter.
                view.toggle_progress_filter(crate::gantt::ProgressBucket::Waiting, cx);
                assert!(view.filters_active());
                assert_eq!(visible_ids(view), vec![waiting.id]);
                view.toggle_progress_filter(crate::gantt::ProgressBucket::Waiting, cx);
                assert!(!view.filters_active());
                assert_eq!(visible_ids(view).len(), 5);

                // Waiting tasks remain counted in their current stage bucket.
                view.toggle_progress_filter(crate::gantt::ProgressBucket::Dev, cx);
                assert_eq!(visible_ids(view), vec![waiting.id]);
                view.toggle_progress_filter(crate::gantt::ProgressBucket::Dev, cx);
                assert_eq!(visible_ids(view).len(), 5);

                view.toggle_progress_filter(crate::gantt::ProgressBucket::DoneReleased, cx);
                assert_eq!(visible_ids(view), vec![done.id]);
                view.toggle_progress_filter(crate::gantt::ProgressBucket::NotStarted, cx);
                assert_eq!(visible_ids(view), vec![not_started.id, delayed.id]);
                view.clear_task_filters(cx);
                assert!(!view.filters_active());

                // The delayed block toggles the risky-only filter and replaces a
                // previously selected stage bucket.
                view.toggle_progress_filter(crate::gantt::ProgressBucket::Design, cx);
                view.toggle_delayed_filter(cx);
                assert!(view.filter_risky_only);
                assert!(view.filter_progress.is_none());
                assert_eq!(visible_ids(view), vec![delayed.id]);
                view.toggle_delayed_filter(cx);
                assert!(!view.filter_risky_only);
                assert_eq!(visible_ids(view).len(), 5);
            });
        });
    }

    #[gpui::test]
    #[allow(clippy::too_many_lines)]
    fn focus_date_picker_groups_links_and_project_autosave_regressions(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::light()));
        let db = Database::open_in_memory().expect("in-memory database");
        let project_repo = flux_storage::ProjectRepository::new(db.clone());
        let task_repo = flux_storage::TaskRepository::new(db.clone());
        let project = project_repo
            .create(&NewProject {
                name: "回归项目".into(),
                description: String::new(),
                color_hex: 0x00_71EC,
                current_version: String::new(),
            })
            .expect("project created");
        let today = flux_core::CivilDate::today();
        let task_a = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "任务 A".into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                release_id: None,
                start_date: today,
                end_date: today.add_days(3),
                status: TaskStatus::Pending,
            })
            .expect("task A created");
        let task_b = task_repo
            .create(&NewTask {
                project_id: project.id,
                title: "任务 B".into(),
                priority: TaskPriority::P2,
                assignees: Vec::new(),
                release_id: None,
                start_date: today,
                end_date: today.add_days(4),
                status: TaskStatus::Pending,
            })
            .expect("task B created");

        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-regressions-v41"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(
                db,
                paths,
                test_config_without_subscriptions(),
                AppState::default(),
                cx,
            )
        });
        let root = handle.entity(cx).expect("workspace root entity");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // 1. Render must not unconditionally steal focus after an explicit blur;
        //    focus returns to the workspace root when explicitly restored.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.begin_task_cell_edit(
                    task_a.id,
                    crate::workspace::EditableField::Title,
                    window,
                    cx,
                );
                view.cancel_cell_edit(cx);
                window.blur(cx);
            });
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), None);
            let root_focus = root.read(cx).focus_handle.clone();
            window.focus(&root_focus, cx);
            assert_eq!(window.focused(cx), Some(root_focus));
        });

        // 2. Calendar picker works in calendar_only mode, closes on pick, and updates EndDate.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.calendar_only = true;
                view.open_date_picker(
                    task_a.id,
                    crate::workspace::DateField::EndDate,
                    point(px(200.0), px(200.0)),
                    cx,
                );
                assert!(view.active_date_picker().is_some());
                let target_date = today.add_days(7);
                view.pick_date_picker_date(Some(target_date), None, cx);
                assert!(view.active_date_picker().is_none());
                let updated = view
                    .tasks
                    .iter()
                    .find(|t| t.id == task_a.id)
                    .expect("task A present");
                assert!(updated.end_date().is_some_and(|end| end >= today));
                view.calendar_only = false;
            });
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // 3. Switching tasks resets link drafts and edit index to prevent cross-task overwrite.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.select_task(task_a.id, cx);
                view.inspector_link_title_input
                    .update(cx, |input, cx| input.set_value("PROJ-1", cx));
                view.inspector_link_url_input
                    .update(cx, |input, cx| input.set_value("https://example.com/1", cx));
                view.inspector_link_edit_index = Some(0);
                view.inspector_adding_link = true;

                view.select_task(task_b.id, cx);
                assert_eq!(view.inspector_link_title_input.read(cx).value(), "");
                assert_eq!(view.inspector_link_url_input.read(cx).value(), "");
                assert_eq!(view.inspector_link_edit_index, None);
                assert!(!view.inspector_adding_link);
            });
        });

        // 4. Invalid task space URL blocks persistence and flags inline error;
        //    empty project name clears stale URL error; discard restores persisted values;
        //    valid URL persists.
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                view.inspector_tab = Some(crate::workspace::InspectorTab::Project);
                view.inspector_project_task_space_input
                    .update(cx, |input, cx| {
                        input.set_value("https://example.com:badport", cx);
                    });
                view.submit_project_info(cx);
                assert!(view.inspector_task_space_error.is_some());
                assert_eq!(view.selected_project().expect("project").task_space_url, "");

                // Empty project name clears stale URL error and blocks close until discarded.
                view.inspector_project_name_input
                    .update(cx, |input, cx| input.set_value("   ", cx));
                view.submit_project_info(cx);
                assert!(view.inspector_project_name_error.is_some());
                assert!(view.inspector_task_space_error.is_none());
                assert!(!view.flush_inspector_drafts(cx));

                // Discard restores persisted fields and clears errors so drawer can close.
                view.discard_inspector_project_draft(cx);
                assert!(view.inspector_project_name_error.is_none());
                assert!(view.inspector_task_space_error.is_none());
                assert!(view.flush_inspector_drafts(cx));

                view.inspector_project_task_space_input
                    .update(cx, |input, cx| {
                        input.set_value("https://jira.example.com/browse", cx);
                    });
                view.submit_project_info(cx);
                assert!(view.inspector_task_space_error.is_none());
                assert_eq!(
                    view.selected_project().expect("project").task_space_url,
                    "https://jira.example.com/browse"
                );
            });
        });
        visual.run_until_parked();

        // 5. Group dissolve bumps tasks_version and clears stale selected_group_id.
        visual.update(|window, cx| {
            root.update(cx, |view, cx| {
                view.selected_task_ids = vec![task_a.id, task_b.id];
                view.group_selected_tasks(window, cx);
            });
        });
        visual.run_until_parked();
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                let group_id = view.task_groups.first().expect("group created").id;
                view.selected_group_id = Some(group_id);
                let version_before = view.tasks_version;
                view.dissolve_group(group_id, cx);
                assert!(view.tasks_version > version_before);
                assert_eq!(view.selected_group_id, None);
            });
        });
        visual.run_until_parked();
    }
}
