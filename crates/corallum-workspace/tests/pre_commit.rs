use std::sync::Arc;
use std::time::{Duration, Instant};

use corallum_core::cli::{CancellationToken, CliRunner};
use corallum_platform::detect_python_for;
use corallum_workspace::pre_commit::{
    HookStatus, PreCommitContext, PreCommitHook, run_pre_commit_hooks,
};

fn test_ctx(dir: &std::path::Path) -> PreCommitContext {
    PreCommitContext {
        repo_path: dir.to_path_buf(),
        branch: "feature/hooks".to_string(),
        message: "feat: test python hook".to_string(),
        amend: true,
        sign: false,
        staged_files: vec!["src/main.rs".to_string(), "README.md".to_string()],
    }
}

#[test]
fn parallel_python_hooks_succeed_and_preserve_declaration_order() {
    let dir = tempfile::tempdir().expect("temp repo");
    let platform = corallum_platform::default_platform();
    if detect_python_for(&*platform).is_none() {
        eprintln!("skipping python hook test: no python interpreter installed");
        return;
    }

    std::fs::write(
        dir.path().join("slow_ok.py"),
        "import os, time\ntime.sleep(0.25)\nassert os.environ['CORALLUM_AMEND'] == '1'\nassert os.environ['CORALLUM_BRANCH'] == 'feature/hooks'\nprint('slow ok')\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("fast_ok.py"),
        "import os, sys\nprint(os.environ['CORALLUM_COMMIT_MESSAGE'])\nassert 'README.md' in os.environ['CORALLUM_STAGED_FILES']\n",
    )
    .unwrap();

    let hooks = vec![
        PreCommitHook {
            id: "first".to_string(),
            name: "Slow First".to_string(),
            command: "slow_ok.py".to_string(),
            args: Vec::new(),
            timeout_secs: 10,
            enabled: true,
        },
        PreCommitHook {
            id: "second".to_string(),
            name: "Fast Second".to_string(),
            command: "fast_ok.py".to_string(),
            args: Vec::new(),
            timeout_secs: 10,
            enabled: true,
        },
        PreCommitHook {
            id: "disabled".to_string(),
            name: "Disabled".to_string(),
            command: "missing.py".to_string(),
            args: Vec::new(),
            timeout_secs: 5,
            enabled: false,
        },
    ];

    let runner = Arc::new(CliRunner::new(Arc::clone(&platform)));
    let report = run_pre_commit_hooks(
        platform,
        Arc::clone(&runner),
        &hooks,
        &test_ctx(dir.path()),
        4,
        None,
    );
    assert!(report.all_passed, "expected all hooks to pass: {report:?}");
    assert!(!report.early_stopped);
    assert_eq!(report.results.len(), 2);
    // Declaration order preserved even though `second` finished before `first`.
    assert_eq!(report.results[0].hook_id, "first");
    assert_eq!(report.results[1].hook_id, "second");
    assert!(report.results[1].stdout.contains("feat: test python hook"));
    assert_eq!(runner.record_count(), 2);
}

#[test]
fn single_failing_hook_kills_running_sibling_and_stops_queued() {
    let dir = tempfile::tempdir().expect("temp repo");
    let platform = corallum_platform::default_platform();
    if detect_python_for(&*platform).is_none() {
        eprintln!("skipping fail-fast test: no python interpreter installed");
        return;
    }

    std::fs::write(
        dir.path().join("fail_now.py"),
        "import sys, time\ntime.sleep(0.1)\nsys.stderr.write('boom rule violated\\n')\nsys.exit(1)\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("sleep_long.py"),
        "import time\ntime.sleep(15)\n",
    )
    .unwrap();

    let hooks = vec![
        PreCommitHook {
            id: "sleeper".to_string(),
            name: "Long Sleeper".to_string(),
            command: "sleep_long.py".to_string(),
            args: Vec::new(),
            timeout_secs: 30,
            enabled: true,
        },
        PreCommitHook {
            id: "failer".to_string(),
            name: "Fast Failer".to_string(),
            command: "fail_now.py".to_string(),
            args: Vec::new(),
            timeout_secs: 10,
            enabled: true,
        },
        PreCommitHook {
            id: "queued".to_string(),
            name: "Queued Hook".to_string(),
            command: "sleep_long.py".to_string(),
            args: Vec::new(),
            timeout_secs: 10,
            enabled: true,
        },
    ];

    let runner = Arc::new(CliRunner::new(Arc::clone(&platform)));
    let started = Instant::now();
    // Concurrency = 2 so sleeper and failer run simultaneously while queued waits.
    let report = run_pre_commit_hooks(platform, runner, &hooks, &test_ctx(dir.path()), 2, None);
    let elapsed = started.elapsed();

    assert!(!report.all_passed);
    assert!(report.early_stopped);
    assert!(
        elapsed < Duration::from_secs(5),
        "sibling should be terminated quickly, took {elapsed:?}"
    );
    assert_eq!(report.results[0].status, HookStatus::Interrupted);
    assert!(matches!(
        report.results[1].status,
        HookStatus::Failed {
            exit_code: Some(1),
            ..
        }
    ));
    assert!(report.results[1].stderr.contains("boom rule violated"));
    assert_eq!(report.results[2].status, HookStatus::Interrupted);
}

#[test]
fn timeout_and_cancellation_and_noisy_output_are_handled_cleanly() {
    let dir = tempfile::tempdir().expect("temp repo");
    let platform = corallum_platform::default_platform();
    if detect_python_for(&*platform).is_none() {
        return;
    }

    std::fs::write(dir.path().join("hang.py"), "import time\ntime.sleep(15)\n").unwrap();
    std::fs::write(
        dir.path().join("noisy.py"),
        "import sys\nfor i in range(4000):\n    sys.stdout.write('A'*64 + '\\n')\n    sys.stderr.write('B'*64 + '\\n')\n",
    )
    .unwrap();

    let runner = Arc::new(CliRunner::new(Arc::clone(&platform)));

    // Noisy stdout/stderr (>256 KiB each) must not deadlock.
    let noisy_report = run_pre_commit_hooks(
        Arc::clone(&platform),
        Arc::clone(&runner),
        &[PreCommitHook {
            id: "noisy".to_string(),
            name: "Noisy".to_string(),
            command: "noisy.py".to_string(),
            args: Vec::new(),
            timeout_secs: 10,
            enabled: true,
        }],
        &test_ctx(dir.path()),
        2,
        None,
    );
    assert!(noisy_report.all_passed);

    // Timeout trips TimedOut status.
    let timeout_report = run_pre_commit_hooks(
        Arc::clone(&platform),
        Arc::clone(&runner),
        &[PreCommitHook {
            id: "hang".to_string(),
            name: "Hang".to_string(),
            command: "hang.py".to_string(),
            args: Vec::new(),
            timeout_secs: 1,
            enabled: true,
        }],
        &test_ctx(dir.path()),
        2,
        None,
    );
    assert!(!timeout_report.all_passed);
    assert!(matches!(
        timeout_report.results[0].status,
        HookStatus::TimedOut { timeout_secs: 1 }
    ));

    // Caller cancellation stops immediately.
    let token = CancellationToken::new();
    let token_bg = token.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        token_bg.cancel();
    });
    let cancel_report = run_pre_commit_hooks(
        platform,
        runner,
        &[PreCommitHook {
            id: "cancel".to_string(),
            name: "Cancel Me".to_string(),
            command: "hang.py".to_string(),
            args: Vec::new(),
            timeout_secs: 20,
            enabled: true,
        }],
        &test_ctx(dir.path()),
        2,
        Some(token),
    );
    assert!(!cancel_report.all_passed);
    assert!(cancel_report.early_stopped);
    assert_eq!(cancel_report.results[0].status, HookStatus::Interrupted);
}
