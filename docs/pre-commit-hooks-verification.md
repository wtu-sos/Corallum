# 提交前 Hook 工作流（`add-pre-commit-hook-workflow`）实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) · Git `2.56.1.windows.1` · Python `3.11.9`（`py` / `python` 可用；`python3` 为 Microsoft Store 占位 stub）

## 1. 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告、零错误
- `cargo tree -p corallum-platform -p corallum-core -p corallum-workspace -p corallum-plugin -e normal`：**4 个非 UI crate 零 `gpui` / `gpui-component` 依赖**，且 `unsafe_code = "forbid"` 保持生效
- `cargo test --workspace`：**143 个测试全部通过，0 失败**
  - `corallum-platform`（16 个）：新增 `probe_python_skips_failing_stub_and_detects_real_python`（跳过失效 stub，验证真实 `--version` 退出码 0 且包含 `Python`）
  - `corallum-workspace`（30 个）：新增 `tests/pre_commit.rs` 3 个端到端真实 Python 多进程集成测试：
    1. `parallel_python_hooks_succeed_and_preserve_declaration_order`：并行执行两个 `.py` 脚本（验证 `CORALLUM_AMEND=1`、`CORALLUM_BRANCH`、`CORALLUM_COMMIT_MESSAGE`、`CORALLUM_STAGED_FILES` 注入），确认结果严格按声明顺序排列且全部记入 `CliRunner` 命令日志
    2. `single_failing_hook_kills_running_sibling_and_stops_queued`：并发 2 下运行 15s 睡眠脚本与快速失败脚本 + 排队脚本，确认失败后**立即强杀兄弟进程树**（整体耗时 `< 5s`）、兄弟与排队项均标记 `HookStatus::Interrupted`、`early_stopped = true`
    3. `timeout_and_cancellation_and_noisy_output_are_handled_cleanly`：验证 `> 256 KiB` stdout/stderr 不死锁、1s 超时触发 `HookStatus::TimedOut`、以及 `CancellationToken` 主动取消触发 `HookStatus::Interrupted`

## 2. Windows 11 GUI 冒烟实测

- 启动 `target\debug\corallum.exe`，`ERR_SIZE=0`（无 panic、无错误日志）
- UIA 点击 `设置` 打开设置弹窗，确认新增的 `提交前 Hooks` 区域与 `+ 添加 Hook` 按钮正常渲染（`OPEN_SETTINGS=True`、`SETTINGS_ADD_HOOK=True`、`CLOSE_SETTINGS=True`）
- 说明：Windows 下 `directories::ProjectDirs` 通过 Shell API `SHGetKnownFolderPath` 读取真实 `%APPDATA%\Corallum\`（忽略 `$env:APPDATA` 环境变量覆盖），为避免污染用户真实 `config.toml`，失败弹窗点击与“跳过 Hook 本次直接提交”完整 GUI 流程未在用户配置目录中写入测试 Hook，建议人工在 Settings 中添加一个临时 `.py` 规则做一次手感复核（底层并发 fail-fast、Python 调用、超时/取消与命令日志审计均已由 `tests/pre_commit.rs` 覆盖）。

## 3. 已确认行为清单

- 常规提交与 **Amend** 均执行已启用的提交前 Hook。
- 未配置（或全部禁用）Hook 时直接执行 `git commit`，不弹确认框、不启额外线程。
- 全部 Hook 通过时**不弹确认框**，直接执行 `git commit`。
- 任一 Hook 失败 / 超时 / 被取消时，立即设置全局取消标志、强杀所有在跑兄弟 Hook 进程树（Windows `taskkill /PID <pid> /T /F`）并标记 `Interrupted`，打开失败通知窗口展示失败原因与各 Hook 状态，提供 `返回编辑` / `重新检查` / `跳过 Hook 本次直接提交`（逃生口写入 `pre-commit-skip` 命令日志审计）。
