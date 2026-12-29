# SimpleGit 开发路线图（M0 – M4）

本路线图采用**纵向切片、每阶段可真实自举日常使用**的交付节奏：每个里程碑结束时都产出可运行的 Windows 桌面版本，并用 SimpleGit 管理自身与真实多仓库项目。

---

## M0：技术验证与工程底座（Spike，建议 1–2 周）

**目标**：在投入完整业务开发前，验证 `gpui` + `gpui-component` 在 Windows 11 上的关键底线，锁死工具链与 crate 版本，避免后期返工。

### 核心交付项

- 初始化 Git 仓库与 Cargo Workspace（`simplegit-core`、`simplegit-workspace`、`simplegit-platform`、`simplegit-ui`、`simplegit-app`）。
- 锁定 `gpui` 与 `gpui-component` 兼容版本，验证 Windows 11 DirectX 11 编译与启动速度。
- **Windows UI 关键冒烟验证**：
  - 中文与等宽混合字体清晰度、HiDPI（125%/150%/200%）缩放；
  - 微软拼音/搜狗等 Windows IME 中文输入法在 `gpui-component` 输入框中的候选窗位置与提交；
  - 深色/浅色主题与原生窗口标题栏/缩放行为；
  - GPUI 多窗口创建与关闭无崩溃。
- `CliRunner` 最小原型（含 `CREATE_NO_WINDOW`、UTF-8 编码参数、取消、命令日志记录）与 `gix` 打开仓库 + revwalk 基准测试。
- 基础 CI / 本地检查脚本（`cargo clippy`、`cargo test`、格式规范）。

### 验收标准（DoD）

- Windows 11 上可稳定运行空白多标签壳应用，中文 IME 输入正常，切换深浅主题正常。
- `simplegit-core` 针对临时测试仓库的 `gix` + `CliRunner` 单元测试全部通过。

---

## M1：日常高频工作流 MVP + 多仓库基础

**目标**：达到**个人主力日常使用（Daily Driver）**水平，能够流畅完成浏览历史、查看 Diff、暂存提交、分支切换、拉取推送及多仓库多标签切换。

### 核心交付项

- **单仓库核心功能**：
  - 打开本地仓库 / Init / Clone（带进度展示与取消）。
  - 提交图（`gix` 分页 revwalk + 增量泳道布局 + GPUI 自绘 + 虚拟滚动 + Refs 徽标）。
  - 提交详情与 Diff 查看器（Unified & Side-by-Side 切换、`tree-sitter` 语法高亮、行内词级高亮、大文件截断保护）。
  - 工作区变更视图：Staged / Unstaged / Untracked 列表、文件级 Stage / Unstage / Discard、Commit & Amend（支持最近 commit message 历史）。
  - 左侧仓库导航：Local Branches / Remote Branches / Tags / Stashes（创建、切换、删除、重命名分支；基础 Stash 创建/应用/弹出/删除）。
  - 远端操作：Fetch / Pull / Push（兼容本机 GCM 与 SSH Agent，展示错误详情）。
  - 底部可折叠 **命令日志面板**。
  - 基础外部打开：在资源管理器中显示、在终端中打开。
- **多仓库基础能力**：
  - Repository Manager / Recent Repositories（搜索、Pin、排序、无效路径清理）。
  - 顶部多标签页，每标签独立 `RepoView`（切 Tab 保留选中与草稿状态）。
  - 支持“在新窗口打开仓库”，共享底层 `RepoEntity`。
  - 单激活仓库 `notify` 双通道监听。

### 验收标准（DoD）

- 在 5 万+ 提交的真实仓库上，打开到提交图首帧渲染 `< 100ms`，滚动流畅不掉帧。
- 同时打开 5 个仓库标签页，可完整走通“修改代码 → 查看 Diff → 暂存 → 提交 → 切分支 → Push”，无 `index.lock` 冲突、无黑框闪烁。

---

## M2：Workspace 多仓库完整版 + 进阶 Git 能力

**目标**：成为真正的 **Fork 级替代品 + Workspace 增强版**，覆盖绝大多数团队日常复杂 Git 操作与多仓库协同场景。

### 核心交付项

- **Workspace 体系**：
  - 命名 Workspace 创建/编辑/切换/分组/颜色标识，配置持久化与重启恢复。
  - 左侧 **Repositories 面板**：分组、搜索、Pin、实时状态徽标（分支、dirty ●、ahead/behind ⇡⇣、冲突警告）。
  - `.gitworkspace` 团队共享文件导入与导出（相对路径解析 + 缺失仓库一键 Clone）。
  - 全局 **命令面板（`Ctrl+P`）**（模糊搜索仓库/Workspace/分支/提交/动作）与快捷键切仓库（`Ctrl+Tab`、`Alt+1..9`）。
  - 后台仓库低频错峰轮询与 `gix` 句柄 LRU 回收策略落地。
- **进阶 Git 操作**：
  - **行级 / Hunk 级暂存、取消暂存、丢弃**（完整覆盖未追踪文件 `add -N`、CRLF、尾行无换行符边界）。
  - Merge / 非交互式 Rebase / Cherry-pick / Revert / Reset（Soft/Mixed/Hard）/ Reflog 浏览与恢复。
  - 仓库进行中状态检测横幅（Merge/Rebase/Cherry-pick 暂停态的 Continue/Skip/Abort）+ **外部 Diff / Merge 工具无缝集成**（自动探测 VS Code、Beyond Compare、KDiff3、WinMerge、P4Merge）。
  - 文件历史（`git log --follow -M`）+ 可钻取 Blame（点击行跳 Commit 或继续追溯父提交）。
  - 任意提交的文件树浏览器（预览与外部打开）。
  - 提交图高级搜索与过滤（关键字 `--grep`、作者 `--author`、路径、时间范围、仅当前分支/全部分支）。
  - 子模块管理（状态、更新、同步、`.gitmodules` 编辑、双击新标签打开）。
  - 补丁管理（`format-patch` / `am` / `apply`）与 Archive 导出。
  - 自定义脚本配置（右键/命令面板触发）与外部编辑器/终端预设扩展。
  - 多语言 i18n 框架落地（内置 `zh-CN` / `en-US`）。

### 验收标准（DoD）

- 加载包含 25 个仓库的 `.gitworkspace`，常驻内存与 CPU 占用可控（仅激活+固定仓库开 watcher，无事件风暴），徽标刷新不阻塞主窗口交互。
- 行级/hunk 级暂存通过自动化集成测试矩阵（LF/CRLF、无尾换行、untracked、rename、二进制）。
- 遇到合并冲突时可一键唤起已配置的外部合并工具并自动感知解决状态。

---

## M3：旗舰自研模块、Workspace 智能协同与 Git Extensions 深度补齐

**目标**：交付最具差异化的两个重型自研模块（内置三方冲突解决器 + 可视化交互式 Rebase）以及 Workspace 级批量协同能力，基本完成对 Git Extensions 核心能力的 ~95% 覆盖。

### 核心交付项

- **内置三方冲突解决器**：
  - 基于 Git Index 3-stage（`:1:` Base / `:2:` Ours / `:3:` Theirs）的无损三方视图 + 底部可编辑结果区。
  - 冲突块一键采纳（Ours / Theirs / Both）、语法高亮、未解决冲突导航、一键保存并标记已解决。
  - 专门处理 Modify/Delete、二进制（含图片预览对比）、子模块指针冲突。
- **可视化交互式 Rebase**：
  - 自回调 IPC（`simplegit.exe --git-editor-ipc`）接管 `GIT_SEQUENCE_EDITOR` 与 `GIT_EDITOR`。
  - 拖拽重排提交、批量标记 `pick / reword / edit / squash / fixup / drop`、插入 `exec / break`、联动查看提交 Diff。
- **Workspace 级高阶能力**：
  - **Workspace 总览仪表盘**：全仓库健康状态一屏纵览（分支、dirty、ahead/behind、冲突、stash、最近提交）与一键跳转。
  - **批量操作**：全部 Fetch、全部 Pull（支持 ff-only 选项），输出逐仓库成败汇总报告与失败项一键重试。
  - **跨仓库搜索**：并行 `git grep` 代码搜索与跨仓库提交信息搜索，结果分组跳转。
  - 仓库健康提示（落后远端、存在冲突、长期未清理 stash、detached HEAD 高亮）。
- **Git Extensions 长尾核心能力补齐**：
  - Bisect 可视化向导条。
  - 内置 Git Flow 工作流支持（Feature / Release / Hotfix）。
  - Git LFS 封装（追踪规则、pull/fetch/prune、文件锁管理与缺失提示）。
  - GPG / SSH 签名提交与签名校验徽标。
  - 仓库统计面板（提交趋势、贡献者排行、活跃时段）。
  - **Windows 资源管理器右键集成**（零提权 HKCU 注册表安装/卸载，支持一键在 SimpleGit 打开目录或查看文件历史）。

### 验收标准（DoD）

- 可完全脱离外部工具，在 SimpleGit 内完成多文件三方冲突解决与复杂交互式 Rebase（含 squash + reword + 中途冲突恢复）。
- 在 20+ 仓库的 Workspace 上执行“全部 Fetch”与跨仓库 `git grep`，界面全程响应流畅且异常仓库清晰聚合报告。

---

## M4：插件体系与周边生态（Post-1.0）

**目标**：补齐原 Git Extensions 无法直接迁移的插件生态与 IDE 联动体验，并按需扩展跨平台发行。

### 核心交付项

- **插件宿主体系**：
  - 基于 M1–M3 预留的 Command Registry / Event Bus / Contribution Points，接入 `wasmtime` WASM 沙箱插件与外部进程插件（JSON-RPC over stdio）。
- **代码托管平台集成**：
  - GitHub / GitLab / Gerrit / Bitbucket 轻量集成（优先复用 `gh` CLI 或 REST API）：在提交/分支旁显示 PR/MR 与 CI 状态徽标、一键创建/跳转 PR。
- **IDE 协同扩展**：
  - 配套 VS Code 扩展（TypeScript）：一键在 SimpleGit 中打开当前仓库、定位当前文件历史或当前行 Blame。
- **跨平台与分发**：
  - Windows 安装包（MSI / NSIS / Winget manifest）与自动更新通道；按需求补齐 macOS / Linux 的 `simplegit-platform` 实现与打包。

---

## 关键技术风险与应对策略

| 风险项 | 影响程度 | 应对策略 |
|-------|---------|---------|
| `gpui` / `gpui-component` API 变动快或 Windows 下 IME/焦点细节有 Bug | 高 | M0 阶段优先做真实 Windows 冒烟验证并锁定版本；将 `gpui-component` 封装在薄适配层后，降低上游升级改造成本 |
| 大型仓库（如游戏客户端/Monorepo）工作区构建事件风暴导致卡顿 | 高 | M1 即实现双通道监听 + 忽略目录预过滤 + 窗口失焦合并刷新；M2 严格执行 watcher 数量上限与 `--no-optional-locks` |
| `gix` 与 `git.exe` 在 Windows 特殊配置下的行为细微不一致 | 中 | 明确只读高速路径与权威 CLI 路径边界，工作区状态与全部写操作统一信任 `git.exe`，为关键边界建真实仓库回归测试集 |
| 行级暂存 / 交互式 Rebase / 三方冲突解决器的边界用例遗漏 | 高 | 将 Patch 合成器、Todo 解析器、3-Way 合并器全部沉淀在无 UI 的 `simplegit-core` 中，编写覆盖 CRLF/二进制/rename/modify-delete 的自动化集成测试 |
| Windows Defender 实时扫描导致频繁 spawn `git.exe` 变慢 | 中 | 高频点查（revwalk、tree、blob、refs）走进程内 `gix`；后台状态轮询先判文件 mtime 再决定是否启动 `git.exe`，尽量降低进程创建频次 |
