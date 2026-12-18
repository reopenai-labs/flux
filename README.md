<div align="center">

# Flux

**本地优先、纯 Rust 编写的 macOS 原生甘特图与交付排期工具**

![platform](https://img.shields.io/badge/platform-macOS-000000?style=flat-square)
![rust](https://img.shields.io/badge/rust-1.100%2B-DEA584?style=flat-square)
![UI](https://img.shields.io/badge/UI-GPUI-2563EB?style=flat-square)
![license](https://img.shields.io/badge/license-MIT-10B981?style=flat-square)

</div>

<!-- 建议放一张 2x Retina 浅色或深色主界面截图，例如 docs/assets/preview.png -->
<!-- ![preview](docs/assets/preview.png) -->

Flux 将电子表格的编辑效率与甘特图的时间轴视图合二为一，围绕研发交付流程构建轻量、即开即用的桌面体验。基于 **Rust + GPUI** 原生渲染，无 Electron、无账号绑定、无云端依赖，所有数据安全保存在本地 SQLite 中。

## 设计理念

- **原生性能**：基于 GPUI 与 macOS AppKit 原生渲染，支持 Retina HiDPI、系统浅色 / 深色外观与毛玻璃侧边栏材质，保持流畅的滚动与拖拽响应。
- **表图一体**：左侧结构化表格与右侧日 / 周 / 月时间轴实时联动，支持内联编辑、任务分组与直接拖拽排期。
- **交付流水线**：内建从方案设计到上线的阶段状态机、里程碑与等待追踪，让排期进度与实际交付状态始终保持一致。
- **本地优先**：数据与配置统一存储于本地 `~/.config/flux/`（SQLite WAL 模式 + 迁移前自动备份），支持自定义工作日历与节假日订阅，完全离线可用。

## 快速开始

### 环境要求

- macOS（Apple Silicon 优先，亦支持 Intel 自行构建）
- Rust Stable `1.100+`（详见 `rust-toolchain.toml`）
- Xcode Command Line Tools

### 从源码运行

```bash
# 构建并启动应用
./scripts/run.sh

# 打包发布版 macOS .dmg / .zip
./scripts/package-macos.sh --out-dir dist
```

## 文档与工程

- **架构设计**：Workspace 分层、依赖边界与存储设计见 [docs/architecture.md](docs/architecture.md)
- **更新日志**：版本演进与变更记录见 [CHANGELOG.md](CHANGELOG.md)
- **参与贡献**：开发环境、代码规范与提交流程见 [CONTRIBUTING.md](CONTRIBUTING.md)

## 许可证

本项目基于 [MIT License](LICENSE) 开源。
