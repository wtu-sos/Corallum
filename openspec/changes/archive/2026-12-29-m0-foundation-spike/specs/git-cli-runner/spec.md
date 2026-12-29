## ADDED Requirements

### Requirement: Unified Git CLI execution with UTF-8 and Windows windowless flags
`simplegit-core` SHALL provide a `CliRunner` that executes `git` subprocesses with mandatory UTF-8 and non-interactive defaults (`-c core.quotepath=false`, `-c i18n.logOutputEncoding=utf-8`, `-c color.ui=never`, `GIT_TERMINAL_PROMPT=0`), and applies `PlatformServices::configure_background_command` (`CREATE_NO_WINDOW` on Windows) so no console window flashes.

#### Scenario: Non-ASCII filenames and commit messages are preserved verbatim
- **WHEN** `CliRunner` runs `git status --porcelain=v2 -z` or `git log` in a repository containing Chinese filenames and UTF-8 commit messages
- **THEN** stdout SHALL return unescaped UTF-8 filenames and messages rather than octal escape sequences

#### Scenario: Non-zero exit code returns structured error
- **WHEN** `CliRunner` executes a Git command that exits with a non-zero status code
- **THEN** it SHALL return a structured error containing the executed arguments, exit code, and captured stderr without panicking

### Requirement: Read-only optional lock avoidance and per-repository serialized writes
`CliRunner` SHALL distinguish between `Read` and `Write` command modes. `Read` commands MUST automatically pass `--no-optional-locks` and MAY execute concurrently; `Write` commands targeting the same normalized repository path MUST execute sequentially via a per-repository lock queue.

#### Scenario: Concurrent write commands on the same repository do not collide
- **WHEN** multiple `Write` commands (such as staging and committing or creating refs) are submitted concurrently to `CliRunner` for the same repository path
- **THEN** `CliRunner` SHALL serialize their execution so they complete without `.git/index.lock` contention errors

#### Scenario: Read commands include optional-lock avoidance flag
- **WHEN** `CliRunner` executes a `Read` command
- **THEN** the invoked `git` arguments MUST include `--no-optional-locks` before the subcommand

### Requirement: Command cancellation and structured audit logging
`CliRunner` SHALL support cancelling an in-flight command via a cancellation handle (terminating the child process) and SHALL emit a `CommandRecord` (including command arguments, repository path, start timestamp, elapsed duration in milliseconds, exit code, and stdout/stderr summary) for every executed command.

#### Scenario: Every executed command is recorded in the audit log
- **WHEN** `CliRunner` runs a successful or failed Git command
- **THEN** a `CommandRecord` containing accurate arguments, repository path, exit code, and elapsed duration SHALL be appended to the runner's log sink / subscriber stream

#### Scenario: Cancelling a running command terminates the subprocess
- **WHEN** a caller triggers cancellation on a long-running Git command handled by `CliRunner`
- **THEN** the child process SHALL be terminated promptly and the call SHALL resolve with a cancelled status
