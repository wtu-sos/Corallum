mod common;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use common::TestRepo;
use simplegit_core::cli::{
    CancellationToken, CliError, CliRequest, CliRunner, CommandMode, GitProgress,
};
use simplegit_platform::default_platform;

#[test]
fn non_ascii_filenames_and_commit_messages_are_preserved_verbatim() {
    let repo = TestRepo::init();
    let runner = CliRunner::new(default_platform());

    repo.write_file("中文文件.txt", "第一行\n");
    runner
        .run(CliRequest::write(
            repo.path_buf(),
            ["add", "--", "中文文件.txt"],
        ))
        .expect("stage Chinese filename");
    runner
        .run(CliRequest::write(
            repo.path_buf(),
            ["commit", "-m", "提交信息：修复中文路径"],
        ))
        .expect("commit with UTF-8 message");

    let log = runner
        .run(CliRequest::read(
            repo.path_buf(),
            ["log", "-1", "--pretty=format:%s"],
        ))
        .expect("git log");
    assert_eq!(log.stdout, "提交信息：修复中文路径");

    // Modify the tracked file so `git status --porcelain` mentions it.
    repo.write_file("中文文件.txt", "第二行\n");
    let status = runner
        .run(CliRequest::read(repo.path_buf(), ["status", "--porcelain"]))
        .expect("git status");
    assert!(
        status.stdout.contains("中文文件.txt"),
        "status output should contain the unescaped filename, got: {}",
        status.stdout
    );
    assert!(
        !status.stdout.contains("\\344"),
        "status output must not octal-escape the Chinese filename: {}",
        status.stdout
    );

    // `-z` status uses NUL separators and raw UTF-8 bytes.
    let status_z = runner
        .run(CliRequest::read(
            repo.path_buf(),
            ["status", "--porcelain=v2", "-z"],
        ))
        .expect("git status -z");
    assert!(status_z.stdout.contains("中文文件.txt"));
}

#[test]
fn non_zero_exit_code_returns_structured_error() {
    let repo = TestRepo::init();
    let runner = CliRunner::new(default_platform());

    let error = runner
        .run(CliRequest::read(
            repo.path_buf(),
            ["rev-parse", "--verify", "refs/heads/does-not-exist"],
        ))
        .expect_err("rev-parse of a missing ref must fail");

    match error {
        CliError::CommandFailed {
            args,
            exit_code,
            stderr,
            ..
        } => {
            assert_ne!(exit_code, 0);
            assert!(args.contains(&"rev-parse".to_string()));
            assert!(args.contains(&"--no-optional-locks".to_string()));
            assert!(
                !stderr.trim().is_empty(),
                "stderr should carry git's diagnostic"
            );
        }
        other => panic!("expected CliError::CommandFailed, got {other:?}"),
    }

    let records = runner.records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.mode, CommandMode::Read);
    assert!(matches!(record.exit_code, Some(code) if code != 0));
    assert!(!record.stderr_summary.trim().is_empty());
}

#[test]
fn concurrent_write_commands_on_same_repository_are_serialized() {
    let repo = TestRepo::init();
    let runner = Arc::new(CliRunner::new(default_platform()));

    const FILES: usize = 8;
    for index in 0..FILES {
        repo.write_file(&format!("file{index}.txt"), &format!("content {index}\n"));
    }

    // All workers stage their own file concurrently. Without the per-repository
    // FIFO write gate these `git add` invocations would race on
    // `.git/index.lock`.
    let mut handles = Vec::new();
    for index in 0..FILES {
        let runner = Arc::clone(&runner);
        let path = repo.path_buf();
        handles.push(thread::spawn(move || -> Result<(), CliError> {
            let file_name = format!("file{index}.txt");
            runner.run(CliRequest::write(path, ["add", "--", &file_name]))?;
            Ok(())
        }));
    }

    for handle in handles {
        handle
            .join()
            .expect("worker thread panicked")
            .expect("serialized write command failed");
    }

    let staged = repo.git_ok(&["ls-files"]);
    assert_eq!(
        staged.lines().count(),
        FILES,
        "all files should be staged, got:\n{staged}"
    );
    let write_records = runner
        .records()
        .into_iter()
        .filter(|record| record.mode == CommandMode::Write)
        .count();
    assert_eq!(write_records, FILES);

    let message = "commit staged files";
    runner
        .run(CliRequest::write(
            repo.path_buf(),
            ["commit", "-m", message],
        ))
        .expect("commit after concurrent staging");
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 1);
}

#[test]
fn every_command_emits_complete_command_record_and_subscriber_event() {
    let repo = TestRepo::init();
    repo.commit_file("readme.txt", "hello\n", "initial commit");
    // Leave a modification so `git status --porcelain=v2` produces output.
    repo.write_file("readme.txt", "hello again\n");
    let runner = CliRunner::new(default_platform());

    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink_seen = Arc::clone(&seen);
    runner.subscribe(move |record| {
        sink_seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(record.clone());
    });

    let before = Utc::now();
    let read = runner
        .run(CliRequest::read(
            repo.path_buf(),
            ["status", "--porcelain=v2"],
        ))
        .expect("read status");
    let write = runner
        .run(CliRequest::write(
            repo.path_buf(),
            ["branch", "feature/test"],
        ))
        .expect("create branch");
    let after = Utc::now();

    assert_eq!(read.exit_code, 0);
    assert_eq!(write.exit_code, 0);

    let records = runner.records();
    assert_eq!(records.len(), 2);
    assert_eq!(seen.lock().unwrap().len(), 2);

    let read_record = &records[0];
    assert_eq!(read_record.id, read.record_id);
    assert_eq!(read_record.repo_path, repo.path_buf());
    assert_eq!(read_record.mode, CommandMode::Read);
    assert!(read_record.started_at >= before && read_record.started_at <= after);
    assert_eq!(read_record.exit_code, Some(0));
    assert!(!read_record.cancelled);
    assert!(!read_record.stdout_summary.is_empty());

    let lock_pos = read_record
        .args
        .iter()
        .position(|arg| arg == "--no-optional-locks")
        .expect("read command must include --no-optional-locks");
    let status_pos = read_record
        .args
        .iter()
        .position(|arg| arg == "status")
        .expect("status argument");
    assert!(lock_pos < status_pos, "flag must precede the subcommand");
    assert!(
        read_record
            .args
            .iter()
            .any(|arg| arg == "core.quotepath=false")
    );
    assert!(read_record.args.iter().any(|arg| arg == "color.ui=never"));

    let write_record = &records[1];
    assert_eq!(write_record.id, write.record_id);
    assert_eq!(write_record.mode, CommandMode::Write);
    assert_eq!(write_record.exit_code, Some(0));
    assert!(!write_record.cancelled);
    assert!(
        !write_record
            .args
            .iter()
            .any(|arg| arg == "--no-optional-locks"),
        "write commands must not pass --no-optional-locks"
    );
    assert!(write_record.args.contains(&"branch".to_string()));
    assert!(write_record.args.contains(&"feature/test".to_string()));
}

#[test]
fn cancelling_a_running_command_terminates_the_process_and_resolves_promptly() {
    let repo = TestRepo::init();
    repo.commit_file("readme.txt", "hello\n", "initial commit");
    let runner = CliRunner::new(default_platform());
    let token = CancellationToken::new();
    let cancel_handle = token.clone();

    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        cancel_handle.cancel();
    });

    let started = Instant::now();
    let result = runner.run_cancellable(
        CliRequest::write(repo.path_buf(), ["-c", "alias.wait=!sleep 30", "wait"]),
        Some(&token),
    );
    let elapsed = started.elapsed();
    canceller.join().expect("canceller thread");

    match result {
        Err(CliError::Cancelled { args }) => {
            assert!(args.contains(&"wait".to_string()));
        }
        other => panic!("expected CliError::Cancelled, got {other:?}"),
    }
    assert!(
        elapsed < Duration::from_secs(10),
        "cancellation should resolve promptly, took {elapsed:?}"
    );

    let records = runner.records();
    let record = records.last().expect("cancelled command record");
    assert!(record.cancelled);
    assert_eq!(record.mode, CommandMode::Write);
}

#[test]
fn stdin_payload_safely_commits_multiline_utf8_message() {
    let repo = TestRepo::init();
    repo.write_file("note.txt", "hello\n");
    let runner = CliRunner::new(default_platform());
    runner
        .run(CliRequest::write(
            repo.path_buf(),
            ["add", "--", "note.txt"],
        ))
        .expect("stage note.txt");

    let message = "feat: 多行提交 \"quoted\" \\ backslash\n\n第二段：详细说明\n第三行";
    let request =
        CliRequest::write(repo.path_buf(), ["commit", "-F", "-"]).with_stdin_text(message);
    runner.run(request).expect("commit via stdin");

    let body = repo.git_ok(&["log", "-1", "--pretty=%B"]);
    assert_eq!(body.trim_end_matches(['\r', '\n']), message);
}

#[test]
fn clone_into_non_existent_target_uses_external_working_dir_and_streams_progress() {
    let source = TestRepo::init();
    source.commit_file("hello.txt", "hello\n", "initial commit");
    let parent = tempfile::tempdir().expect("parent temp dir");
    let target = parent.path().join("cloned-repo");
    assert!(!target.exists(), "clone target must not exist yet");

    let runner = CliRunner::new(default_platform());
    let progress_events: Arc<Mutex<Vec<GitProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&progress_events);
    let source_url = format!(
        "file:///{}",
        source.path().display().to_string().replace('\\', "/")
    );
    let target_str = target.to_str().expect("UTF-8 target path");
    let request = CliRequest::write(
        target.clone(),
        ["clone", "--progress", source_url.as_str(), target_str],
    )
    .with_working_dir(parent.path());

    let output = runner
        .run_with_progress(request, None, move |event| {
            sink.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(event);
        })
        .expect("clone via run_with_progress");

    assert_eq!(output.exit_code, 0);
    assert!(
        target.join(".git").exists(),
        "clone should create the repository"
    );

    let events = progress_events
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert!(
        !events.is_empty(),
        "git clone --progress should stream progress updates"
    );
    assert!(
        events.iter().any(|event| event.percent.is_some()),
        "expected at least one percentage progress update, got: {events:?}"
    );

    let records = runner.records();
    let record = records.last().expect("clone command record");
    assert_eq!(record.repo_path, target);
    assert_eq!(record.mode, CommandMode::Write);
    assert_eq!(record.exit_code, Some(0));
}
