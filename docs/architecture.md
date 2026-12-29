# SimpleGit 系统架构设计

## 1. 设计原则

1. **核心与 UI 严格解耦**：`simplegit-core` 和 `simplegit-workspace` 不依赖 `gpui`，全部 Git 逻辑与多仓库编排可通过标准 `cargo test` 在无 GUI 环境下做单元与集成测试（针对真实临时 git 仓库）。
2. **读走 `gix` 提速，写与复杂语义走 `git CLI` 兜底**：以**语义正确性**为第一优先级，不在 Windows 特殊场景（`core.autocrlf`、`.gitignore` 复杂否定规则、submodule、LFS、worktree、sparse-checkout）上硬赌纯 Rust 重实现，确保与用户本机 `git.exe` 行为一致。
3. **每仓库状态隔离 + 写操作串行化**：每个打开的仓库是独立的 `RepoEntity`，内部维护每仓库串行写队列与并发读池，彻底杜绝并发触发 `.git/index.lock` 冲突。
4. **Windows 优先、核心跨平台**：所有平台相关逻辑收敛在 `simplegit-platform`，核心层和 UI 布局代码不散落 Win32 API 调用。
5. **通用控件复用，自研聚焦差异化**：依托 `gpui-component` 解决常规桌面应用基础设施，把工程预算集中投入到提交图、Diff 视图、三方冲突解决器、交互式 Rebase 与 Workspace 体验。

---

## 2. Cargo Workspace 与 Crate 划分

```text
SimpleGit/
├── Cargo.toml                      # Cargo workspace root（统一管理依赖版本与 profile）
├── docs/                           # 架构、可行性、深潜与路线图文档
├── assets/                         # 图标（SVG）、字体、默认主题、i18n 翻译文件
└── crates/
    ├── simplegit-core/             # Git 领域模型、gix 读取、CliRunner、Diff/Patch、Graph 算法、Conflict/Rebase 解析
    ├── simplegit-workspace/        # Workspace 模型、Recent 列表、.gitworkspace 读写、Watcher 调度、批量操作、跨仓库搜索
    ├── simplegit-platform/         # PlatformServices trait + Windows 实现（未来可扩展 macOS/Linux）
    ├── simplegit-ui/               # GPUI + gpui-component 视图、Entity 状态、自绘组件、命令面板、主题、i18n
    └── simplegit-app/              # 二进制入口（GUI 启动、命令行参数处理、--git-editor-ipc 辅助模式）
```

### Crate 依赖关系（严格单向无环）

```text
                simplegit-app
               /      |      \
              v       v       v
    simplegit-ui   simplegit-workspace
          |   \       /    |
          |    v     v     |
          | simplegit-core |
          v                v
          simplegit-platform
```

- `simplegit-platform`：零业务逻辑，仅提供路径、进程创建选项、外部工具发现、IPC 通道封装、系统集成接口。
- `simplegit-core`：依赖 `gix`、`imara-diff`、`serde`、`thiserror`、`tokio`（或轻量化异步执行器桥接），依赖 `simplegit-platform` 的进程启动与 IPC 原语。
- `simplegit-workspace`：依赖 `simplegit-core`、`simplegit-platform`、`notify`、`notify-debouncer-mini`。
- `simplegit-ui`：依赖 `gpui`、`gpui-component`、`tree-sitter`、`simplegit-core`、`simplegit-workspace`、`simplegit-platform`。
- `simplegit-app`：极薄壳层，组装平台实现、解析启动参数（如右键打开仓库路径，或作为 `GIT_SEQUENCE_EDITOR` 被 `git.exe` 回调时直接走 IPC 通道而不启动主 GUI 窗口）。

> **依赖版本说明**：`gpui` 与 `gpui-component` 版本耦合紧密，具体版本在 **M0 阶段**初始化 Cargo workspace 时统一拉取并锁定（`Cargo.lock` 入库），本文档不硬编码未经实测的 crate 版本号。

---

## 3. `gix` 与 `git CLI` 职责边界矩阵

### 3.1 分工原则

| 操作类别 | 执行引擎 | 理由 |
|---------|---------|------|
| 仓库发现、`.git` / worktree 解析、基础 config 读取 | `gix` | 零进程开销，毫秒级响应 |
| 提交图默认历史遍历（revwalk 分页） | `gix` | 比反复 spawn `git log` 快一个数量级，内存可控 |
| Commit 元信息、Tree 浏览、Blob 内容读取 | `gix` | 随机点查高频操作，适合 `gix` 对象库直接读取 |
| Refs（分支/Tag/Remote/HEAD）列举 | `gix` | 轻量高效，方便刷新徽标与侧边栏 |
| Working Tree 状态（`status --porcelain=v2 -z`） | `git CLI`（主） | Windows 上 NTFS 大小写、`autocrlf`、sparse-checkout、submodule、worktree、`.gitignore` 边缘规则以 `git.exe` 为权威基准；后续可针对纯干净大仓库做 `gix` 快速预检 |
| Diff 生成（工作区 / 暂存区 / 任意两提交） | `git CLI`（主）+ `imara-diff`（行内词级 diff） | 完整兼容 `-M -C` 重命名检测、`diff.algorithm`、`.gitattributes` textconv 与 LFS filter |
| 复杂提交搜索（`--grep` / `--author` / `-S` / `-G` / `--follow`） | `git CLI` | 直接复用 Git 完整检索与路径追踪引擎 |
| Blame（`git blame --porcelain`） | `git CLI` | 语义复杂（`-C -M -w`），CLI 稳定且按需调用频率低 |
| 全部写操作（stage/unstage/apply/commit/checkout/merge/rebase/cherry-pick/revert/reset/stash/fetch/pull/push/submodule/bisect/lfs/gpg） | `git CLI` | 100% 尊重用户 hooks、GPG/SSH 签名配置、GCM 凭证、reflog、safe.directory 与协议扩展 |
| 跨仓库代码检索（`git grep`） | `git CLI`（并行） | 尊重 `.gitignore` 与索引，极快 |

### 3.2 `CliRunner` 统一执行器设计

所有 `git.exe` 调用必须经过 `simplegit-core::cli::CliRunner`，禁止业务代码直接 `std::process::Command::new("git")`：

1. **统一安全与编码参数**：
   - 强制注入 `-c core.quotepath=false -c i18n.logOutputEncoding=utf-8 -c color.ui=never`（确保中文文件名与提交信息不被八进制转义）。
   - 支持按需注入 `--no-optional-locks`（用于后台只读轮询命令，如 `status`/`rev-list`，避免后台刷新阻塞用户或 IDE 的写操作！）。
2. **Windows 无黑框与进程隔离**：
   - Windows 下自动附加 `CREATE_NO_WINDOW`（`0x08000000`），杜绝闪烁控制台窗口。
   - 使用 UTF-8 管道流式读取 stdout/stderr，支持进度解析（如 `clone`/`fetch`/`push --progress` 的 stderr 百分比）和取消令牌（CancellationToken / kill 进程树）。
3. **非交互保护与凭证处理**：
   - 默认设置 `GIT_TERMINAL_PROMPT=0`，防止后台进程卡死等待 stdin。
   - 远端操作（fetch/pull/push/clone）保留用户本机 Git Credential Manager（GCM）和 SSH Agent 环境变量；对于需要显式交互的场景（如自定义 HTTP 密码或 SSH passphrase 缺失），提供可选 `GIT_ASKPASS` 回调弹窗接入。
4. **命令日志自动审计**：
   - 每条命令生成 `CommandRecord { id, repo_path, args, started_at, duration_ms, exit_code, stdout_preview, stderr }` 推送到事件总线，直接驱动“命令日志面板”与故障排查。
5. **每仓库写锁（Repo Write Queue）**：
   - 只读命令允许在受控并发度下并行执行（且带 `--no-optional-locks`）。
   - 写命令按 `repo_path` 进入 FIFO 串行队列，执行完毕后自动触发受控的增量状态刷新，防止并发修改损坏或触发 `index.lock` 报错。

---

## 4. 状态模型与并发架构（GPUI Entity Graph）

```text
AppState (Global)
 ├── ConfigStore (config.toml: 主题、字体、工具路径、脚本、语言)
 ├── RecentReposStore (最近仓库列表、Pin 状态)
 ├── WorkspaceManager
 │    ├── WorkspaceEntity (当前活动 Workspace)
 │    │    ├── repos: Vec<RepoEntry>
 │    │    ├── summaries: HashMap<PathBuf, RepoBadgeSummary>  (分支、dirty、ahead/behind、冲突)
 │    │    └── batch_runner (全部 fetch/pull、跨仓库 grep 任务状态)
 │    └── PollingScheduler (后台仓库低频错峰刷新器)
 ├── RepoRegistry: HashMap<PathBuf, WeakEntity<RepoEntity>>   (跨 Tab / 跨 Window 共享同一仓库状态)
 └── CommandRegistry (全局 Action / 快捷键 / 菜单贡献 / 命令面板数据源)

MainWindow (可存在多个 GPUI Window)
 ├── WorkspaceHeaderBar (Workspace 切换、Dashboard 入口、命令面板按钮)
 ├── RepoTabBar ([client ×] [server ×] [Dashboard] [+])
 ├── LeftSidebar (Repositories 列表 / 当前仓库 Branches, Remotes, Tags, Stashes, Submodules)
 └── ActiveTabContent
      ├── WorkspaceDashboardView (总览仪表盘)
      └── RepoView (独立 UI 状态，绑定一个 Entity<RepoEntity>)
           ├── CommitGraphView (滚动位置、选中 commit、过滤条件)
           ├── WorkingTreeView (选中文件、暂存/未暂存展开态、commit message 草稿)
           ├── InspectorPane (Commit 详情 / DiffViewer / BlameView / FileTreeView)
           ├── OperationBanner (Merge / Rebase / Cherry-pick / Bisect 进行中引导条)
           └── CommandLogDrawer (可折叠底部命令日志)
```

### 关键并发与生命周期设计

- **跨窗口共享 `RepoEntity`**：`RepoRegistry` 以规范化后的仓库根路径（Windows 下做大小写与 `\\?\` 规范化）为 Key 持有 `WeakEntity<RepoEntity>`。若同一仓库在两个窗口打开，共享底层数据缓存、watcher 与写队列，但两个窗口各自拥有独立的 `RepoView`（选中不同提交或不同过滤条件互不干扰）。
- **异步任务全部离主线程**：GPUI 主线程仅负责轻量状态变更与帧渲染。所有 `gix` 遍历、`git.exe` 执行、Diff 解析、Tree-sitter 高亮与搜索均运行在后台线程池（`cx.background_executor()` / 专用 blocking pool），通过 `Entity::update` 批量回写结果，并配合 generation/revision 号丢弃过期任务结果（避免快速点击提交时旧 Diff 覆盖新 Diff）。
- **精准局部刷新（Refresh Scope）**：定义 `RefreshScope` 位掩码（`STATUS | REFS | GRAPH | STASH | SUBMODULES | OPERATION_STATE`）。例如：
  - 工作区文件变动 → 仅刷新 `STATUS`；
  - `git commit` → 刷新 `STATUS | REFS | GRAPH`；
  - `git fetch` → 刷新 `REFS | GRAPH`（以及后台 ahead/behind 徽标）；
  - 避免每次小操作都重跑全量 revwalk。

---

## 5. 多仓库与 Workspace 数据模型及持久化

### 5.1 核心数据结构

```rust
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub groups: Vec<RepoGroup>,          // 有序分组定义
    pub repos: Vec<RepoEntry>,
    pub last_active_repo: Option<PathBuf>,
    pub source_file: Option<PathBuf>,    // 若从外部 .gitworkspace 导入，记录来源便于同步
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub struct RepoGroup {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
}

pub struct RepoEntry {
    pub path: PathBuf,                   // 本地规范化绝对路径
    pub alias: Option<String>,           // 自定义显示名
    pub pinned: bool,                    // 固定置顶 + 享有常驻 watcher 优先级
    pub group_id: Option<String>,
    pub remote_url_hint: Option<String>, // 供 .gitworkspace 缺失本地目录时一键 Clone
    pub last_opened: Option<DateTime<Utc>>,
    pub tab_state: Option<TabViewState>, // 恢复上次面板模式（Graph/Changes）、选中分支、过滤条件
}

pub struct RepoBadgeSummary {
    pub branch: Option<String>,          // None 表示 detached HEAD（显示短 SHA）
    pub dirty_count: usize,
    pub staged_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub stash_count: usize,
    pub in_progress: Option<RepoOperationState>, // Merging / Rebasing / CherryPicking / Bisecting
    pub has_conflicts: bool,
    pub last_checked_at: DateTime<Utc>,
}
```

### 5.2 本地配置目录（基于 `directories::ProjectDirs`）

Windows 默认路径 `%APPDATA%\SimpleGit\`（macOS `~/Library/Application Support/SimpleGit/`，Linux `~/.config/simplegit/`）：

```text
%APPDATA%\SimpleGit\
├── config.toml                  # 用户显式配置（可手动编辑、可备份）
├── state.json                   # 运行态持久化（窗口位置、已打开标签、Recent 列表、当前 Workspace）
└── workspaces/
    ├── <uuid-1>.json            # 命名 Workspace 数据
    └── <uuid-2>.json
```

### 5.3 可共享工作区文件（`*.gitworkspace`）

采用显式版本号与**相对路径优先**原则，方便提交进团队仓库：

```json
{
  "schema_version": 1,
  "name": "GameProject",
  "color": "#4F8EF7",
  "groups": [
    { "id": "core", "name": "核心服务" },
    { "id": "tools", "name": "工具链" }
  ],
  "repos": [
    {
      "path": "./client",
      "alias": "Game Client",
      "group_id": "core",
      "pinned": true,
      "remote_url_hint": "git@example.com:org/client.git"
    },
    {
      "path": "./server",
      "group_id": "core",
      "remote_url_hint": "git@example.com:org/server.git"
    },
    {
      "path": "../shared-tools",
      "group_id": "tools"
    }
  ]
}
```

- 导出时自动计算各仓库相对于 `.gitworkspace` 目录的相对路径（跨盘符时降级保留绝对路径并提示用户）。
- 导入时逐项校验目录是否存在：存在的直接挂入；缺失但提供 `remote_url_hint` 的在界面中标灰并提供“一键 Clone 到目标路径”操作。

---

## 6. 平台抽象层设计（`simplegit-platform`）

```rust
pub trait PlatformServices: Send + Sync {
    fn config_dir(&self) -> PathBuf;
    fn cache_dir(&self) -> PathBuf;

    /// 规范化路径（Windows 去除/统一 \\?\ 前缀，处理大小写一致性）
    fn normalize_repo_path(&self, path: &Path) -> PathBuf;

    /// 为外部命令附加平台隐藏窗口/进程组标志
    fn configure_background_command(&self, cmd: &mut std::process::Command);

    /// 在文件管理器中打开或选中文件
    fn reveal_in_file_manager(&self, path: &Path) -> Result<()>;

    /// 打开终端 / 编辑器 / 外部 Diff & Merge 工具
    fn detect_terminals(&self) -> Vec<ExternalToolPreset>;
    fn detect_editors(&self) -> Vec<ExternalToolPreset>;
    fn detect_diff_merge_tools(&self) -> Vec<MergeToolPreset>;

    /// 跨进程本地 IPC 端点（Windows Named Pipe / Unix Domain Socket）
    fn create_ipc_endpoint(&self, name: &str) -> Result<Box<dyn LocalIpcServer>>;

    /// Shell 右键集成（Windows 注册表 HKCU 动词；非 Windows 返回 Unsupported）
    fn shell_integration_status(&self) -> ShellIntegrationStatus;
    fn install_shell_integration(&self, exe_path: &Path) -> Result<()>;
    fn uninstall_shell_integration(&self) -> Result<()>;
}
```

### Windows 首发重点适配项

- **零管理员权限右键集成**：优先写入 `HKCU\Software\Classes\Directory\Background\shell\SimpleGit`、`Directory\shell\SimpleGit` 与 `*\shell\SimpleGit`（仅当前用户生效，安装/卸载无需 UAC 提权）；M3 后期可评估打包 MSIX / Sparse Package 以直接展示在 Win11 一级右键菜单。
- **内置工具自动发现**：扫描 `PATH`、常见安装目录与注册表，开箱识别 Git for Windows、Windows Terminal、PowerShell 7/5.1、Git Bash、VS Code、Cursor、Visual Studio、Beyond Compare、KDiff3、WinMerge、P4Merge。
- **Windows 路径与编码陷阱防护**：
  - 统一处理 `git.exe` 返回的正斜杠路径与 Windows 反斜杠路径转换。
  - 检查仓库 `core.longpaths` 并在长路径仓库报错时给出清晰修复引导。
  - 处理 NTFS 大小写不敏感引起的仅改大小写重命名（`git mv`）场景。

---

## 7. UI 架构设计（GPUI + `gpui-component`）

### 7.1 主窗口布局

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ [SimpleGit]  Workspace: [游戏项目 ▾]  [总览]   [client ×][server ×][+]  🔍 Ctrl+P │
├─────────────────┬───────────────────────────────────────────────────────┤
│ Repositories    │ [!] Rebase 进行中 (3/7)  [继续] [跳过] [中止]          │
│ 🔍 过滤仓库      ├─────────────────────────────┬─────────────────────────┤
│ ★ client   ●2   │                             │ Commit 详情 / 文件列表   │
│ ● server   ⇡2   │   主视图区（可切模式）：      │ ─────────────────────── │
│ ○ tools         │   - 提交图（自绘泳道+虚拟列表）│ Diff 视图               │
│ ─────────────── │   - 工作区变更（暂存/未暂存）  │ - Unified / Side-by-Side│
│ 当前仓库导航     │   - 文件历史 / Blame / 树    │ - 语法高亮 + 词级 Diff   │
│ ▸ 本地分支 (12)  │                             │ - 行/Hunk 暂存按钮      │
│ ▸ 远端分支 (8)   │                             │                         │
│ ▸ Tags (24)     │                             │                         │
│ ▸ Stashes (2)   ├─────────────────────────────┴─────────────────────────┤
│ ▸ 子模块 (1)     │ 命令日志 [▼]  git status --porcelain=v2 (14ms) OK     │
└─────────────────┴───────────────────────────────────────────────────────┘
```

### 7.2 `gpui-component` 复用与自研组件边界

| 组件类别 | 来源 | 说明 |
|---------|------|------|
| 分栏布局 / Dock / Resizable Panel | `gpui-component` | 左右栏、主副面板、底部命令日志抽屉可拖拽调整并记忆比例 |
| Tabs、Button、Input、Select、Dropdown、ContextMenu、Modal、Popover、Toast、Tooltip | `gpui-component` | 保持桌面原生质感与一致的主题 Token |
| 通用 Tree / Table / VirtualList | `gpui-component` | 用于侧边栏分支树、文件树、Workspace 总览表格、命令日志列表 |
| 主题系统（Light / Dark / 跟随系统） | `gpui-component` + 自定义 Git 语义色 | 额外定义 Git 专属语义色板（泳道 8–12 色、Diff 增删背景与词级高亮、冲突三方着色） |
| **提交图泳道画布（`CommitGraphCanvas`）** | **自研 GPUI Element/Canvas** | 像素对齐贝塞尔/折线连线、节点圆点、分支/Tag/GPG 胶囊徽标、虚拟滚动 |
| **高性能 Diff 视图（`DiffViewer`）** | **自研（结合虚拟列表 + `tree-sitter`）** | Unified & Side-by-Side 切换、行号双列、框选/Shift 多选行级暂存、Hunk 折叠与操作条、大文件截断 |
| **三方冲突解决器（`ThreeWayConflictView`）** | **自研（M3）** | 上三栏（Ours / Base / Theirs）同步滚动 + 下栏可编辑合并结果 + 块级一键采纳 |
| **可视化交互式 Rebase（`InteractiveRebaseView`）** | **自研（M3）** | 支持拖拽重排、批量修改动作（pick/squash/fixup/reword/drop）、提交摘要联动预览 |

### 7.3 面向 M4 的前置扩展点（Plugin Seams）

为了避免 M4 引入插件系统时推倒重来，从 M1 起在 `simplegit-ui` 与 `simplegit-core` 内部统一遵守三条扩展边界：

1. **Command Registry**：所有菜单项、工具栏按钮、快捷键、命令面板条目和用户自定义脚本统一注册为 `CommandDescriptor { id, title, category, when_clause, shortcut, handler }`。未来插件只需向 Registry 注入命令，即可自动出现在命令面板与右键菜单。
2. **Typed Event Bus**：仓库生命周期事件（`RepoOpened`, `CommitCreated`, `RefsChanged`, `BranchCheckedOut`, `OperationFailed`）统一通过发布/订阅广播，未来插件可订阅事件执行自动化检查或通知。
3. **Contribution Points**：提交行徽标（如未来 PR 状态、CI 图标）、右键菜单分组、侧边栏自定义面板均预留槽位接口。
