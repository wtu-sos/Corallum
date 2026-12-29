# SimpleGit 设计文档总览

SimpleGit 是一个基于 **Rust + GPUI + gix (gitoxide) + git CLI** 构建的现代桌面 Git 客户端，目标是在保持原生级启动与渲染性能的前提下，覆盖 **Git Extensions ~95% 的 Git 能力**，并提供超越 **Fork** 的 **多仓库与 Workspace** 体验。

## 已确认的核心架构决策

| 维度 | 决策 | 说明 |
|------|------|------|
| **目标平台** | Windows 优先，核心跨平台 | Windows 11 为首发与深度集成目标（资源管理器右键、GCM 凭证、Win 原生体验）；`simplegit-core` 与 UI 主体不绑定 Win32，平台差异收敛到 `simplegit-platform`，保留 macOS/Linux 扩展能力 |
| **Git 引擎策略** | `gix` + `git CLI` 混合架构 | 高频只读路径（revwalk、refs、commit/tree/blob 对象读取）优先走 `gix`；全部写操作及语义复杂的读操作（blame、follow、diff3、LFS、submodule）走统一封装的 `CliRunner`（`git.exe`） |
| **UI 技术栈** | `gpui` + `gpui-component` | 通用控件（分栏 Dock、Tabs、虚拟列表、表格、输入框、Popover、主题）复用 `gpui-component`；自研精力聚焦于提交图、Diff 视图、三方冲突解决器、交互式 Rebase 等 Git 专属自绘模块 |
| **高难模块排期** | M2 外部合并工具 + M3 内置三方解决器 | M1 打通日常高频工作流与多标签；M2 交付完整 Workspace、行/hunk 暂存与外部 merge tool 集成；M3 集中攻克内置三方冲突解决器与可视化交互式 Rebase |
| **插件与生态** | 前置扩展点，M4 落地插件宿主 | M1–M3 在内部统一通过 Command Registry / Event Bus / Menu Contribution 解耦，M4 再接入 WASM（`wasmtime`）与外部进程插件，以及配套 VS Code 扩展 |

## 本地基线环境（已验证）

- **OS**: Windows 11 Enterprise (`10.0.26300`)
- **Rust / Cargo**: `1.100.1`
- **Git**: `2.56.1.windows.1`

## 文档导航

1. **[可行性与功能清单](./feasibility-and-features.md)**
   Git Extensions 功能逐项可行性、实现路径、已知边界与 M1–M4 里程碑归属；多仓库 + Workspace 能力清单。
2. **[系统架构设计](./architecture.md)**
   Cargo Workspace crate 划分、依赖关系、`gix` 与 `git CLI` 职责边界、并发与 GPUI Entity 状态模型、多仓库资源管控、持久化与 `.gitworkspace` 格式、平台抽象层、UI 布局与扩展点设计。
3. **[核心重难点技术深潜](./technical-deep-dives.md)**
   针对五个高风险/高工程量模块的详细设计：提交图分页与泳道绘制、Diff 与行/hunk 级暂存（含 Windows CRLF/未追踪文件边界）、跨进程 `GIT_SEQUENCE_EDITOR` 交互式 Rebase、基于 Index 3-stage 的内置三方冲突解决器、多仓库文件监听与 Windows 性能调优。
4. **[开发路线图（M0–M4）](./roadmap.md)**
   从 M0 技术验证（Spike）到 M4 生态扩展的分阶段交付项、验收标准（DoD）与主要技术风险及应对策略。
