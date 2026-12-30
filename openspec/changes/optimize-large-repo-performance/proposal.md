## Why

Real-world profiling on large repositories (e.g., `NeoX` with 7,208 remote branches and an empty `.gitmodules`) via `perf.log` revealed a `2,497ms` serial refresh stall before the commit graph renders, driven by `git submodule status --recursive` (`1,403ms`), full ref peeling (`541ms`), serial `git.exe` subprocesses (`list_remotes`, `list_stashes`, `commit_signature`), and unvirtualized sidebar re-cloning/rebuilding on every UI frame. Eliminating these bottlenecks makes large repositories render their initial commit graph in tens of milliseconds and keeps sidebar interaction smooth even with thousands of remote branches.

## What Changes

- **Fast empty-`.gitmodules` skip**: Parse `.gitmodules` before spawning `git submodule status --recursive`; if no `[submodule "..."]` sections define a path, return an empty list immediately without invoking Git.
- **Zero-subprocess local readers**:
  - Read configured remotes directly via `gix` repository configuration instead of spawning `git remote -v`.
  - Read stash entries directly from `<common_dir>/logs/refs/stash` instead of spawning `git stash list`.
  - Pre-check commit raw headers via `gix` for `gpgsig` before spawning `git` to verify commit signatures; skip subprocess verification for unsigned commits.
- **Phased multi-lane repository refresh**: Split `RepoEntity` refresh from one monolithic serial pass into independent concurrent lanes (`Fast`: `HEAD` + commit graph revwalk; `Status`: working tree status + operation state; `Meta`: refs/badges, remotes, stashes, submodules), each with its own `in_flight` / `pending` / `generation` state so the commit graph appears immediately without waiting on status or metadata.
- **Fast ref enumeration & caching**:
  - In `GixRepo::list_refs`, use direct `reference.try_id()` for local and remote branches (falling back to `peel_to_id()` only for symbolic refs and tags), avoiding thousands of redundant object-database peels.
  - Cache `RefListing` on `GixRepo` keyed by `packed-refs` metadata and ref directory timestamps so unchanged remote-heavy repositories skip re-enumeration.
- **Cached & virtualized sidebar**:
  - Cache the flattened sidebar row list (`Vec<SidebarRow>`) keyed by repo ref/stash/submodule revisions, filter query, collapse/expand state, and `GraphBranchFilter`.
  - Skip scanning or grouping collapsed remote branches entirely when folded.
  - Render the sidebar body with `v_virtual_list` so expanding repositories with 7,000+ remote branches only paints the ~30 visible viewport rows.

## Capabilities

### New Capabilities
- `large-repo-performance`: Phased multi-lane refresh scheduling, zero-subprocess local readers (`remotes`, `stashes`, empty `.gitmodules`, unsigned commit pre-check), direct-OID ref enumeration with cache invalidation, and cached virtualized sidebar rendering for large repositories.

### Modified Capabilities
<!-- Existing functional requirements remain unchanged; this change introduces performance and scheduling guarantees without altering user-facing Git semantics. -->

## Impact

- **`crates/corallum-core`**: `submodule.rs`, `gix_repo.rs`, `ops.rs` (add `gix`-backed remote listing, reflog-backed stash listing, `has_gpg_signature` helper, fast `collect_refs`, and `RefListing` caching).
- **`crates/corallum-ui`**: `repo_entity.rs` (multi-lane refresh state machine), `repo_view.rs` (`select_commit` signature pre-check), `repo_view/sidebar.rs` (flattened row cache + `v_virtual_list` virtualization).
- **Dependencies**: None added; preserves `unsafe_code = "forbid"` and zero-`gpui` boundaries on non-UI crates.
