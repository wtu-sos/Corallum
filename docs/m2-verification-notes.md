# M2（Workspace + 进阶 Git + 外部合并工具）实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) · Git `2.56.1.windows.1`
> 说明：仓库 crate 已由 `simplegit-*` 统一重命名为 `corallum-*`；本阶段沿用 `corallum-*` 命名体系。

## 1. 新增依赖与平台配置

- `toml = "0.8"`（`corallum-workspace`）：持久化 `<config_dir>/config.toml`（语言、外部工具预设、自定义脚本）。
- `tempfile`（`corallum-core`）：由 `dev-dependencies` 提升至 `dependencies`，用于外部 Diff/Merge 时导出 `:1:`/`:2:`/`:3:` 临时文件并在退出后自动清理。
- `crates/corallum-app/build.rs`：Windows MSVC 下通过 `/STACK:8388608` 将主线程默认栈由 1 MiB 提升至 8 MiB（修复 unoptimized debug 构建下 GPUI / `gpui-component` 深层元素树在主线程布局绘制阶段溢出的问题；release 构建默认无溢出）。

## 2. 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告、零错误
- `cargo tree -p corallum-platform -p corallum-core -p corallum-workspace -e normal`：零 `gpui` / `gpui-component` 依赖
- `corallum.exe --git-editor-ipc`：跳过 GPUI 初始化，退出码 `2`（约 `1076ms`）
- `cargo test --workspace`：**112 个测试全部通过**
  - `corallum-platform`（12 个）：含外部工具 `$BASE`/`$LOCAL`/`$REMOTE`/`$MERGED` 含空格/UTF-8 路径展开
  - `corallum-core`（75 个）：
    - lib 单元测试 17 个：新增 `operation_state`（`MERGE_HEAD`、`rebase-merge`/`rebase-apply` 步数、`REBASE_HEAD`、`CHERRY_PICK_HEAD`、`REVERT_HEAD`、`BISECT_LOG`）
    - `tests/gix_repo.rs` 15 个：新增 `GixHandleCache` LRU 提升、超容（15 > 12）淘汰、透明重开与显式 `evict`/`clear`
    - `tests/patch.rs` 7 个：单 Hunk 暂存/取消暂存、Hunk 内离散多行、CRLF + 无尾换行、未追踪 `git add -N` + 全部取消恢复未追踪、unborn `HEAD` 使用 `git rm -f --cached`、丢弃单 Hunk、二进制与 mode-only 拒绝
    - `tests/advanced_ops.rs` 4 个：Merge `--no-ff`/Cherry-pick/Revert/Reset（Soft/Mixed/Hard）/Reflog 恢复、Rebase 冲突暂停与 Abort、Merge 冲突 `checkout --ours/--theirs` + `mark_resolved` + Continue、Windows PowerShell mock 外部合并工具（含 `AA` 缺失 `:1:` Base 阶段）
    - `tests/m2_query_and_io.rs` 5 个：`search_commits`（`--grep`/`--author`/路径）、`file_history --follow -M` 跨重命名 + `file_blame --porcelain` 钻取 `previous` 父提交、`gix` 文件树浏览与历史已删除文件读取、`format-patch` + `am` + `archive --format=zip`、子模块状态 listing 与 update
    - 保留 M0/M1 测试：`cli_runner` 7、`diff` 6、`ops` 9、`status` 5
  - `corallum-workspace`（23 个）：新增 `WorkspaceStore` 原子 CRUD/损坏 JSON 跳过/删组解绑、`.gitworkspace` v1 相对路径导出/跨盘符回退/缺失仓库检测、`WatcherPool`（上限 8 与增量调和）、`PollingScheduler`（mtime 预检跳过未变更仓库与外部暂存检测、`count_stashes_fast` 无 reflog 兜底）、`ConfigStore`（`config.toml` 与脚本参数安全展开）
  - `corallum-ui`（2 个）：`i18n`（`zh-CN`/`en-US`）与 `fuzzy_match`（前缀 > 子串 > 子序列 + 中文）

## 3. Windows 11 GUI 端到端实测（debug 构建，含 8 MiB 栈修复）

测试仓库 `target/m2-demo`：

| 验证项 | 结果 |
|--------|------|
| debug 启动无堆栈溢出 | ✅ `PID=33808 Alive=True Title=Corallum`，`ERR_SIZE=0`（加入 `build.rs` `/STACK:8388608` 后修复此前 1 MiB debug 溢出） |
| 顶栏与工作区控件（UIA） | ✅ 共 58 个按钮正常渲染：`WS: 无工作区`、`仓库列表`、`仓库管理`、`命令面板 (Ctrl+P)`、`设置`、`切换到深色主题`、`新窗口`、`关闭窗口` |
| 仓库工具栏与中心页签 | ✅ `刷新` / `Fetch` / `Pull` / `Push` / `应用补丁` / `导出归档` / `在资源管理器显示` / `打开终端`；`提交图 (1)` / `工作区变更 (1)` / `Reflog`；过滤栏 `全部分支` / `搜索` |
| 右侧 Inspector 页签与提交动作 | ✅ `详情与 Diff` / `文件历史` / `Blame` / `文件树`；`Cherry-pick` / `Revert` / `Reset Soft/Mixed/Hard` / `生成补丁` |
| 工作区变更视图 | ✅ UIA 点击 `工作区变更 (1)` 展开 `全部暂存` / `暂存` / `丢弃` 等按钮（61 个按钮），`ERR_SIZE=0` |
| 命令面板（Modal Overlay） | ✅ 点击 `命令面板 (Ctrl+P)` 弹出并可通过 `关闭` 正常收起（`PALETTE_OPENED_AND_CLOSED=True`） |
| 文件树（`gix` 直读） | ✅ 点击 `文件树` 渲染树条目与 `Blame` 动作按钮（`TREE=True`, `TREE_BLAME_BTNS=2`） |
| `zh-CN` ↔ `en-US` 实时切换 | ✅ 打开 `设置` → 点击 `English (en-US)` → 关闭后顶栏立即切换为英文（`Manager` / `Settings` / `Repositories`，`EN_HEADER_BTNS=3`），随后切回 `简体中文 (zh-CN)`，`ERR_SIZE=0` |

## 4. 关键实现修正记录

- **`RepoOperationState` 单一来源**：已从 `corallum-workspace` 下沉至 `corallum-core::operation_state`，并在 `corallum-workspace` 中重导出 `pub use corallum_core::RepoOperationState;`。
- **Unborn `HEAD` 下局部取消暂存**：实测 `git rm --cached` 在 intent-to-add 空索引条目与工作区内容不一致时会拒绝删除，已改为 `git rm -f --cached --ignore-unmatch -- <path>`（工作区文件完全保留）。
- **过滤模式提交图**：`search_commits` 稀疏结果改为平面列表渲染，避免缺失父提交导致的孤立泳道爆炸。
- **外部命令日志**：`CommandRecord` 新增 `program: String`（默认 `"git"`），`CliRunner` 新增 `record_external` / `run_external` 供自定义脚本与外部 Diff/Merge 工具统一记录。
- **`AA`/`UD`/`DU` 冲突临时文件**：`launch_external_merge` 对缺失 stage（如 `:1:`）导出空临时文件而非失败退出。
- **`RefreshScope` 扩展**：新增 `OPERATION_STATE` 和 `SUBMODULES` 位标志，避免每次工作区变化重扫子模块。

## 5. 未通过 GUI 自动化覆盖的项

- 真实 25 仓库 `.gitworkspace` 导入与长时间后台轮询压力（核心逻辑已由 `WorkspaceStore` / `gitworkspace` / `WatcherPool` / `PollingScheduler` 单元与集成测试覆盖）。
- 键盘组合键 `Ctrl+P`、`Ctrl+Tab`、`Alt+1..9` 的真实焦点注入与 Shift-click 连续行选交互、真实外部 GUI 合并工具（VS Code / Beyond Compare 等）弹窗流程建议人工复核。
- `Reflog` 页签按钮交互、`Hunk` 暂存视图内按钮在选中变更文件后的点击、子模块双击新窗口打开与 `.patch` / `.zip` 文件对话框交互未逐一通过 UIA 脚本触发。
- `release` 构建已确认无栈溢出（`REL_Alive=True`）。
