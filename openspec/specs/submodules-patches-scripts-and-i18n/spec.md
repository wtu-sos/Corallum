# submodules-patches-scripts-and-i18n Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Submodule inspection, update, sync, and tab navigation
`corallum-core` SHALL provide submodule operations via `CliRunner`:
1. `list_submodules` parsing `git submodule status --recursive` and `.gitmodules` into structured `SubmoduleInfo { name, path, url, oid, state: Clean | Uninitialized | Modified | Conflict }`.
2. `submodule_update(path: Option<&str>, init: bool, recursive: bool)` and `submodule_sync(path: Option<&str>)`.
3. `read_gitmodules` / `write_gitmodules` helpers for viewing and editing `.gitmodules`.

`corallum-ui` SHALL render a Submodules section in the left `RepoView` sidebar showing submodule status badges, Update/Sync/Edit `.gitmodules` actions, and opening a submodule as its own repository tab on double-click (or Open action).

#### Scenario: Listing, initializing, and updating a submodule
- **WHEN** a repository contains a configured submodule in uninitialized or outdated state
- **THEN** `list_submodules` SHALL report its path, URL, and state accurately, and `submodule_update(..., init=true, recursive=true)` SHALL bring the submodule to `Clean` state

### Requirement: Patch management (format-patch, apply, am) and Archive export
`corallum-core` SHALL provide:
1. `format_patch(range_or_commit, output_dir)` generating `.patch` files via `git format-patch`.
2. `apply_patch(patch_path, cached: bool)` applying a patch via `git apply`.
3. `am_patch(patch_path)` plus `am_continue` / `am_abort` applying mailbox patches via `git am`.
4. `export_archive(rev, format: ArchiveFormat::{Zip, TarGz}, output_path)` exporting a commit or branch snapshot via `git archive`.

`corallum-ui` SHALL expose Create Patch / Export Archive from commit/branch actions and Apply Patch / Apply Mailbox (`am`) from the repository toolbar/Command Palette.

#### Scenario: Exporting a patch and applying it to another repository or exporting a zip archive
- **WHEN** `format_patch` exports a commit from Repo A and `am_patch` applies it to Repo B (or `export_archive` writes a `.zip` file)
- **THEN** Repo B SHALL contain the applied commit with matching message/changes and `export_archive` SHALL produce a non-empty valid archive file

### Requirement: User config.toml, external tool presets, and custom scripts
`corallum-workspace` SHALL provide `ConfigStore` persisted atomically to `<config_dir>/config.toml` storing:
- `language`: `"zh-CN"` (default) or `"en-US"`;
- `external_editor`, `external_terminal`, `external_diff_tool`, `external_merge_tool` (preset ID or custom command template);
- `custom_scripts`: `Vec<CustomScript { id, name, command, args, working_dir_mode, show_in_menu, show_in_palette }>` supporting placeholder expansion (`{repo}`, `{branch}`, `{commit}`, `{file}`).

`corallum-ui` SHALL provide a Settings dialog to edit these options and allow triggering custom scripts from repository menus and the Command Palette, logging executions in the Command Log drawer.

#### Scenario: ConfigStore persists config.toml and expands custom script placeholders
- **WHEN** a user configures a custom script with arguments `["--repo", "{repo}", "--commit", "{commit}"]` and saves `config.toml`
- **THEN** reloading `ConfigStore` SHALL restore the exact configuration and placeholder expansion SHALL substitute the active repository path and selected commit OID without shell-injection corruption

### Requirement: Multi-language i18n framework (zh-CN and en-US)
`corallum-ui` SHALL provide a lightweight localization module (`i18n`) with complete built-in `zh-CN` (default) and `en-US` translation tables covering shell chrome, Workspace panel, Command Palette, RepoView, dialogs, and Settings. Switching language in Settings or Command Palette SHALL update UI labels immediately on repaint and persist the choice in `config.toml`.

#### Scenario: Switching locale between zh-CN and en-US updates labels immediately
- **WHEN** the user switches language from `zh-CN` to `en-US` in Settings (or via Command Palette)
- **THEN** `i18n` SHALL immediately resolve UI strings to English (and restore `en-US` on next startup from `config.toml`)

