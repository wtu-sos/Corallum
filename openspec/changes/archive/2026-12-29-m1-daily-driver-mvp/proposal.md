## Why

M0 已验证 Windows 11 上 `gpui-kit`（`gpui 0.3.0` + `gpui-component 1.2.0`）DX11 渲染、多标签/多窗口、深浅主题以及 `gix` + `CliRunner` 混合引擎的可行性，但当前应用仅是一个只读验证壳，无法满足日常开发中的 Git 工作流。M1 的目标是把 SimpleGit 推进到**个人日常主力可用（Daily Driver MVP）**水平，完整打通浏览提交图、审查 Diff、暂存提交、分支/Stash/远端同步以及多仓库多标签切换，同时为 M2 的完整 Workspace、行级暂存与进阶 Git 能力预留干净的架构接缝。

## What Changes

- **核心 Git 操作与数据层（`simplegit-core`）**：
  - 扩展 `CliRunner` 支持流式 stderr 进度回调（用于 `clone`/`fetch`/`push --progress`）与非仓库工作目录执行（用于 `init`/`clone`）。
  - 扩展 `GixRepo` 支持多 tip（全部分支/Tag）分页 revwalk 与引用反查映射，供提交图渲染徽标。
  - 新增纯 Rust 增量提交图泳道布局引擎（`graph` 模块），生成支持虚拟列表 `O(1)` 访问的 `GraphRow`（节点列、颜色、直通/分叉/合流/章鱼合并边）。
  - 新增结构化工作区状态解析器（`git status --porcelain=v2 -z -uall --branch`，区分 Staged / Unstaged / Untracked / Renamed / Conflicted 及 ahead/behind）与文件级暂存、取消暂存、丢弃、Commit/Amend 写操作封装。
  - 新增 Diff 服务与解析器（支持未暂存、已暂存、未追踪文件与任意提交 Diff、提交变更文件统计、二进制识别及超大文件截断保护，同时保留精确原始行尾以供 M2 行/hunk 级暂存复用）。
  - 新增分支（创建/切换/删除/重命名/设上游）、Tag（创建/删除）、Stash（保存/应用/弹出/删除）与远端（Fetch/Pull/Push、Clone/Init）操作封装。
- **多仓库基础与双通道监听（`simplegit-workspace` & `simplegit-platform`）**：
  - 在 `simplegit-workspace` 中实现 `RecentReposStore` 持久化（`%APPDATA%\SimpleGit\state.json`，含搜索、Pin、排序、失效路径清理及最近提交信息历史）。
  - 在 `simplegit-workspace` 中实现面向激活仓库的双通道 `notify` 文件监听器（精确监听 `.git` 元数据 + 过滤高频构建目录的工作区监听，窗口失焦自动合并刷新）。
  - 在 `simplegit-platform` 中扩展 `PlatformServices`：`reveal_in_file_manager` 与 `open_in_terminal`（Windows 自动探测 Windows Terminal / PowerShell / Git Bash）。
- **日常主力桌面 UI（`simplegit-ui` & `simplegit-app`）**：
  - 将 M0 冒烟验证壳升级为完整的三栏可调桌面工作台（左侧导航栏、中间提交图 / 工作区变更双模式视图、右侧提交详情与 Diff 审查器、底部可折叠命令日志抽屉）。
  - 实现自绘 GPUI 提交图画布（`CommitGraphCanvas`，抗锯齿曲线/折线、合并节点、HEAD 与工作区虚拟行、分支/Tag 徽标、触底增量分页）。
  - 集成 `gpui-component` 虚拟化 `Diff` 视图（启用 `syntect` 纯 Rust 语法高亮，支持 Unified / Split 双栏切换与行内词级高亮）。
  - 实现 Repository Manager / Recent 首页（支持打开、Init、带进度与取消的 Clone）、多标签独立 `RepoView`、以及跨 Tab / 跨 Window 共享底层 `RepoEntity` 的 `RepoRegistry` 与按 `RefreshScope` 精准增量刷新。

## Capabilities

### New Capabilities

- `commit-graph-and-layout`: 纯 Rust 增量提交图泳道布局算法（`simplegit-core::graph`）与 GPUI 虚拟化自绘提交图视图（泳道连线、提交节点、Ref 徽标、工作区虚拟行与触底分页加载）。
- `working-tree-and-commits`: 结构化 `porcelain=v2` 工作区状态模型、文件级 Stage / Unstage / Discard、Commit 与 Amend 操作（含提交信息历史），以及工作区变更管理界面。
- `diff-viewer-and-inspector`: 统一 Diff 获取与解析模型（支持工作区/暂存区/未追踪文件/提交对比、二进制与大文件截断保护）以及支持 Unified/Split 切换、`syntect` 语法高亮和行内词级差异的提交详情与 Diff 审查面板。
- `branches-tags-stashes-remotes`: 分支、Tag、Stash 的完整基础 CRUD 及远端 Fetch / Pull / Push 同步能力与左侧仓库导航栏交互。
- `repo-lifecycle-and-recent`: 仓库打开 / Init / 带进度取消的 Clone、Recent Repositories 持久化管理、跨窗口共享的 `RepoRegistry`/`RepoEntity` 状态模型，以及资源管理器定位与外部终端打开能力。
- `repo-fs-watcher`: 激活仓库的双通道 `notify` 文件系统监听（`.git` 元数据精确低延迟通道 + 忽略构建产物风暴的工作区防抖通道 + 窗口失焦合并刷新）。

### Modified Capabilities

- `git-cli-runner`: 新增流式 stderr 进度回调（支撑 `clone`/`fetch`/`push --progress`）以及面向尚未初始化/克隆目标目录的外部工作目录执行模式。
- `gix-read-engine`: 扩展分页 revwalk 支持全引用多 tip 遍历（`AllRefs` / `HeadOnly`）与按提交 OID 聚合的引用徽标索引，支撑提交图渲染。
- `gpui-windows-shell`: 将 M0 冒烟验证壳演进为 M1 三栏日常主力桌面工作台（Repository Manager 首页、多标签 `RepoView`、可折叠命令日志抽屉、主题切换与多窗口共享 `RepoEntity`），同时保持 `--git-editor-ipc` 无头早分发契约不变。

## Impact

- **受影响 Crate**：`simplegit-platform`、`simplegit-core`、`simplegit-workspace`、`simplegit-ui`、`simplegit-app` 全部 5 个 crate；保持 `simplegit-platform` / `simplegit-core` / `simplegit-workspace` 零 `gpui` 依赖红线不变。
- **新增 / 调整依赖**：
  - `gpui-kit` 开启 `syntect` 特性以提供纯 Rust 200+ 语言语法高亮（无需本机安装 `clang`/`libclang`）。
  - `simplegit-workspace` 引入 `notify`（已在本地 Cargo 缓存中存在 `9.0.x`）并启用对 `simplegit-core`、`simplegit-platform` 的实际依赖。
  - 原生目录选择直接复用 `gpui` 内置的 `App::prompt_for_paths`（`PathPromptOptions`），无需新增 `rfd` 等第三方对话框依赖，同时保留文本路径输入 fallback。
- **本地状态持久化**：首次在 `%APPDATA%\SimpleGit\state.json` 读写 Recent 仓库列表、固定状态、最近提交信息历史及上次打开标签页（兼容空目录与损坏 JSON 容错恢复）。
- **向 M2 的平滑衔接**：M1 的 `FileDiff` 保留精确原始行尾字节、`state.json` 与 `Workspace` 模型预留分组字段、`RepoEntity` 采用 `RefreshScope` 掩码，M2 实现 Workspace 管理、行/hunk 级暂存与进阶 Git 操作时无需重构 M1 地基。
