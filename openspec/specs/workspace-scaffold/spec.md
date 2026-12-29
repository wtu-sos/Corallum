# workspace-scaffold Specification

## Purpose
TBD - created by archiving change m0-foundation-spike. Update Purpose after archive.
## Requirements
### Requirement: Repository and Cargo workspace initialization
The project SHALL be initialized as a Git repository with a 5-crate Rust Cargo Workspace (`simplegit-platform`, `simplegit-core`, `simplegit-workspace`, `simplegit-ui`, `simplegit-app`) at the repository root, using workspace-level dependency management, formatting configuration (`rustfmt.toml`), and a `.gitignore` excluding build artifacts and local IDE state.

#### Scenario: Workspace builds and passes checks from clean checkout
- **WHEN** a developer runs `cargo check --workspace`, `cargo test --workspace`, and `cargo clippy --workspace --all-targets`
- **THEN** all 5 crates compile without errors, all unit and integration tests pass, and clippy reports zero warnings under the configured workspace lints

#### Scenario: Acyclic crate dependency boundaries are enforced
- **WHEN** inspecting `Cargo.toml` dependencies across workspace members
- **THEN** `simplegit-platform`, `simplegit-core`, and `simplegit-workspace` MUST NOT depend on `gpui` or `gpui-component`, and the workspace dependency graph MUST remain strictly acyclic

### Requirement: Core workspace data model stubs
`simplegit-workspace` SHALL define serializable foundational domain types (`Workspace`, `RepoGroup`, `RepoEntry`, `RepoBadgeSummary`) compatible with JSON persistence and expose config/workspace directory resolution via `simplegit-platform::PlatformServices`.

#### Scenario: Workspace model round-trip serialization
- **WHEN** a `Workspace` instance containing groups and `RepoEntry` items is serialized to JSON and deserialized back
- **THEN** all fields (`id`, `name`, `groups`, `repos`, `path`, `alias`, `pinned`, `remote_url_hint`) SHALL preserve their exact values without data loss

### Requirement: Platform abstraction with Windows implementation
`simplegit-platform` SHALL define a `PlatformServices` trait and provide a working Windows implementation covering config/cache directory discovery, repository path normalization (stripping Windows `\\?\` extended-length prefix for standard paths), and background subprocess creation flags.

#### Scenario: Windows path normalization strips extended prefix
- **WHEN** `PlatformServices::normalize_repo_path` is called on a canonicalized Windows path containing the `\\?\` prefix
- **THEN** it SHALL return a normalized path suitable for display and passing to `git.exe`, and equivalent paths with different ASCII drive/directory casing SHALL map to the same canonical lookup key

