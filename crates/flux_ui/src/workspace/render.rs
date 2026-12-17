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
use crate::actions::TimelineDayAction;
use crate::actions::TimelineMonthAction;
use crate::actions::TimelineWeekAction;
use crate::actions::ToggleCalendarOnly;
use crate::actions::ToggleColAssignee;
use crate::actions::ToggleColEndDate;
use crate::actions::ToggleColExpectedLaunch;
use crate::actions::ToggleColPriority;
use crate::actions::ToggleColRemarks;
use crate::actions::ToggleColStage;
use crate::actions::ToggleColStartDate;
use crate::actions::ToggleSidebar;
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
        if self.last_synced_dark != Some(theme.is_dark) {
            flux_macos::sync_sidebar_material(&*window, theme.is_dark);
            self.last_synced_dark = Some(theme.is_dark);
        }
        div()
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_root_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.dismiss_overlays(cx);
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
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_sidebar(cx);
            }))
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
            .on_action(cx.listener(|this, _: &ToggleColRemarks, _window, cx| {
                if !this.can_handle_workspace_action() {
                    return;
                }
                this.toggle_column_visibility(7, cx);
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
                .when_some(self.confirm_dialog(), |el, dialog| {
                    el.child(render_confirm_dialog(dialog, theme, cx))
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
    use flux_config::{AppConfig, AppState};
    use flux_core::AppPaths;
    use flux_storage::Database;
    use gpui::{TestAppContext, VisualTestContext, point, px};
    use std::path::PathBuf;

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
                next_version: String::new(),
                next_release_date: None,
            })
            .expect("project created");
        let task = task_repo
            .create(&flux_core::NewTask {
                project_id: project.id,
                title: "测试任务".into(),
                priority: flux_core::TaskPriority::P1,
                assignees: Vec::new(),
                remarks: Vec::new(),
                expected_launch_date: None,
                start_date: flux_core::CivilDate::today(),
                end_date: flux_core::CivilDate::today().add_days(3),
                status: flux_core::TaskStatus::Pending,
            })
            .expect("task created");
        let paths = AppPaths::from_root(PathBuf::from("/tmp/flux-test-workspace-view"));
        let handle = cx.add_window(|_window, cx| {
            WorkspaceView::new(db, paths, AppConfig::default(), AppState::default(), cx)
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
                view.cancel_confirm_dialog(cx);
                assert!(view.stage_editor().is_some());
                assert!(view.confirm_dialog().is_none());
                view.close_stage_editor(cx);

                view.toggle_dropdown(
                    task.id,
                    crate::workspace::DropdownKind::Stage,
                    point(px(240.0), px(120.0)),
                    cx,
                );
            });
        });
        draw_root(&mut visual);
        visual.update(|_window, cx| {
            root.update(cx, |view, cx| {
                let future_stage = task.stages.last().expect("future stage").id;
                view.open_stage_state_menu(task.id, future_stage, point(px(260.0), px(120.0)), cx);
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
}
