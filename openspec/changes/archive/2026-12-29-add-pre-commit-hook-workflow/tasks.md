## 1. Platform Python Auto-Detection (`corallum-platform`)

- [x] 1.1 Add `PythonInterpreter` struct and `detect_python(&self) -> Option<PythonInterpreter>` on `PlatformServices` (`windows.rs`, `macos.rs`, `linux.rs`, `fallback.rs`) verifying candidates (`py -3` → `python` → `python3` on Windows; `python3` → `python` on Unix) via windowless `--version` execution so Microsoft Store stubs are skipped, with unit tests.

## 2. Hook Config & Multithreaded Fail-Fast Runner (`corallum-workspace`)

- [x] 2.1 Extend `AppConfig` in `corallum-workspace::config` with `pre_commit_max_concurrency` (default `4`) and `pre_commit_hooks: Vec<PreCommitHook>` (`id`, `name`, `command`, `args`, `timeout_secs`, `enabled`), preserving backward compatibility via `#[serde(default)]`, plus round-trip unit tests.
- [x] 2.2 Implement `corallum-workspace::pre_commit` (`PreCommitContext`, `HookStatus`, `HookResult`, `PreCommitReport`, `run_pre_commit_hooks`) with `.py` auto-dispatch via `detect_python()`, safe placeholder expansion (`{repo}`, `{branch}`, `{message}`, `{files}`), injected `CORALLUM_*` env vars, concurrent stdout/stderr draining, per-hook timeout, immediate fail-fast sibling process-tree termination (`taskkill /T /F` on Windows), declaration-ordered results, and `CliRunner::record_external` auditing.
- [x] 2.3 Add integration tests (`crates/corallum-workspace/tests/pre_commit.rs`) covering: parallel success preserving declaration order, real Python (`.py`) hook execution receiving env vars & commit message, single hook failure immediately killing a long-running sibling hook (`Interrupted`, `early_stopped = true`), timeout triggering fail-fast, user `CancellationToken` abort, and noisy stdout/stderr non-deadlock.

## 3. UI Integration: Commit/Amend Gate, Failure Notification Dialog & Settings (`corallum-ui`)

- [x] 3.1 Create `crates/corallum-ui/src/repo_view/pre_commit_dialog.rs` implementing the Pre-Commit Hook Failure Notification Dialog (failed hook name, exit code/reason, stdout/stderr summary, per-hook status list, `返回编辑` / `重新检查` / `跳过 Hook 本次直接提交` buttons with Command Log audit on skip).
- [x] 3.2 Update `crates/corallum-ui/src/repo_view/changes.rs` (and `repo_view.rs` state for `hook_cancel_token`) so both Commit and Amend run enabled hooks in parallel first (showing live progress + `取消` button), commit immediately with zero modal when no hooks are configured or all pass, and open the failure dialog when any hook fails/times out/is interrupted.
- [x] 3.3 Add the **提交前 Hooks** management section (list/enable/disable/delete/add supporting `.py` paths + `pre_commit_max_concurrency` selector) to `crates/corallum-ui/src/main_shell/settings_dialog.rs` and update `crates/corallum-ui/src/i18n.rs` (`zh-CN` / `en-US`).

## 4. Verification & Documentation

- [x] 4.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`, verifying `corallum-platform`, `corallum-core`, `corallum-workspace`, and `corallum-plugin` stay free of `gpui` and zero `unsafe` code.
- [x] 4.2 Perform Windows 11 GUI smoke test verifying Settings hook controls, passing `.py` hook committing directly without confirmation dialog, failing hook opening the failure notification dialog, and `跳过 Hook 本次直接提交` auditing to Command Log; record results in `docs/pre-commit-hooks-verification.md`.
