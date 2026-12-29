# M0 技术验证（Spike）实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) + CMake + Ninja · Git `2.56.1.windows.1` · 桌面分辨率 `1920x1080`，系统缩放 `100%`（96 DPI）

## 1. 锁定的依赖版本（`Cargo.lock`）

| 组件 | 版本 | 说明 |
|------|------|------|
| `gpui-kit` | `1.2.0` | 统一门面（`default-features = false`，`features = ["gpui-pre", "component", "assets"]`）；无 `x11` / `web-threads` |
| `gpui` | `0.3.0` | 由 `gpui-kit` 锁定（`gpui-pre-*` 家族） |
| `gpui-base` | `1.2.0` | 输入引擎、虚拟列表、Root 等基础设施 |
| `gpui-component` | `1.2.0` | `gpui_kit::component` 重导出；按需导入 `Button`、`Input`、`Theme`、`h_flex`、`v_flex` 等 |
| `gpui_platform` / `gpui_platform_windows` / `gpui_renderer_d3d11` | `0.3.0` | Windows DirectX 11 渲染后端 |
| `gix` | `0.91.0` | `default-features = false`，`features = ["sha1", "parallel"]`（无网络传输特性） |
| `directories` | `6.0.0` | 配置 / 缓存目录解析 |
| `chrono` | `0.4.46` | 时间戳与 `DateTime<Utc>` 序列化 |
| `uuid` | `1.30.0` | Workspace / Repo id |
| `serde` / `serde_json` | `1.0.230` / `1.0.157` | 领域模型序列化 |
| `tempfile` | `3.27.0` | 集成测试临时仓库 |

编译耗时参考：首次 `cargo check --workspace` 全量拉取并检查约 `1m34s`（后续增量检查 `1–4s`）。

## 2. 实测发现与设计修正

1. **GPUI 0.3.0 的推荐入口是 `gpui-kit` 门面**
   `gpui 0.3.0` 以 `gpui-pre-*` 系列 crate 发布，`gpui-kit 1.2.0` 负责把 `gpui 0.3.0`、`gpui-base 1.2.0`、`gpui-component 1.2.0`、`gpui-kit-assets 1.2.0` 及配套宏锁定在一起，并提供 `gpui_kit::application()` / `gpui_kit::init(cx)` / `gpui_kit::open_window(...)`（自动挂载 `Root`）。
   因此 `simplegit-ui` 依赖 `gpui-kit` 并通过 `gpui_kit::component::*` 使用 `gpui-component`，避免手工对齐宏与平台适配版本。
2. **`gix::ThreadSafeRepository` 需要 `parallel` 特性才是 `Send + Sync`**
   `gix 0.91` 在 `default-features = false` 时明确不是 `Send`；开启 `features = ["parallel"]` 后 `GixRepo` 才满足 `Send + Sync`（已由 `gix_repo_is_send_and_sync` 测试锁定），可安全放入后台任务捕获与跨线程共享。
3. **`gix::Reference::peel_to_id_in_place` 已废弃**，应改用 `peel_to_id()`；annotated tag 可被正确剥离到目标提交，与轻量 tag 行为一致。
4. **`directories 6.0` 的 Windows 配置目录布局**
   `ProjectDirs::from("", "", "SimpleGit").config_dir()` 在 Windows 返回 `<RoamingAppData>\SimpleGit\config`。为与 `docs/architecture.md` 中 `%APPDATA%\SimpleGit\` 的目录树保持一致，`WindowsPlatformServices` 在探测到末级目录名为 `config` 时取其父目录作为 `config_dir()`；`cache_dir()` 仍使用 `<LocalAppData>\SimpleGit\cache`。
5. **gix 分页游标为 M0 的 offset 游标（锚定起始 tip）**
   每页重新以固定排序（`Sorting::DateOrder`）从 tip 遍历并 `skip(offset)`，保证固定仓库状态下分页无重复、无遗漏且 `HEAD` 移动不影响续页；后续 M1 如需超大历史性能可替换为增量游标。
6. **Cargo `unused_dependencies` 告警约束**
   M0 阶段 `simplegit-workspace` 仅含领域模型桩，不依赖 `simplegit-core` / `simplegit-platform`；`simplegit-ui` 通过顶栏 “Workspace: 默认工作区” 实际使用了 `simplegit-workspace::Workspace`。待 M1/M2 落地后按实际使用补齐 `workspace → core/platform` 依赖边，保持零告警。

## 3. 验证结果

### 3.1 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets`：零警告
- `cargo test --workspace`：**25 个测试全部通过**
  - `simplegit-platform`：7 个（`\\?\` 前缀剥离、UNC 转换、路径键大小写/分隔符无关、`directories` 目录、词法规范化等）
  - `simplegit-workspace`：3 个（JSON 往返无损、路径辅助、新建 Workspace）
  - `simplegit-core` 集成测试（真实临时仓库）：
    - `cli_runner`：5 个（中文文件名/提交信息无八进制转义、非零退出结构化错误、8 线程并发 `git add` 无 `index.lock` 冲突、`CommandRecord` 全字段 + 订阅者回调、运行中命令 `sleep 30` 取消并在 10s 内返回 `CliError::Cancelled`）
    - `gix_repo`：10 个（标准仓库/子目录/linked worktree 发现、非仓库返回 `NotARepository`、空仓库 unborn、分支/远端/Tag/annotated tag 剥离、detached HEAD、25 提交 10/10/5 分页合并父节点、单提交详情、`Send + Sync`、1000 提交基线）
- `cargo tree`：`simplegit-platform`、`simplegit-core`、`simplegit-workspace` 均无 `gpui` / `gpui-component` 依赖
- **revwalk 基线**（debug 构建，1000 提交线性历史，`fast-import` 生成）：首页 500 条约 `107ms`，第二页 500 条约 `114ms`（M0 offset 游标会重走前缀，后续可优化）

### 3.2 `--git-editor-ipc` 早分发

```
$ simplegit.exe --git-editor-ipc
simplegit: --git-editor-ipc helper mode is reserved for the M3 interactive rebase and is not enabled in M0
exit code = 2，耗时约 1.1s（未初始化 GPUI、无窗口）
```

### 3.3 Windows 11 GUI 实测（debug 构建 `simplegit.exe`）

通过真实启动窗口 + 截屏 + Windows UI Automation（GPUI AccessKit 暴露了 `Zed::Window` 下的 Button / Edit 控件）逐项验证：

| 验证项 | 结果 |
|--------|------|
| DirectX 11 渲染启动 | ✅ 窗口正常显示（标题 `SimpleGit`），stderr/stdout 无错误日志 |
| 真实仓库加载（命令行参数传入） | ✅ 启动参数 `target/m0-demo-repo` 自动加载：`HEAD main (branch)` + 完整 OID、本地分支 2 · 远端分支 0 · 标签 0、`git status --porcelain=v2`（工作区干净）、提交历史首批 3 条（含中文提交信息与作者） |
| `CliRunner` 命令日志 | ✅ 显示 `READ` 徽标、完整注入参数（`-c core.quotepath=false ... --no-optional-locks status ...`）、`exit 0`、耗时（111ms）与 `repo:` 路径；加载第二个仓库后两条记录按最新在前排列 |
| 深色 / 浅色主题运行时切换 | ✅ 点击“切换到深色主题”后标题栏外全部表面（卡片、输入框、按钮、等宽 SHA、徽标）立即重绘为深色；再次切换回浅色正常 |
| 多标签独立状态 | ✅ 点击“+ 新建标签”生成“标签 2”（空输入、空状态）；在标签 2 输入 `m0-demo-repo-2` 并加载 → 标题变为 `m0-demo-repo-2`，显示 `HEAD dev (branch)`、本地分支 1 · 远端分支 1 · 标签 1、1 条提交；切回标签 1 后其 IME 文本与 `m0-demo-repo` 的 3 条提交仍在；点击标签 1 的 `×` 关闭后自动切到剩余标签且输入框仍为 `m0-demo-repo-2` |
| 多窗口 | ✅ 点击“新窗口”出现独立窗口 `SimpleGit — 新窗口`（顶栏徽标为“副窗口”，单标签“标签 1”）；点击副窗口“关闭窗口”后副窗口消失、进程存活、主窗口状态与输入完全保留且可继续切换主题 |
| 中英混排 + 等宽字体 | ✅ 微软雅黑 UI + Cascadia Mono 正常显示中文提交信息、作者与等宽短 SHA / 命令参数 |
| 中文文本输入 | ✅ 通过 UIA `ValuePattern.SetValue` 写入 `中文输入测试：你好 SimpleGit 简易客户端 (#1)` 并读回一致，切换标签后保留（走 GPUI 输入实体，非离屏绘制） |
| Windows 中文 IME 组合输入 | ⚠️ **待人工复核** — 自动化无法驱动微软拼音/搜狗候选窗，需人工在“冒烟验证”输入框中切换真实中文输入法确认候选框定位与上屏 |
| HiDPI 缩放 | ⚠️ **待人工复核** — 本机系统缩放为 100%（96 DPI），未在 125% / 150% / 200% 下实测 |

> 测试用截图与 UIA 探测脚本位于 `target/`（已被 `.gitignore` 忽略），不作为源码提交。

## 4. 对后续里程碑的启示

- GPUI AccessKit 已暴露稳定的可访问性名称（按钮文本 / 输入框 placeholder），M1 起可直接基于 UIA 或 `gpui_kit::driver` 编写真实窗口 UI 回归测试。
- `gpui_kit::open_window` 自带 `Root` 挂载；`Theme::change` 会刷新所有窗口，多窗口主题同步无需额外代码。
- `InputState` 使用 `Entity` 保存在标签状态中即可天然实现切换标签保留输入；关闭标签时随实体一起释放。
- `CliRunner` 的按仓库 FIFO 写锁、参数注入、取消与取消子进程树（Windows `taskkill /T /F`）已在真实仓库并发与长耗时命令场景验证通过，M1 可直接在其上封装 status/diff/branch/fetch/push 等具体命令 API。
