# Corallum

<img src="assets/icon.svg" alt="Corallum icon" width="120" align="right">

> 基于 **Rust + GPUI + gix (gitoxide) + git CLI** 构建的现代原生桌面 Git 客户端 —— Windows 优先，提供多仓库与 Workspace 体验。

**Corallum** 源自拉丁语，意为“珊瑚群体 / 珊瑚骨骼”。珊瑚靠出芽分枝长成群体：每一枝都是一次分叉（branch），整片珊瑚群则是多仓库协同（Workspace）。Corallum 希望在保持原生级启动与渲染性能的前提下，覆盖 **Git Extensions ~95% 的 Git 能力**，并提供超越 **Fork** 的多仓库与 Workspace 体验。

## 功能特性

当前已完成 **M0 技术底座** 与 **M1 日常主力 MVP**，可作为个人日常使用的桌面 Git 客户端：

- **提交图**：`gix` 分页 revwalk + 自绘泳道提交图、虚拟滚动、HEAD / 本地分支 / 远端分支 / 标签 Ref 徽标、工作区脏状态行
- **Diff 查看器**：Unified / Side-by-Side 切换、`syntect` 语法高亮、大文件截断保护
- **工作区变更**：Staged / Unstaged / Untracked 分区，文件级暂存、取消暂存、丢弃，Commit 与 Amend，最近提交信息复用
- **分支与引用**：本地/远端分支、标签、Stash、Remotes 的浏览与管理（创建、切换、重命名、删除，Stash 创建/应用/弹出/删除）
- **远端操作**：Fetch / Pull / Push（兼容本机 GCM 凭证与 SSH Agent），失败时展示错误详情
- **多仓库**：多标签页（每标签独立状态）、新窗口共享底层仓库实体、Repository Manager（最近仓库搜索、固定、排序、失效路径清理）、Init / Clone（带进度与取消）
- **体验**：深色 / 浅色主题、可折叠命令日志面板（含完整参数、退出码、耗时与复制）、在资源管理器中显示 / 在终端中打开
- **文件监听**：激活仓库的 `.git` 与工作区双通道 `notify` 监听，窗口失焦时合并事件、重新激活后一次性刷新

后续里程碑（详见 [开发路线图](docs/roadmap.md)）：

| 里程碑 | 状态 | 内容概要 |
|--------|------|----------|
| M0 技术验证与工程底座 | ✅ 已完成 | GPUI Windows 冒烟、`CliRunner` 原型、`gix` 基准、Cargo Workspace 脚手架 |
| M1 日常主力 MVP | ✅ 已完成 | 单仓库日常高频工作流 + 多标签/多窗口多仓库基础 |
| M2 Workspace 完整版 + 进阶 Git | 🚧 规划中 | 命名 Workspace 与 Repositories 面板、命令面板、行/Hunk 级暂存、Merge/Rebase/Cherry-pick/Revert/Reset、外部合并工具、Blame/文件历史、i18n |
| M3 旗舰自研模块 | 规划中 | 内置三方冲突解决器、可视化交互式 Rebase、Workspace 批量操作与跨仓库搜索、Bisect、Git Flow、LFS、资源管理器右键集成 |
| M4 插件与生态 | 规划中 | WASM/外部进程插件宿主、GitHub/GitLab 集成、VS Code 扩展、跨平台与安装包分发 |

## 系统架构

核心原则：**读走 `gix` 提速，写与复杂语义走 `git CLI` 兜底**；核心层与 UI 严格解耦；每仓库状态隔离 + 写操作串行化；Windows 优先、平台差异收敛于 `corallum-platform`。

```text
Corallum/
├── crates/
│   ├── corallum-platform/   # 平台抽象（路径、进程、外部工具发现、终端/资源管理器集成）
│   ├── corallum-core/       # Git 领域模型、gix 只读引擎、CliRunner、Diff/Patch、提交图算法
│   ├── corallum-workspace/  # Workspace 模型、Recent 列表、.gitworkspace、文件监听与后台刷新
│   ├── corallum-ui/         # GPUI + gpui-component 视图、Entity 状态、自绘组件
│   └── corallum-app/        # 二进制入口（GUI 启动与命令行参数处理）
├── assets/                  # 应用图标（SVG 源文件、多尺寸 PNG、Windows ICO）
├── docs/                    # 架构、可行性、技术深潜、路线图与实测记录
├── openspec/                # 规格驱动（spec-driven）变更与规格文档
└── Cargo.toml               # Cargo Workspace 根
```

依赖方向严格单向无环：`corallum-app → corallum-ui / corallum-workspace → corallum-core / corallum-platform`；`corallum-core`、`corallum-workspace`、`corallum-platform` 均不依赖 `gpui`，可在无 GUI 环境下用 `cargo test` 完整测试。

## 快速开始

### 环境要求

- Windows 11（首发平台，macOS / Linux 为核心跨平台预留）
- Rust 1.100+（Edition 2024）与 MSVC 构建工具
- Git 2.56+（需在 `PATH` 中，写操作与复杂语义均以本机 `git.exe` 为权威）

### 构建与运行

```powershell
# 构建
cargo build -p corallum-app

# 运行（可选传入仓库路径）
cargo run -p corallum-app -- D:\path\to\repo
# 或直接运行二进制
.\target\debug\corallum.exe [REPOSITORY_PATH]

# 查看命令行帮助
.\target\debug\corallum.exe --help
```

命令行用法：

```text
corallum [REPOSITORY_PATH]
corallum --git-editor-ipc <endpoint> --kind sequence|commit-msg <file>   # M3 交互式 Rebase 预留辅助模式
```

### 开发检查

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

### 本地数据目录

| 目录 | 内容 |
|------|------|
| `%APPDATA%\Corallum\` | `config.toml`、`state.json`（最近仓库、标签页、主题、提交信息历史）与 `workspaces\` |
| `%LOCALAPPDATA%\Corallum\` | 缓存等本机数据 |

## 文档

| 文档 | 说明 |
|------|------|
| [docs/README.md](docs/README.md) | 设计文档总览与已确认的核心架构决策 |
| [docs/feasibility-and-features.md](docs/feasibility-and-features.md) | Git Extensions 功能逐项可行性与多仓库/Workspace 能力清单 |
| [docs/architecture.md](docs/architecture.md) | 系统架构、Crate 划分、`gix` 与 `git CLI` 边界、状态模型、持久化与扩展点设计 |
| [docs/technical-deep-dives.md](docs/technical-deep-dives.md) | 提交图绘制、Diff 暂存、交互式 Rebase、三方冲突解决、文件监听五个重难点模块深潜 |
| [docs/roadmap.md](docs/roadmap.md) | M0–M4 开发路线图、验收标准与风险应对 |
| [docs/m0-spike-notes.md](docs/m0-spike-notes.md) | M0 技术验证实测记录 |
| [docs/m1-verification-notes.md](docs/m1-verification-notes.md) | M1 静态检查、自动化测试与 Windows 11 GUI 端到端实测记录 |

## 许可证

[Apache License 2.0](LICENSE)
