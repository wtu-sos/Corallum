//! Parallel cancellable cross-repository code search (`git grep`) and commit
//! message search across a Workspace.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use corallum_core::cli::{CancellationToken, CliRequest, CliRunner};
use corallum_core::gix_repo::{CommitSummary, WalkScope};
use corallum_core::search::{CommitSearchFilter, search_commits};

use crate::batch::BatchTarget;

/// Default maximum simultaneous cross-repo searches.
pub const DEFAULT_SEARCH_CONCURRENCY: usize = 4;
/// Default maximum matches kept per repository to avoid memory spikes.
pub const DEFAULT_PER_REPO_MATCH_CAP: usize = 200;

/// One code match returned by `git grep`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepMatch {
    /// Repository-relative file path.
    pub file_path: String,
    /// 1-based line number.
    pub line_number: usize,
    /// Matching line content.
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

/// Run parallel `git grep -n -I --no-color -F` (or regex) across `targets`.
pub fn cross_repo_grep(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    query: &str,
    max_concurrency: usize,
    per_repo_cap: usize,
    token: Option<CancellationToken>,
) -> Vec<RepoGrepMatches> {
    let needle = query.trim();
    if needle.is_empty() {
        return Vec::new();
    }
    let cap = per_repo_cap.max(1);
    let valid: VecDeque<BatchTarget> = targets
        .iter()
        .filter(|t| t.repo_path.is_dir())
        .cloned()
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }

    let worker_count = max_concurrency.max(1).min(valid.len());
    let queue = Arc::new(Mutex::new(valid));
    let out = Arc::new(Mutex::new(Vec::new()));
    let needle = needle.to_string();

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let out = Arc::clone(&out);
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
                let req = CliRequest::read(
                    target.repo_path.clone(),
                    [
                        "grep".to_string(),
                        "-n".to_string(),
                        "-I".to_string(),
                        "--no-color".to_string(),
                        "-i".to_string(),
                        "-F".to_string(),
                        "-e".to_string(),
                        needle.clone(),
                    ],
                );
                // `git grep` exits 1 when there are simply no matches.
                if let Ok(output) = runner.run_cancellable(req, token.as_ref()) {
                    let (matches, truncated) = parse_grep_output(&output.stdout, cap);
                    if !matches.is_empty() {
                        out.lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(RepoGrepMatches {
                                repo_path: target.repo_path,
                                display_name: target.display_name,
                                matches,
                                truncated,
                            });
                    }
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
    let mut results = Arc::try_unwrap(out)
        .ok()
        .and_then(|mutex| mutex.into_inner().ok())
        .unwrap_or_default();
    results.sort_by_key(|r| r.display_name.to_lowercase());
    results
}

fn parse_grep_output(raw: &str, cap: usize) -> (Vec<GrepMatch>, bool) {
    let mut matches = Vec::new();
    let mut truncated = false;
    for line in raw.lines() {
        let Some((file_part, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((line_part, text_part)) = rest.split_once(':') else {
            continue;
        };
        let Ok(line_number) = line_part.parse::<usize>() else {
            continue;
        };
        if matches.len() >= cap {
            truncated = true;
            break;
        }
        matches.push(GrepMatch {
            file_path: file_part.to_string(),
            line_number,
            line_text: text_part.to_string(),
        });
    }
    (matches, truncated)
}

/// Run parallel commit-message searches across `targets`.
pub fn cross_repo_commit_search(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    grep_query: &str,
    max_concurrency: usize,
    per_repo_limit: usize,
    token: Option<CancellationToken>,
) -> Vec<RepoCommitMatches> {
    let needle = grep_query.trim();
    if needle.is_empty() {
        return Vec::new();
    }
    let valid: VecDeque<BatchTarget> = targets
        .iter()
        .filter(|t| t.repo_path.is_dir())
        .cloned()
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }

    let worker_count = max_concurrency.max(1).min(valid.len());
    let queue = Arc::new(Mutex::new(valid));
    let out = Arc::new(Mutex::new(Vec::new()));
    let filter = CommitSearchFilter {
        grep: needle.to_string(),
        scope: WalkScope::AllRefs,
        ..CommitSearchFilter::default()
    };

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let out = Arc::clone(&out);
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
                    out.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(RepoCommitMatches {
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
    let mut results = Arc::try_unwrap(out)
        .ok()
        .and_then(|mutex| mutex.into_inner().ok())
        .unwrap_or_default();
    results.sort_by_key(|r| r.display_name.to_lowercase());
    results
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
}
