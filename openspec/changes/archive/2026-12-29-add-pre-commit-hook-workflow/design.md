## Context

Corallum has completed M0–M4 (`corallum-platform`, `corallum-core`, `corallum-workspace`, `corallum-plugin`, `corallum-ui`, `corallum-app`; 28 main specs). Currently `changes.rs::do_commit` invokes `ops::commit_with_options` directly with no pre-commit hook gate.

The user wants a fast, low-friction pre-commit hook workflow:
- Runs on **both Commit and Amend**.
- **Multithreaded parallel** execution with **immediate fail-fast** (any failure/timeout/cancel immediately kills running sibling hook process trees and marks them `Interrupted`).
- First-class **Python** script support (`.py` scripts auto-detected reliably on Windows without hitting the Microsoft Store `python3.exe` stub).
- **Zero confirmation dialog when all hooks pass** (or when no hooks are configured) — commit proceeds immediately.
- On failure/timeout/interrupt, open a **Failure Notification Dialog** showing why it failed, with `返回编辑`, `重新检查`, and **`跳过 Hook 本次直接提交`** (escape hatch audited in Command Log).

## Goals / Non-Goals

**Goals:**
- Keep the entire hook runner and Python probing UI-agnostic (`corallum-platform` + `corallum-workspace`) so real multi-process fail-fast, Python, timeout, and cancellation behavior are covered by automated integration tests.
- Guarantee zero deadlocks on noisy stdout/stderr pipes by draining both pipes concurrently on helper threads.
- Preserve declaration order of `PreCommitReport.results` despite parallel execution.
- Terminate entire child process trees on Windows (`taskkill /PID <pid> /T /F`) so spawned sub-commands (e.g. `pytest`, `ruff`, child shells) never leak as zombies.

**Non-Goals:**
- External human approval workflows / approval tokens.
- Blocking confirmation modal after hooks succeed (user explicitly opted for direct commit on pass).
- Replacing Git's native `.git/hooks/pre-commit` (Git still runs native hooks inside `git commit` as usual).

## Decisions

### 1. Python Auto-Detection (`corallum-platform`)
- **Decision**: Add `PythonInterpreter { program: PathBuf, prefix_args: Vec<String>, version: String }` and `detect_python(&self) -> Option<PythonInterpreter>` on `PlatformServices`.
  - Candidate list on Windows: `("py", &["-3"])`, `("python", &[])`, `("python3", &[])`.
  - Candidate list on macOS/Linux: `("python3", &[])`, `("python", &[])`.
  - Each candidate is verified by running `<program> <prefix_args> --version` windowlessly (`CREATE_NO_WINDOW`) and requiring exit code `0` and output containing `"Python"`. Result can be cached lazily per `PlatformServices` instance or called once when resolving `.py` hooks.
- **Rationale**: On Windows 11 (confirmed on this machine: `py`/`python` = Python 3.11.9, while `python3` is the Microsoft Store stub returning exit code 49), checking `PATH` existence alone breaks.

### 2. Multithreaded Fail-Fast Hook Runner (`corallum-workspace::pre_commit`)
- **Decision**: Use a worker pool of `worker_count = max_concurrency.max(1).min(enabled.len())` threads pulling `(decl_index, PreCommitHook)` jobs from a `Mutex<VecDeque<_>>`, sharing `abort_flag: Arc<AtomicBool>` and optional caller `CancellationToken`.
  - For each hook:
    - If `abort_flag` or `token` is already set before starting → record `HookStatus::Interrupted` immediately without spawning.
    - Resolve executable: if `hook.command` ends with `.py` (case-insensitive), invoke `detect_python()` and build `<py> <prefix_args> <script_path> <expanded_args>`. If relative and exists under `repo_path`, resolve against `repo_path`!
    - Expand `{repo}`, `{branch}`, `{message}`, `{files}` per-argument (no shell interpolation) and set `CORALLUM_REPO`, `CORALLUM_BRANCH`, `CORALLUM_COMMIT_MESSAGE`, `CORALLUM_STAGED_FILES`, `CORALLUM_AMEND`, `CORALLUM_SIGN`, `CORALLUM_HOOK_ID`.
    - Spawn with `stdin(Stdio::null())`, `stdout(Stdio::piped())`, `stderr(Stdio::piped())`, `current_dir(repo_path)`, and `configure_background_command`.
    - Drain stdout/stderr concurrently on reader threads (prevents >64 KiB pipe deadlock).
    - Poll `child.try_wait()` every `15ms`:
      - If `abort_flag` or `token` becomes true → kill process tree (`taskkill /PID <pid> /T /F` on Windows, `child.kill()` on Unix), record `HookStatus::Interrupted`.
      - If `elapsed >= timeout` → set `abort_flag = true`, kill process tree, record `HookStatus::TimedOut { timeout_secs }`.
      - On exit code `0` → record `HookStatus::Passed`.
      - On non-zero exit code → set `abort_flag = true`, record `HookStatus::Failed { exit_code, reason }`.
    - Audit every executed hook via `runner.record_external(program, repo_path, args, CommandMode::Read, duration_ms, exit_code, &stdout, &stderr)`.
  - Sort `results` by `decl_index` before returning `PreCommitReport`.
- **Rationale**: Simple, zero new dependencies, deterministic declaration order, instant cross-thread sibling termination (typically `< 50ms` after a failure!).

### 3. UI Flow (`corallum-ui`)
- **Decision**:
  - Split `RepoView::do_commit` into:
    1. `request_commit(window, cx)`: validate non-empty message; read enabled hooks from `AppState::get(cx).config.config().pre_commit_hooks`. If empty → call `execute_git_commit(...)` immediately. Otherwise spawn `run_pre_commit_hooks` on background executor with a `CancellationToken` stored in `self.hook_cancel_token`, showing `正在执行提交前 Hook…` + `取消` button.
    2. On `all_passed == true` → immediately call `execute_git_commit(...)` (no confirmation modal).
    3. On `all_passed == false` (and not user-cancelled) → open `open_hook_failure_dialog` (`pre_commit_dialog.rs`) showing each hook's status badge, duration, exit code, and truncated stdout/stderr output, with three actions:
       - `返回编辑` (close dialog, keep draft message)
       - `重新检查` (close dialog, re-run `request_commit`)
       - `跳过 Hook 本次直接提交` (audit `runner.record_external("pre-commit-skip", ...)` and call `execute_git_commit(...)`).
  - Keep Settings UI clean inside `main_shell/settings_dialog.rs`: list hooks with enable/disable toggle and delete button, add hook form (`名称 | 命令或 .py 路径 | 参数 | 超时秒数`), and concurrency buttons (`1` / `2` / `4` / `8`).

## Risks / Trade-offs

- **Windows `python` spawning console flash**: Always apply `platform.configure_background_command(&mut cmd)` (`CREATE_NO_WINDOW`) for both `detect_python` probes and hook executions.
- **Noisy stdout/stderr deadlocking `try_wait`**: Drain stdout and stderr on dedicated reader threads immediately after `spawn()` before entering the `try_wait` loop.
- **Parallel edits to `settings_dialog.rs` / `changes.rs`**: Read live file lines immediately before editing and keep changes strictly scoped.
