# Flux

Flux 是一款纯 Rust 编写的 macOS 原生桌面应用，将**表格化的任务管理**与**甘特图排期**合二为一，内置可滚动的日 / 周 / 月时间轴、交付阶段流水线（方案设计 → 开发 → 联调 → 测试 → UAT → 上线）、工作日历订阅与调休覆盖。

- 原生 macOS 体验：AppKit 侧边栏材质、深色 / 浅色系统外观跟随、Retina HiDPI
- 100% Rust + GPUI 渲染，无 Electron / WebView
- 本地优先：所有数据保存在 `~/.config/flux/`，不需要账号，也不依赖云服务
- SQLite 本地存储（WAL 模式），升级迁移前自动备份

## 核心特性

- **项目与任务管理**：左侧项目侧边栏（版本、发布日期倒计时、任务进度摘要），右侧可筛选 / 搜索的表格与甘特图联动
- **甘特图时间轴**：日 / 周 / 月三档缩放，任务条拖拽移动 / 两端缩放，阶段进度分段着色，里程碑与期望交付标记，视口虚拟化渲染
- **交付阶段流水线**：方案设计、开发、联调、测试、UAT、上线六个阶段；支持开始 / 完成 / 完成并开始下一阶段 / 跳至 / 跳过 / 回退 / 重置，等待锚点与等待原因自动维护
- **任务分组**：多选任务组合为彩色分组，组内整体拖拽排序，删除任务后自动清理不足两人的分组
- **工作日历**：支持本地 `.ics` 与 HTTP(S) / webcal 订阅，内置中国法定节假日日历，可加班 / 调休覆盖到项目、任务或全局
- **体验细节**：内联单元格编辑、行内日期选择器、快捷搜索、系统浅色 / 深色主题、字号预设、侧边栏透明度调节、自定义快捷键

## 系统要求

- macOS（Apple Silicon；Intel 亦可自行构建）
- Rust Stable 1.100 及以上（见 `rust-toolchain.toml` 与 `Cargo.toml` 的 `rust-version`）
- Xcode Command Line Tools（链接 macOS 框架）

## 构建与运行

```bash
# 构建并启动 debug 应用（自动生成 target/debug/Flux.app）
./scripts/run.sh

# 仅构建
cargo build --manifest-path Cargo.toml -p flux_app --bin Flux

# 运行全部检查（提交前必须通过）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 打包 macOS .dmg / .zip
./scripts/package-macos.sh --out-dir dist
```

## 快捷键速查

| 动作 | 默认快捷键 |
| --- | --- |
| 打开设置 | `⌘,` |
| 新建任务 | `⌘N` |
| 新建项目 | `⇧⌘N` |
| 查找任务 | `⌘F` |
| 撤销 / 重做 | `⌘Z` / `⇧⌘Z` |
| 切换侧边栏 | `⌃⌘S` |
| 仅日历视图 | `⌘\` |
| 自动适应列宽 | `⇧⌘L` |
| 跳到今天 | `⌘T` |
| 日 / 周 / 月视图 | `⌘1` / `⌘2` / `⌘3` |
| 最小化窗口 | `⌘M` |
| 退出 Flux | `⌘Q` |

可在「设置 → 快捷键」中覆盖可编辑项；覆盖值保存在 `config.toml` 的 `[keybindings]` 中。

## 数据目录

所有持久化数据统一存放在 `~/.config/flux/`（可用环境变量 `FLUX_CONFIG_DIR` 覆盖）：

```text
~/.config/flux/
├── config.toml          # 用户配置（主题、快捷键、字号、日历订阅等）
├── state.json           # 窗口几何、选中项目、列宽/列可见性等 UI 状态
├── data/
│   ├── flux.db          # SQLite 主数据库（WAL 模式）
│   └── blobs/           # 二进制资源目录
├── backups/             # 数据库备份（含 schema 升级前自动备份）
├── logs/                # 按天滚动的结构化日志
└── cache/               # 可安全删除的派生缓存
```

## 仓库结构

```text
crates/
├── flux_app/       # [bin] 应用入口：日志、配置、窗口启动、macOS 菜单
├── flux_core/      # [lib] 领域模型、日期、工作日历、阶段状态机（零 UI/DB 依赖）
├── flux_config/    # [lib] config.toml / state.json 加载、校验与原子持久化
├── flux_storage/   # [lib] SQLite 封装、迁移与 Repository
├── flux_assets/    # [lib] rust-embed 资源加载（gpui::AssetSource）
├── flux_ics/       # [lib] ICS 拉取、解析与周期展开
├── flux_macos/     # [lib] 隔离的 macOS AppKit FFI（唯一允许 unsafe 的 crate）
└── flux_ui/        # [lib] GPUI 视图、组件、主题系统、Actions 与 Keymaps
```

依赖方向严格保持单向无环：`flux_app → flux_ui → {flux_assets, flux_macos, flux_ics, flux_config, flux_storage} → flux_core`。详见 [docs/architecture.md](docs/architecture.md)。

## 参与贡献

欢迎提交 Issue 与 Pull Request。开发规范、代码风格与提交前检查请阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [AGENTS.md](AGENTS.md)。

## 许可证

[MIT](LICENSE)
