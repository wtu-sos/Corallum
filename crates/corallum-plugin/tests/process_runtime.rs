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
}
