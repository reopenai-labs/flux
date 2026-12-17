# 参与贡献

感谢关注 Flux！提交 Issue 或 Pull Request 前，请先阅读 [AGENTS.md](AGENTS.md)（架构与工程规范主文档）以及 [docs/architecture.md](docs/architecture.md)。

## 开发环境

- macOS（Apple Silicon 推荐）
- Rust 1.100+（`rust-toolchain.toml` 会启用 `rustfmt` 与 `clippy` 组件）
- Xcode Command Line Tools

```bash
# 启动 debug 应用
./scripts/run.sh
```

## 提交前检查

所有 Pull Request 必须通过以下三项检查（CI 同样会执行）：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 代码规范要点

- **零 panic 业务路径**：非测试代码禁止 `.unwrap()`、`.expect()`、`panic!()`、`todo!()`；若确有编译器无法证明的不变量，使用带原因的 `.expect("invariant: ...")`。
- **禁止 `unsafe`**：根 `Cargo.toml` 对所有 crate 启用 `unsafe_code = "forbid"`；仅 `flux_macos` 例外，且每处 FFI 必须附 `// SAFETY:` 注释。
- **依赖方向**：保持 `flux_core` 零 UI / 零 DB 依赖，`flux_storage` / `flux_config` / `flux_ics` 不依赖 `gpui`；新增第三方依赖先加入根 `Cargo.toml` 的 `[workspace.dependencies]`。
- **模块布局**：使用 `foo.rs` + `foo/*.rs` 布局，禁止新增 `mod.rs`。
- **SQLite**：
  - 严禁在 GPUI 前台线程执行 SQLite I/O；
  - 参数化查询，禁止拼接 SQL；
  - 多步写操作使用 `TransactionBehavior::Immediate`；
  - Schema 变更必须追加新迁移文件（不可修改已发布迁移），并补充内存数据库测试。
- **数据库迁移**：新迁移放在 `crates/flux_storage/src/migrations/` 并在 `migrations.rs` 末尾追加；应用启动时会对升级前的数据库自动备份。
- **主题与文案**：颜色 / 间距 / 字号统一走 `Theme`；新增配色需保证 `theme::tests::semantic_color_pairs_meet_wcag_aa` 通过；面向用户的错误提示使用友好中文，原始错误写入 `tracing` 日志。
- **GPUI**：长期 `Subscription` / `Task` 必须保存在组件字段中；`WorkspaceView::render()` 保持无副作用。

## 测试

- 领域与存储逻辑使用内存 SQLite（`Database::open_in_memory()`）测试，确保快速且无磁盘副作用。
- 界面交互使用 `#[gpui::test]`（见 `crates/flux_ui/src/workspace/render.rs`）。
- 修复缺陷时请同时补充能复现问题的回归测试。

## Commit 与 PR

- 提交信息建议采用 `type(scope): summary` 形式（如 `fix(ui): keep stage editor open on validation errors`）。
- 保持 PR 聚焦，Bug 修复与大规模重构尽量拆分提交。
- 描述中说明变更动机、用户可见行为及验证方式（测试 / 手动步骤）。
