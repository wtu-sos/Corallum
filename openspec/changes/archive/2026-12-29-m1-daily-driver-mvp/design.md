## Context

M0（`2026-12-29-m0-foundation-spike`）已完成并归档，奠定了以下已验证基线：

- 5-crate 无环 Cargo Workspace（`simplegit-platform`、`simplegit-core`、`simplegit-workspace`、`simplegit-ui`、`simplegit-app`），非 UI crate 零 `gpui` 依赖。
- 锁定版本：`gpui-kit 1.2.0`（重导出 `gpui 0.3.0`、`gpui-base 1.2.0`、`gpui-component 1.2.0`、`gpui-kit-assets 1.2.0`）、`gix 0.91.0`（`features = ["sha1", "parallel"]`）、`directories 6.0.0`。
- 本地环境为 Windows 11 + Rust `1.100.1` + MSVC 2022 + Git `2.56.1`（PATH 中无 `clang`/`libclang`）。
- 已通过真实临时仓库验证 `CliRunner`（UTF-8、`CREATE_NO_WINDOW`、`--no-optional-locks`、按仓库 FIFO 写锁、取消与 `taskkill /T /F`、`CommandRecord` 审计）与 `GixRepo`（仓库/worktree 发现、HEAD/refs、分页 revwalk、`get_commit`）。

M1 需要在此底座上交付**个人日常主力可用的 Git 桌面客户端 MVP**，同时确保全部核心数据结构和 UI 状态模型可无缝承接 M2（完整命名 Workspace、`.gitworkspace`、行/hunk 级暂存、合并/变基/重置与外部合并工具）。

## Goals / Non-Goals

**Goals:**

- **单仓库完整日常闭环**：打开 / Init / Clone（进度+取消）→ 提交图自绘泳道与分页浏览 → 查看任意提交详情与 Diff（Unified / Split、`syntect` 语法高亮、词级高亮、大文件保护）→ 工作区状态分类查看与文件级 Stage / Unstage / Discard → Commit & Amend（含历史消息复用）→ 本地/远端分支、Tag、Stash 基础 CRUD → Fetch / Pull / Push 远端同步 → 底部可折叠命令日志抽屉 → 资源管理器定位与外部终端打开。
- **多仓库基础能力**：Repository Manager / Recent 列表持久化（`state.json`，搜索/Pin/排序/清理失效路径）、多标签独立 `RepoView`、多窗口通过 `RepoRegistry` 共享底层 `RepoEntity`、按 `RefreshScope` 精准局部刷新。
- **低噪声文件监听**：为当前激活仓库实现双通道 `notify` 监听（`.git` 元数据精确低延迟 + 工作区构建目录预过滤 + 失焦合并刷新）。
- **面向 M2 的干净接缝**：`FileDiff` 保留精确原始行尾字节、`state.json` 保留 Workspace 扩展位、`RepoEntity` 隔离刷新域与生成号（generation），避免 M2 重构。

**Non-Goals:**

- 不实现 M2 的命名 Workspace 管理 UI、左侧 Repositories 多仓库徽标面板、`.gitworkspace` 导入导出、全局命令面板（`Ctrl+P`）或后台非激活仓库轮询调度器（仅保留 `Workspace` 数据模型与 `state.json` 兼容结构）。
- 不实现 M2 的行级 / Hunk 级暂存（M1 仅做文件级 Stage / Unstage / Discard，但 Diff 模型预先保存完整原始行与行尾）。
- 不实现 M2 的 Merge / Rebase / Cherry-pick / Revert / Reset / Reflog、外部 Merge Tool 集成、文件历史（`--follow`）、Blame、提交搜索过滤、子模块/补丁/Archive 或 i18n 框架。
- 不实现 M3 的内置三方冲突解决器、可视化交互式 Rebase、Workspace 总览仪表盘、批量 Fetch/Pull、跨仓库 grep 或资源管理器右键菜单。

## Decisions

### 1. Diff 渲染策略：核心自研解析 + `gpui-component` 虚拟化 `Diff` 组件 + `syntect`

- **决策**：
  - `simplegit-core::diff` 独立实现无 UI 依赖的统一 Diff 获取与解析层（`FileDiff` / `DiffHunk` / `DiffLine` / `CommitFileChange`），负责调用 `git diff` / `git show`、识别二进制文件、执行超大文件截断保护（默认单文件 > 2 MB 或 > 20,000 行返回截断标志并允许显式强制加载）、保留精确行尾（`\r\n` / `\n` / 无尾换行）以及为未追踪文件构造合成 added unified patch。
  - `simplegit-ui` 通过 `gpui-kit` 开启 `syntect` 特性，将核心层产出的 unified patch 交给 `gpui_kit::component::diff::Diff`（`DiffState`）渲染，直接获得虚拟滚动、`DiffMode::Unified` / `DiffMode::Split`（Side-by-Side）切换、~200 种语言纯 Rust 语法高亮与 `DiffInlineUnit` 行内词级差异高亮。
- **理由**：
  - 经查本地缓存的 `gpui-component 1.2.0` 源码，其内置 `diff` 模块已提供虚拟化 Unified/Split 渲染、词级差异、行选择与复制能力；`syntect` 为纯 Rust 实现，不依赖 `clang`/`libclang`（本机 PATH 未安装 `clang`），比直接拉入 30 个 C 语法 `tree-sitter-*` crate 构建更稳、更快。
  - 同时把权威解析模型留在 `simplegit-core::diff`，M2 实现行/hunk 级 patch 合成与 `git apply --cached --unidiff-zero` 时无需受限于 `gpui-component` 内部类型。
- **备选方案**：完全手工自绘 Diff 视图或 M1 即引入 `tree-sitter`。拒绝原因：手写 Split 同步滚动 + 词级差异 + 虚拟化工作量巨大且易出排版 Bug；`tree-sitter` 可在后续按需引入。

### 2. 提交图布局引擎与 GPUI 自绘策略

- **决策**：
  - 在 `simplegit-core::graph` 中实现纯 Rust、无 UI 依赖的增量泳道布局引擎 `GraphLayoutEngine`（详见 `docs/technical-deep-dives.md` 第 1 节）：维护 `active_lanes: Vec<Option<String>>` 与 8 色语义调色板索引，每追加一批 `CommitSummary` 增量生成对应 `GraphRow { commit_idx, node_col, node_color, edges, max_col }`，供虚拟列表 `O(1)` 按行索引读取。
  - 在 `simplegit-core::gix_repo` 中扩展 `revwalk_page` 支持 `WalkScope::AllRefs`（收集所有本地分支、远端追踪分支与剥离后的 Tag 作为 tips，默认）与 `WalkScope::HeadOnly`，并保留顺序分页稳定性；同时返回 `RefBadgeMap: HashMap<String, Vec<RefBadge>>`（按 commit OID 聚合 HEAD、本地分支、远端分支、Tag 徽标）。
  - 在 `simplegit-ui` 中基于 `gpui-component` 的 `v_virtual_list` + 每行左侧固定/自适应宽度的 GPUI `canvas`（`PathBuilder` 绘制抗锯齿圆角折线/三次贝塞尔曲线、实心普通节点、空心环合并节点、双环 HEAD 节点）渲染提交图；工作区存在未提交变更时，在列表第 0 行插入虚拟“工作区变更（Working Tree）”行，点击直接切换/定位工作区变更视图；滚动接近底部时自动触发下一页增量加载。
- **理由**：布局计算与渲染彻底分离，既可用单元测试覆盖分叉、合流、章鱼合并（3+ 父节点）、多根历史（orphan branch）等复杂图拓扑，又能让 GPUI 每帧仅绘制视口内约 30–50 行，满足 5 万+ 提交仓库 60fps 流畅滚动。
- **备选方案**：调用 `git log --graph` 渲染 ASCII 字符。拒绝原因：视觉与交互体验远逊于 Fork/Git Extensions，且无法支持平滑曲线与清晰彩色泳道。

### 3. `RepoRegistry`、`RepoEntity` 与 `RefreshScope` 并发模型

- **决策**：
  - 在 `simplegit-ui` 中定义全局 `AppState`（GPUI `Global`），持有 `PlatformServices`、`Arc<CliRunner>`、`RecentReposStore` 与 `RepoRegistry(HashMap<String, WeakEntity<RepoEntity>>)`（Key 为 `PlatformServices::repo_path_key`）。
  - 每个打开的仓库在进程内仅存在一个 `RepoEntity`（缓存 `Arc<GixRepo>`、`HeadInfo`、`RefListing`、`RefBadgeMap`、`WorkingTreeStatus`、已加载的 `CommitSummary` 与 `GraphRow`、`Vec<StashEntry>`、以及防乱序回写的 `generation` 计数器）。
  - 所有 Git 写操作或外部监听事件触发 `RepoEntity::refresh(scope: RefreshScope, cx)`，其中 `RefreshScope` 为位标志组合（`STATUS | REFS | GRAPH | STASH`）：
    - 工作区文件改动 → `STATUS`
    - 文件级 Stage / Unstage / Discard → `STATUS`
    - Commit / Amend → `STATUS | REFS | GRAPH`
    - Branch / Tag CRUD → `REFS | GRAPH`
    - Stash push / apply / pop / drop → `STATUS | STASH`
    - Fetch / Pull / Push → `REFS | GRAPH | STATUS`
  - 每个 Tab 拥有独立的 `RepoView` Entity，仅持有对 `Entity<RepoEntity>` 的引用和自身 UI 态（当前视图模式 Graph/Changes、选中提交 OID、选中文件路径、Diff 模式 Unified/Split、commit message 草稿与 amend 勾选态、侧边栏折叠态）。跨窗口打开同一仓库时共享同一 `RepoEntity`，操作结果在所有窗口实时同步，而各 Tab 选中与草稿互不干扰。
- **理由**：契合 `docs/architecture.md` 的 Entity Graph 设计，天然支持多窗口一致性与增量刷新，同时为 M2 的多仓库 `WorkspaceEntity` 复用 `RepoRegistry` 铺平道路。

### 4. `CliRunner` 流式进度与非仓库工作目录扩展

- **决策**：
  - 为 `CliRequest` 增加 `working_dir` 概念（兼容现有 `repo_path`，对 `clone`/`init` 这类仓库尚不存在的命令使用父目录作为进程 `current_dir` 且不进入基于缺失路径的仓库锁，或者按目标规范化路径加写锁避免重复克隆到同一目录）。
  - 增加 `CliRunner::run_with_progress(request, token, on_progress)`：读取子进程 stderr 时按 `\r` / `\n` 增量切分并解析 Git `--progress` 阶段与百分比（如 `Receiving objects: 42% (120/285)`、`Resolving deltas: 80%`），通过回调推给 UI 进度条，同时继续完整收集 stderr 供错误诊断与 `CommandRecord` 审计。
- **理由**：`git clone` / `fetch` / `push` 在大仓库下耗时数十秒，流式进度与可取消是日常主力客户端的硬需求，且保持向后兼容 M0 全部 `run` / `run_cancellable` 签名与测试。

### 5. 工作区状态权威解析与文件级操作安全边界

- **决策**：
  - 状态统一解析 `git status --porcelain=v2 -z -uall --branch`（通过 `CliRunner` `Read` 模式执行）：
    - 解析 `# branch.head`、`# branch.oid`、`# branch.upstream`、`# branch.ab +A -B`（ahead/behind）。
    - 解析 `1`（普通变更）、`2`（重命名/复制，含两段 NUL 分隔路径）、`u`（未合并冲突，含 XY 冲突码）、`?`（未追踪文件）。
    - 将每个文件拆分为清晰的 `staged` / `unstaged` / `untracked` / `conflicted` 分区列表（同一文件可同时有 staged 与 unstaged 变更，如 `MM`）。
  - 文件级操作：
    - Stage：`git add -- <paths>`
    - Unstage：`git reset HEAD -- <paths>`（若处于 unborn HEAD 空仓库，自动降级为 `git rm --cached -- <paths>`！）
    - Discard：对已追踪文件执行 `git checkout -- <paths>`（或 `git restore --worktree -- <paths>`）；对未追踪文件经二次确认后安全删除文件/目录（限制路径必须在 `work_dir` 内防越界）；UI 层对 Discard 提供显式确认弹窗防误删。
    - Commit：`git commit -F -`（通过 stdin 传入 commit message，彻底规避 Windows 命令行引号、换行与长度限制！）；Amend：`git commit --amend -F -`（Amend 模式下自动预填 `HEAD` 完整提交信息）。
- **理由**：`porcelain=v2 -z` 机器可读、无引号转义歧义、自带 ahead/behind；通过 stdin 传 commit message（需给 `CliRunner` 支持可选 `stdin_data: Option<Vec<u8>>`）彻底消除多行/含特殊符号提交信息在 Windows 下的转义隐患。

### 6. 双通道激活仓库监听器（`simplegit-workspace::watcher`）

- **决策**：
  - 在 `simplegit-workspace` 中引入 `notify`（`9.0.x`）实现 `RepoWatcher`：
    - **通道 1（Git 元数据）**：非递归监听 `<gitdir>`（含 `HEAD`、`index`、`packed-refs`、`MERGE_HEAD`、`REBASE_HEAD`、`CHERRY_PICK_HEAD`）并递归监听 `<gitdir>/refs/`，显式过滤 `index.lock`、`objects/`、`logs/`，100ms 防抖，触发 `RefreshScope::REFS | GRAPH | STATUS | STASH`。
    - **通道 2（工作区）**：递归监听 `work_dir`，事件进入防抖队列前按快速路径前缀过滤 `.git/`、`target/`、`node_modules/`、`Binaries/`、`Intermediate/`、`Saved/`、`DerivedDataCache/`、`dist/`、`build/`，500ms 防抖，触发 `RefreshScope::STATUS`。
  - 仅当前激活仓库持有活跃 `RepoWatcher`（切换激活 Tab 时平滑切换监听器，最多 1 个常驻 watcher，满足 M1 最小资源占用；M2 再扩展至激活+Pin ≤ 8 个）。
  - 窗口失焦期间，`RepoView`/主窗口将收到的监听事件合并为 `pending_refresh: RefreshScope`，待窗口重新激活时一次性触发刷新。
- **理由**：直接落实 `docs/technical-deep-dives.md` 第 5 节的防事件风暴策略，保证外部终端执行 Git 命令 200ms 内可见，同时避免编译产物刷爆主线程。

### 7. 原生目录选择与外部打开（`simplegit-platform` + GPUI）

- **决策**：
  - 目录选择弹窗直接使用 `gpui` 原生 `cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, ... })`（Windows 下调用原生文件对话框），同时保留文本框直接粘贴路径。
  - 在 `simplegit-platform::PlatformServices` 增加 `reveal_in_file_manager(&self, path: &Path)`（Windows：文件调用 `explorer.exe /select,<path>`，目录调用 `explorer.exe <path>`）与 `open_in_terminal(&self, dir: &Path)`（Windows：按优先级探测 `wt.exe` Windows Terminal → `pwsh.exe` PowerShell 7 → `powershell.exe` Windows PowerShell，并在目标目录启动，不附加 `CREATE_NO_WINDOW`）。

### 8. `state.json` 持久化格式（向 M2 兼容）

- **决策**：在 `%APPDATA%\SimpleGit\state.json` 中使用带 `schema_version: 1` 的 JSON 结构，原子写回（先写临时文件再 rename）：
  - `recent_repos: Vec<RecentRepoEntry>`（`path`、`alias`、`pinned`、`last_opened`）
  - `commit_message_history: HashMap<String, Vec<String>>`（按规范化仓库键保留最近 20 条提交信息）
  - `open_tabs: Vec<PathBuf>` 与 `theme_mode: Option<String>`（启动恢复上次主题与标签，文件缺失或损坏时回退默认状态不阻塞启动）

## Risks / Trade-offs

- **[Risk] `gpui-kit` 开启 `syntect` 特性后首次增量编译时间与二进制体积上升** → Mitigation：在任务早期优先验证 `gpui-kit` 开启 `syntect` 后的编译与链接时间；`syntect` 为纯 Rust，无 C 编译器风险，且 M1 即可提供 ~200 种语言高亮。
- **[Risk] `GixRepo` 分页 revwalk 在 M0 采用 `skip(offset)` 游标，在 5 万+ 提交仓库翻到深页时会线性变慢** → Mitigation：首页（前 500 条）直接遍历无 skip 仍保持 `< 100ms`；M1 将 revwalk 改为按批在后台单次持久迭代器或缓存已遍历 OID 列表（例如 `RevwalkSession` 或一次性后台流式分批推送 500 → 1000 条），消除深页重复遍历开销，并在测试中增加大历史（5000+ 提交）首批与续批耗时基准验证。
- **[Risk] `git commit` / `push` / `fetch` 在缺失上游分支、认证失败或未配置 `user.name`/`user.email` 时报错信息复杂** → Mitigation：`CliRunner` 保留完整 `stderr` 并在 UI 通过 Toast / 内联错误条清晰展示原始 Git 诊断信息，同时提供“在命令日志中查看”快捷入口；对未设上游的首次 `push` 明确提示并支持 `--set-upstream`（`-u`）。
- **[Risk] `notify` 在 Windows 上监视大型工作区可能遇到 `ReadDirectoryChangesW` 缓冲区溢出或偶发丢事件** → Mitigation：收到 `notify` 的 `Rescan` / 错误事件时自动降级触发一次 `RefreshScope::STATUS`，并在界面工具栏保留显式“刷新”按钮与快捷键（`F5`）兜底。
- **[Risk] `Discard` 丢弃工作区变更或强制删除分支属于破坏性操作** → Mitigation：所有不可逆写操作（Discard 文件、Drop Stash、强制删除分支 `-D`、删除 Tag）必须在 UI 层经过明确二次确认弹窗（`gpui-component` Dialog / AlertDialog），且未追踪文件删除在核心层强制校验目标路径位于仓库 `work_dir` 内。

## Open Questions

- 5 万+ 提交仓库上 `GixRepo` `Sorting::DateOrder` 在无 `.git/objects/info/commit-graph` 文件时的首帧耗时（按 `gix` 文档，`DateOrder` 在无 commit-graph 时需先探索可见图谱，而 `ByCommitTime(NewestFirst)` 可流式立即产出首条提交）。M1 实施时将在真实 5000+ 提交测试仓库上实测 `DateOrder` vs `ByCommitTime(NewestFirst)`，若 `DateOrder` 在无 commit-graph 仓库上首帧超出 100ms 目标，则在 M1 采用带拓扑修正的流式策略或优先在有 commit-graph 时走 `DateOrder`、否则走 `ByCommitTime(NewestFirst)`。
