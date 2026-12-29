# M3（旗舰自研模块 & Workspace 协同）实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) · Git `2.56.1.windows.1`

## 1. 新增依赖（零 `unsafe`）

| 依赖 | 所在 crate | 用途 |
|------|-----------|------|
| `similar = "2"`（已锁定 `2.7.0`） | `corallum-core` | Diff3 区间归并、假冲突消解、Ghost Lines 对齐、行内词级高亮 |
| `serde_json`、`uuid` | `corallum-core` | 本地回环 TCP IPC JSON 协议与 256-bit 随机 Token |
| `windows-registry = "0.6"`（仅 Windows） | `corallum-platform` | 零提权 `HKCU\Software\Classes` 资源管理器右键菜单安装/卸载 |
| `corallum-core` | `corallum-app` | 激活 `--git-editor-ipc` 无头 IPC 客户端辅助模式 |

`unsafe_code = "forbid"` 在整个 workspace 保持生效；`cargo tree` 确认 `corallum-platform`、`corallum-core`、`corallum-workspace` 零 `gpui` / `gpui-component` 依赖。

## 2. 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告、零错误
- `cargo test --workspace`：**127 个测试全部通过，0 失败**
  - `corallum-core`（87 个）：
    - lib 单元测试 22 个：新增 `ipc`（Token 鉴权与拒绝）、`rebase_todo`（8 种指令解析/重排/序列化）、`lfs`（`.gitattributes` 规则）、`status`（`stage1_oid`/`stage2_oid`/`stage3_oid` 含全零 OID → `None`）
    - `tests/merge3.rs` 4 个：非重叠与相同重叠修改自动合并、冲突块 Ghost Line 对齐 + 行内词级高亮 + CRLF 保留、`ignore_eol`/`ignore_whitespace` 抑制假冲突、真实 `UU` 与 `UD` 冲突经 `GixRepo` 直读 3-stage OID
    - `tests/m3_long_tail.rs` 3 个：`bisect` 定位首个 bad 提交（兼容 Git 2.56 `is the first 'bad' commit`）并 reset、内置 `git_flow`（init + feature + hotfix 含标签）、LFS 规则检测 + GPG/SSH 签名解析（`G`/`B`/`U`/`N`）+ `GixRepo` 统计（贡献者/月趋势/24 小时分布）
    - 保留 M0–M2 测试：`advanced_ops` 4、`cli_runner` 7、`diff` 6、`gix_repo` 15、`m2_query_and_io` 5、`ops` 9、`patch` 7、`status` 5
  - `corallum-platform`（13 个）：新增隔离 HKCU 子键（`HKCU\Software\CorallumTest\<pid>`）安装/校验/卸载测试
  - `corallum-workspace`（25 个）：新增 `batch_fetch_all`（并发隔离失败并生成重试清单）与 `cross_repo_grep` / `cross_repo_commit_search`（尊重 `.gitignore`）
  - `corallum-ui`（2 个）：`i18n` 与 `fuzzy_match`

## 3. `--git-editor-ipc` 无头 IPC 实测

直接调用编译产物 `target\debug\corallum.exe`：
- 裸参数 `corallum.exe --git-editor-ipc`：跳过 GPUI 初始化，stderr 打印 usage，退出码 `2`（`1391ms`）
- 有效 `sequence` 请求（`{"decision":"ok"}`）：透传 `{"token":"secret123","kind":"sequence","file_path":"C:/tmp/todo"}`，退出码 **`0`**
- 有效 `commit-msg` 请求（`{"decision":"abort"}`）：透传 `{"token":"secret123","kind":"commit_msg","file_path":"C:/tmp/msg"}`，退出码 **`1`**

## 4. Windows 11 GUI 端到端实测（debug 构建）

测试仓库 `target/m3-demo`（构造真实 `UU` 合并冲突）：

| 验证项 | 结果 |
|--------|------|
| 内置三方冲突解决器（方案 A） | ✅ 从 `工作区变更 (1)` 点击 `内置三方解决` 成功打开 Layout A 视图，`保存并标记已解决` / `Ours` / `Theirs` 按钮完整呈现（`OPENED_BUILTIN_MERGE3=True HAS_SAVE_RESOLVED=True HAS_OURS=True HAS_THEIRS=True`） |
| 仓库统计视图（`GixRepo`） | ✅ 点击 `统计` 渲染贡献者排行/月趋势/24h 活跃分布与 `重新统计`（`STATS_OK=True`） |
| Workspace 仪表盘 | ✅ 点击 `仪表盘` 渲染仓库健康总览与 `全部 Fetch` / `全部 Pull`（`DASHBOARD_OK=True`） |
| 跨仓库搜索 | ✅ 点击 `跨库搜索` 渲染搜索栏与 `跨仓库搜索`（`CROSS_SEARCH_OK=True`） |
| 运行稳定性 | ✅ `ERR_SIZE=0`（无 panic、无堆栈溢出、无错误日志） |

## 5. 与并发性能优化变更的兼容性

开始实施时检测到工作区存在并行性能优化第一批的未提交改动（`cli.rs`、`main_shell.rs`、`command_log.rs`、`repo_view.rs`）。本轮编辑完整保留了全部性能优化改动（`Arc<FileDiff>`、`record_count`/`recent_records`、`child.wait()` 快路径、`last_tab_badges` 去噪等），且未引入冲突。

## 6. 建议人工复核项

- 真实 `git rebase -i` 在 GUI 内拖拽/重排、`squash` + `reword` 弹窗回调与中途冲突转交三方解决器的完整交互流程。
- 20+ 仓库 `.gitworkspace` 下的批量 `Fetch All` / `Pull All` 与跨仓库 `git grep` 实际体感耗时。
- Settings 中真实安装/卸载 `HKCU\Software\Classes` 资源管理器右键菜单（自动化测试使用隔离的 `HKCU\Software\CorallumTest\<pid>` 键，未改动用户真实注册表）。
- `MergeConflictView` 中长行的行内词级高亮颜色渲染与 Location Pane 点击跳转的视觉细调（当前已实现自绘色块渲染，点击跳转坐标与高亮 Span 渲染可按手感继续打磨）。
