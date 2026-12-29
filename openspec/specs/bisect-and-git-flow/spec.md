# bisect-and-git-flow Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Visual Git Bisect wizard operations and banner
`corallum-core` SHALL provide `corallum-core::bisect` wrapping `git bisect` via `CliRunner` (`Write` mode): `bisect_start(bad, good)`, `bisect_good(rev)`, `bisect_bad(rev)`, `bisect_skip(rev)`, `bisect_reset()`, and `bisect_status(git_dir)` parsing remaining steps / culprit commit info. `corallum-ui` SHALL render a Bisect wizard banner whenever `RepoOperationState::Bisecting` is active (showing current commit and remaining-step info with `Good`, `Bad`, `Skip`, `Reset` buttons) and allow starting a Bisect session from a commit or toolbar action.

#### Scenario: Bisect session locates the culprit commit and resets cleanly
- **WHEN** a repository has 5 linear commits where commit 3 introduces a regression, and `bisect_start`, `bisect_good`/`bisect_bad`, and `bisect_reset` are executed sequentially
- **THEN** `bisect` SHALL identify commit 3 as the first bad commit and `bisect_reset` SHALL restore the original branch and clear `BISECT_LOG`

### Requirement: Built-in Git Flow workflow (Feature, Release, Hotfix)
`corallum-core` SHALL provide `corallum-core::git_flow` implementing standard Git Flow conventions purely through `CliRunner` (no external `git-flow` script dependency):
- `GitFlowConfig { main_branch, develop_branch, feature_prefix, release_prefix, hotfix_prefix, tag_prefix }` (read/written via `git config gitflow.*` with sensible defaults: `main`/`develop`, `feature/`, `release/`, `hotfix/`).
- `git_flow_init` (ensures `develop` branch exists and saves `gitflow.*` config).
- `feature_start` / `feature_finish` (branch from `develop`, merge back `--no-ff` into `develop`, delete feature branch).
- `release_start` / `release_finish` (branch from `develop`, merge `--no-ff` into `main`, tag release, merge back into `develop`, delete release branch).
- `hotfix_start` / `hotfix_finish` (branch from `main`, merge `--no-ff` into `main`, tag hotfix, merge back into `develop`, delete hotfix branch).

`corallum-ui` SHALL expose a Git Flow dialog/menu in `RepoView` for Initialize, Start Feature/Release/Hotfix, and Finish active Git Flow branch.

#### Scenario: Git Flow initializes, starts, and finishes a feature and hotfix branch
- **WHEN** `git_flow_init`, `feature_start("login")`, a commit, and `feature_finish("login")` run on a test repository, followed by `hotfix_start("1.0.1")` and `hotfix_finish("1.0.1")`
- **THEN** `feature/login` SHALL merge into `develop` and be deleted, and `hotfix/1.0.1` SHALL merge into both `main` and `develop` with tag `1.0.1` created

