## 1. Core Foundations: Operation State & GixHandleCache (`corallum-core`)

- [x] 1.1 Add `RepoOperationState` / `RepoOperationInfo` and `detect_operation_state(git_dir: &Path)` in `corallum-core` (covering `MERGE_HEAD`, `rebase-merge`/`rebase-apply` step counts, `REBASE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`) with unit/integration tests.
- [x] 1.2 Implement bounded LRU `GixHandleCache` (default capacity 12) in `corallum-core::gix_repo` with `get_or_open`, `evict`, `len`, and tests verifying LRU promotion, eviction, and transparent reopen.

## 2. Workspace Store, `.gitworkspace`, WatcherPool & PollingScheduler (`corallum-workspace`)

- [x] 2.1 Implement `WorkspaceStore` (`crates/corallum-workspace/src/workspace_store.rs`) with atomic `<config_dir>/workspaces/<uuid>.json` CRUD, corrupted-file resilience, `RepoGroup` & `RepoEntry` operations, and backward-compatible `active_workspace_id` / `repositories_panel_visible` fields on `AppPersistedState`.
- [x] 2.2 Implement `.gitworkspace` v1 export & import (`crates/corallum-workspace/src/gitworkspace.rs`) with relative-path diffing, path normalization on import, `source_file` tracking, missing-repo detection with `remote_url_hint`, and unit tests.
- [x] 2.3 Implement `WatcherPool` (`crates/corallum-workspace/src/watcher_pool.rs`) enforcing `MAX_WATCHERS = 8` (active + pinned repos), incremental reconciliation, unified `mpsc` event forwarding, and integration tests.
- [x] 2.4 Implement `probe_repo_badge` and `PollingScheduler` (`crates/corallum-workspace/src/poller.rs`) with bounded concurrency (default 2), `.git` metadata mtime/size pre-check, `--no-optional-locks` reads, clean stop, and integration tests.

## 3. Hunk & Line-Level Patch Synthesizer (`corallum-core`)

- [x] 3.1 Implement `corallum-core::patch` pure-Rust unified patch synthesizer for Hunk-level and selected-line Stage, Unstage, and Discard (`git apply --unidiff-zero --whitespace=nowarn -`), preserving exact LF/CRLF and `\ No newline at end of file` markers, handling untracked `git add -N` + auto `git reset`, and rejecting binary/symlink/mode-only diffs.
- [x] 3.2 Add comprehensive integration test matrix (`crates/corallum-core/tests/patch.rs`) covering single hunk, contiguous & discontinuous lines, CRLF, missing trailing newline, untracked partial stage + full unstage cleanup, rename, and binary/mode-only rejection.

## 4. Advanced Git Ops, Operation Recovery & External Diff/Merge Tools (`corallum-platform` & `corallum-core`)

- [x] 4.1 Implement `corallum-core::advanced_ops`: `merge` (`--no-ff`/`--squash`), `rebase` (non-interactive), `cherry_pick`, `revert` (with `mainline`), `reset` (`Soft`/`Mixed`/`Hard`), `list_reflog`, `continue_operation`, `skip_operation`, `abort_operation`, plus conflict helpers (`checkout_ours`, `checkout_theirs`, `mark_resolved`), with integration tests (`tests/advanced_ops.rs`).
- [x] 4.2 Extend `corallum-platform` with Windows external Diff/Merge/Editor tool auto-detection (VS Code, Beyond Compare, KDiff3, WinMerge, P4Merge), custom command template expansion (`$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED`), and process launch/await helpers, plus unit tests.
- [x] 4.3 Implement external Diff & 3-way Merge launch workflow in `corallum-core` (materializing `:1:`/`:2:`/`:3:` temp files via `git show`, launching tool, awaiting exit, cleaning temp files, checking remaining conflict markers) with an integration test using a mock merge script.

## 5. Search/Filter, File History, Blame, Commit File Tree, Submodules, Patches & Config (`corallum-core` & `corallum-workspace`)

- [x] 5.1 Implement `corallum-core::search` (`search_commits` supporting `--grep`, `--author`, path, `--since`/`--until`, scope, pagination, and cancellation) with integration tests.
- [x] 5.2 Implement `corallum-core::blame` (`file_history` via `git log --follow -M --name-status` and `file_blame` via `git blame --porcelain` with `previous` parent tracking) with cross-rename and drill-down integration tests.
- [x] 5.3 Implement `corallum-core::tree` (`list_tree_entries` and `read_blob` backed by `GixRepo` with binary & truncation guards) with integration tests including historical deleted files.
- [x] 5.4 Implement `corallum-core::submodule` (`list_submodules`, `submodule_update`, `submodule_sync`, `.gitmodules` read/write) and `corallum-core::patch_io` (`format_patch`, `apply_patch`, `am_patch`/`am_continue`/`am_abort`, `export_archive` `.zip`/`.tar.gz`) with integration tests.
- [x] 5.5 Add `toml` dependency and implement `ConfigStore` (`crates/corallum-workspace/src/config.rs`) for `<config_dir>/config.toml` storing `language` (`zh-CN`/`en-US`), external tool presets/templates, and `CustomScript` definitions with safe per-argument placeholder expansion (`{repo}`, `{branch}`, `{commit}`, `{file}`) and unit tests.

## 6. UI: Workspace Panel, Command Palette, Shortcuts & i18n (`corallum-ui`)

- [x] 6.1 Wire `GixHandleCache`, `WorkspaceStore`, `ConfigStore`, `WatcherPool`, `PollingScheduler`, and `RepoBadgeSummary` cache into `AppState` and `RepoEntity` (with focus-aware coalescing).
- [x] 6.2 Implement `corallum-ui::i18n` (`zh-CN` default + `en-US` translation tables) and Settings dialog (`main_shell/settings_dialog.rs`) for language switching, external editor/terminal/diff/merge tool presets, and custom scripts management.
- [x] 6.3 Implement Workspace switcher & dialogs (`main_shell/workspace_dialogs.rs`) and collapsible left Workspace Repositories panel (`main_shell/workspace_panel.rs`) with search, collapsible groups, pinned-first ordering, live status badges, open/new-window/pin actions, and one-click Clone for missing `.gitworkspace` repos.
- [x] 6.4 Implement fuzzy matcher (`fuzzy_match` + unit tests), modal Command Palette (`main_shell/command_palette.rs` covering Repositories, Workspaces, Branches, Actions, Custom Scripts), and global keyboard shortcuts (`Ctrl+P`, `Ctrl+Shift+P`, `Ctrl+Tab`, `Ctrl+Shift+Tab`, `Alt+1..9`, `Escape`).

## 7. UI: Hunk/Line Staging, Advanced Git, Operation Banner, External Tools, History/Blame/Tree & Submodules (`corallum-ui`)

- [x] 7.1 Add interactive Hunk action buttons (`Stage`/`Unstage`/`Discard Hunk`) and line selection (`Stage`/`Unstage`/`Discard Selected Lines`) in the Diff Inspector for working-tree text diffs, with discard confirmation and binary/mode-only hints.
- [x] 7.2 Add top In-Progress Operation Banner (`Continue`/`Skip`/`Abort`), Merge/Rebase/Cherry-pick/Revert/Reset actions (with strong Hard Reset confirmation), Reflog view with recovery actions, and Working Tree conflict actions (External Merge Tool, Accept Ours, Accept Theirs, Mark Resolved) + External Diff trigger.
- [x] 7.3 Add Commit Graph Filter Bar (`--grep`, `--author`, path, date range, current/all branches toggle with generation cancellation), File History view, drillable Blame view (jump to commit & drill into parent revision), and Commit File Tree tab (text preview, save copy, external open).
- [x] 7.4 Add Submodules section in `RepoView` sidebar (status badges, Update/Sync/Edit `.gitmodules`, open submodule in new tab), Patch (`format-patch`/`apply`/`am`) & Archive export dialogs, and custom script triggers in menus & Command Palette.

## 8. Final Verification & Documentation

- [x] 8.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`, and verify `cargo tree` keeps `corallum-platform`, `corallum-core`, and `corallum-workspace` free of `gpui`.
- [x] 8.2 Perform Windows 11 GUI end-to-end verification (25-repo `.gitworkspace` import & badge polling, Repositories panel, `Ctrl+P` palette & shortcuts, Hunk/Line staging, Merge conflict → Operation Banner + external merge tool, Search/History/Blame/File Tree, Submodules/Archive, `zh-CN`↔`en-US` switching) and record results in `docs/m2-verification-notes.md`.
