//! Parallel cancellable cross-repository code search (preferring `rg`, falling
//! back to `git grep`) and commit message search across a Workspace.
//!
//! Features:
//! * **Streaming per-repo results**: invokes a callback as soon as each
//!   repository finishes so fast/small repos appear immediately in the UI.
//! * **Early-stop truncation**: kills the search subprocess the moment
//!   `per_repo_cap` matches are collected and truncates oversized single lines.
//! * **`ripgrep` fast path**: automatically uses `rg` when available on `PATH`
//!   (with `--max-filesize 2M`), falling back seamlessly to `git grep`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Instant;

use corallum_core::cli::{CancellationToken, CliRunner, CommandMode};
use corallum_core::gix_repo::{CommitSummary, WalkScope};
use corallum_core::search::{CommitSearchFilter, search_commits};
use corallum_platform::find_on_path;

use crate::batch::BatchTarget;

/// Default maximum simultaneous cross-repo searches.
pub const DEFAULT_SEARCH_CONCURRENCY: usize = 4;
/// Default maximum matches kept per repository to avoid memory spikes.
pub const DEFAULT_PER_REPO_MATCH_CAP: usize = 200;
/// Preset choices exposed in the UI for per-repository match limits.
pub const CROSS_SEARCH_CAP_PRESETS: &[usize] = &[50, 200, 500, 1000];
/// Maximum characters retained per matched line (prevents minified files from
/// stalling UI layout).
pub const MAX_GREP_LINE_CHARS: usize = 300;

/// Cached path to `rg` (`ripgrep`) if installed on `PATH`.
fn ripgrep_path() -> Option<&'static Path> {
    static RG: OnceLock<Option<PathBuf>> = OnceLock::new();
    RG.get_or_init(|| find_on_path("rg")).as_deref()
}

/// Active code-search backend name (`"rg"` or `"git grep"`).
pub fn grep_backend_name() -> &'static str {
    if ripgrep_path().is_some() {
        "rg"
    } else {
        "git grep"
    }
}

/// One code match returned by `rg` or `git grep`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepMatch {
    /// Repository-relative file path.
    pub file_path: String,
    /// 1-based line number.
    pub line_number: usize,
    /// Matching line content (truncated to [`MAX_GREP_LINE_CHARS`]).
    pub line_text: String,
}

/// Code matches grouped by repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoGrepMatches {
    /// Repository root path.
    pub repo_path: PathBuf,
    /// Display name.
    pub display_name: String,
    /// Matches (capped at `per_repo_cap`).
    pub matches: Vec<GrepMatch>,
    /// `true` when additional matches were truncated.
    pub truncated: bool,
}

/// Commit matches grouped by repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCommitMatches {
    /// Repository root path.
    pub repo_path: PathBuf,
    /// Display name.
    pub display_name: String,
    /// Matching commits.
    pub commits: Vec<CommitSummary>,
}

/// Run parallel code search across `targets`, collecting all results sorted by
/// repository display name.
pub fn cross_repo_grep(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    query: &str,
    max_concurrency: usize,
    per_repo_cap: usize,
    token: Option<CancellationToken>,
) -> Vec<RepoGrepMatches> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let out_cb = Arc::clone(&out);
    cross_repo_grep_streaming(
        runner,
        targets,
        query,
        max_concurrency,
        per_repo_cap,
        token,
        move |group| {
            out_cb
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(group);
        },
    );
    let mut results = Arc::try_unwrap(out)
        .ok()
        .and_then(|mutex| mutex.into_inner().ok())
        .unwrap_or_default();
    results.sort_by_key(|r| r.display_name.to_lowercase());
    results
}

/// Run parallel code search across `targets`, invoking `on_repo_done` as soon
/// as each repository completes with at least one match.
pub fn cross_repo_grep_streaming<F>(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    query: &str,
    max_concurrency: usize,
    per_repo_cap: usize,
    token: Option<CancellationToken>,
    on_repo_done: F,
) where
    F: Fn(RepoGrepMatches) + Send + Sync + 'static,
{
    let needle = query.trim();
    if needle.is_empty() {
        return;
    }
    let cap = per_repo_cap.max(1);
    let valid: VecDeque<BatchTarget> = targets
        .iter()
        .filter(|t| t.repo_path.is_dir())
        .cloned()
        .collect();
    if valid.is_empty() {
        return;
    }

    let worker_count = max_concurrency.max(1).min(valid.len());
    let queue = Arc::new(Mutex::new(valid));
    let on_done = Arc::new(on_repo_done);
    let needle = needle.to_string();

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let on_done = Arc::clone(&on_done);
        let runner = Arc::clone(&runner);
        let needle = needle.clone();
        let token = token.clone();
        handles.push(thread::spawn(move || {
            loop {
                if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
                    break;
                }
                let next = queue
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .pop_front();
                let Some(target) = next else {
                    break;
                };
                let (matches, truncated) =
                    run_single_repo_grep(&runner, &target.repo_path, &needle, cap, token.as_ref());
                if !matches.is_empty() {
                    on_done(RepoGrepMatches {
                        repo_path: target.repo_path,
                        display_name: target.display_name,
                        matches,
                        truncated,
                    });
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
}

fn run_single_repo_grep(
    runner: &CliRunner,
    repo_path: &Path,
    needle: &str,
    cap: usize,
    token: Option<&CancellationToken>,
) -> (Vec<GrepMatch>, bool) {
    let started = Instant::now();
    let (program, args): (&str, Vec<String>) = if let Some(rg) = ripgrep_path() {
        let _ = rg;
        (
            "rg",
            vec![
                "--no-heading".to_string(),
                "--line-number".to_string(),
                "--with-filename".to_string(),
                "--color".to_string(),
                "never".to_string(),
                "-i".to_string(),
                "-F".to_string(),
                "--max-filesize".to_string(),
                "2M".to_string(),
                "--".to_string(),
                needle.to_string(),
            ],
        )
    } else {
        (
            "git",
            vec![
                "-c".to_string(),
                "core.quotepath=false".to_string(),
                "-c".to_string(),
                "color.ui=never".to_string(),
                "--no-optional-locks".to_string(),
                "grep".to_string(),
                "-n".to_string(),
                "-I".to_string(),
                "--no-color".to_string(),
                "-i".to_string(),
                "-F".to_string(),
                "-e".to_string(),
                needle.to_string(),
            ],
        )
    };

    let mut cmd = if program == "rg" {
        Command::new(ripgrep_path().unwrap())
    } else {
        Command::new("git")
    };
    cmd.args(&args)
        .current_dir(repo_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    runner.platform().configure_background_command(&mut cmd);

    let Ok(mut child) = cmd.spawn() else {
        return (Vec::new(), false);
    };

    let mut matches = Vec::with_capacity(cap.min(256));
    let mut truncated = false;
    let mut cancelled = false;

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::with_capacity(512);
        loop {
            if token.is_some_and(CancellationToken::is_cancelled) {
                cancelled = true;
                terminate_grep_child(&mut child, runner.platform());
                break;
            }
            buf.clear();
            let Ok(read) = reader.read_until(b'\n', &mut buf) else {
                break;
            };
            if read == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim_end_matches(['\r', '\n']);
            let Some(m) = parse_grep_line(line) else {
                continue;
            };
            if matches.len() >= cap {
                truncated = true;
                terminate_grep_child(&mut child, runner.platform());
                break;
            }
            matches.push(m);
        }
    }

    let exit_code = child.wait().ok().and_then(|s| s.code());
    let duration_ms = started.elapsed().as_millis() as u64;
    runner.record_external(
        program,
        repo_path.to_path_buf(),
        args,
        CommandMode::Read,
        duration_ms,
        exit_code,
        &format!(
            "matches={} truncated={truncated} cancelled={cancelled}",
            matches.len()
        ),
        "",
    );
    (matches, truncated)
}

fn terminate_grep_child(child: &mut Child, platform: &dyn corallum_platform::PlatformServices) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut taskkill = Command::new("taskkill");
        taskkill
            .args(["/PID", &pid, "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform.configure_background_command(&mut taskkill);
        let _ = taskkill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = platform;
    }
    let _ = child.kill();
}

fn parse_grep_line(line: &str) -> Option<GrepMatch> {
    let (file_part, rest) = line.split_once(':')?;
    let (line_part, text_part) = rest.split_once(':')?;
    let line_number = line_part.parse::<usize>().ok()?;
    let line_text = truncate_chars(text_part, MAX_GREP_LINE_CHARS);
    Some(GrepMatch {
        file_path: file_part.to_string(),
        line_number,
        line_text,
    })
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &text[..idx]),
        None => text.to_string(),
    }
}

/// Run parallel commit-message searches across `targets`, collecting all results
/// sorted by repository display name.
pub fn cross_repo_commit_search(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    grep_query: &str,
    max_concurrency: usize,
    per_repo_limit: usize,
    token: Option<CancellationToken>,
) -> Vec<RepoCommitMatches> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let out_cb = Arc::clone(&out);
    cross_repo_commit_search_streaming(
        runner,
        targets,
        grep_query,
        max_concurrency,
        per_repo_limit,
        token,
        move |group| {
            out_cb
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(group);
        },
    );
    let mut results = Arc::try_unwrap(out)
        .ok()
        .and_then(|mutex| mutex.into_inner().ok())
        .unwrap_or_default();
    results.sort_by_key(|r| r.display_name.to_lowercase());
    results
}

/// Run parallel commit-message searches across `targets`, invoking
/// `on_repo_done` as soon as each repository finishes with matching commits.
pub fn cross_repo_commit_search_streaming<F>(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    grep_query: &str,
    max_concurrency: usize,
    per_repo_limit: usize,
    token: Option<CancellationToken>,
    on_repo_done: F,
) where
    F: Fn(RepoCommitMatches) + Send + Sync + 'static,
{
    let needle = grep_query.trim();
    if needle.is_empty() {
        return;
    }
    let valid: VecDeque<BatchTarget> = targets
        .iter()
        .filter(|t| t.repo_path.is_dir())
        .cloned()
        .collect();
    if valid.is_empty() {
        return;
    }

    let worker_count = max_concurrency.max(1).min(valid.len());
    let queue = Arc::new(Mutex::new(valid));
    let on_done = Arc::new(on_repo_done);
    let filter = CommitSearchFilter {
        grep: needle.to_string(),
        scope: WalkScope::AllRefs,
        ..CommitSearchFilter::default()
    };

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let on_done = Arc::clone(&on_done);
        let runner = Arc::clone(&runner);
        let filter = filter.clone();
        let token = token.clone();
        handles.push(thread::spawn(move || {
            loop {
                if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
                    break;
                }
                let next = queue
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .pop_front();
                let Some(target) = next else {
                    break;
                };
                if let Ok(page) = search_commits(
                    &runner,
                    &target.repo_path,
                    &filter,
                    0,
                    per_repo_limit,
                    token.as_ref(),
                ) && !page.commits.is_empty()
                {
                    on_done(RepoCommitMatches {
                        repo_path: target.repo_path,
                        display_name: target.display_name,
                        commits: page.commits,
                    });
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn init_repo(files: &[(&str, &str)], message: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp repo");
        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(dir.path())
                    .status()
                    .unwrap()
                    .success()
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Search"]);
        run(&["config", "user.email", "s@example.com"]);
        run(&["config", "commit.gpgsign", "false"]);
        for (p, c) in files {
            let full = dir.path().join(p);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(full, c).unwrap();
        }
        run(&["add", "-A"]);
        run(&["commit", "-m", message]);
        dir
    }

    #[test]
    fn cross_repo_grep_and_commit_search_respect_gitignore() {
        let ra = init_repo(
            &[("src/auth.rs", "fn verify_token() {}\n")],
            "fix: auth token",
        );
        let rb = init_repo(
            &[(".gitignore", "secret.log\n"), ("README.md", "nothing\n")],
            "chore: docs",
        );
        std::fs::write(rb.path().join("secret.log"), "verify_token ignored\n").unwrap();
        let rc = init_repo(&[("lib.rs", "verify_token()\n")], "feat: call verify");

        let runner = Arc::new(CliRunner::new(corallum_platform::default_platform()));
        let targets = vec![
            BatchTarget {
                repo_path: ra.path().to_path_buf(),
                display_name: "repo-a".to_string(),
            },
            BatchTarget {
                repo_path: rb.path().to_path_buf(),
                display_name: "repo-b".to_string(),
            },
            BatchTarget {
                repo_path: rc.path().to_path_buf(),
                display_name: "repo-c".to_string(),
            },
        ];

        let code = cross_repo_grep(Arc::clone(&runner), &targets, "verify_token", 4, 50, None);
        let names: Vec<&str> = code.iter().map(|r| r.display_name.as_str()).collect();
        assert_eq!(names, vec!["repo-a", "repo-c"]);
        assert_eq!(code[0].matches[0].line_number, 1);

        let commits = cross_repo_commit_search(runner, &targets, "fix: auth", 4, 10, None);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].display_name, "repo-a");
    }

    #[test]
    fn early_stop_truncates_per_repo_cap_and_long_lines() {
        let content: String = (1..=30)
            .map(|i| format!("hit_{i} {}\n", "x".repeat(400)))
            .collect();
        let ra = init_repo(&[("many.txt", &content)], "seed");
        let runner = Arc::new(CliRunner::new(corallum_platform::default_platform()));
        let targets = vec![BatchTarget {
            repo_path: ra.path().to_path_buf(),
            display_name: "repo-many".to_string(),
        }];

        let code = cross_repo_grep(runner, &targets, "hit_", 2, 5, None);
        assert_eq!(code.len(), 1);
        assert_eq!(code[0].matches.len(), 5);
        assert!(code[0].truncated);
        assert!(code[0].matches[0].line_text.chars().count() <= MAX_GREP_LINE_CHARS + 1);
    }
}
