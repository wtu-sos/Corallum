# 核心重难点技术深潜

本文档针对 SimpleGit 中工程复杂度最高、最容易踩坑的五个模块给出具体实现方案与边界处理清单。

---

## 1. 提交图（Commit Graph）分页加载与泳道渲染

### 1.1 问题挑战

- 大型仓库（如 10 万+ 提交、数千分支/合并节点）不能全量一次性算完布局再渲染。
- 虚拟滚动需要 `O(1)` 按行索引随机访问任意行的图形绘制数据。
- 用户既需要默认极速全图浏览（`gix`），也需要复杂过滤（`--grep`、`--author`、路径过滤 `--follow`、`git log`）。

### 1.2 分层数据流

```text
[CommitSource] (gix revwalk 流 / git log 流)
      │  每次拉取 Batch（如首批 500 条，后续滚动触底按 1000 条增量拉取）
      ▼
[GraphLayoutEngine]（纯 Rust、可单测、状态可增量续算）
      │  输入: CommitNode { oid, parents: SmallVec<[Oid; 2]>, ... }
      │  输出: GraphRow { commit_idx, node_col, node_color, edges: SmallVec<[GraphEdge; 6]>, max_col }
      ▼
[CommitGraphCanvas]（GPUI 自定义 Element，虚拟列表只绘制视口内 ~40 行）
```

### 1.3 增量泳道布局算法

- 维护 `active_lanes: Vec<Option<Oid>>`（记录当前每条泳道正在等待的下一个祖先 OID）及 `lane_colors: Vec<ColorId>`。
- 对拓扑顺序（Topo + Commit Date）到达的每个 commit `C`：
  1. 查找 `active_lanes` 中所有等于 `C.oid` 的列：
     - 取最左列 `col` 作为 `C` 的绘制列；若存在其他同 OID 列（多个子分支汇聚到同一父提交），生成从那些列汇入 `col` 的收敛边，并释放多余列。
     - 若 `active_lanes` 中不存在 `C.oid`（新分支头），优先复用最左空闲槽位（`None`），否则追加新列并分配颜色。
  2. 处理 `C.parents`：
     - `parents[0]`（第一父提交）：继承 `col` 与颜色；若 `parents[0]` 已在其他活跃列 `target_col` 中，则生成一条 `col → target_col` 的合流边并释放 `col`。
     - `parents[1..]`（合并父提交，含 Octopus Merge）：若父提交已在某活跃列，则连向该列；否则分配最左空闲列或新列，记录一条从 `col` 出发的分叉边。
  3. 其余未参与本行汇聚/分叉的非空列生成直通竖线（pass-through edge）。
  4. 记录当前行的 `GraphRow`，作为只读快照供虚拟列表 `O(1)` 渲染。

### 1.4 GPUI 自绘细节与性能目标

- **绘制原语**：使用 GPUI `PathBuilder` 绘制抗锯齿圆角折线或三次贝塞尔曲线（从行中点平滑过渡到上下行边界），提交节点为实心圆（普通提交）/ 空心环（Merge 提交）/ 菱形或双环（HEAD / Working Tree 虚拟行）。
- **列宽自适应**：动态计算当前视口可见行的最大活跃列数（带平滑上限与横向裁剪），避免远处历史的大合并永久撑宽泳道区。
- **性能目标**：首批 500 条提交从打开仓库到首帧渲染 `< 80ms`；滚动期间稳定 60fps+；切换过滤条件时通过 `generation_id` 立即取消旧遍历任务。

---

## 2. Diff 引擎与行级 / Hunk 级暂存

### 2.1 数据模型

```rust
pub struct FileDiff {
    pub old_path: Option<PathBuf>,
    pub new_path: Option<PathBuf>,
    pub status: FileDiffStatus,        // Added, Modified, Deleted, Renamed, Copied, TypeChanged, Unmerged
    pub is_binary: bool,
    pub is_truncated: bool,            // 超大文件保护（如 > 2MB 或 > 20,000 行）
    pub old_mode: Option<u32>,
    pub new_mode: Option<u32>,
    pub hunks: Vec<DiffHunk>,
}

pub struct DiffHunk {
    pub header: String,                // "@@ -10,6 +10,8 @@ fn foo()"
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

pub struct DiffLine {
    pub kind: DiffLineKind,            // Context, Added, Removed, NoNewlineMarker
    pub old_lineno: Option<u32>,
    pub new_lineno: Option<u32>,
    pub content: String,               // 原始字节/文本（保留精确行尾信息）
    pub word_highlights: Vec<Range<usize>>, // 基于 imara-diff 的行内词级差异范围
}
```

### 2.2 行级 / Hunk 级 Patch 精确合成

对用户选中的一组变更行（支持单行、Shift 连续多行、Ctrl 离散多行或整块 Hunk）构造最小标准 unified patch：

- **暂存（Stage，工作区 → Index）**：应用到 `git apply --cached --unidiff-zero --whitespace=nowarn -`
  - 选中的 `+` 行：保留为 `+`。
  - 未选中的 `+` 行：直接忽略（不写入 patch）。
  - 选中的 `-` 行：保留为 `-`。
  - 未选中的 `-` 行：转为上下文行（前缀改为 `' '`）！
  - 原上下文行：保留为 `' '`。
- **取消暂存（Unstage，Index → 恢复至 HEAD）**：构造反向 patch，调用 `git apply --cached --reverse --unidiff-zero --whitespace=nowarn -`（或按反向规则互换 `+`/`-` 后 apply）。
- **丢弃工作区变更（Discard）**：调用 `git apply --reverse --unidiff-zero --whitespace=nowarn -`（操作前支持确认弹窗；对大范围丢弃建议留备份提示）。
- **精确重算 Hunk 头**：遍历生成的 patch 行，统计 `old_count = count(' ' | '-')` 与 `new_count = count(' ' | '+')`，写入 `@@ -{old_start},{old_count} +{new_start},{new_count} @@`。

### 2.3 Windows 与 Git 关键边界坑（必须写自动化集成测试覆盖）

1. **未追踪文件（Untracked）不支持直接局部暂存**：
   - 未加入索引的文件直接 `git apply --cached` 会失败。
   - **方案**：检测到对未追踪文件执行 hunk/行级暂存时，先执行 `git add -N -- <path>`（intent-to-add），再生成 patch 执行 `git apply --cached`；若用户随后取消暂存全部行，自动 `git reset -- <path>` 还原为 untracked。
2. **CRLF vs LF（`core.autocrlf=true`）**：
   - Patch 内容的行尾必须与 `git diff` 原始字节流保持一致，禁止在 Rust 字符串解析中盲目 `.lines()` 丢弃 `\r` 后再统一拼 `\n`。解析 Diff 时必须按字节记录每行的真实行尾（`\r\n` / `\n` / 无换行）。
3. **文件末尾无换行符（`\ No newline at end of file`）**：
   - 该标记属于紧邻其前的那一行，合成局部 patch 时必须跟随对应行正确保留或省略，否则 `git apply` 会报 `corrupt patch`。
4. **二进制文件、符号链接、文件模式变更（`100644 -> 100755`）与 LFS 指针**：
   - 二进制与模式变更仅提供文件级 Stage/Unstage/Discard，禁用行级按钮并给出清晰提示。
5. **大文件与超长单行（如压缩后的 minified JS）**：
   - 超过阈值（如单文件 > 2MB 或单行 > 4096 字符）时默认跳过语法高亮与词级 diff，并提供“强制展开完整 Diff”按钮，防止 UI 卡死。

---

## 3. 可视化交互式 Rebase（M3）

### 3.1 为什么用“自回调 IPC”而不是直接写外部脚本

在 Windows 下，Git for Windows 运行在 MSYS2/MinGW 环境中，路径空格、反斜杠转义、Shell 脚本引号极易出错。采用**主程序自回调模式**最干净：

1. 用户在 SimpleGit 中选中基准提交，点击“交互式 Rebase”。
2. SimpleGit 在主进程启动一个一次性本地 IPC 服务端（Windows 为 `\\.\pipe\simplegit-rebase-<uuid>`，Unix 为临时 UDS），同时生成一个随机一次性鉴权 token。
3. SimpleGit 通过 `CliRunner` 启动：
   ```text
   git rebase -i [--rebase-merges] <base-oid>
   ```
   并设置环境变量：
   - `GIT_SEQUENCE_EDITOR="\"C:/Path/To/simplegit.exe\" --git-editor-ipc <endpoint> --token <token> --kind sequence"`（路径统一正斜杠避免 MSYS2 转义问题）
   - `GIT_EDITOR="\"C:/Path/To/simplegit.exe\" --git-editor-ipc <endpoint> --token <token> --kind commit-msg"`
4. `git.exe` 生成 `.git/rebase-merge/git-rebase-todo` 后调用 `simplegit.exe --git-editor-ipc ... <file_path>`。
5. 轻量辅助进程**不初始化 GPUI**，直接通过 IPC 将 `<file_path>` 发送给主窗口并阻塞等待响应。
6. 主窗口解析 todo 文件，弹出 `InteractiveRebaseView`（支持拖拽重排、批量切换 `pick / reword / edit / squash / fixup / drop`、插入 `break / exec`、联动预览每个提交的 Diff）。
7. 用户点击“开始执行”或“取消”：
   - **执行**：主窗口将编辑后的 todo 写回 `<file_path>`，通过 IPC 回复 `OK` → 辅助进程退出码 `0` → `git rebase` 继续执行。
   - **取消**：主窗口清空 todo 文件或通过 IPC 回复 `ABORT` → 辅助进程退出码 `1` → `git rebase` 安全中止且工作区不受影响。
8. 若执行中触发 `reword` / `squash`，`git.exe` 再次通过 `GIT_EDITOR` 回调同一 IPC，主窗口弹出 Commit Message 编辑弹窗，保存后继续。

### 3.2 冲突暂停与恢复状态机

- 若 `git rebase` 中途遇到冲突退出，主窗口通过检测 `.git/rebase-merge/`（或 `.git/rebase-apply/`）读取 `msgnum` / `end` / `head-name` / `stopped-sha`，在仓库顶部展示醒目状态横幅：
  - `Rebase 进行中（第 3 / 7 步）— 发现 2 个冲突文件`
  - 操作按钮：`打开冲突解决器` / `继续 Rebase (--continue)` / `跳过当前提交 (--skip)` / `编辑剩余 Todo (--edit-todo)` / `中止 (--abort)`。

---

## 4. 内置三方冲突解决器（M3）

### 4.1 数据获取策略：优先 Index 3-Stage，而非仅解析 `<<<<<<<` 标记

很多简易工具直接解析工作区文件中的 `<<<<<<<` / `=======` / `>>>>>>>`，这有个致命缺陷：除非用户预先配置了 `merge.conflictStyle = diff3 / zdiff3`，否则工作区文件里**根本没有 Base（共同祖先）内容**！

SimpleGit 采用 Git 底层更权威的方式：

1. 通过 `git status --porcelain=v2 -z` 识别所有 `u`（Unmerged）条目，获取冲突子类型（`UU` 双方修改、`AA` 双方新增、`DU`/`UD` 修改-删除、`DD` 双方删除等）与 3-stage OID。
2. 对 `UU` 文本冲突，直接读取三个完整版本（可用 `gix` 按 stage OID 直接读 blob，或 `git show :1:<path>` / `:2:<path>` / `:3:<path>`）：
   - Stage 1 = **Base**（共同祖先）
   - Stage 2 = **Ours**（当前 HEAD / rebase 时的目标分支，注意在 UI 上清晰标注 rebase 期间 ours/theirs 的语义反转提示！）
   - Stage 3 = **Theirs**（待合入分支 / rebase 时的当前待重放提交）
3. 兜底路径：若某些冲突文件缺失 Base（如 `AA` 双方新增）或来自外部补丁，将 Base 视为空文本或退化解析工作区冲突标记。

### 4.2 三方合并与块切分

- 使用 `imara-diff` 分别计算 `Base → Ours` 与 `Base → Theirs` 的变更区间，按 Base 行坐标做区间归并：
  - **无冲突变更块**（仅 Ours 改或仅 Theirs 改，或双方改动完全一致）：自动采纳结果，在结果区以柔和色调标出（允许用户人工复核）。
  - **真正冲突块**（Ours 与 Theirs 在重叠区间做了不同修改）：标记为 `Unresolved`，提供快捷动作按钮：
    - `采纳 Ours`
    - `采纳 Theirs`
    - `两者都保留（Ours 在前）`
    - `两者都保留（Theirs 在前）`
    - `手动编辑`

### 4.3 UI 交互与非文本冲突覆盖

- **四区域布局**：顶部三栏（Ours | Base [可折叠开关] | Theirs）联动滚动，底部为主结果编辑区（支持直接手工修改 + 语法高亮 + 上/下一个未解决冲突快捷导航）。
- **保存与标记已解决**：全部冲突块处理完后，一键写入工作区文件并执行 `git add -- <path>`；若仍有未解决块则拦截提醒。
- **非文本冲突专门面板**（高频且容易被忽略）：
  - **Modify / Delete（`UD`/`DU`）**：明确展示一方修改的 Diff 与另一方删除操作，提供两个清晰大按钮：`保留修改后的文件 (git add)` / `接受删除 (git rm)`。
  - **二进制文件冲突**：展示 Ours/Theirs 文件大小、哈希与图片缩略图对比（若为图片格式），提供 `保留 Ours (git checkout --ours)` / `保留 Theirs (git checkout --theirs)` / `用外部工具打开`。
  - **子模块指针冲突**：展示 Ours 与 Theirs 各自指向的子模块提交信息，允许选择任一提交指针或打开子模块解决。

---

## 5. 多仓库文件监听与 Windows 性能调优

### 5.1 双通道监听设计（解决大型项目构建产物刷屏问题）

在游戏（Unreal/Unity）或大型后端/前端仓库中，编译时 `Binaries/`、`Intermediate/`、`target/`、`node_modules/` 可能在 1 秒内产生数万次文件事件。如果对整个仓库开粗粒度递归 watcher，GUI 会被事件风暴拖垮。

**双通道策略**：

1. **Git 元数据精确监听（极轻量、低防抖 ~100ms）**：
   - 解析仓库真实 `gitdir`（正确兼容标准仓库 `.git/`、Git Worktree 的 `.git` 文本指针与子模块 `.git/modules/...`）。
   - 重点关注 `HEAD`、`index`、`packed-refs`、`refs/`、`MERGE_HEAD`、`REBASE_HEAD`、`CHERRY_PICK_HEAD`、`BISECT_LOG`。
   - **过滤掉** `index.lock`、`objects/`、`logs/` 的高频中间写事件（或对 `objects/` 完全忽略），确保用户在外部终端跑 `git commit/checkout/pull` 时界面在 200ms 内响应。
2. **工作区变更监听（分级 + 长防抖 ~400–800ms + 忽略列表）**：
   - 仅对「当前激活仓库 + 已 Pin 仓库（≤ 8）」开启。
   - 事件入队前先按硬编码高频构建目录 + 仓库 `.gitignore` 前缀做快速路径预过滤，丢弃被忽略目录的事件风暴。
   - 当仓库处于窗口非激活状态时，合并所有事件为“待刷新脏标记”，等窗口重新获得焦点（`WindowActivationChanged`）时再触发一次刷新。

### 5.2 后台仓库状态轮询预算

- 对 Workspace 中未激活、未 Pin 的仓库：
  - 维护单个全局 `PollingScheduler`，限制同时运行的最大后台探测并发数（默认 `2`）。
  - 先通过极轻量的文件系统 `metadata().modified()` 检查 `.git/index` 与 `.git/HEAD` 是否有变化；若自上次检查以来无变化且距离上次完整检查未超长周期，跳过 `git status`。
  - 后台只读命令一律附加 `--no-optional-locks`，绝不干扰用户或 IDE 的 Git 写操作。
- **句柄 LRU 上限**：`RepoEntity` 中的 `gix::ThreadSafeRepository` 默认最多保留 12 个热实例，超限时按 LRU 回收非激活仓库的对象缓存，避免多仓库常驻占用数百 MB 内存。
