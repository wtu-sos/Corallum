## ADDED Requirements

### Requirement: Streaming progress callback and optional stdin payload
`CliRunner` SHALL support an optional UTF-8/byte `stdin_data` payload on `CliRequest` (piped directly to the child process stdin and closed cleanly, e.g. for `git commit -F -`) and a `run_with_progress` method that incrementally parses `\r`/`\n`-delimited Git `--progress` lines from stderr (phase name and optional percentage) and invokes a caller-supplied progress callback while preserving full stderr capture for error reporting and `CommandRecord` auditing.

#### Scenario: Passing multi-line UTF-8 text via stdin succeeds without shell escaping
- **WHEN** `CliRunner` executes `git commit -F -` with a multi-line Chinese/English message containing quotes and backslashes in `stdin_data`
- **THEN** Git SHALL record the exact verbatim commit message without truncation or escaping artifacts

#### Scenario: Streaming progress parses phase and percentage updates
- **WHEN** `CliRunner::run_with_progress` runs a `git clone --progress` or `git fetch --progress` operation
- **THEN** stderr progress chunks SHALL invoke the progress callback before process exit while still populating the final `CommandRecord`

### Requirement: Executing Git commands outside an existing repository directory
`CliRunner` SHALL support running commands such as `git init` and `git clone` whose target repository directory does not yet exist or is not yet a Git repository, executing the process in a valid existing working directory while serializing writes against the normalized target path.

#### Scenario: Cloning into a non-existent destination directory runs cleanly
- **WHEN** `CliRunner` runs `git clone --progress <source> <target>` where `<target>` does not exist yet and its parent directory exists
- **THEN** the command SHALL spawn in the existing parent directory, create `<target>`, and record the invocation in `CommandRecord`
