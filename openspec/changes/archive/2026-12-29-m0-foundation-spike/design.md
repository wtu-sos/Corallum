## Context

SimpleGit 目前仅有设计文档（`docs/`），项目根目录 `D:\git\SimpleGit` 尚未初始化 Git 仓库与 Rust Cargo Workspace。本地已验证开发环境如下：

- OS: Windows 11 Enterprise (`10.0.26300`)
- Rust / Cargo: `1.100.1`（含 `rustfmt`、`cargo-clippy`）
- Git: `2.56.1.windows.1`
- MSVC / Build Tools: Visual Studio Community 2022、`cmake`、`ninja`（注意：PATH 中暂未检测到 `clang`）

M0 是整套路线图的技术底座与风险验证阶段（Spike）。架构上已确立 **Windows 优先、核心跨平台**、**`gix` + `git CLI` 混合引擎**、**`gpui` + `gpui-component` UI 栈** 等核心决策（详见 `docs/architecture.md`）。

## Goals / Non-Goals

**Goals:**

- 建立严格的 5-crate 单向无环 Cargo Workspace 结构，保证 `simplegit-core`、`simplegit-workspace`、`simplegit-platform` 零 GPUI 依赖且可在无头环境运行全量测试。
- 实现生产可用的 `CliRunner` 原型（UTF-8 参数强制注入、`CREATE_NO_WINDOW`、只读 `--no-optional-locks`、取消、按仓库串行写队列与结构化命令审计日志）。
- 实现基于 `gix` 的只读访问层原型（仓库发现、refs 列举、分页 revwalk、单提交查询），并对真实临时仓库测量耗时基线。
- 跑通 Windows 11 DirectX 11 上的 `gpui` + `gpui-component` 最小桌面应用壳，实测多标签、多窗口、深浅主题、中文/等宽字体、HiDPI 缩放与 Windows 中文 IME 输入，并能在 UI 中读取真实本地仓库展示 `gix` 提交摘要与 `CliRunner` 日志。
- 在 `simplegit-app` 入口预留 `--git-editor-ipc` 参数早返回分发骨架，确保未来 M3 交互式 Rebase 无需改写启动架构。

**Non-Goals:**

- 不实现 M1 的正式提交图自绘泳道、完整 Diff/语法高亮、暂存/提交/推送/分支操作 UI。
- 不实现 M2 的完整 Workspace 持久化管理、`.gitworkspace` 导入导出、文件监听器（`notify`）或行级暂存。
- 不实现 M3 的内置三方冲突解决器、可视化交互式 Rebase、Windows 资源管理器右键菜单写入。
- 不在本阶段做 macOS / Linux 编译验证（仅在 `simplegit-platform` 保留 trait 边界与非 Windows 编译桩）。

## Decisions

### 1. 5-Crate 单向依赖拓扑与 `simplegit-workspace` 早期占位

- **决策**：从 M0 起一次性建立 5 个 crate（`simplegit-platform` ← `simplegit-core` ← `simplegit-workspace` ← `simplegit-ui` ← `simplegit-app`，其中 `simplegit-ui` 与 `simplegit-app` 也可直接依赖下层核心 crate）。`simplegit-workspace` 在 M0 提供可序列化的 `Workspace` / `RepoEntry` / `RepoBadgeSummary` 领域结构体及单元测试。
- **理由**：在 M0 阶段就通过 Cargo 依赖图强制约束架构分层，防止 M1 快速开发时 UI 代码直接耦合 `git` 进程调用或 Win32 API。
- **备选方案**：M0 只建单 crate，后续再拆分。拒绝原因：单 crate 下很容易在 UI 模块混入核心状态逻辑，后期拆 crate 成本高。

### 2. `CliRunner` 同步/异步边界与每仓库写锁策略

- **决策**：`CliRunner` 基于异步任务执行外部 `git.exe`（通过 `tokio::process::Command` 或在独立线程池运行 `std::process::Command` + channel 流式读取 stdout/stderr），支持 `CancellationToken` 终止子进程；在 `CliRunner` 内部维护 `DashMap<PathBuf, Arc<Mutex<()>>>`（或 `RwLock<HashMap<PathBuf, Arc<AsyncMutex<()>>>>`），所有标记为 `CommandMode::Write` 的命令按规范化仓库路径获取写锁后串行执行，`CommandMode::Read` 自动附加 `--no-optional-locks` 并行执行。
- **理由**：
  - Git 对 `.git/index.lock` 和 refs 锁极为敏感，从引擎底层保证按仓库串行写比在每个 UI 按钮手动防重入更可靠。
  - 只读命令附加 `--no-optional-locks`（Git 2.15+ 支持，本地为 2.56.1）可避免刷新操作意外写入 index 缓存并阻塞外部 IDE/CLI。
  - 所有命令强制前置 `-c core.quotepath=false -c i18n.logOutputEncoding=utf-8 -c color.ui=never` 并设置 `GIT_TERMINAL_PROMPT=0`，消除 Windows 中文路径八进制转义和后台进程挂起风险。
- **备选方案**：每个命令自行调用 `std::process::Command`。拒绝原因：无法统一记录命令日志、容易遗漏 `CREATE_NO_WINDOW` 导致闪烁黑框，且缺乏集中写锁保护。

### 3. `gix` 特性裁剪与 `ThreadSafeRepository` 线程模型

- **决策**：在 `simplegit-core` 中仅启用 `gix` 的只读必需特性（禁用 `blocking-network-client` 等网络传输特性以大幅缩短编译时间并避开 OpenSSL/curl Windows 依赖），在 `GixRepo` 中持有 `gix::ThreadSafeRepository`，每次后台读取任务通过 `to_thread_local()` 获取线程局部句柄执行 revwalk 与对象查询。
- **理由**：`gix` 默认 full feature 编译体量庞大且可能拉入不需要的传输/TLS 依赖；SimpleGit 的网络读写全部由 `git.exe` 兜底，裁剪 `gix` features 能把 M0/M1 编译时间与 Windows 依赖复杂度降至最低。`ThreadSafeRepository` 满足 `Send + Sync`，天然适配多线程后台池与 GPUI 跨 Entity 共享。
- **备选方案**：使用 `git2`（libgit2 绑定）。拒绝原因：libgit2 存在 C 依赖、Windows 长路径/SSH/现代 Git 特性（如 reftable/SHA-256/partial clone）支持滞后，且方案已明确采用纯 Rust `gix` + `git CLI`。

### 4. `gpui` + `gpui-component` 版本绑定与适配薄层

- **决策**：优先采用 crates.io 上互相兼容的最新稳定 `gpui-component` 及其锁定的 `gpui` 版本（若 crates.io 发布版在 Windows 11 / Rust `1.100.1` 下存在编译或 IME 缺陷，再回退到经验证的 git revision 并在 `Cargo.lock` 锁死）；在 `simplegit-ui` 中通过 `ui_kit` 模块集中导出与封装 `gpui-component` 常用组件及应用主题初始化。
- **理由**：`gpui` 与 `gpui-component` 仍在快速演进，集中封装能将未来升级破坏面局限在单一模块内。
- **备选方案**：直接依赖裸 `gpui` 全部自绘。拒绝原因：已在前期架构评审中否决，通用桌面控件工程量过大。

### 5. `simplegit-app` 入口早分发设计

- **决策**：`main()` 首先解析极轻量命令行参数：若检测到 `--git-editor-ipc`（预留给 M3 交互式 Rebase），立即走无 GUI 的 CLI 占位分支并返回，绝不初始化 GPUI 应用和渲染上下文；否则解析可选的初始仓库路径并启动 GPUI 主窗口。
- **理由**：确保后续 M3 接入 `GIT_SEQUENCE_EDITOR` 自回调时辅助进程毫秒级启动且零窗口闪烁。

### 6. 平台路径规范化与 `PlatformServices` Trait

- **决策**：`simplegit-platform` 定义 `PlatformServices` trait，Windows 实现使用 `directories::ProjectDirs` 定位 `%APPDATA%\SimpleGit` / `%LOCALAPPDATA%\SimpleGit`，`configure_background_command` 通过 `std::os::windows::process::CommandExt::creation_flags(0x08000000)` 注入 `CREATE_NO_WINDOW`，`normalize_repo_path` 剥离 Windows canonicalize 产生的 `\\?\` 扩展前缀（保留普通短路径可读性）并统一大小写键用于写锁与注册表索引。
- **理由**：`std::fs::canonicalize` 在 Windows 上会返回 `\\?\D:\...` 前缀，直接传给 `git.exe` 或显示在 UI 中都会造成兼容与体验问题。

## Risks / Trade-offs

- **[Risk] `gpui` / `gpui-component` 在 Windows + Rust `1.100.1` 下可能遇到传递依赖编译问题（例如缺少 `clang` / `libclang` 或 Windows SDK 组件）** → Mitigation：在任务早期优先运行空壳 `cargo check -p simplegit-app`，一旦发现缺失系统工具或 crate 版本冲突，第一时间切换兼容版本/feature 或记录明确的环境安装步骤，不把问题拖到业务代码编写之后。
- **[Risk] `gpui-component` 在 Windows 11 中文 IME（微软拼音/搜狗）或 HiDPI 缩放下存在候选框偏移或字体回退异常** → Mitigation：M0 验收清单包含明确的手动交互冒烟测试（在验证壳中提供专门的 IME 输入验证区与中英+等宽混排展示区），把实测现象与所需配置（如字体回退链设置）记录在 `docs/` 中供 M1 复用。
- **[Risk] `gix` revwalk 默认排序与 `git log` 拓扑/日期顺序存在细微差异** → Mitigation：M0 阶段用真实多分支合并临时仓库编写对比测试，明确配置 `gix` revwalk 排序策略（`ByCommitTime` / 拓扑顺序）并记录分页续拉（cursor/offset）契约。
- **[Risk] Windows `git.exe` 并发读/写测试触发杀毒软件瞬时文件锁导致偶发 flaky** → Mitigation：集成测试全部在独立 `tempfile::TempDir` 下运行，并在 `CliRunner` 错误类型中保留完整 `stdout` / `stderr` / `exit_code` 便于定位。

## Open Questions

- 当前 crates.io 上最新的 `gpui-component` 与 `gpui` 组合在 Rust `1.100.1` + Windows 11 DX11 下的确切可编译版本号（将在 M0 Task 1 依赖拉取时实测锁定并写入 `Cargo.lock`）。
- Windows 下 GPUI 默认字体回退对微软雅黑 + 等宽代码字体（Cascadia Mono / Consolas / JetBrains Mono）的混排效果是否需要显式配置 font fallback 列表（将在 M0 UI 冒烟验证中确认）。
