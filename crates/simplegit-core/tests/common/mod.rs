#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A disposable Git repository backed by a `tempfile::TempDir`.
pub struct TestRepo {
    dir: tempfile::TempDir,
}

impl TestRepo {
    /// `git init -b main` with local identity and signing disabled.
    pub fn init() -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let repo = Self { dir };
        repo.git_ok(&["init", "-b", "main"]);
        repo.git_ok(&["config", "user.name", "SimpleGit Test"]);
        repo.git_ok(&["config", "user.email", "test@example.com"]);
        repo.git_ok(&["config", "commit.gpgsign", "false"]);
        repo.git_ok(&["config", "core.autocrlf", "false"]);
        repo.git_ok(&["config", "gc.auto", "0"]);
        repo
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn path_buf(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    pub fn git(&self, args: &[&str]) -> Output {
        Command::new("git")
            .args(["-c", "core.quotepath=false"])
            .args(args)
            .current_dir(self.dir.path())
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .expect("spawn git")
    }

    pub fn git_ok(&self, args: &[&str]) -> String {
        let output = self.git(args);
        assert!(
            output.status.success(),
            "git {args:?} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    pub fn git_stdin(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(self.dir.path())
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn git");
        child
            .stdin
            .take()
            .expect("stdin pipe")
            .write_all(input.as_bytes())
            .expect("write stdin");
        child.wait_with_output().expect("wait git")
    }

    pub fn write_file(&self, relative: &str, content: &str) {
        let path = self.dir.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(path, content).expect("write file");
    }

    pub fn commit_all(&self, message: &str) -> String {
        self.git_ok(&["add", "-A"]);
        self.git_ok(&["commit", "-m", message]);
        self.head()
    }

    pub fn commit_file(&self, relative: &str, content: &str, message: &str) -> String {
        self.write_file(relative, content);
        self.commit_all(message)
    }

    pub fn head(&self) -> String {
        self.git_ok(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Create `count` linear commits on `refs/heads/main` using `git
    /// fast-import` so large-history tests stay fast.
    pub fn fast_import_linear_history(&self, count: usize) {
        let mut stream = String::new();
        let base_time: i64 = 1_700_000_000;
        for index in 0..count {
            let message = format!("perf commit {:05}\n", index + 1);
            let time = base_time + index as i64;
            stream.push_str(&format!(
                "commit refs/heads/main\n\
                 mark :{}\n\
                 author Perf Author <perf@example.com> {} +0000\n\
                 committer Perf Author <perf@example.com> {} +0000\n\
                 data {}\n{}\n",
                index + 1,
                time,
                time,
                message.len(),
                message
            ));
            if index == 0 {
                stream.push_str("deleteall\n");
            }
        }
        let output = self.git_stdin(&["fast-import", "--quiet"], &stream);
        assert!(
            output.status.success(),
            "git fast-import failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // fast-import updates refs/heads/main without touching the working
        // tree; reset the index/worktree to match so `git status` is clean.
        self.git_ok(&["reset", "--hard", "main"]);
    }
}
