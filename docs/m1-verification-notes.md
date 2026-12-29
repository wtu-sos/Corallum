# M1 日常主力 MVP 实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) · Git `2.56.1.windows.1`

## 1. 新增依赖版本（`Cargo.lock`）

| 组件 | 版本 | 用途 |
|------|------|------|
| `gpui-kit` | `1.2.0`（新增 `syntect` 特性） | 提供 `gpui-component` 虚拟化 `Diff` 组件与 `syntect` 纯 Rust 语法高亮 |
| `syntect` / `two-face` | `5.3.0` / `0.4.5` | `Diff` 视图语法高亮（无 C 编译器依赖） |
| `notify` | `9.0.1` | 激活仓库双通道文件监听（`.git` 元数据 + 工作区） |

## 2. 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets`：零警告
- `cargo test --workspace`：**82 个测试全部通过**
  - `simplegit-platform`：11 个（新增终端探测 / `wt -d` / `-NoExit` 命令构造、Explorer `/select,` 与目录参数、缺失路径错误）
  - `simplegit-workspace`：14 个（Recent 持久化/损坏 JSON 回退/搜索排序/失效清理/提交信息历史 20 条上限/`RefreshScope` 位运算 + `RepoWatcher` 路径过滤、外部 `git commit` 元数据响应、构建目录噪声过滤、linked worktree 元数据监听）
  - `simplegit-core`：16 个单元测试（`parse_progress_line`、`GraphLayoutEngine` 线性/分叉合流/章鱼合并/orphan/分批一致、`status` 解析、`diff` 解析 CRLF/无尾换行/头部歧义/二进制/重命名/截断）
    - `tests/cli_runner.rs` 7 个：新增 stdin 多行 UTF-8 提交（`git commit -F -`）、`git clone --progress` 外部工作目录 + 流式进度
    - `tests/gix_repo.rs` 14 个：新增 `AllRefs` 含未合并分支、`ref_badge_map`（HEAD/本地/远端/Tag/annotated peel/detached）、空仓库 AllRefs、5000 提交分页基线
    - `tests/status.rs` 5 个：Staged/Unstaged/MM/Untracked/中文空格文件名/重命名/upstream ahead-behind/unborn/冲突分区
    - `tests/diff.rs` 6 个：CRLF 保留、staged/unstaged、未追踪合成（CRLF+无尾换行）、二进制、2MB/行数截断与强制全量、root/普通/merge/rename 提交差异
    - `tests/ops.rs` 9 个：stage/unstage(unborn `git rm --cached`)/commit 多行/amend、stage_all/unstage_all、丢弃与越界路径拒绝、init/clone、分支创建/切换/重命名/安全与强制删除、轻量/附注标签、Stash 全生命周期、bare remote push/fetch/pull
- `cargo tree`：`simplegit-platform`、`simplegit-core`、`simplegit-workspace` 仍零 `gpui` / `gpui-component` 依赖
- **revwalk 基线**（debug 构建，`fast-import` 线性历史）：1000 提交首页 500 条 `145.8ms`、第二页 `19.1ms`；5000 提交首页 500 条 `622.6ms`、第二页 `25.7ms`、其余 8 页合计 `214.5ms`（walk id 序列缓存避免重复遍历）

## 3. `--git-editor-ipc` 回归

`simplegit.exe --git-editor-ipc` 仍跳过 GPUI 初始化，退出码 `2`（约 1.0s），stderr 输出 M3 占位提示。

## 4. Windows 11 GUI 端到端实测（debug 构建）

测试仓库 `target/m1-demo`：含主线 + `feature/diff-viewer` 分支与 `--no-ff` 合并（共 5 次提交）、轻量标签 `v0.1.0`、附注标签 `v0.2.0`、`origin` 指向本地 bare 远程、已暂存 `CHANGELOG.md`、未暂存 `README.md`、未追踪 `笔记 草稿.txt`。

| 验证项 | 结果 |
|--------|------|
| 启动与初始渲染 | ✅ 窗口 `SimpleGit`（1340x860），stderr/stdout 无错误日志 |
| 三栏工作台与自绘提交图 | ✅ 顶栏显示 `m1-demo` / `main` / `● 3 变更`；左侧本地分支 3（`main` 高亮 + `HEAD` 徽标）、远端分支 `origin/main`、标签 `v0.1.0`/`v0.2.0`、Stashes 0、Remotes `origin`；中间 `提交图 (5)` 顶部合成“工作区”脏状态行（已暂存 1 · 未暂存 1 · 未追踪 1）+ 5 条提交，merge 节点为空心环，蓝/绿分叉合流泳道与 `HEAD → …`、`feature/diff-viewer`、`origin/main` 等 Ref 徽标正常绘制 |
| 提交详情与 Diff 视图 | ✅ 自动选中 HEAD merge 提交并加载变更文件列表（`src/diff.rs +7 -0`、`src/main.rs +3 -0`）；首次选中文件自动加载 Unified Diff，`syntect` 语法高亮生效；UIA 暴露 `Diff for src/diff.rs` 文档与各行/行选择按钮 |
| Unified / Split 切换 | ✅ UIA 点击“切换为 Split”后按钮变为“切换为 Unified”，右侧重排为左右双栏（右侧新增行绿色高亮） |
| 工作区变更视图 | ✅ 切换 `工作区变更 (3)` 显示 Staged 1（CHANGELOG.md，带“取消暂存/全部取消暂存”）、Unstaged 1（README.md，“暂存/丢弃/全部暂存”）、Untracked 1（`笔记 草稿.txt`，“暂存/删除”）与提交输入区 |
| 文件级暂存 + Commit | ✅ 通过 UIA 写入提交信息 `feat: 验证 M1 暂存与提交流程`，点击 README 的“暂存”→ `git status` 显示 `M  README.md`；点击“提交”→ 生成提交 `55eebf5`，Textarea 自动清空，`提交图` 由 5 变 6，顶部出现“提交 成功”提示条，提交区出现“最近提交信息”复用按钮 |
| 提交信息历史与 `state.json` | ✅ `%APPDATA%\SimpleGit\state.json` 写入 `schema_version: 1`、`recent_repos`、`commit_message_history`（键为规范化小写仓库键）、`open_tabs`、`theme_mode`、`last_active_repo` |
| 双通道 watcher + 失焦合并刷新 | ✅ 外部追加修改 `README.md` 与外部 `git commit --allow-empty`（此时浏览器窗口处于前台，SimpleGit 失焦）期间不立即刷新（事件合并进 `pending_watch_scope`）；窗口重新激活后一次性刷新为 `提交图 (7)`、`工作区变更 (2)`，未暂存列表出现 `README.md` |
| 远端 Push / Fetch | ✅ UIA 点击 `Push`：本地 bare `origin` 的 `main` 从 `dcd9c82` 前进到本地最新 `be29c1e`（`ahead` 归零）；随后 `Fetch` 成功 |
| 命令日志抽屉 | ✅ 展开后显示全部记录（每条含 `READ`/`WRITE` 徽标、完整参数、退出码、耗时与“复制”按钮），随操作从 8 条增长到 24+ 条且 Pushed/Fetched 后继续更新 |
| 侧边栏新建分支（弹窗 + 输入） | ✅ 点击本地分支 `＋` 弹出输入对话框，UIA 填入 `feature/m1-ui-test` 并点击“创建”→ `git branch --list "feature/*"` 出现新分支，列表自动刷新 |
| 深浅主题切换 | ✅ 顶栏按钮在“切换到深色主题”/“切换到浅色主题”间切换并写入 `theme_mode` |
| 新窗口共享 `RepoEntity` | ✅ 点击“新窗口”出现 `SimpleGit — 新窗口`（恢复上次标签 `m1-demo`），显示相同的 `提交图 (7)` / `工作区变更 (2)`；关闭副窗口后主窗口存活且状态不变 |
| Repository Manager | ✅ 点击“仓库管理”展示 3 个输入框（搜索/路径/Clone URL）与按钮：浏览目录…、打开仓库、初始化仓库、克隆到上方路径、按最近打开、按名称、清理失效路径、最近仓库行的打开/固定；点击 `m1-demo` 标签返回工作台正常 |

> 说明：实测期间桌面被其它窗口占用，后续交互项改用 Windows UI Automation（GPUI AccessKit 暴露的 Button/Edit/Document 控件）与 `git` CLI 状态交叉验证；前 5 个关键界面（初始三栏、Split Diff、工作区变更、提交后）保留了真实截屏。

## 5. 本阶段未通过 GUI 自动化覆盖的项

- **原生目录选择器**（`App::prompt_for_paths` 的“浏览目录…”按钮）与 **Clone 进度/取消 UI 流程**未在 GUI 中实际点击（会弹出系统模态框/需要长耗时远程仓库）；其底层 `ops::clone_repo` 外部工作目录、`--progress` 流式回调与取消已由 `simplegit-core` 集成测试覆盖，UI 侧通过同类型 `mpsc` 轮询通道驱动进度条。
- 侧边栏的重命名 / 删除分支（安全 `-d` 与强制 `-D` 三按钮弹窗）、删除标签、Stash 应用/弹出/丢弃弹窗、Discard/删除未追踪确认弹窗未逐一通过 UIA 点击验证（其核心操作均有集成测试，弹窗组件复用已通过“新建分支”与 AlertDialog/自定义 Dialog 路径编译与渲染）。
- 分栏拖拽手柄、鼠标悬停高亮、大型提交图（>400 条滚动分页触发）、大文件截断后的“加载完整 Diff”按钮未做交互验证（核心截断与强制全量逻辑有单元/集成测试）。
- M0 遗留人工项：真实 Windows 中文 IME 候选窗组合输入、HiDPI 125%/150%/200% 缩放仍建议人工复核（本机为 100% 缩放）。

## 6. 实施要点与偏差记录

- **跨线程事件回传**：GPUI 0.3 的 `AsyncApp` 内部持有 `Rc<Weak<AppCell>>`（`!Send`），不能从 watcher / stderr 读取线程直接回调。改为：后台线程通过 `std::sync::mpsc` 发送事件/进度 → 前台 `cx.spawn` 任务以 40ms `BackgroundExecutor::timer` 轮询接收并更新 Entity，通道发送端随任务/监听器释放自动退出。
- **`gpui-component` Dialog 使用**：`AlertDialog` 适合纯确认弹窗（`title/description/ok_text/ok_variant/show_cancel/on_ok`）；带输入框的自定义弹窗使用 `Dialog` + `.content(...)`（必须返回 `DialogContent::child(...)`）+ 自绘 `.footer(...)` 按钮。
- **`gpui-kit` 导出**：`h_flex` / `v_flex` 需从 `gpui_kit::component` 导入；`gpui_kit::*` 仅重导出底层 `gpui` 根模块。
- **`GixRepo::common_dir()`**：为支持 linked worktree 的元数据监听（`HEAD` 在 worktree gitdir、`refs/` 在 common dir）新增该访问器。
- **Windows 异步状态**：`simplegit-workspace` 实际使用 `simplegit-core::GixRepo` 解析仓库路径；`simplegit-platform` 依赖保留以满足架构约定（工具链未报告未使用依赖告警）。

## 7. 留给 M2 的衔接点

- `simplegit-core::diff::FileDiff` 已保存每行精确 `LineEnding`（`Lf`/`CrLf`/`None`）与 `\ No newline at end of file` 标记，可直接开始行/hunk 级 patch 合成。
- `RefreshScope` 位掩码与 `RepoEntity` 串行合并刷新可直接被 M2 `WorkspaceEntity` 复用。
- `RecentReposStore` 的 `state.json`（`schema_version: 1`）已预留 Workspace 扩展位，可平滑升级到命名 Workspace 与 `.gitworkspace`。
