## Why

在投入 SimpleGit 完整业务功能（M1–M3）开发之前，需要先建立清晰的 Cargo Workspace 工程底座，并在 Windows 11 真实环境下验证最高风险的技术前提——`gpui` + `gpui-component` 的 DX11 构建与中文 IME/HiDPI/深浅主题/多窗口表现，以及 `gix` 与 `git CLI` 混合读取/执行引擎的基础契约。通过 M0 技术验证（Spike）提前锁定依赖版本与架构边界，避免后续开发阶段因 UI 框架或平台适配问题返工。

## What Changes

- 初始化 Git 仓库（含 `.gitignore`、Rustfmt 与 Clippy 工作区规范）以及 5-crate Cargo Workspace：`simplegit-platform`、`simplegit-core`、`simplegit-workspace`、`simplegit-ui`、`simplegit-app`。
- 在 `simplegit-platform` 中定义跨平台 `PlatformServices` trait 及 Windows 首发实现（配置/缓存目录、路径规范化、后台子进程 `CREATE_NO_WINDOW` 配置）。
- 在 `simplegit-core` 中实现统一 Git CLI 执行器 `CliRunner`（强制 UTF-8 / `core.quotepath=false`、可选 `--no-optional-locks`、流式输出、取消机制、按仓库路径串行化的写锁队列、结构化 `CommandRecord` 命令审计日志）。
- 在 `simplegit-core` 中实现基于 `gix` 的只读核心引擎原型（仓库与 worktree 发现、HEAD/分支/Tag 引用读取、分页 revwalk 批次输出、单次提交元信息读取），并附带针对真实临时 Git 仓库的自动化测试与基准测试。
- 在 `simplegit-workspace` 中建立核心领域数据模型雏形（`Workspace`、`RepoEntry`、`RepoBadgeSummary`）及序列化单测，锁定 5-crate 单向无环依赖关系。
- 在 `simplegit-ui` 与 `simplegit-app` 中搭建最小可运行的 Windows 11 `gpui` + `gpui-component` 桌面验证壳（多标签页切换、深浅主题切换、新窗口创建与关闭、中文+等宽字体与 HiDPI 渲染、中文 IME 输入框测试、命令行/输入框指定本地仓库路径后展示 `gix` 提交摘要与 `CliRunner` 命令日志），并预留 `--git-editor-ipc` 参数分发入口骨架。

## Capabilities

### New Capabilities

- `workspace-scaffold`: 初始化 Git 仓库、5-crate Cargo Workspace 目录结构与单向依赖边界、基础域模型桩代码（`simplegit-workspace`）以及格式化/静态检查/测试校验流程。
- `git-cli-runner`: 统一的 `git.exe` 执行器（`CliRunner`）与 Windows 后台进程封装，提供 UTF-8 编码保障、`CREATE_NO_WINDOW`、只读 `--no-optional-locks`、取消支持、每仓库串行写队列与结构化命令日志记录。
- `gix-read-engine`: 基于 `gix` 的只读 Git 访问层原型，支持仓库发现、引用列举、分页 revwalk 提交摘要加载与提交对象查询，并包含真实临时仓库集成测试与耗时基线测量。
- `gpui-windows-shell`: 基于 `gpui` + `gpui-component` 的 Windows 11 最小桌面应用验证壳，验证 DX11 编译启动、多标签、多窗口、深浅主题、HiDPI 与中文/等宽字体、Windows IME 输入以及端到端读取本地仓库并在 UI 中展示结果。

### Modified Capabilities

<!-- 无既有规范修改（本项目首个变更） -->

## Impact

- **新增代码结构**：项目根目录新建 `.gitignore`、`Cargo.toml`、`Cargo.lock`、`rustfmt.toml` 及 `crates/` 下 5 个 crate。
- **核心第三方依赖**：引入并锁定 `gpui`、`gpui-component`、`gix`、`serde`、`serde_json`、`thiserror`、`directories`、`uuid`、`chrono`、`tokio`（或异步运行时桥接）等基础依赖。
- **构建与本地环境依赖**：验证 Windows 11 + Rust `1.100.1` + Visual Studio 2022 MSVC + CMake + Git `2.56.1` 工具链可无报错完成 `cargo build` / `cargo test` / `cargo clippy`；若上游传递依赖要求额外工具（如 LLVM/libclang）将在 M0 阶段显式识别并文档化。
- **后续影响**：本变更完成后即作为 M1（日常主力 MVP）开发的稳定地基，不涉及外部破坏性变更。
