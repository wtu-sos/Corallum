## Why

Teams and power users frequently want automated pre-commit checks (such as conflict-marker scans, message format checks, lint checks, or custom Python scripts) to run **in parallel** before Corallum executes `git commit` or `git commit --amend`. If any hook fails, times out, or is cancelled, all other running hooks should stop immediately and a clear failure notification dialog should explain why—while allowing an explicit "Skip hooks and commit anyway" escape hatch, and committing immediately with zero modal friction when all hooks pass (or when none are configured).

## What Changes

- **Python interpreter auto-detection (`corallum-platform`)**:
  - Add `detect_python()` on `PlatformServices` probing `py -3` → `python` → `python3` with a real `--version` execution check so Windows Microsoft Store placeholder stubs (like `python3.exe`) are skipped reliably.
- **Pre-commit Hook configuration & parallel fail-fast runner (`corallum-workspace`)**:
  - Extend `AppConfig` (`config.toml`, backward-compatible `#[serde(default)]`) with `pre_commit_max_concurrency` (default `4`) and `pre_commit_hooks: Vec<PreCommitHook>` (`id`, `name`, `command`, `args`, `timeout_secs`, `enabled`).
  - Add `corallum-workspace::pre_commit` executing enabled hooks across a bounded thread pool (`min(hooks.len(), max_concurrency)`), with first-class Python support (`.py` scripts automatically invoked via `detect_python()`), safe per-argument placeholder expansion (`{repo}`, `{branch}`, `{message}`, `{files}`), injected env vars (`CORALLUM_REPO`, `CORALLUM_BRANCH`, `CORALLUM_COMMIT_MESSAGE`, `CORALLUM_STAGED_FILES`, `CORALLUM_AMEND`, `CORALLUM_SIGN`, `CORALLUM_HOOK_ID`), per-hook timeout, and **immediate fail-fast cancellation** (killing running sibling process trees via `taskkill /PID <pid> /T /F` on Windows and marking them `Interrupted`).
  - Preserve declaration order in `PreCommitReport.results` and record every hook execution (plus skip-override actions) in `CliRunner` (`record_external`).
- **Commit flow integration & Failure Notification Dialog (`corallum-ui`)**:
  - Trigger pre-commit hooks on both normal Commit and Amend.
  - Zero enabled hooks → commit immediately without spawning extra threads or showing a dialog.
  - All hooks pass → **no confirmation dialog**, execute `ops::commit_with_options` immediately.
  - Any hook fails / times out / is interrupted → show a **Pre-Commit Hook Failure Dialog** displaying failed hook name, exit code / reason, stdout/stderr summary, status of all hooks (`Passed`/`Failed`/`TimedOut`/`Interrupted`), and buttons: `返回编辑` / `重新检查` / **`跳过 Hook 本次直接提交`**.
  - Display live running progress and a `取消` button while hooks execute.
  - Add a **提交前 Hooks** management section in Settings (`main_shell/settings_dialog.rs`) to add/delete/enable/disable hooks (including `.py` script paths) and adjust concurrency.

## Capabilities

### New Capabilities
- `pre-commit-hooks`: Python interpreter detection (skipping Store stubs), `config.toml` pre-commit hook configuration, multithreaded parallel fail-fast hook execution with sibling process termination, declaration-ordered reporting, Command Log auditing, and Settings management UI.

### Modified Capabilities
- `working-tree-and-commits`: Integrate pre-commit hook execution into both Commit and Amend flows, committing directly when no hooks are configured or all pass, and showing a failure notification dialog with a one-time skip escape hatch when any hook fails/interrupts.

## Impact

- **`corallum-platform`**: Add `PythonInterpreter` struct and `detect_python(&self) -> Option<PythonInterpreter>` on `PlatformServices` (`windows.rs`, `macos.rs`, `linux.rs`, `fallback.rs`).
- **`corallum-workspace`**: Extend `AppConfig` (`config.rs`) and add `src/pre_commit.rs` with full integration tests (parallel success, Python hook, fail-fast killing sibling process, timeout, cancellation, declaration order).
- **`corallum-ui`**: Update `repo_view/changes.rs` (split commit entry into hook gate + direct commit + cancel/skip), add `repo_view/pre_commit_dialog.rs` (failure notification dialog), extend `main_shell/settings_dialog.rs` and `i18n.rs`.
- **Dependencies**: Zero new external crates required.
