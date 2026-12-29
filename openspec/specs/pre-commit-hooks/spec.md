# pre-commit-hooks Specification

## Purpose
TBD - created by archiving change add-pre-commit-hook-workflow. Update Purpose after archive.
## Requirements
### Requirement: Verified Python interpreter detection skipping OS placeholder stubs
`corallum-platform::PlatformServices` SHALL provide `detect_python(&self) -> Option<PythonInterpreter>` returning `{ program: PathBuf, prefix_args: Vec<String>, version: String }`. On Windows, detection MUST probe candidates in order (`py -3`, `python`, `python3`) by actually executing `<candidate> --version` windowlessly and accepting only exit code `0`, so Windows Microsoft Store placeholder stubs (such as `python3.exe`) are skipped.

#### Scenario: Windows detects a working Python interpreter and skips Microsoft Store stub
- **WHEN** `detect_python` runs on a Windows machine where `py -3` or `python` works and `python3` is a Microsoft Store alias returning non-zero
- **THEN** `detect_python` SHALL return the working interpreter with its version string and MUST NOT select the broken stub

### Requirement: Parallel fail-fast pre-commit hook runner with Python support
`corallum-workspace` SHALL provide `corallum-workspace::pre_commit` with:
- Persistent config in `config.toml` (`AppConfig`, backward-compatible `#[serde(default)]`): `pre_commit_max_concurrency: usize` (default `4`) and `pre_commit_hooks: Vec<PreCommitHook { id, name, command, args, timeout_secs, enabled }>`.
- First-class Python support: when `command` ends with `.py` (case-insensitive), the runner SHALL invoke it via `PlatformServices::detect_python()` (prepending `prefix_args` and the script path); explicit `python` / `py` commands SHALL also work.
- Safe per-argument placeholder expansion (`{repo}`, `{branch}`, `{message}`, `{files}`) without shell concatenation, plus injected env vars (`CORALLUM_REPO`, `CORALLUM_BRANCH`, `CORALLUM_COMMIT_MESSAGE`, `CORALLUM_STAGED_FILES`, `CORALLUM_AMEND`, `CORALLUM_SIGN`, `CORALLUM_HOOK_ID`).
- Multithreaded execution capped at `min(enabled_hooks.len(), max_concurrency.max(1))`, using `CREATE_NO_WINDOW` on Windows, concurrent stdout/stderr draining (no pipe deadlock), and per-hook `timeout_secs` (default `10`).
- **Immediate fail-fast interruption**: when any hook fails (non-zero exit or spawn error), times out, or the caller cancels via `CancellationToken`, the runner SHALL immediately set the shared cancellation flag, terminate all running sibling hook process trees (marking them `HookStatus::Interrupted`), skip queued hooks (marking them `HookStatus::Interrupted`), and set `early_stopped = true`.
- Deterministic ordering: `PreCommitReport.results` MUST match the declaration order of enabled hooks in `config.toml`.
- Every executed hook (and any skip-override decision) SHALL be audited in `CliRunner::record_external`.

#### Scenario: Parallel hooks succeed and preserve declaration order
- **WHEN** 3 enabled hooks (including a `.py` Python script) all exit with code `0`
- **THEN** `run_pre_commit_hooks` SHALL execute them concurrently (respecting `max_concurrency`), return `all_passed = true`, `early_stopped = false`, and list all 3 `HookResult` entries in declaration order

#### Scenario: Single failing hook immediately kills running sibling hooks and stops the batch
- **WHEN** hook A fails immediately with exit code `1` while hook B is sleeping for 10 seconds and hook C is queued
- **THEN** hook B's process tree SHALL be terminated promptly (`< 2s`), hook B and hook C SHALL be reported as `HookStatus::Interrupted`, `all_passed` SHALL be `false`, and `early_stopped` SHALL be `true`

#### Scenario: Timed-out hook triggers fail-fast termination
- **WHEN** a hook exceeds its configured `timeout_secs`
- **THEN** its process tree SHALL be terminated, its status SHALL be `HookStatus::TimedOut`, and sibling running hooks SHALL be interrupted

### Requirement: Pre-commit hook configuration UI in Settings
`corallum-ui` SHALL expose a **提交前 Hooks** section inside the Settings dialog allowing users to inspect configured hooks (name, command/script, timeout, enabled state), toggle enabled/disabled, add a new hook (supporting `.py` script paths or executable commands), delete a hook, and configure `pre_commit_max_concurrency`, persisting all changes atomically to `config.toml`.

#### Scenario: Adding and toggling a Python hook persists in config.toml
- **WHEN** the user adds a `.py` pre-commit hook in Settings and toggles it disabled
- **THEN** `ConfigStore` SHALL save the hook and its `enabled = false` state to `config.toml` and reload it identically on restart

