# 可行性与功能清单

## 总结结论

- **Git 能力几乎 100% 可覆盖**：全部写操作与复杂读路径均由 `git CLI` 兜底，高频读路径由 `gix` 加速；Git 本身能做到的能力，SimpleGit 都可以提供。
- **唯二无法原样复刻的项**：**.NET 插件体系**与 **Visual Studio 插件**（平台运行时绑定），分别以 **内置能力 + WASM/外部进程插件体系** 与 **VS Code 扩展 / IDE 外部工具集成** 替代。
- **真正的工作量瓶颈不在可行性，而在三大自绘/交互工程大头**：提交图渲染、可视化交互式 Rebase、内置三方冲突解决器；以及 Windows 平台细节打磨（IME、中文/等宽字体、CRLF、长路径、Shell 集成）。
- **多仓库 + Workspace**：直接做成 **Fork 的超集**（Fork 提供 Repository Manager、多标签、多窗口与 Quick Launch，SimpleGit 在此基础上增加命名 Workspace、`.gitworkspace` 团队共享文件、总览仪表盘、批量 fetch/pull 与跨仓库 grep）。

---

## 1. Git Extensions 功能逐项可行性与里程碑映射

| 功能模块 | 可行性 | 工程难度 | 目标阶段 | 实现路径与关键注意事项 |
|---------|--------|---------|---------|----------------------|
| 提交图 + 过滤搜索 | ✅ 可行 | 中-高 | M1 基础 / M2 过滤 | `gix` 流式分页 revwalk + 自研增量泳道算法 + GPUI 自绘；复杂过滤（`--grep`/`--author`/`--since`/路径）走 `git log` 流式解析 |
| 文件历史 + 重命名追踪 | ✅ 可行 | 易 | M2 | `git log --follow -M --numstat`，支持选中任意历史版本与当前/父提交对比 |
| Blame（可钻取） | ✅ 可行 | 易 | M2 | `git blame --porcelain -w -C`，按行点击跳转 commit 或“从该 commit 的父提交继续 blame” |
| 任意版本浏览文件树 / 打开文件 | ✅ 可行 | 易 | M2 | `gix` 遍历 commit tree 与读取 blob，支持预览、语法高亮与导出到临时文件用外部编辑器打开 |
| 工作区状态 + 提交 / Amend | ✅ 可行 | 易-中 | M1 | 状态读取（`git status --porcelain=v2 -z -uall` 保证与 git 语义 100% 一致，含重命名/冲突/子模块状态）；支持 commit message 模板与 history |
| 行级 / hunk 级暂存、取消暂存、丢弃 | ✅ 可行 | 中 | M2 | 解析 diff hunk → 精确重算头行号并生成 patch → `git apply --cached --unidiff-zero`；需特殊处理未追踪文件（`git add -N`）、CRLF 与尾行缺失换行符 |
| 可视化交互式 Rebase | ✅ 可行 | 中-高 | M3 | 自身作为 `GIT_SEQUENCE_EDITOR` / `GIT_EDITOR`（`simplegit.exe --git-editor-ipc`），通过命名管道与主窗口通信，提供拖拽重排/squash/fixup/reword/drop/edit UI |
| Merge / Rebase / Cherry-pick / Revert / Reset / Stash | ✅ 可行 | 易 | M1 Stash / M2 其余 | 统一 `CliRunner` 封装 + 仓库进行中状态检测（`.git/MERGE_HEAD`、`REBASE_HEAD`、`CHERRY_PICK_HEAD`、`REVERT_HEAD`）与顶部状态横幅 |
| 冲突解决 UI | ✅ 可行 | 中-高 | M2 外部 / M3 内置 | M2：无缝调用外部 merge tool（VS Code / Beyond Compare / KDiff3 / WinMerge / P4Merge）；M3：基于 Index 3-stage（`:1:` / `:2:` / `:3:`）的内置三方冲突视图，覆盖文本/二进制/修改-删除/子模块冲突 |
| 分支 / Tag / Remote 管理 | ✅ 可行 | 易 | M1 | `gix` 读取 refs 与上游追踪关系，`git CLI` 执行创建/切换/删除/重命名/设上游/prune/push tag |
| 子模块管理 | ✅ 可行 | 中 | M2 | `git submodule status/update/sync/add/deinit` + `.gitmodules` 解析与编辑；支持双击子模块在新标签打开 |
| 补丁管理（format-patch / am / apply） | ✅ 可行 | 易 | M2 | 纯 `git CLI` 封装，支持选中提交范围批量生成补丁、预览与应用 |
| Bisect | ✅ 可行 | 易 | M3 | `git bisect start/good/bad/skip/reset` 状态机封装为顶部向导条，实时高亮当前待测提交 |
| Git Flow | ✅ 可行 | 中 | M3 | 内置遵循 Git Flow 分支命名规范的实现（读取 `git config gitflow.*`），不强制依赖外部 `git-flow` 脚本 |
| Git LFS | ✅ 可行 | 易 | M3 | 自动检测 `git lfs version`，支持 LFS 追踪规则查看/添加、pull/fetch/prune、文件锁（lock/unlock），缺失环境时明确提示 |
| GPG / SSH 提交签名 | ✅ 可行 | 中 | M3 | 支持 `git commit -S` 签名；通过 `git log --format=%G?...` / `git verify-commit` 解析签名状态并渲染已验证/未信任/无效徽标 |
| Archive 导出 | ✅ 可行 | 易 | M2 | `git archive --format=zip/tar.gz` 导出任意提交/分支/标签 |
| Reflog | ✅ 可行 | 易 | M2 | `git reflog --format=...`（或 `gix` reflog 读取），支持查看误操作历史并一键 reset/checkout/cherry-pick 恢复 |
| 命令日志面板 | ✅ 可行 | 易 | M1 | `CliRunner` 统一记录每条命令的参数、耗时、退出码、stdout/stderr，支持复制命令与过滤错误 |
| 自定义脚本 / 外部 diff & merge 工具 | ✅ 可行 | 易 | M2 | 支持环境变量占位符（`{repo}`, `{commit}`, `{branch}`, `{file}`），配置化注册到右键菜单与命令面板 |
| 多语言 i18n | ✅ 可行 | 易 | M2 | 使用 `rust-i18n`（或 `fluent`），首发内置简体中文（`zh-CN`）与英文（`en-US`） |
| 统计（commit 数、贡献者、热力图等） | ✅ 可行 | 易 | M3 | 后台流式聚合提交历史（作者、时间分布、增删行），独立标签页展示 |
| 资源管理器右键集成 | ✅ 可行 | 中 | M3 | Windows 注册表菜单动词（`HKCU\Software\Classes\Directory\Background\shell\SimpleGit` 等，无需管理员权限），Win11 经典菜单与现代右键菜单按需通过 sparse package 增强 |
| 终端 / 编辑器打开 | ✅ 可行 | 易 | M1 基础 / M2 完善 | 自动检测 Windows Terminal / PowerShell / Git Bash 与 VS Code / Cursor / Rider / Notepad++，允许用户自定义命令 |
| Gerrit / GitHub / GitLab / Bitbucket 集成 | ✅ 可行 | 中 | M4 | 通过 REST API 或外部 CLI（如 `gh`）读取 PR/MR/CI 状态与快捷跳转，不与核心 Git 引擎耦合 |
| **.NET 插件体系** | ❌ 不兼容 | — | M4 替代 | 替代：高频能力直接内置 + 全新插件机制（`wasmtime` WASM 沙箱插件 + 外部进程 JSON-RPC 插件）；原 .NET 插件无法复用 |
| **Visual Studio 插件** | ❌ Rust 无法直接编写 VS 扩展 | — | M4 替代 | 替代：提供 TypeScript 编写的 VS Code 扩展（一键在 SimpleGit 打开当前文件历史/Blame/仓库）+ 通用 IDE 外部工具 CLI 入口 |

---

## 2. 多仓库 + Workspace 功能清单

### 2.1 组织模型

- **Recent Repositories（Fork 式）**：记录所有打开过的仓库，支持模糊搜索、收藏固定（Pin）、按最近使用/名称排序、快速清理无效路径。
- **Workspace（命名工作区）**：把一组关联仓库（例如游戏项目的 `client` / `server` / `tools` / `proto`）组织为命名工作区，支持分组、自定义别名、颜色标识与独立视图状态恢复。
- **可共享工作区文件（`*.gitworkspace`）**：采用相对路径（基于 `.gitworkspace` 文件所在目录解析）存储仓库列表与分组，可直接提交到主仓库或团队共享，新成员双击打开即可拉起全部关联仓库。

### 2.2 核心交互与能力

| 能力 | 目标阶段 | 说明 |
|------|---------|------|
| 仓库打开 / Clone / Init / Recent 列表 | M1 | Repository Manager 首页与快速打开弹窗 |
| 多标签页（每仓库独立状态） | M1 | 每个 Tab 对应独立 `RepoView`，切换不丢失滚动位置、选中提交、筛选条件与草稿 commit message |
| 多窗口打开 | M1 | GPUI 原生多窗口，支持“在新窗口打开仓库”，共享底层 `RepoEntity` 数据缓存 |
| Workspace 命名分组与切换 | M2 | 顶部 Workspace 选择器 + 持久化到配置目录；启动自动恢复上次活动 Workspace |
| 左侧 Repositories 面板 + 状态徽标 | M2 | 支持搜索、分组折叠、Pin 固定；展示当前分支、dirty 文件数（●）、ahead/behind（⇡/⇣）、冲突警告（!） |
| `.gitworkspace` 导入与导出 | M2 | 导出时自动转为相对路径；导入时检测缺失路径并支持一键 Clone 补齐 |
| 全局命令面板（`Ctrl+P`） | M2 | 统一模糊检索：切换仓库 / 切换 Workspace / 切换分支 / 跳转提交 / 执行 Git 操作 |
| 快捷键切换仓库 | M2 | `Ctrl+Tab` MRU 切换、`Alt+1..9` 按索引切换标签 |
| Workspace 总览仪表盘 | M3 | 一屏查看当前 Workspace 全部仓库状态（分支、dirty、ahead/behind、最近提交、冲突/stash），支持按健康状态筛选与点击跳转 |
| 批量操作 | M3 | “全部 Fetch”、“全部 Pull（可配置 fast-forward only）”、“全部打开终端/资源管理器”，执行后展示逐仓库结果汇总与失败重试 |
| 跨仓库搜索 | M3 | 并行调用 `git grep` 搜索代码，以及跨仓库按提交信息/作者搜索 commit，结果按仓库分组跳转 |
| 仓库健康提示 | M3 | 自动高亮落后远端、处于 merge/rebase 冲突中、存在未清理 stash 或 detached HEAD 的仓库 |

### 2.3 多仓库资源管控原则（架构红线）

当一个 Workspace 包含 20–50 个仓库时，资源管控必须从 M1 起内置到架构中：

1. **Watcher 分级**：仅对「当前激活仓库 + 已 Pin 仓库」（设上限，默认 ≤ 8）开启 `notify` 文件系统监听；其余后台仓库不常驻 watcher。
2. **后台低频错峰轮询**：后台仓库采用错峰低频刷新（仅在窗口聚焦且空闲时检查 `.git/HEAD`、`.git/index` mtime 与轻量 `status`），避免同时启动数十个 `git.exe` 进程造成 CPU/IO 尖峰。
3. **`gix` 句柄懒加载与 LRU 回收**：仅在打开或刷新仓库时初始化 `gix::ThreadSafeRepository`，超出 LRU 缓存上限的非激活仓库自动释放内存映射与对象缓存。
