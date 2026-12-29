## Why

M1 delivered a single-repository daily-driver MVP with basic multi-tab and Recent Repositories support. To become a true Fork-grade replacement with first-class multi-repository Workspace support (as defined in `docs/roadmap.md` M2), Corallum needs named Workspaces with `.gitworkspace` sharing and bounded background polling, keyboard-first navigation (`Ctrl+P`), hunk/line-level staging, advanced Git history/branch operations (Merge, non-interactive Rebase, Cherry-pick, Revert, Reset, Reflog), in-progress operation recovery with external Diff/Merge tool integration, advanced commit search/file history/Blame/file-tree inspection, submodule/patch/archive tooling, custom scripts, and `zh-CN`/`en-US` localization.

## What Changes

- **Workspace System & Multi-Repo Performance (`corallum-workspace`, `corallum-core`, `corallum-ui`)**:
  - Implement `WorkspaceStore` (`<config_dir>/workspaces/<uuid>.json`), named Workspace CRUD, color accents, collapsible `RepoGroup`s, pin/alias/reorder, and `.gitworkspace` (schema v1) relative-path import/export with missing-repo one-click Clone.
  - Add collapsible left Workspace Repositories panel with search, grouping, pinned-first ordering, and live `RepoBadgeSummary` badges (branch/detached SHA, dirty `●`, staged, ahead/behind `⇡⇣`, conflict/in-progress warning, missing-path Clone).
  - Add global `Ctrl+P` Command Palette (fuzzy search across Repositories, Workspaces, active repo Branches, Actions, and Custom Scripts) and tab shortcuts (`Ctrl+Tab`, `Ctrl+Shift+Tab`, `Alt+1..9`).
  - Upgrade single active `RepoWatcher` to `WatcherPool` (active + pinned repos, cap 8), add `PollingScheduler` (inactive unpinned repos, max concurrency 2, `.git` metadata mtime pre-check, `--no-optional-locks`), and add `GixHandleCache` (LRU cap 12).
- **Hunk & Line-Level Staging (`corallum-core`, `corallum-ui`)**:
  - Implement pure-Rust unified patch synthesizer for Hunk-level and selected-line Stage, Unstage, and Discard (`git apply --unidiff-zero --whitespace=nowarn -`), handling untracked files (`git add -N` + auto `git reset` on full unstage), LF/CRLF, `\ No newline at end of file`, and binary/mode-change guards.
  - Add interactive Hunk action buttons and line selection controls in the Diff Inspector.
- **Advanced Git Operations & External Diff/Merge Tools (`corallum-core`, `corallum-platform`, `corallum-ui`)**:
  - Add Merge (`--no-ff`/`--squash`), non-interactive Rebase, Cherry-pick, Revert (including merge `-m 1`), Reset (Soft/Mixed/Hard with confirmation), and Reflog browse & recovery.
  - Detect in-progress repository states (`MERGE_HEAD`, `rebase-merge`, `rebase-apply`, `REBASE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`) and display a top operation banner with `Continue` / `Skip` / `Abort`.
  - Auto-detect installed Windows external Diff/Merge tools (VS Code, Beyond Compare, KDiff3, WinMerge, P4Merge) plus custom command templates; launch external merge tool on conflicted files using `:1:`/`:2:`/`:3:` stages and detect resolution status on exit.
- **Search, File History, Blame & Commit File Tree (`corallum-core`, `corallum-ui`)**:
  - Add Commit Graph search & filter bar (`--grep`, `--author`, path, `--since`/`--until`, current-branch vs all-branches) with generation-based cancellation.
  - Add File History (`git log --follow -M`), drillable Blame (`git blame --porcelain` with jump-to-commit and parent-commit drill-down), and Commit File Tree Browser (`gix` Tree/Blob preview & external open).
- **Submodules, Patches, Archive, Custom Scripts & i18n (`corallum-core`, `corallum-platform`, `corallum-workspace`, `corallum-ui`)**:
  - Add Submodule management (`status`, `update --init --recursive`, `sync`, `.gitmodules` edit, double-click open in new tab).
  - Add Patch management (`format-patch`, `apply`, `am` with continue/abort) and `git archive` export (`.zip`/`.tar.gz`).
  - Add `config.toml` user configuration for external editor/terminal/diff/merge presets and custom scripts (`{repo}`, `{branch}`, `{commit}`, `{file}`) triggerable from menus and Command Palette.
  - Add lightweight i18n localization framework with built-in `zh-CN` (default) and `en-US` runtime switching.

## Capabilities

### New Capabilities
- `workspace-and-repositories-panel`: Persistent named Workspaces, groups, `.gitworkspace` relative-path import/export, and the collapsible left Workspace Repositories panel with live `RepoBadgeSummary` badges and missing-repo Clone.
- `command-palette-and-shortcuts`: Global fuzzy-searchable Command Palette (`Ctrl+P`) across workspaces, repositories, branches, actions, and custom scripts, plus keyboard tab navigation (`Ctrl+Tab`, `Alt+1..9`).
- `background-polling-and-lru`: Bounded staggered background repository polling with `.git` metadata mtime pre-checks (`--no-optional-locks`) and bounded LRU caching (`GixHandleCache`) for hot `gix` handles.
- `hunk-and-line-staging`: Pure-Rust Hunk/line patch synthesis and Diff Viewer controls for partial Stage, Unstage, and Discard across LF/CRLF, no-trailing-newline, untracked, rename, and binary edge cases.
- `advanced-git-and-external-tools`: Merge, non-interactive Rebase, Cherry-pick, Revert, Reset, Reflog recovery, in-progress operation state banner (`Continue`/`Skip`/`Abort`), and auto-detected/custom external Diff & Merge tool integration.
- `history-blame-tree-and-search`: Commit graph advanced search/filtering, cross-rename File History (`--follow`), drillable Blame, and `gix`-backed Commit File Tree Browser.
- `submodules-patches-scripts-and-i18n`: Submodule management, Patch (`format-patch`/`apply`/`am`) & Archive export, `config.toml` tool presets & custom scripts, and `zh-CN`/`en-US` i18n framework.

### Modified Capabilities
- `repo-fs-watcher`: Upgrade single active watcher budget to a bounded `WatcherPool` (active + pinned repositories, max 8) with incremental reconciliation and focus-aware coalescing.
- `gpui-windows-shell`: Integrate Workspace switcher, collapsible Repositories panel, Command Palette modal, in-progress operation banner, Settings/i18n controls, and keyboard shortcuts into `MainShell`.
- `working-tree-and-commits`: Extend working tree changes panel with conflict resolution actions (external merge tool, Ours/Theirs, mark resolved) and hunk/line-level staging integration.

## Impact

- **`corallum-platform`**: External Diff/Merge/Editor tool discovery on Windows (VS Code, Beyond Compare, KDiff3, WinMerge, P4Merge, Notepad++/Cursor), process launch & exit monitoring, and custom command template expansion.
- **`corallum-core`**: New modules/extensions for `GixHandleCache`, `detect_operation_state`, `patch.rs` (hunk/line patch synthesizer), `advanced_ops.rs` (merge/rebase/cherry-pick/revert/reset/reflog/continue/skip/abort), `search.rs` (filtered `git log`), `blame.rs`, `tree.rs` (`gix` commit file tree & blob reader), `submodule.rs`, `patch_io.rs` (`format-patch`/`apply`/`am`/`archive`).
- **`corallum-workspace`**: New modules `workspace_store.rs`, `gitworkspace.rs`, `watcher_pool.rs`, `poller.rs`, `config.rs` (`config.toml` with tool presets, custom scripts, language).
- **`corallum-ui`**: `WorkspaceRepositoriesPanel`, `CommandPalette`, `WorkspaceDialogs`, `OperationBanner`, interactive Hunk/Line Diff controls, `ReflogView`, `CommitFilterBar`, `FileHistoryView`, `BlameView`, `CommitTreeView`, `SubmodulesSidebar`, `SettingsDialog`, and `i18n` module (`zh-CN` / `en-US`).
- **Dependencies**: Add `toml` crate (for `config.toml` serialization); all other capabilities reuse existing workspace dependencies (`gix`, `notify`, `serde`, `serde_json`, `uuid`, `chrono`, `gpui-kit`).
