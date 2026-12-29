## Context

M1 established the 5-crate Cargo workspace (`corallum-platform`, `corallum-core`, `corallum-workspace`, `corallum-ui`, `corallum-app`), `CliRunner` (`--no-optional-locks` reads + per-repo FIFO write lock + streaming progress + stdin + cancellation), `GixRepo` (walk caching, `ref_badge_map`, `common_dir()`), `GraphLayoutEngine`, `diff::FileDiff` (exact `LineEnding` & `\ No newline` preservation), `RecentReposStore`, `RepoRegistry`/`RepoEntity`, and single-repo `RepoWatcher`.

M2 delivers the complete **Workspace + Advanced Git + External Merge Tools** milestone in one unified OpenSpec change (`m2-workspace-advanced-git`), maintaining strict crate boundaries (zero `gpui` dependencies in `corallum-platform`, `corallum-core`, and `corallum-workspace`).

## Goals / Non-Goals

**Goals:**
- Full named Workspace management (`WorkspaceStore`, `.gitworkspace` relative-path import/export, collapsible Repositories panel with live `RepoBadgeSummary` badges & one-click Clone).
- Global `Ctrl+P` Command Palette (fuzzy search across Repositories, Workspaces, Branches, Actions, Custom Scripts) and tab shortcuts (`Ctrl+Tab`, `Alt+1..9`).
- Scalable 25+ repository performance via `WatcherPool` (cap 8), `PollingScheduler` (max concurrency 2, `.git` metadata mtime pre-check, `--no-optional-locks`), and `GixHandleCache` (LRU cap 12).
- Pure-Rust Hunk & Line-level unified patch synthesis (`corallum-core::patch`) with full edge-case test matrix (LF/CRLF, no-trailing-newline, untracked `add -N` + auto `reset`, binary/mode-change rejection) and Diff Inspector interactive controls.
- Advanced Git operations (Merge, non-interactive Rebase, Cherry-pick, Revert, Reset Soft/Mixed/Hard, Reflog browse & recovery), in-progress operation banner (`Continue`/`Skip`/`Abort`), and auto-detected/custom external Diff & Merge tool integration.
- Commit graph advanced search/filtering, cross-rename File History (`--follow`), drillable Blame (`--porcelain`), and `gix`-backed Commit File Tree Browser.
- Submodule management, Patch (`format-patch`/`apply`/`am`) & `git archive` export, `config.toml` tool presets & custom scripts, and `zh-CN`/`en-US` i18n framework.

**Non-Goals:**
- Built-in 3-way conflict resolver and visual interactive Rebase (`--git-editor-ipc`) — deferred to M3.
- Workspace Dashboard overview, batch Fetch/Pull All, and cross-repo `git grep` — deferred to M3.
- Bisect wizard, Git Flow, Git LFS, GPG signing UI, Windows Explorer context menu — deferred to M3.

## Decisions

### 1. Workspace Persistence & `.gitworkspace` Portability
- **Decision**: Store each named `Workspace` in `<config_dir>/workspaces/<uuid>.json` via atomic temp-file + rename in `corallum-workspace::workspace_store`. Extend `AppPersistedState` (`state.json`) with `#[serde(default)] active_workspace_id: Option<Uuid>` and `#[serde(default = "default_true")] repositories_panel_visible: bool` for M1 backward compatibility. Store `.gitworkspace` (schema v1) repository paths relative to the file's parent directory using `/` separators when on the same drive/root; on import, resolve relative paths, set `source_file`, and return `MissingWorkspaceRepo` items with `remote_url_hint`.
- **Rationale**: Per-workspace JSON files isolate corruption and avoid rewriting unrelated workspaces; relative paths make `.gitworkspace` directly committable in team repos.

### 2. Multi-Repo Watcher Pool, Polling Scheduler & `GixHandleCache`
- **Decision**:
  - `WatcherPool` (`corallum-workspace::watcher_pool`, cap 8): reconciles `active + pinned` repositories incrementally, forwarding all events over a single `mpsc::Sender<PoolWatchEvent>` consumed by a single foreground 40ms poller (matching GPUI 0.3's `!Send` `AsyncApp` constraint).
  - `PollingScheduler` (`corallum-workspace::poller`, max concurrency 2): probes inactive unpinned repos by first fingerprinting `mtime`+`len` of `<git_dir>/HEAD`, `<git_dir>/index`, `<common_dir>/packed-refs`, `<common_dir>/logs/refs/stash`, and operation markers; skips `git status --porcelain=v2 -z --branch --no-optional-locks` when unchanged within `full_refresh_interval` (120s).
  - `GixHandleCache` (`corallum-core::gix_repo`, LRU cap 12): `Mutex<(VecDeque<String>, HashMap<String, Arc<GixRepo>>)>`; `RepoEntity` fetches `Arc<GixRepo>` on demand per background task so evicted handles release pack caches cleanly.
- **Rationale**: Keeps CPU, file-handle count, and memory bounded on 25+ repository Workspaces without interfering with external IDE Git writes.

### 3. Pure-Rust Hunk & Line Patch Synthesizer (`corallum-core::patch`)
- **Decision**: Build patch synthesis directly on M1's `FileDiff` / `DiffHunk` / `DiffLine` (which already retain per-line `LineEnding::{Lf, CrLf, None}` and `NoNewlineMarker`).
  - Stage: selected `+`/`-` kept, unselected `+` dropped, unselected `-` converted to `' '` context; recompute `old_count`/`new_count`; pipe bytes verbatim via `CliRequest::with_stdin` to `git apply --cached --unidiff-zero --whitespace=nowarn -`.
  - Unstage: reverse-apply (`--cached --reverse`) selected lines/hunk.
  - Discard: reverse-apply (`--reverse`) selected lines/hunk to worktree.
  - Untracked: run `git add -N -- <path>` first; after unstaging, if `git diff --cached -- <path>` is empty and the file is intent-to-add, run `git reset -- <path>`.
- **Rationale**: Keeping patch byte-synthesis pure Rust in `corallum-core` enables exhaustive integration testing against real `git.exe` across CRLF, no-trailing-newline, untracked, rename, and binary fixtures.

### 4. In-Progress Operation State & External Diff/Merge Tools
- **Decision**:
  - `detect_operation_state(git_dir)` inspects `MERGE_HEAD`, `rebase-merge/{msgnum,end}`, `rebase-apply/{next,last}`, `REBASE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`.
  - `corallum-platform` discovers Windows tools via `PATH` + standard install roots (`code.cmd`/`Code.exe`, `BComp.exe`, `kdiff3.exe`, `WinMergeU.exe`, `p4merge.exe`) and expands custom templates (`$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED`).
  - On conflict launch, `corallum-core` materializes `:1:`/`:2:`/`:3:` via `git show` into a temp directory (`tempfile::TempDir`), spawns the external merge tool pointing `$MERGED` at the worktree file, awaits exit on a background thread, cleans up temp files, checks for remaining `<<<<<<<` markers, and notifies UI to refresh/stage.
- **Rationale**: Exporting stages via `git show :1:/:2:/:3:` gives external 3-way merge tools true Base/Ours/Theirs inputs even when `merge.conflictStyle` is default.

### 5. Search/Filter, File History, Blame & Commit File Tree
- **Decision**:
  - Unfiltered Commit Graph keeps using fast `gix` revwalk; when any filter (`grep`, `author`, `path`, `since`, `until`) is active, switch `CommitSource` to `CliRunner` `git log` (`Read` mode) with structured `\x1f`/`\x1e` format and generation cancellation, feeding the exact same `GraphLayoutEngine`.
  - File History uses `git log --follow -M --name-status` so each entry carries the historical path prior to renames.
  - Blame uses `git blame --porcelain` so each line carries `previous <oid> <path>` for one-click parent drill-down.
  - Commit File Tree uses `GixRepo` (`commit.tree()` + `lookup_entry_by_path` + blob read with 2MB/binary guard) — zero subprocesses.

### 6. Configuration (`config.toml`), Custom Scripts & i18n
- **Decision**: Add `toml` crate to `corallum-workspace` for `<config_dir>/config.toml` (`ConfigStore`). Custom scripts expand `{repo}`, `{branch}`, `{commit}`, `{file}` per-argument (never via shell string concatenation) to avoid Windows quoting/injection bugs. Implement `corallum-ui::i18n` as a zero-overhead `Locale::{ZhCn, EnUs}` static lookup (`t(locale, key)`) stored in `AppState`, triggering window re-render immediately on switch.

## Risks / Trade-offs

- **Scope size in a single change**: M2 spans ~30 tasks across 5 crates. → Execute strictly in vertical phases (Workspace/Polling/Palette → Hunk/Line Staging → Advanced Git/External Tools → Search/History/Blame/Tree → Submodules/Patches/Scripts/i18n), keeping `cargo test --workspace` and `cargo clippy` green after every phase.
- **`gpui-component` Diff line selection**: `gpui-component`'s `Diff` widget supports line-click callbacks or custom hunk headers; if its built-in `Diff` does not expose per-hunk action slots cleanly, render a thin interactive hunk/line overlay or custom diff list for working-tree partial staging while keeping `gpui-component` `Diff` for Split/read-only inspection.
- **Windows `Ctrl+Tab` capture**: Bind shortcuts at `MainShell` root focus handle and always keep clickable UI buttons for every shortcut.
- **External merge tool testing in CI/headless**: Test tool discovery + template expansion + full conflict launch lifecycle using a tiny cross-platform/PowerShell mock merge executable in integration tests.
