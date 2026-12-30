#[cfg(windows)]
mod process_tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use corallum_plugin::{PluginContext, PluginError, PluginHost, PluginStatus};

    fn write_cmd_plugin(dir: &std::path::Path, id: &str, script_body: &str) -> PathBuf {
        let pdir = dir.join(id);
        std::fs::create_dir_all(&pdir).unwrap();
        let entry = pdir.join("run.cmd");
        std::fs::write(&entry, script_body).unwrap();
        std::fs::write(
            pdir.join("plugin.toml"),
            format!(
                r#"
id = "{id}"
name = "{id}"
version = "0.1.0"
runtime = "process"
entry = "run.cmd"
permissions = ["read_repo", "notify_ui"]

[[commands]]
id = "run"
title = "Run {id}"
"#
            ),
        )
        .unwrap();
        pdir
    }

    #[test]
    fn process_plugin_executes_json_rpc_isolates_malformed_and_times_out() {
        let dir = tempfile::tempdir().expect("temp plugins dir");
        write_cmd_plugin(
            dir.path(),
            "ok-plugin",
            "@echo off\r\nmore > nul\r\necho {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"notify\":\"from-proc\",\"output\":\"done\"}}\r\n",
        );
        write_cmd_plugin(
            dir.path(),
            "bad-plugin",
            "@echo off\r\nmore > nul\r\necho not-json-at-all\r\n",
        );
        write_cmd_plugin(
            dir.path(),
            "hang-plugin",
            "@echo off\r\nping -n 10 127.0.0.1 > nul\r\n",
        );

        let platform = corallum_platform::default_platform();
        let mut host = PluginHost::discover(dir.path().to_path_buf(), &[]);
        host.set_timeout(Duration::from_millis(800));

        let ctx = PluginContext {
            repo_path: "D:/demo".into(),
            branch: "main".into(),
            ..Default::default()
        };

        let ok = host
            .execute_command(&platform, "ok-plugin", "run", &ctx)
            .expect("ok plugin succeeds");
        assert_eq!(ok.notify.as_deref(), Some("from-proc"));
        assert_eq!(ok.output.as_deref(), Some("done"));

        let bad = host.execute_command(&platform, "bad-plugin", "run", &ctx);
        assert!(bad.is_err());
        assert!(matches!(
            host.plugins()
                .iter()
                .find(|p| p.manifest.id == "bad-plugin")
                .unwrap()
                .status,
            PluginStatus::Faulted(_)
        ));

        let hang = host.execute_command(&platform, "hang-plugin", "run", &ctx);
        assert!(matches!(hang, Err(PluginError::Timeout(_))));
        assert!(matches!(
            host.plugins()
                .iter()
                .find(|p| p.manifest.id == "hang-plugin")
                .unwrap()
                .status,
            PluginStatus::Faulted(_)
        ));

        // Healthy plugin remains active and callable.
        let still_ok = host
            .execute_command(&platform, "ok-plugin", "run", &ctx)
            .expect("ok plugin still active");
        assert_eq!(still_ok.notify.as_deref(), Some("from-proc"));
    }

    #[test]
    fn process_plugin_times_out_when_child_replies_but_never_exits_and_handles_noisy_stderr() {
        let dir = tempfile::tempdir().expect("temp plugins dir");
        // Writes a valid JSON-RPC response, then sleeps without exiting.
        write_cmd_plugin(
            dir.path(),
            "linger-plugin",
            "@echo off\r\nmore > nul\r\necho {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"notify\":\"late\"}}\r\nping -n 10 127.0.0.1 > nul\r\n",
        );
        // Emits >100 KiB to stderr before responding (would deadlock if stderr were an unread pipe).
        write_cmd_plugin(
            dir.path(),
            "noisy-stderr",
            "@echo off\r\nmore > nul\r\nfor /L %%i in (1,1,1500) do echo 01234567890123456789012345678901234567890123456789012345678901234567890123456789 1>&2\r\necho {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"output\":\"ok-after-stderr\"}}\r\n",
        );

        let platform = corallum_platform::default_platform();
        let mut host = PluginHost::discover(dir.path().to_path_buf(), &[]);
        host.set_timeout(Duration::from_millis(800));
        let ctx = PluginContext::default();

        let linger = host.execute_command(&platform, "linger-plugin", "run", &ctx);
        assert!(matches!(linger, Err(PluginError::Timeout(_))));

        host.set_timeout(Duration::from_secs(5));
        let noisy = host
            .execute_command(&platform, "noisy-stderr", "run", &ctx)
            .expect("noisy stderr plugin must not deadlock");
        assert_eq!(noisy.output.as_deref(), Some("ok-after-stderr"));
    }

    #[test]
    fn declarative_ui_commit_template_round_trip_and_legacy_payload() {
        let dir = tempfile::tempdir().expect("temp plugins dir");
        // Emits a declarative UI form on initial run, and emits SetCommitMessage + CloseDialog
        // when invoked with action_id="apply".
        let script = concat!(
            "@echo off\r\n",
            "setlocal\r\n",
            "set \"INFILE=%TEMP%\\corallum_ui_test_%RANDOM%.json\"\r\n",
            "more > \"%INFILE%\"\r\n",
            "findstr /C:\"apply\" \"%INFILE%\" > nul\r\n",
            "if errorlevel 1 goto initial\r\n",
            "del /Q \"%INFILE%\" > nul 2>&1\r\n",
            "echo {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"notify\":\"ok-applied\",\"effects\":[{\"type\":\"set_commit_message\",\"message\":\"feat(render): optimize graph\"},{\"type\":\"close_dialog\"}]}}\r\n",
            "exit /b 0\r\n",
            ":initial\r\n",
            "del /Q \"%INFILE%\" > nul 2>&1\r\n",
            "echo {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ui\":{\"title\":\"Commit Template\",\"width\":520,\"root\":{\"type\":\"v_stack\",\"gap\":8,\"children\":[{\"type\":\"heading\",\"text\":\"Generate Commit\",\"level\":2},{\"type\":\"select\",\"id\":\"kind\",\"label\":\"Type\",\"options\":[\"feat\",\"fix\",\"chore\"],\"value\":\"feat\"},{\"type\":\"input\",\"id\":\"scope\",\"label\":\"Scope\",\"placeholder\":\"render\"},{\"type\":\"checkbox\",\"id\":\"breaking\",\"label\":\"Breaking\",\"checked\":false},{\"type\":\"button\",\"label\":\"Apply\",\"action_id\":\"apply\",\"variant\":\"primary\"}]}}}}\r\n",
            "exit /b 0\r\n"
        );
        write_cmd_plugin(dir.path(), "commit-template", script);

        // Also verify oversized UI tree is rejected safely by PreparedCommand::execute.
        let bad_rows = (0..201).map(|_| "[\"x\"]").collect::<Vec<_>>().join(",");
        write_cmd_plugin(
            dir.path(),
            "oversized-ui",
            &format!(
                "@echo off\r\nmore > nul\r\necho {{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"ui\":{{\"title\":\"too big\",\"root\":{{\"type\":\"table\",\"columns\":[\"a\"],\"rows\":[{bad_rows}]}}}}}}}}\r\n"
            ),
        );

        let platform = corallum_platform::default_platform();
        let mut host = PluginHost::discover(dir.path().to_path_buf(), &[]);
        host.set_timeout(Duration::from_secs(5));

        // Step 1: initial invocation returns declarative UI form.
        let initial_ctx = PluginContext {
            repo_path: "D:/demo".into(),
            branch: "main".into(),
            ..Default::default()
        };
        let step1 = host
            .execute_command(&platform, "commit-template", "run", &initial_ctx)
            .expect("initial UI view");
        let ui = step1.ui.expect("ui view returned");
        assert_eq!(ui.title, "Commit Template");
        assert_eq!(ui.clamped_width(), 520);
        assert!(step1.effects.is_empty());

        // Step 2: clicking button sends action_id + form inputs back.
        let mut action_ctx = initial_ctx;
        action_ctx.action_id = Some("apply".into());
        action_ctx.inputs.insert("kind".into(), "feat".into());
        action_ctx.inputs.insert("scope".into(), "render".into());
        action_ctx.inputs.insert("breaking".into(), "false".into());
        let step2 = host
            .execute_command(&platform, "commit-template", "run", &action_ctx)
            .expect("action round-trip");
        assert_eq!(step2.notify.as_deref(), Some("ok-applied"));
        assert_eq!(
            step2.effects,
            vec![
                corallum_plugin::PluginEffect::SetCommitMessage {
                    message: "feat(render): optimize graph".into(),
                },
                corallum_plugin::PluginEffect::CloseDialog,
            ]
        );

        // Oversized UI fails validation cleanly and marks only that plugin Faulted.
        let oversized =
            host.execute_command(&platform, "oversized-ui", "run", &PluginContext::default());
        assert!(oversized.is_err());

        // Legacy payload without UI fields deserializes cleanly.
        let legacy: corallum_plugin::PluginExecutionResult =
            serde_json::from_str(r#"{"notify":"hi","output":"ok"}"#).expect("legacy result");
        assert!(legacy.ui.is_none());
        assert!(legacy.effects.is_empty());
    }
}
