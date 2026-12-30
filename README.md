# Corallum

<img src="assets/icon.svg" alt="Corallum icon" width="120" align="right">

> 轻量、快速、无付费墙的现代原生桌面 Git 客户端 —— 专注于大仓库流畅体验与多仓库协同（Workspace）。

**Corallum** 源自拉丁语，意为“珊瑚群体”。珊瑚靠分枝生长成群：每一枝是一次 `branch`，整片珊瑚群则是多仓库协同的 **Workspace**。它结合了极简瑞士风格（Swiss Coral）界面、日常高频工作流与进阶 Git 能力，开源免费（Apache-2.0）。

## 核心功能

### 历史浏览与提交图
- **流畅提交图**：打开大仓库即可快速浏览首屏历史，支持向下滚动持续加载；多分支泳道自适应压缩，避免遮挡提交标题。
- **Fork 风格分支侧栏**：支持文件夹树形分组、搜索过滤、分支置顶（Pin）、仅看某分支（Only）和显示/隐藏切换，以及完整的右键菜单操作。
- **快速定位与筛选**：支持按提交信息、作者、路径与范围筛选；按 `Ctrl+F` 聚焦搜索，直接输入 7–40 位 SHA 即可跳转；分支/标签右键支持一键 **跳转到最新提交**。
- **Reflog 时序视图**：默认隐藏无变化的 `reset: moving to HEAD` 噪声记录，用时间轨与操作类型徽标清晰展示 `HEAD` 的状态流转，方便安全找回误删分支或误重置提交。
- **跨重命名历史与 Blame**：查看单个文件的跨重命名演进历史，或逐行 Blame 并向父提交继续追溯。
- **提交文件树**：无需切分支即可浏览任意历史提交的目录与文件内容，支持**递归搜索过滤**与文件快照另存为。
- **仓库统计**：一键查看贡献者排行、按月提交趋势与 24 小时活跃分布。

### Diff 查看、暂存与提交
- **代码 Diff**：支持 Unified / Split 双栏切换、语法高亮、**词级（Inline / Word）改动高亮**、大文件保护与外部 Diff 工具联动。
- **图片 Diff**：支持 PNG / JPG / GIF / WebP / BMP / ICO / SVG 的**并排对比**与可拖动**卷帘（Swipe）对比**，附带棋盘格透明背景、像素尺寸与体积变化。
- **灵活暂存**：支持文件列表/目录树视图、双击快速暂存/取消暂存、`Ctrl+Click` 多选批量操作，以及 **Hunk 级与单行级** 暂存/取消暂存/丢弃。
- **提交与检查**：支持 Amend、GPG/SSH 提交签名、历史提交信息一键复用，以及并行的 **Pre-commit Hooks** 提交前检查（失败时可返回编辑、重试或跳过本次提交）。

### 进阶 Git 操作
- **Fixup! / Autosquash 快捷流**：提交右键菜单支持一键创建 `fixup!` 提交、执行 Fixup 并 Autosquash，以及对既有 `fixup!` / `squash!` 提交一键折叠。
- **一键撤销（`Ctrl+Z`）**：在本次会话内记录可逆操作（提交、Amend、Reset、切换分支、删除本地分支、创建 Stash、双击暂存/取消暂存），一键撤销且不抢占输入框的文字撤销。
- **内置三方冲突解决器**：提供 Ours / Base / Theirs 三方对比与合并结果编辑，也支持调用外部合并工具。
- **可视化交互式 Rebase**：直观调整提交顺序与操作动作（pick / reword / edit / squash / fixup / drop），并可插入断点。
- **完整日常工具箱**：Bisect 二分排查向导、Git Flow 工作流、Git LFS 状态/追踪/文件锁、子模块浏览与更新、Patch 导入导出与 Zip 归档导出。
- **浏览器快捷跳转**：识别 GitHub / GitLab / Gitee / Bitbucket 远程地址后，右键可直接在浏览器打开提交、分支或创建 PR / MR。

### 多仓库与 Workspace
- **命名工作区**：按项目或环境组织多个仓库，顶部仓库标签页自动跟随当前工作区切换；支持 `.gitworkspace` 文件导入/导出。
- **工作区仪表盘**：集中查看所有仓库的分支、未提交变更、落后/领先与冲突状态，支持批量 **Fetch / Pull** 及一键重试失败项。
- **跨仓库并行搜索**：同时在当前工作区所有仓库中检索代码或提交信息。
- **仓库管理**：集中管理最近仓库（搜索、置顶、排序、清理失效路径），支持打开、初始化、带进度与取消的 Clone，以及多窗口打开。

### 扩展性与桌面体验
- **插件系统**：内置插件管理与安全沙箱，支持命令面板、工具栏、提交/分支/文件右键菜单及自定义 **Inspector 标签页**；仓库自带 `theme-switcher`、`commit-template`、`release-notes`、`branch-lint`、`large-file-audit` 等示例插件（详见 [插件说明](plugins/README.md)）。
- **自定义脚本**：在设置中配置常用脚本，随时从命令面板（`Ctrl+P`）快速执行。
- **界面与可用性**：浅色 / 深色双主题、中英双语（`zh-CN` / `en-US`）、常驻细滚动条、按钮悬停 10 秒功能提示、Windows 资源管理器免提权右键菜单（在 Corallum 中打开）、可折叠命令日志面板，以及免打扰的新版本检查。

## 下载与使用

1. 前往 [GitHub Releases](https://github.com/wtu-sos/Corallum/releases) 下载最新版 Windows 便携包（`corallum-*-x86_64-windows-portable.zip`）。
2. 解压后直接运行 `corallum.exe`（需本机已安装 Git 并加入 `PATH`）。
3. 可选在命令行中传入仓库路径直接打开：
   ```powershell
   .\corallum.exe D:\path\to\repo
   ```

## 常用快捷键

| 快捷键 | 功能 |
|--------|------|
| `Ctrl+P` / `Ctrl+Shift+P` | 打开命令面板（快速切仓库、分支、工作区、执行脚本与插件） |
| `Ctrl+F` | 聚焦当前视图搜索框（提交图 / Reflog / 文件树） |
| `Ctrl+Z` | 撤销上次可逆 Git 操作（焦点不在文本输入框时） |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | 切换下一个 / 上一个仓库标签页 |
| `Alt+1` – `Alt+9` | 直接切换到第 1–9 个仓库标签页 |
| `Esc` | 关闭当前弹层或命令面板 |

## 从源码构建（开发者）

需要 **Rust 1.100+**（MSVC）与 **Git 2.56+**：

```powershell
cargo run --release -p corallum-app
```

架构设计、开发路线图、技术深潜与发布说明等开发者文档请见：

- [文档总览](docs/README.md)
- [系统架构](docs/architecture.md)
- [功能与可行性清单](docs/feasibility-and-features.md)
- [开发路线图](docs/roadmap.md)
- [插件说明与示例](plugins/README.md)
- [Release 冒烟检查清单](docs/release-smoke-checklist.md)

## 许可证

[Apache License 2.0](LICENSE)
