# 架构说明

本文档面向参与 Flux 开发的外部贡献者，简明说明 crate 分层、依赖方向以及核心领域模型。更完整的工程规范与协作约定见仓库根目录的 [AGENTS.md](../AGENTS.md)。

## Crate 分层与依赖方向

```text
flux_app (bin)
 ├── flux_ui
 │    ├── flux_assets
 │    ├── flux_macos
 │    ├── flux_ics ──▶ flux_config / flux_core
 │    ├── flux_config ──▶ flux_core
 │    └── flux_storage ──▶ flux_core
 ├── flux_config
 ├── flux_storage
 └── flux_core
```

| Crate | 职责 | 禁止依赖 |
| --- | --- | --- |
| `flux_app` | 日志初始化、配置加载、数据库打开、窗口启动、macOS 菜单 | — |
| `flux_ui` | GPUI 视图与组件、主题、Actions / Keymaps、后台任务调度 | — |
| `flux_core` | 领域模型、Newtype ID、日期与工作日历、阶段状态机 | `gpui`、`rusqlite` 或任何框架类型 |
| `flux_storage` | SQLite 连接配置、Schema 迁移、Repository 实现 | `gpui` |
| `flux_config` | `config.toml` / `state.json` 的读写校验与原子持久化 | `gpui` |
| `flux_ics` | ICS 拉取、解析、周期展开与事件分类（阻塞任务放后台线程） | `gpui` |
| `flux_assets` | 基于 `rust-embed` 的静态资源加载 | — |
| `flux_macos` | 隔离的 macOS AppKit FFI（侧边栏材质等），唯一允许 `unsafe` 的 crate | `gpui` |

## 交付阶段状态机

每个任务拥有固定顺序的阶段：`方案设计 → 开发 → 联调 → 测试 → UAT → 上线`。

阶段状态由时间戳与 `skipped` 字段派生（`TaskStage::state`）：

- `Skipped`：`skipped = true`
- `Done`：`completed_at` 存在
- `InProgress`：`started_at` 存在
- `Waiting`：`ready_at` 存在
- `NotStarted`：以上均无

核心不变量（由 `flux_storage::task_repo::stages` 在每次写事务末尾统一维护）：

1. **单一等待锚点**：第一个未完成 / 未跳过的阶段，其 `ready_at` 锚定到上一个已完成非跳过阶段的完成时间；之后的阶段 `ready_at` 必须为 `NULL`。`ready_at` 为 `NULL` 时同步清空 `wait_reason`。
2. **顺序约束**：设置阶段开始 / 完成时间前，所有更早的非跳过阶段必须已完成；已完成阶段在后续阶段已有进度时不可直接重开，必须使用回退（Rollback）。
3. **里程碑同步**：`测试提交 / UAT 交付 / 上线` 里程碑的实际完成时间跟随对应阶段（开发 / 测试 / 上线）的完成时间同步更新。
4. **任务状态派生**：任务状态由当前活跃阶段的 `StageKey` 派生并写回 `gantt_tasks.status`。

所有阶段写操作通过 `WorkspaceView` 侧的串行队列（`StageWriteKind`）按任务串行执行，并使用 `tasks_epoch` 防止过期异步结果覆盖新状态。

## 数据与并发模型

- **所有 SQLite I/O 不得在 GPUI 前台线程执行**：统一通过 `cx.background_executor().spawn(...)` 调度，完成后回传 UI 线程更新状态。
- 写操作走 `Database::with_transaction`（`IMMEDIATE` 事务），读操作走 `with_read_transaction` / `with_connection`；连接由 `Mutex<Connection>` 串行保护。
- 每次连接初始化执行固定 PRAGMA：`WAL`、`synchronous = NORMAL`、`foreign_keys = ON`、`busy_timeout = 5000`、`temp_store = MEMORY`、`cache_size = -16000`。
- Schema 迁移由 `rusqlite_migration` 管理，使用 SQLite 原生 `PRAGMA user_version`；已发布迁移不可修改，只能追加新文件。检测到有待执行迁移且数据库非空时，会先在 `~/.config/flux/backups/` 生成 `flux.db.bak.v<old>.<timestamp>` 备份（`VACUUM INTO`），再执行迁移。
- 一次性数据修复（如阶段等待锚点回填）完成后会在 `app_meta` 表写入带版本号的标记，后续启动通过 `O(1)` 点查跳过全表扫描。

## UI 架构概览

- `WorkspaceView` 是根视图，持有项目 / 任务状态、鼠标与键盘交互、阶段写队列、派生缓存等。
- `SidebarView`、`SettingsView`、`HoverCardView` 为独立 GPUI `Entity`，通过 `ViewActions` / `WeakEntity<WorkspaceView>` 回调根视图，并用版本号 / 快照 key 做差分，避免每帧重复计算。
- 甘特图使用 `DerivedGanttCache` 按 `(tasks_version, filter_version, timeline_scale, selected_project, release_date, today, calendar identity)` 缓存时间窗、可见任务索引与任务级调休索引；渲染只对可见日期 / 块做虚拟化。
- 配色 token 由 `Theme` 统一管理，对比度由 `theme::tests::semantic_color_pairs_meet_wcag_aa` 按 WCAG AA 自动校验。

## 数据目录

所有持久化数据位于 `~/.config/flux/`（可由 `FLUX_CONFIG_DIR` 覆盖），统一通过 `flux_core::paths::AppPaths` 解析：

- `config.toml` / `state.json`：原子写入（同目录临时文件 + `fs::rename`）
- `data/flux.db`：主数据库
- `backups/`：手动 / 迁移前备份
- `logs/`：按天滚动的结构化日志
- `cache/`：可安全删除的派生缓存
