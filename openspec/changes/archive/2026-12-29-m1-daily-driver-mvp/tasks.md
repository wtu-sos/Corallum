## 1. 依赖配置与平台外部能力（simplegit-platform）

- [x] 1.1 在根 `Cargo.toml` 为 `gpui-kit` 开启 `syntect` 特性，引入 `notify` 工作区依赖并接入 `simplegit-workspace`（同步接通 `simplegit-workspace` 对 `simplegit-core`/`simplegit-platform` 的依赖），跑通 `cargo check --workspace` 验证 Windows 11 编译无误
- [x] 1.2 在 `simplegit-platform::PlatformServices` 中新增 `reveal_in_file_manager`、`detect_terminal`、`open_in_terminal`（Windows 实现 Explorer 文件选中/目录打开，按 `wt.exe` → `pwsh.exe` → `powershell.exe` 优先级探测并可见启动终端；非 Windows 提供基础实现桩），并编写单元测试

## 2. CliRunner 与 GixRepo 引擎增强（simplegit-core）

- [x] 2.1 扩展 `CliRequest` / `CliRunner` 支持可选 `stdin_data` 管道输入、面向尚未存在仓库目录的外部工作目录执行（支撑 `init`/`clone`）以及 `run_with_progress` 流式解析 stderr `--progress` 阶段与百分比，并编写真实临时仓库集成测试
- [x] 2.2 扩展 `GixRepo` 支持 `WalkScope::AllRefs` / `WalkScope::HeadOnly` 多 tip 分页遍历（避免深页重复扫描前缀）与 `ref_badge_map`（按 commit OID 聚合 HEAD/本地分支/远端分支/Tag 徽标），编写集成测试并实测大历史（5000+ 提交）首帧与续页耗时

## 3. 提交图增量泳道布局引擎（simplegit-core::graph）

- [x] 3.1 实现无 UI 依赖的 `GraphLayoutEngine`、`GraphRow`、`GraphEdge`（支持线性提交、分支分叉与合流、2-parent 合并、3+ parent 章鱼合并、多根/orphan 分支与跨批次增量续算，提供 `O(1)` 行索引访问）
- [x] 3.2 编写 `simplegit-core::graph` 单元测试，覆盖分叉合流、章鱼合并、orphan 分支及分批喂入与整批喂入输出完全一致

## 4. 工作区状态、Diff 解析与日常 Git 写操作（simplegit-core）

- [x] 4.1 实现 `simplegit-core::status`：通过 `CliRunner`（`Read` 模式）解析 `git status --porcelain=v2 -z -uall --branch` 为 `WorkingTreeStatus`（分支/上游/ahead/behind 及 `staged`/`unstaged`/`untracked`/`conflicted` 分区，保留 UTF-8 与重命名路径），编写集成测试
- [x] 4.2 实现 `simplegit-core::diff`：获取并解析未暂存、已暂存（`--cached`）、未追踪文件（合成 added patch）与任意提交（含 root commit 与 merge commit）Unified Diff 及变更文件统计，保留精确原始行尾（CRLF/LF/无尾换行）、识别二进制文件并实现 2MB / 20,000 行截断保护与强制全量加载开关，编写单元与集成测试
- [x] 4.3 实现 `simplegit-core::ops` 工作区与提交操作：`stage_files`、`unstage_files`（unborn HEAD 自动降级 `git rm --cached`）、`stage_all`、`unstage_all`、`discard_files`（未追踪文件强制校验路径在 `work_dir` 内）、`commit` / `commit_amend`（`git commit -F -` 经 stdin 传入多行 UTF-8 信息），编写集成测试
- [x] 4.4 实现 `simplegit-core::ops` 仓库与协同操作：`init_repo`、`clone_repo`（流式进度与取消）、Branch CRUD（create/checkout/rename/delete `-d`/`-D`）、Tag CRUD（轻量/附注创建与删除）、Stash（list/push/apply/pop/drop）及 Remote（list/fetch/pull/push 含 `-u`），编写基于本地 bare remote 临时仓库的端到端集成测试

## 5. Recent 仓库持久化与双通道文件监听（simplegit-workspace）

- [x] 5.1 实现 `RecentReposStore` 与 `AppPersistedState`（原子写入 `<config_dir>/state.json`，保存 recent repos、Pin、别名、每仓库最近提交信息历史、上次主题与打开标签；支持搜索、Pin、排序、失效路径清理及损坏 JSON 容错回退），编写单元测试
- [x] 5.2 实现基于 `notify` 的双通道 `RepoWatcher`：通道 1 解析真实 `gitdir`（兼容标准仓库与 linked worktree）低延迟监听元数据（100ms 防抖，忽略 `index.lock`/`objects/`/`logs/`）；通道 2 递归监听工作区（500ms 防抖，预过滤 `.git/`/`target/`/`node_modules/`/`Binaries/`/`Intermediate/` 等），编写临时仓库集成测试验证外部 `git commit` 响应与构建目录过滤

## 6. 全局应用状态、RepoRegistry 与工作台框架（simplegit-ui）

- [x] 6.1 在 `simplegit-ui` 中建立全局 `AppState`（`PlatformServices`、`CliRunner`、`RecentReposStore`、`RepoRegistry`）、跨窗口共享的 `RepoEntity`（按 `RefreshScope` 增量异步刷新 + generation 号防过期结果乱序覆盖）与可折叠底部 `CommandLogDrawer`（倒序记录、一键复制命令、仅看错误过滤）
- [x] 6.2 升级主窗口顶栏与标签系统：Repository Manager 首页入口、多仓库标签页（独立 `RepoView` 状态）、“在新窗口打开”共享 `RepoEntity`、顶部工具栏（Fetch/Pull/Push/Refresh、在资源管理器显示、打开终端、主题切换、新窗口）
- [x] 6.3 实现 Repository Manager / Recent 首页：支持 `App::prompt_for_paths` 原生目录选择与路径输入打开仓库、Init 新仓库、带实时进度与取消按钮的 Clone 弹窗，以及 Recent 列表模糊搜索、Pin 固定、排序与失效路径清理

## 7. 三栏 RepoView 核心视图（simplegit-ui）

- [x] 7.1 基于 `gpui-component` 可调分栏搭建三栏 `RepoView` 并实现左侧仓库导航栏：分组展示 Local Branches（高亮 HEAD）、Remote Branches、Tags、Stashes、Remotes，提供分支/Tag/Stash 创建、切换、重命名、删除、应用/弹出/丢弃操作（破坏性操作带二次确认弹窗）
- [x] 7.2 实现中间自绘提交图视图（`CommitGraphCanvas` + `v_virtual_list`）：绘制抗锯齿泳道连线、普通/合并/HEAD 节点、Ref 徽标、工作区脏状态虚拟首行、点击选中联动右侧审查器以及触底增量分页加载
- [x] 7.3 实现中间工作区变更视图（Graph / Changes 双模式切换）：Staged / Unstaged / Untracked 分区列表、文件级 Stage / Unstage / Discard（带确认弹窗）、Commit / Amend 输入区（Amend 自动预填 HEAD 信息、支持最近提交信息历史快速复用）
- [x] 7.4 实现右侧提交详情与 Diff 审查器（`InspectorPane`）：展示提交完整信息/父节点/变更文件列表，集成 `gpui-component` 虚拟化 `Diff` 组件（`syntect` 语法高亮、`Unified` / `Split` 双栏切换、行内词级高亮、二进制与大文件截断提示及“加载完整 Diff”按钮）
- [x] 7.5 接入激活仓库单 `RepoWatcher` 与窗口失焦刷新合并逻辑（切换激活标签平滑切换监听，窗口失焦期间合并 `RefreshScope` 并在窗口重新激活时一次性刷新）

## 8. 全面校验与 Windows 11 日常工作流验收

- [x] 8.1 运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets`、`cargo test --workspace` 并确认全部通过、零警告
- [x] 8.2 通过 `cargo tree` 验证 `simplegit-platform`、`simplegit-core`、`simplegit-workspace` 零 `gpui` / `gpui-component` 依赖，并回归验证 `simplegit.exe --git-editor-ipc` 无头早分发契约
- [x] 8.3 在 Windows 11 上启动 `simplegit.exe` 走通端到端日常主力闭环（多标签打开仓库 → 自绘提交图与 Unified/Split Diff 浏览 → 外部修改代码触发 watcher 自动刷新 → 暂存 → Commit & Amend → 分支创建/切换 → 与本地 bare remote Push/Fetch → 命令日志抽屉检查 → 多窗口共享状态验证），将实测记录保存至 `docs/m1-verification-notes.md`
