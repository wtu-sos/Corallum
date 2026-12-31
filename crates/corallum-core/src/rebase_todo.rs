//! Parser, serializer, and launcher for `git rebase -i` todo files.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::advanced_ops::OperationOutcome;
use crate::cli::{CliError, CliRequest, CliRunner};
use crate::ipc::IpcEditorKind;
use crate::operation_state::detect_operation_state;
use crate::ops::OpsError;

/// One instruction in a `git-rebase-todo` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebaseAction {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
    Exec,
    Break,
}

impl RebaseAction {
    /// Git todo command word.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Edit => "edit",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
            Self::Exec => "exec",
            Self::Break => "break",
        }
    }

    /// Parse a command word (including single-letter aliases).
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "pick" | "p" => Some(Self::Pick),
            "reword" | "r" => Some(Self::Reword),
            "edit" | "e" => Some(Self::Edit),
            "squash" | "s" => Some(Self::Squash),
            "fixup" | "f" => Some(Self::Fixup),
            "drop" | "d" => Some(Self::Drop),
            "exec" | "x" => Some(Self::Exec),
            "break" | "b" => Some(Self::Break),
            _ => None,
        }
    }

    /// Commit-bearing actions selectable in the UI dropdown.
    pub const COMMIT_ACTIONS: &[RebaseAction] = &[
        Self::Pick,
        Self::Reword,
        Self::Edit,
        Self::Squash,
        Self::Fixup,
        Self::Drop,
    ];
}

/// One parsed line in a `git-rebase-todo` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseTodoItem {
    /// Action command.
    pub action: RebaseAction,
    /// Commit short SHA (empty for `exec` / `break`).
    pub commit_id: String,
    /// Commit summary or shell command (for `exec`).
    pub rest: String,
}

/// Parsed `git-rebase-todo` document preserving trailing comment lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RebaseTodo {
    /// Active instructions in execution order.
    pub items: Vec<RebaseTodoItem>,
    /// Comment lines preserved verbatim on write-back.
    pub comments: Vec<String>,
}

impl RebaseTodo {
    /// Parse raw `git-rebase-todo` text.
    pub fn parse(raw: &str) -> Self {
        let mut items = Vec::new();
        let mut comments = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.trim().is_empty() {
                continue;
            }
            if trimmed.starts_with('#') {
                comments.push(trimmed.to_string());
                continue;
            }
            let mut parts = trimmed.splitn(3, ' ');
            let Some(cmd) = parts.next() else {
                continue;
            };
            let Some(action) = RebaseAction::parse(cmd) else {
                comments.push(format!("# {trimmed}"));
                continue;
            };
            match action {
                RebaseAction::Break => items.push(RebaseTodoItem {
                    action,
                    commit_id: String::new(),
                    rest: String::new(),
                }),
                RebaseAction::Exec => {
                    let cmd_rest = trimmed[cmd.len()..].trim().to_string();
                    items.push(RebaseTodoItem {
                        action,
                        commit_id: String::new(),
                        rest: cmd_rest,
                    });
                }
                _ => {
                    let commit_id = parts.next().unwrap_or_default().to_string();
                    let rest = parts.next().unwrap_or_default().to_string();
                    items.push(RebaseTodoItem {
                        action,
                        commit_id,
                        rest,
                    });
                }
            }
        }
        Self { items, comments }
    }

    /// Serialize back to valid Git todo text.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            match item.action {
                RebaseAction::Break => out.push_str("break\n"),
                RebaseAction::Exec => {
                    out.push_str("exec ");
                    out.push_str(&item.rest);
                    out.push('\n');
                }
                _ => {
                    out.push_str(item.action.keyword());
                    out.push(' ');
                    out.push_str(&item.commit_id);
                    if !item.rest.is_empty() {
                        out.push(' ');
                        out.push_str(&item.rest);
                    }
                    out.push('\n');
                }
            }
        }
        if !self.comments.is_empty() {
            out.push('\n');
            for comment in &self.comments {
                out.push_str(comment);
                out.push('\n');
            }
        }
        out
    }
}

/// Build the forward-slash quoted editor command string for MSYS2/Git for
/// Windows.
pub fn build_editor_command(
    exe_path: &Path,
    endpoint: &str,
    token: &str,
    kind: IpcEditorKind,
) -> String {
    let exe = exe_path.to_string_lossy().replace('\\', "/");
    format!(
        "\"{exe}\" --git-editor-ipc {endpoint} --token {token} --kind {}",
        kind.as_cli_str()
    )
}

/// Launch `git rebase -i [--rebase-merges] <base_oid>` wired to the given IPC
/// server endpoint and authentication token.
#[allow(clippy::too_many_arguments)]
pub fn start_interactive_rebase(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    base_oid: &str,
    rebase_merges: bool,
    exe_path: &Path,
    endpoint: &str,
    token: &str,
) -> Result<OperationOutcome, OpsError> {
    if base_oid.is_empty() || base_oid.starts_with('-') {
        return Err(OpsError::InvalidPath(base_oid.to_string()));
    }
    let mut args = vec!["rebase".to_string(), "-i".to_string()];
    if rebase_merges {
        args.push("--rebase-merges".to_string());
    }
    args.push(base_oid.to_string());

    let seq_editor = build_editor_command(exe_path, endpoint, token, IpcEditorKind::Sequence);
    let msg_editor = build_editor_command(exe_path, endpoint, token, IpcEditorKind::CommitMsg);

    let req = CliRequest::write(repo_path.to_path_buf(), args)
        .with_env("GIT_SEQUENCE_EDITOR", seq_editor)
        .with_env("GIT_EDITOR", msg_editor);

    match runner.run(req) {
        Ok(output) => Ok(OperationOutcome {
            completed: true,
            paused_state: detect_operation_state(git_dir).map(|i| i.state),
            message: if output.stdout.trim().is_empty() {
                output.stderr.trim().to_string()
            } else {
                output.stdout.trim().to_string()
            },
        }),
        Err(CliError::CommandFailed {
            args,
            exit_code,
            stdout,
            stderr,
        }) => {
            if let Some(info) = detect_operation_state(git_dir) {
                Ok(OperationOutcome {
                    completed: false,
                    paused_state: Some(info.state),
                    message: format!("{}\n{}", stdout.trim(), stderr.trim())
                        .trim()
                        .to_string(),
                })
            } else {
                Err(OpsError::Cli(CliError::CommandFailed {
                    args,
                    exit_code,
                    stdout,
                    stderr,
                }))
            }
        }
        Err(other) => Err(OpsError::Cli(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reorders_and_serializes_all_rebase_instructions() {
        let raw = "\
pick aaa1111 feat: one
reword bbb2222 feat: two
edit ccc3333 feat: three
squash ddd4444 feat: four
fixup eee5555 feat: five
drop fff6666 feat: six
exec cargo test
break

# Rebase comment preserved
";
        let mut todo = RebaseTodo::parse(raw);
        assert_eq!(todo.items.len(), 8);
        assert_eq!(todo.items[0].action, RebaseAction::Pick);
        assert_eq!(todo.items[1].action, RebaseAction::Reword);
        assert_eq!(todo.items[2].action, RebaseAction::Edit);
        assert_eq!(todo.items[3].action, RebaseAction::Squash);
        assert_eq!(todo.items[4].action, RebaseAction::Fixup);
        assert_eq!(todo.items[5].action, RebaseAction::Drop);
        assert_eq!(todo.items[6].action, RebaseAction::Exec);
        assert_eq!(todo.items[6].rest, "cargo test");
        assert_eq!(todo.items[7].action, RebaseAction::Break);
        assert_eq!(todo.comments, vec!["# Rebase comment preserved"]);

        todo.items.swap(0, 1);
        let serialized = todo.serialize();
        assert!(serialized.starts_with("reword bbb2222 feat: two\npick aaa1111 feat: one\n"));
        assert!(serialized.contains("exec cargo test\n"));
        assert!(serialized.contains("break\n"));
        assert!(serialized.contains("# Rebase comment preserved\n"));
    }

    #[test]
    fn parses_aliases_unknown_commands_and_builds_editor_command() {
        assert_eq!(RebaseAction::parse("p"), Some(RebaseAction::Pick));
        assert_eq!(RebaseAction::parse("r"), Some(RebaseAction::Reword));
        assert_eq!(RebaseAction::parse("e"), Some(RebaseAction::Edit));
        assert_eq!(RebaseAction::parse("s"), Some(RebaseAction::Squash));
        assert_eq!(RebaseAction::parse("f"), Some(RebaseAction::Fixup));
        assert_eq!(RebaseAction::parse("d"), Some(RebaseAction::Drop));
        assert_eq!(RebaseAction::parse("x"), Some(RebaseAction::Exec));
        assert_eq!(RebaseAction::parse("b"), Some(RebaseAction::Break));
        assert_eq!(RebaseAction::parse("noop"), None);
        assert_eq!(RebaseAction::COMMIT_ACTIONS.len(), 6);

        let todo = RebaseTodo::parse("\n\r\nunknown foo bar\np abc1234\r\n");
        assert_eq!(todo.items.len(), 1);
        assert_eq!(todo.items[0].commit_id, "abc1234");
        assert!(todo.items[0].rest.is_empty());
        assert_eq!(todo.comments, vec!["# unknown foo bar"]);

        let serialized = todo.serialize();
        assert!(serialized.contains("pick abc1234\n"));
        assert!(serialized.contains("# unknown foo bar\n"));

        let cmd = build_editor_command(
            Path::new(r"C:\Program Files\Corallum\corallum.exe"),
            "127.0.0.1:9999",
            "tok",
            IpcEditorKind::Sequence,
        );
        assert!(cmd.contains("C:/Program Files/Corallum/corallum.exe"));
        assert!(cmd.contains("--token tok"));

        let dir = tempfile::tempdir().expect("temp repo");
        let runner = CliRunner::new(corallum_platform::default_platform());
        assert!(matches!(
            start_interactive_rebase(
                &runner,
                dir.path(),
                &dir.path().join(".git"),
                "",
                false,
                Path::new("corallum"),
                "127.0.0.1:0",
                "t",
            ),
            Err(OpsError::InvalidPath(_))
        ));
        assert!(matches!(
            start_interactive_rebase(
                &runner,
                dir.path(),
                &dir.path().join(".git"),
                "--bad",
                true,
                Path::new("corallum"),
                "127.0.0.1:0",
                "t",
            ),
            Err(OpsError::InvalidPath(_))
        ));
        assert!(matches!(
            start_interactive_rebase(
                &runner,
                dir.path(),
                &dir.path().join(".git"),
                "HEAD~1",
                true,
                Path::new("corallum"),
                "127.0.0.1:0",
                "t",
            ),
            Err(OpsError::Cli(CliError::CommandFailed { .. }))
        ));
    }
}
