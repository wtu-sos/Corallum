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

fn run_ipc_helper(args: &[String]) -> ExitCode {
    let mut endpoint: Option<String> = None;
    let mut token: Option<String> = None;
    let mut kind: Option<IpcEditorKind> = None;
    let mut file_path: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--git-editor-ipc" => {
                endpoint = args.get(i + 1).cloned();
                i += 2;
            }
            "--token" => {
                token = args.get(i + 1).cloned();
                i += 2;
            }
            "--kind" => {
                kind = args.get(i + 1).and_then(|v| IpcEditorKind::parse_cli(v));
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

    let (Some(endpoint), Some(token), Some(kind), Some(file_path)) =
        (endpoint, token, kind, file_path)
    else {
        eprintln!(
            "corallum: usage: corallum --git-editor-ipc <endpoint> --token <token> --kind <sequence|commit-msg> <file>"
        );
        return ExitCode::from(EXIT_IPC_USAGE);
    };

    let req = IpcRequest {
        token,
        kind,
        file_path,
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
