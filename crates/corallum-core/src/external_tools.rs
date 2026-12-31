//! External 2-way Diff and 3-way Merge tool invocation helpers.
//!
//! For conflicted files, Git index stages `:1:` (Base), `:2:` (Ours), and
//! `:3:` (Theirs) are materialized into a disposable temp directory (falling
//! back to empty temp files when a stage is missing, e.g. `AA` both-added or
//! `DU`/`UD` modify-delete conflicts), then the configured external tool is
//! executed with `$MERGED` pointing at the working-tree file.

use std::path::{Path, PathBuf};
use std::time::Instant;

use corallum_platform::{PlatformError, PlatformServices, expand_tool_args};

use crate::cli::{CliError, CliRequest, CliRunner, CommandMode};

/// Result of launching an external 3-way merge tool on a conflicted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMergeResult {
    /// Exit code returned by the merge tool.
    pub exit_code: Option<i32>,
    /// `true` when the working tree file no longer contains conflict markers
    /// (`<<<<<<<` / `>>>>>>>`).
    pub conflict_markers_cleared: bool,
    /// Path to the merged file.
    pub merged_path: PathBuf,
}

/// Errors produced by external Diff/Merge launching.
#[derive(Debug, thiserror::Error)]
pub enum ExternalToolError {
    /// Git command failed.
    #[error(transparent)]
    Cli(#[from] CliError),
    /// Platform launch error.
    #[error(transparent)]
    Platform(#[from] PlatformError),
    /// Temp file I/O failed.
    #[error("temp file I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Launch an external 2-way diff tool comparing the index/HEAD version of
/// `rel_path` against its working-tree copy.
pub fn launch_external_diff(
    runner: &CliRunner,
    platform: &dyn PlatformServices,
    repo_path: &Path,
    rel_path: &str,
    program: &Path,
    arg_template: &[String],
) -> Result<(), ExternalToolError> {
    let temp = tempfile::tempdir()?;
    let file_name = Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let local_path = temp.path().join(format!("HEAD-{file_name}"));
    let head_bytes = read_git_object_or_empty(runner, repo_path, &format!("HEAD:{rel_path}"));
    std::fs::write(&local_path, head_bytes)?;

    let remote_path = repo_path.join(rel_path);
    let args = expand_tool_args(
        arg_template,
        None,
        Some(&local_path),
        Some(&remote_path),
        None,
    );
    let started = Instant::now();
    // Wait on detached-or-blocking? Diff viewers like `code --wait` stay open;
    // keep the temp dir alive until exit in the caller's background thread.
    let exit_code = platform.run_external_wait(program, &args, Some(repo_path))?;
    runner.record_external(
        program.display().to_string(),
        repo_path.to_path_buf(),
        args,
        CommandMode::Read,
        started.elapsed().as_millis() as u64,
        exit_code,
        "",
        "",
    );
    Ok(())
}

/// Materialize `:1:` (Base), `:2:` (Ours), and `:3:` (Theirs) into a temporary
/// directory, launch the external merge tool pointing `$MERGED` at the working
/// tree file, wait for exit, clean up temp files, and check whether conflict
/// markers remain.
pub fn launch_external_merge(
    runner: &CliRunner,
    platform: &dyn PlatformServices,
    repo_path: &Path,
    rel_path: &str,
    program: &Path,
    arg_template: &[String],
) -> Result<ExternalMergeResult, ExternalToolError> {
    let temp = tempfile::tempdir()?;
    let file_name = Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());

    let base_path = temp.path().join(format!("BASE-{file_name}"));
    let ours_path = temp.path().join(format!("OURS-{file_name}"));
    let theirs_path = temp.path().join(format!("THEIRS-{file_name}"));
    let merged_path = repo_path.join(rel_path);

    // Missing stages (e.g. `:1:` in AA both-added, or `:2:`/`:3:` in DU/UD)
    // gracefully become empty temp files rather than failing with exit 128.
    std::fs::write(
        &base_path,
        read_git_object_or_empty(runner, repo_path, &format!(":1:{rel_path}")),
    )?;
    std::fs::write(
        &ours_path,
        read_git_object_or_empty(runner, repo_path, &format!(":2:{rel_path}")),
    )?;
    std::fs::write(
        &theirs_path,
        read_git_object_or_empty(runner, repo_path, &format!(":3:{rel_path}")),
    )?;

    let args = expand_tool_args(
        arg_template,
        Some(&base_path),
        Some(&ours_path),
        Some(&theirs_path),
        Some(&merged_path),
    );
    let started = Instant::now();
    let exit_code = platform.run_external_wait(program, &args, Some(repo_path))?;
    runner.record_external(
        program.display().to_string(),
        repo_path.to_path_buf(),
        args,
        CommandMode::Write,
        started.elapsed().as_millis() as u64,
        exit_code,
        "",
        "",
    );
    // `temp` drops here, cleaning up BASE/OURS/THEIRS stage files.

    let conflict_markers_cleared = match std::fs::read_to_string(&merged_path) {
        Ok(content) => !has_conflict_markers(&content),
        Err(_) => false,
    };

    Ok(ExternalMergeResult {
        exit_code,
        conflict_markers_cleared,
        merged_path,
    })
}

/// Returns `true` when `content` contains standard Git conflict markers at the
/// start of a line.
pub fn has_conflict_markers(content: &str) -> bool {
    content
        .lines()
        .any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>"))
}

fn read_git_object_or_empty(runner: &CliRunner, repo_path: &Path, spec: &str) -> Vec<u8> {
    runner
        .run(CliRequest::read(repo_path.to_path_buf(), ["show", spec]))
        .map(|out| out.stdout.into_bytes())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use corallum_platform::{ExternalToolPreset, TerminalProgram};
    use std::process::Command;

    struct MockPlatform {
        exit_code: Option<i32>,
        captured_args: std::sync::Mutex<Vec<Vec<String>>>,
        captured_contents: std::sync::Mutex<Vec<Vec<Option<String>>>>,
    }

    impl MockPlatform {
        fn new(exit_code: Option<i32>) -> Self {
            Self {
                exit_code,
                captured_args: std::sync::Mutex::new(Vec::new()),
                captured_contents: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl PlatformServices for MockPlatform {
        fn config_dir(&self) -> PathBuf {
            std::env::temp_dir()
        }
        fn cache_dir(&self) -> PathBuf {
            std::env::temp_dir()
        }
        fn normalize_repo_path(&self, path: &Path) -> PathBuf {
            path.to_path_buf()
        }
        fn repo_path_key(&self, path: &Path) -> String {
            path.display().to_string()
        }
        fn configure_background_command(&self, _command: &mut Command) {}
        fn reveal_in_file_manager(&self, _path: &Path) -> Result<(), PlatformError> {
            Ok(())
        }
        fn detect_terminal(&self) -> Option<TerminalProgram> {
            None
        }
        fn open_in_terminal(&self, _dir: &Path) -> Result<(), PlatformError> {
            Ok(())
        }
        fn detect_external_tools(&self) -> Vec<ExternalToolPreset> {
            Vec::new()
        }
        fn launch_external_detached(
            &self,
            _program: &Path,
            _args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<(), PlatformError> {
            Ok(())
        }
        fn run_external_wait(
            &self,
            _program: &Path,
            args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<Option<i32>, PlatformError> {
            let contents = args
                .iter()
                .map(|a| std::fs::read_to_string(a).ok())
                .collect();
            self.captured_args.lock().unwrap().push(args.to_vec());
            self.captured_contents.lock().unwrap().push(contents);
            Ok(self.exit_code)
        }
        fn explorer_context_menu_installed(&self) -> bool {
            false
        }
        fn install_explorer_context_menu(&self, _exe_path: &Path) -> Result<(), PlatformError> {
            Ok(())
        }
        fn uninstall_explorer_context_menu(&self) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    #[test]
    fn has_conflict_markers_detects_standard_markers() {
        assert!(has_conflict_markers("a\n<<<<<<< HEAD\nb\n"));
        assert!(has_conflict_markers("a\n>>>>>>> branch\nb\n"));
        assert!(!has_conflict_markers("clean file\nno markers\n"));
    }

    #[test]
    fn launches_external_diff_and_merge_with_mock_platform() {
        let dir = tempfile::tempdir().expect("temp repo");
        let run_git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .output()
                .expect("git");
            assert!(out.status.success());
        };
        run_git(&["init"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test User"]);
        std::fs::write(dir.path().join("f.txt"), "base\n").expect("write");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);

        let runner = CliRunner::new(corallum_platform::default_platform());
        let platform = MockPlatform::new(Some(0));

        launch_external_diff(
            &runner,
            &platform,
            dir.path(),
            "f.txt",
            Path::new("fake-diff"),
            &["$LOCAL".to_string(), "$REMOTE".to_string()],
        )
        .expect("diff ok");
        {
            let args = platform.captured_args.lock().unwrap();
            let contents = platform.captured_contents.lock().unwrap();
            assert_eq!(args[0].len(), 2);
            assert!(args[0][0].contains("HEAD-f.txt"));
            assert!(
                !Path::new(&args[0][0]).exists(),
                "temp diff file cleaned up"
            );
            assert_eq!(contents[0][0].as_deref(), Some("base\n"));
            assert_eq!(contents[0][1].as_deref(), Some("base\n"));
        }

        let clean_res = launch_external_merge(
            &runner,
            &platform,
            dir.path(),
            "f.txt",
            Path::new("fake-merge"),
            &[
                "$BASE".to_string(),
                "$LOCAL".to_string(),
                "$REMOTE".to_string(),
                "$MERGED".to_string(),
            ],
        )
        .expect("merge ok");
        assert_eq!(clean_res.exit_code, Some(0));
        assert!(clean_res.conflict_markers_cleared);
        {
            let args = platform.captured_args.lock().unwrap();
            assert!(args[1][0].contains("BASE-f.txt"));
            assert!(args[1][1].contains("OURS-f.txt"));
            assert!(args[1][2].contains("THEIRS-f.txt"));
            assert_eq!(Path::new(&args[1][3]), dir.path().join("f.txt"));
            assert!(
                !Path::new(&args[1][0]).exists()
                    && !Path::new(&args[1][1]).exists()
                    && !Path::new(&args[1][2]).exists(),
                "temp merge stage files must be removed after exit"
            );
        }

        std::fs::write(dir.path().join("f.txt"), "<<<<<<< HEAD\na\n>>>>>>> b\n").expect("write");
        let dirty_res = launch_external_merge(
            &runner,
            &platform,
            dir.path(),
            "f.txt",
            Path::new("fake-merge"),
            &["$MERGED".to_string()],
        )
        .expect("merge dirty");
        assert!(!dirty_res.conflict_markers_cleared);

        let missing_res = launch_external_merge(
            &runner,
            &platform,
            dir.path(),
            "missing.txt",
            Path::new("fake-merge"),
            &["$MERGED".to_string()],
        )
        .expect("merge missing");
        assert!(!missing_res.conflict_markers_cleared);
    }
}
