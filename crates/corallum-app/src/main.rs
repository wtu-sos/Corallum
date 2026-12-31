//! Corallum desktop application entry point.
//!
//! The very first thing `main` does is inspect CLI arguments so that helper
//! modes (such as `--git-editor-ipc` for visual interactive rebase) execute
//! headlessly and exit immediately without initializing GPUI or creating a
//! window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use corallum_core::ipc::{IpcDecision, IpcEditorKind, IpcRequest, ipc_client_send};

const EXIT_IPC_OK: u8 = 0;
const EXIT_IPC_ABORT: u8 = 1;
const EXIT_IPC_USAGE: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Early dispatch: never initialize GPUI for the IPC helper mode.
    if args.iter().any(|arg| arg == "--git-editor-ipc") {
        return run_ipc_helper(&args);
    }

    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Corallum — Windows-first Git desktop client");
        println!("Usage: corallum [REPOSITORY_PATH]");
        println!(
            "       corallum --git-editor-ipc <endpoint> --token <token> --kind <sequence|commit-msg> <file>"
        );
        return ExitCode::SUCCESS;
    }

    let initial_repo = args
        .iter()
        .find(|arg| !arg.starts_with('-'))
        .map(PathBuf::from);
    let platform = corallum_platform::default_platform();
    corallum_ui::run_app(platform, initial_repo);
    ExitCode::SUCCESS
}

fn parse_ipc_invocation(args: &[String]) -> Option<(String, IpcRequest)> {
    let mut endpoint: Option<String> = None;
    let mut token: Option<String> = None;
    let mut kind: Option<IpcEditorKind> = None;
    let mut file_path: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--git-editor-ipc" => {
                endpoint = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
                i += 2;
            }
            "--token" => {
                token = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
                i += 2;
            }
            "--kind" => {
                kind = args
                    .get(i + 1)
                    .filter(|v| !v.starts_with("--"))
                    .and_then(|v| IpcEditorKind::parse_cli(v));
                i += 2;
            }
            other if !other.starts_with('-') => {
                file_path = Some(other.to_string());
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    Some((
        endpoint?,
        IpcRequest {
            token: token?,
            kind: kind?,
            file_path: file_path?,
        },
    ))
}

fn run_ipc_helper(args: &[String]) -> ExitCode {
    let Some((endpoint, req)) = parse_ipc_invocation(args) else {
        eprintln!(
            "corallum: usage: corallum --git-editor-ipc <endpoint> --token <token> --kind <sequence|commit-msg> <file>"
        );
        return ExitCode::from(EXIT_IPC_USAGE);
    };
    match ipc_client_send(&endpoint, &req) {
        Ok(IpcDecision::Ok) => ExitCode::from(EXIT_IPC_OK),
        Ok(IpcDecision::Abort) => ExitCode::from(EXIT_IPC_ABORT),
        Err(err) => {
            eprintln!("corallum: IPC error: {err}");
            ExitCode::from(EXIT_IPC_ABORT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use corallum_core::ipc::IpcServer;

    fn args(slice: &[&str]) -> Vec<String> {
        slice.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_ipc_invocation_validates_flags_values_and_kind() {
        let valid = args(&[
            "--git-editor-ipc",
            "127.0.0.1:4242",
            "--token",
            "secret",
            "--kind",
            "sequence",
            "--ignored-flag",
            "git-rebase-todo",
        ]);
        let (ep, req) = parse_ipc_invocation(&valid).expect("valid args");
        assert_eq!(ep, "127.0.0.1:4242");
        assert_eq!(req.token, "secret");
        assert_eq!(req.kind, IpcEditorKind::Sequence);
        assert_eq!(req.file_path, "git-rebase-todo");

        let commit_msg = args(&[
            "--git-editor-ipc",
            "127.0.0.1:4242",
            "--token",
            "t",
            "--kind",
            "commit-msg",
            "COMMIT_EDITMSG",
        ]);
        assert_eq!(
            parse_ipc_invocation(&commit_msg).unwrap().1.kind,
            IpcEditorKind::CommitMsg
        );

        let bad_kind = args(&[
            "--git-editor-ipc",
            "127.0.0.1:4242",
            "--token",
            "t",
            "--kind",
            "unknown",
            "file",
        ]);
        assert!(parse_ipc_invocation(&bad_kind).is_none());

        // Missing value after --token before next flag must be rejected.
        let dangling_token = args(&[
            "--git-editor-ipc",
            "127.0.0.1:4242",
            "--token",
            "--kind",
            "sequence",
            "todo.txt",
        ]);
        assert!(parse_ipc_invocation(&dangling_token).is_none());

        let missing = args(&["--git-editor-ipc", "127.0.0.1:4242"]);
        assert!(parse_ipc_invocation(&missing).is_none());
        assert_eq!(run_ipc_helper(&missing), ExitCode::from(EXIT_IPC_USAGE));
    }

    #[test]
    fn run_ipc_helper_round_trips_ok_abort_and_connection_error() {
        let server = IpcServer::start(|req| match req.kind {
            IpcEditorKind::Sequence => IpcDecision::Ok,
            IpcEditorKind::CommitMsg => IpcDecision::Abort,
        })
        .expect("start ipc server");
        let endpoint = server.endpoint().to_string();
        let token = server.token().to_string();

        let ok_code = run_ipc_helper(&args(&[
            "--git-editor-ipc",
            &endpoint,
            "--token",
            &token,
            "--kind",
            "sequence",
            "todo.txt",
        ]));
        assert_eq!(ok_code, ExitCode::from(EXIT_IPC_OK));

        let abort_code = run_ipc_helper(&args(&[
            "--git-editor-ipc",
            &endpoint,
            "--token",
            &token,
            "--kind",
            "commit-msg",
            "msg.txt",
        ]));
        assert_eq!(abort_code, ExitCode::from(EXIT_IPC_ABORT));

        // Wrong token triggers error -> EXIT_IPC_ABORT.
        let err_code = run_ipc_helper(&args(&[
            "--git-editor-ipc",
            &endpoint,
            "--token",
            "wrong-token",
            "--kind",
            "sequence",
            "todo.txt",
        ]));
        assert_eq!(err_code, ExitCode::from(EXIT_IPC_ABORT));
    }
}
