//! Corallum desktop application entry point.
//!
//! The very first thing `main` does is inspect CLI arguments so that helper
//! modes (such as the reserved `--git-editor-ipc` hook for the M3 interactive
//! rebase) exit immediately without initializing GPUI or creating a window.

use std::path::PathBuf;
use std::process::ExitCode;

/// Exit code used when the reserved IPC helper mode is invoked in M0.
const EXIT_IPC_NOT_IMPLEMENTED: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Early dispatch: never initialize GPUI for the reserved helper mode.
    if args.iter().any(|arg| arg == "--git-editor-ipc") {
        eprintln!(
            "corallum: --git-editor-ipc helper mode is reserved for the M3 interactive rebase and is not enabled in M0"
        );
        return ExitCode::from(EXIT_IPC_NOT_IMPLEMENTED);
    }

    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Corallum M0 validation shell");
        println!("Usage: corallum [REPOSITORY_PATH]");
        println!(
            "       corallum --git-editor-ipc <endpoint> --kind sequence|commit-msg <file>  (reserved for M3)"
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
