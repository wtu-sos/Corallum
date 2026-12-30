# Corallum

<img src="assets/icon.svg" alt="Corallum icon" width="120" align="right">

> 基于 **Rust + GPUI + gix (gitoxide) + git CLI** 构建的现代原生桌面 Git 客户端 —— Windows 优先，提供多仓库与 Workspace 体验。

**Corallum** 源自拉丁语，意为“珊瑚群体 / 珊瑚骨骼”。珊瑚靠出芽分枝长成群体：每一枝都是一次分叉（branch），整片珊瑚群则是多仓库协同（Workspace）。Corallum 希望在保持原生级启动与渲染性能的前提下，覆盖 **Git Extensions ~95% 的 Git 能力**，并提供超越 **Fork** 的多仓库与 Workspace 体验。

## 功能特性

当前已完成 **M0–M4 主体里程碑** 与 **Pre-commit Hooks** 工作流，可作为 Windows 日常主力桌面 Git 客户端（同时预留 macOS / Linux 跨平台构建与打包脚本）：

- **提交图与分支筛选**：`gix` 惰性 `ByCommitTime` 分页 revwalk（首屏 200 条 + 后台自动补齐至 1,200 条，向下滚动续载）+ 自绘泳道提交图（多分支自适应压缩与裁剪）、虚拟滚动、Fork 风格树形侧栏（Pin / Only / 隐藏过滤）、提交右键上下文菜单、搜索过滤（提交信息 / 作者 / 路径 / Ref 范围）
- **Diff 查看器与代码审查**：Unified / Side-by-Side 切换、`syntect` 语法高亮、Hunk 与行级暂存/取消暂存/丢弃、大文件截断保护、跨重命名文件历史（`--follow -M`）、可下钻 Blame、提交文件树浏览与 **递归搜索过滤**（大小写不敏感、防抖、目录作用域隔离）
- **工作区变更与提交**：Staged / Unstaged / Untracked 分区、Commit / Amend、GPG/SSH 签名开关（`-S`）、最近提交信息复用、并行 **Pre-commit Hooks** 检查与失败重试/跳过
- **进阶与旗舰 Git 能力**：命名 Workspace（标签页跟随当前工作区切换）与 `.gitworkspace` 导入/导出、命令面板（`Ctrl+P`）、批量 Fetch/Pull 仪表盘与跨仓库并行搜索、内置三方冲突解决器、可视化交互式 Rebase、Bisect、Git Flow、Git LFS、Reflog、仓库统计、Patch / Archive 导入导出、自定义脚本与中英双语（i18n）
- **插件与更新**：`corallum-plugin` 双运行时宿主（`wasmi` WASM 沙箱 + JSON-RPC 2.0 外部进程插件，含权限白名单与 Fuel 限流）、免打扰更新检查（`Stable` / `Beta` / `Disabled`）、Windows 资源管理器免提权右键菜单（HKCU）
- **体验与性能**：深色 / 浅色主题、常驻细滚动条、所有按钮悬停 10 秒显示功能说明 Tooltip、可折叠命令日志面板、双通道 `notify` 文件监听与失焦事件合并、大仓库对象缓存与按需刷新

里程碑总览（详见 [开发路线图](docs/roadmap.md)）：

| 里程碑 | 状态 | 内容概要 |
|--------|------|----------|
| M0 技术验证与工程底座 | ✅ 已完成 | GPUI Windows 冒烟、`CliRunner` 原型、`gix` 基准、Cargo Workspace 脚手架 |
| M1 日常主力 MVP | ✅ 已完成 | 单仓库日常高频工作流 + 多标签/多窗口多仓库基础 |
| M2 Workspace 完整版 + 进阶 Git | ✅ 已完成 | 命名 Workspace 与 Repositories 面板、命令面板、行/Hunk 级暂存、Merge/Rebase/Cherry-pick/Revert/Reset、外部合并工具、Blame/文件历史、文件树与 i18n |
| M3 旗舰自研模块 | ✅ 已完成 | 内置三方冲突解决器、可视化交互式 Rebase、Workspace 批量操作与跨仓库搜索、Bisect、Git Flow、LFS、GPG/SSH 签名、资源管理器右键集成、Pre-commit Hooks |
| M4 插件与生态 | 🚧 核心已完成 | WASM/外部进程插件宿主、更新检查、跨平台层与打包/Release CI（托管平台 PR/CI 与 VS Code 扩展后续规划） |

## 系统架构

核心原则：**读走 `gix` 提速，写与复杂语义走 `git CLI` 兜底**；核心层与 UI 严格解耦；每仓库状态隔离 + 写操作串行化；Windows 优先、平台差异收敛于 `corallum-platform`。

```text
Corallum/
├── crates/
│   ├── corallum-platform/   # 平台抽象（Windows/macOS/Linux 路径、进程、外部工具、终端/资源管理器集成）
│   ├── corallum-core/       # Git 领域模型、gix 只读引擎、CliRunner、Diff/Patch、提交图、文件树搜索与 perf_log
│   ├── corallum-workspace/  # Workspace 模型、Recent、.gitworkspace、文件监听、跨仓库搜索、更新检查与 Hooks
│   ├── corallum-plugin/     # 独立双运行时插件宿主（wasmi WASM 沙箱 + JSON-RPC 2.0 外部进程）
│   ├── corallum-ui/         # GPUI + gpui-component 视图、Entity 状态、Fork 风格侧栏与自绘组件
│   └── corallum-app/        # 二进制入口（GUI 启动与命令行参数处理）
├── .github/workflows/       # 三端自动构建、打包与 GitHub Release 发布工作流
├── installer/               # Windows (Portable / NSIS / WiX / Winget)、macOS (.dmg)、Linux (.tar.gz) 打包脚本
├── assets/                  # 应用图标（SVG 源文件、多尺寸 PNG、Windows ICO）
├── docs/                    # 架构、可行性、技术深潜、路线图与实测记录
├── openspec/                # 规格驱动（spec-driven）变更与规格文档
└── Cargo.toml               # Cargo Workspace 根
```

依赖方向严格单向无环：`corallum-app → corallum-ui / corallum-workspace / corallum-plugin → corallum-core / corallum-platform`；`corallum-core`、`corallum-workspace`、`corallum-plugin`、`corallum-platform` 均不依赖 `gpui`，可在无 GUI 环境下用 `cargo test` 完整测试。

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

### 自动发布（GitHub Release）

仓库已配置 `.github/workflows/release.yml`：

1. 在 GitHub 仓库 `Settings → Actions → General → Workflow permissions` 中开启 **Read and write permissions**。
2. 更新 `Cargo.toml` 中的 `[workspace.package] version` 并提交到 `main`。
3. 打对应版本 tag 并推送：

```bash
git tag v0.2.0
git push origin main v0.2.0
```

Workflow 会自动校验 tag 与 `Cargo.toml` 版本一致，完成 Windows / macOS / Linux 三端测试、Release 构建与打包，并创建对应的 GitHub Release（含 `-` 的 tag 自动标记为 Pre-release），上传 `.zip` / `.dmg` / `.tar.gz`、`SHA256SUMS.txt` / `.sha256` 与 `latest.json`（供应用内更新检查使用）。

### 本地数据目录

| 目录 | 内容 |
|------|------|
| `%APPDATA%\Corallum\` | `config.toml`、`state.json`（最近仓库、标签页、主题、提交信息历史）、`workspaces\` 与 `plugins\` |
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
| [docs/m2-verification-notes.md](docs/m2-verification-notes.md) | M2 Workspace 与进阶 Git 实测记录 |
| [docs/m3-verification-notes.md](docs/m3-verification-notes.md) | M3 旗舰模块与协作功能实测记录 |
| [docs/m4-verification-notes.md](docs/m4-verification-notes.md) | M4 插件生态、打包脚本与 Release CI 实测记录 |
| [docs/pre-commit-hooks-verification.md](docs/pre-commit-hooks-verification.md) | Pre-commit Hooks 工作流实测记录 |

## 许可证

[Apache License 2.0](LICENSE)
