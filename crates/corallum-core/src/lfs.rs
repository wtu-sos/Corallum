//! Git LFS detection, `.gitattributes` rule parsing, sync, and file locks.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};

/// LFS installation and tracking summary for a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsStatus {
    /// Whether `git lfs` is installed on this machine.
    pub installed: bool,
    /// Reported `git lfs version` string, if installed.
    pub version: Option<String>,
    /// Patterns in `.gitattributes` configured with `filter=lfs`.
    pub tracked_patterns: Vec<String>,
    /// `true` when `.gitattributes` uses `filter=lfs`.
    pub uses_lfs_in_attributes: bool,
}

/// One LFS file lock entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsLock {
    pub path: String,
    pub owner: String,
    pub id: String,
}

/// Probe `git-lfs` availability and parse `.gitattributes` LFS tracking rules.
pub fn detect_lfs(runner: &CliRunner, repo_path: &Path) -> LfsStatus {
    let version = runner
        .run(CliRequest::read(
            repo_path.to_path_buf(),
            ["lfs", "version"],
        ))
        .ok()
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty());
    let installed = version.is_some();
    let attrs = std::fs::read_to_string(repo_path.join(".gitattributes")).unwrap_or_default();
    let tracked_patterns = parse_gitattributes_lfs_patterns(&attrs);
    let uses_lfs_in_attributes = !tracked_patterns.is_empty();
    LfsStatus {
        installed,
        version,
        tracked_patterns,
        uses_lfs_in_attributes,
    }
}

/// Extract patterns configured with `filter=lfs` from `.gitattributes`.
pub fn parse_gitattributes_lfs_patterns(content: &str) -> Vec<String> {
    content
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            if trimmed.contains("filter=lfs") {
                trimmed.split_whitespace().next().map(str::to_string)
            } else {
                None
            }
        })
        .collect()
}

pub fn lfs_track(runner: &CliRunner, repo_path: &Path, pattern: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["lfs", "track", pattern],
    ))?;
    Ok(())
}

pub fn lfs_untrack(runner: &CliRunner, repo_path: &Path, pattern: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["lfs", "untrack", pattern],
    ))?;
    Ok(())
}

pub fn lfs_pull(runner: &CliRunner, repo_path: &Path) -> Result<(), CliError> {
    runner.run(CliRequest::write(repo_path.to_path_buf(), ["lfs", "pull"]))?;
    Ok(())
}

pub fn lfs_fetch(runner: &CliRunner, repo_path: &Path) -> Result<(), CliError> {
    runner.run(CliRequest::write(repo_path.to_path_buf(), ["lfs", "fetch"]))?;
    Ok(())
}

pub fn lfs_prune(runner: &CliRunner, repo_path: &Path) -> Result<(), CliError> {
    runner.run(CliRequest::write(repo_path.to_path_buf(), ["lfs", "prune"]))?;
    Ok(())
}

pub fn lfs_locks(runner: &CliRunner, repo_path: &Path) -> Result<Vec<LfsLock>, CliError> {
    let output = runner.run(CliRequest::read(repo_path.to_path_buf(), ["lfs", "locks"]))?;
    Ok(parse_lfs_locks(&output.stdout))
}

fn parse_lfs_locks(stdout: &str) -> Vec<LfsLock> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let path = parts.next()?.to_string();
            let owner = parts.next().unwrap_or_default().to_string();
            let id = parts
                .next()
                .map(|s| s.trim_start_matches("ID:").to_string())
                .unwrap_or_default();
            Some(LfsLock { path, owner, id })
        })
        .collect()
}

pub fn lfs_lock(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["lfs", "lock", path],
    ))?;
    Ok(())
}

pub fn lfs_unlock(
    runner: &CliRunner,
    repo_path: &Path,
    path: &str,
    force: bool,
) -> Result<(), CliError> {
    let mut args = vec!["lfs".to_string(), "unlock".to_string()];
    if force {
        args.push("--force".to_string());
    }
    args.push(path.to_string());
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lfs_patterns_from_gitattributes() {
        let attrs = "\
# assets
*.psd filter=lfs diff=lfs merge=lfs -text
*.png filter=lfs diff=lfs merge=lfs -text
*.rs text eol=lf
";
        assert_eq!(
            parse_gitattributes_lfs_patterns(attrs),
            vec!["*.psd".to_string(), "*.png".to_string()]
        );
    }

    #[test]
    fn detect_lfs_reads_gitattributes_and_lfs_commands_record_invocations() {
        let dir = tempfile::tempdir().expect("temp repo");
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(dir.path())
            .output()
            .expect("git init");
        std::fs::write(
            dir.path().join(".gitattributes"),
            "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        )
        .expect("write attrs");

        let runner = CliRunner::new(corallum_platform::default_platform());
        let status = detect_lfs(&runner, dir.path());
        assert!(status.uses_lfs_in_attributes);
        assert_eq!(status.tracked_patterns, vec!["*.bin".to_string()]);

        // Exercise each LFS wrapper command and assert explicit results: if
        // git-lfs is absent, every write returns Err; if installed, records match.
        let results = [
            ("track", lfs_track(&runner, dir.path(), "*.dat").is_ok()),
            ("untrack", lfs_untrack(&runner, dir.path(), "*.dat").is_ok()),
            ("pull", lfs_pull(&runner, dir.path()).is_ok()),
            ("fetch", lfs_fetch(&runner, dir.path()).is_ok()),
            ("prune", lfs_prune(&runner, dir.path()).is_ok()),
            ("locks", lfs_locks(&runner, dir.path()).is_ok()),
            ("lock", lfs_lock(&runner, dir.path(), "a.bin").is_ok()),
            (
                "unlock_force",
                lfs_unlock(&runner, dir.path(), "a.bin", true).is_ok(),
            ),
            (
                "unlock",
                lfs_unlock(&runner, dir.path(), "a.bin", false).is_ok(),
            ),
        ];
        if !status.installed {
            for (name, ok) in results {
                assert!(
                    !ok,
                    "expected git lfs {name} to fail when git-lfs is absent"
                );
            }
        }

        let (_, records) = runner.recent_records(20, false);
        let has_tail = |tail: &[&str]| {
            records.iter().any(|r| {
                let args: Vec<&str> = r.args.iter().map(String::as_str).collect();
                args.ends_with(tail)
            })
        };
        assert!(has_tail(&["lfs", "version"]));
        assert!(has_tail(&["lfs", "track", "*.dat"]));
        assert!(has_tail(&["lfs", "untrack", "*.dat"]));
        assert!(has_tail(&["lfs", "pull"]));
        assert!(has_tail(&["lfs", "fetch"]));
        assert!(has_tail(&["lfs", "prune"]));
        assert!(has_tail(&["lfs", "locks"]));
        assert!(has_tail(&["lfs", "lock", "a.bin"]));
        assert!(has_tail(&["lfs", "unlock", "--force", "a.bin"]));
        assert!(has_tail(&["lfs", "unlock", "a.bin"]));
    }

    #[test]
    fn parse_lfs_locks_handles_id_prefix_partial_and_blank_lines() {
        let parsed = parse_lfs_locks(
            "\nassets/hero.psd\talice\tID:1234\nassets/map.bin bob 5678\nsolo.dat\n",
        );
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed[0],
            LfsLock {
                path: "assets/hero.psd".to_string(),
                owner: "alice".to_string(),
                id: "1234".to_string(),
            }
        );
        assert_eq!(parsed[1].id, "5678");
        assert_eq!(parsed[2].owner, "");
        assert_eq!(parsed[2].id, "");
    }
}
