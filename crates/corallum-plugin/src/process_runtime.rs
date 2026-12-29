//! JSON-RPC 2.0 stdio external process plugin runtime with timeout and crash
//! isolation.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use corallum_platform::PlatformServices;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::host::{PluginContext, PluginError, PluginExecutionResult};

/// Default per-invocation timeout for external process plugins.
pub const DEFAULT_PLUGIN_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize)]
struct JsonRpcRequest<'a> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: Value,
}

#[derive(Debug, Deserialize)]
struct JsonRpcResponse {
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

/// Execute a JSON-RPC 2.0 method against an external process plugin binary,
/// enforcing `timeout` and windowless spawning on Windows.
pub fn call_process_plugin(
    platform: &dyn PlatformServices,
    entry: &Path,
    working_dir: &Path,
    method: &str,
    command_id: &str,
    ctx: &PluginContext,
    timeout: Duration,
) -> Result<PluginExecutionResult, PluginError> {
    let mut command = Command::new(entry);
    command
        .current_dir(working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Discard stderr rather than leaving an unread pipe that deadlocks
        // once the child fills the OS pipe buffer (~64 KiB on Windows).
        .stderr(Stdio::null());
    platform.configure_background_command(&mut command);

    let mut child = command.spawn().map_err(|err| {
        PluginError::Runtime(format!("failed to spawn {}: {err}", entry.display()))
    })?;
    let deadline = Instant::now() + timeout;

    let req = JsonRpcRequest {
        jsonrpc: "2.0",
        id: 1,
        method,
        params: json!({
            "command_id": command_id,
            "context": ctx,
        }),
    };
    let payload = serde_json::to_string(&req)
        .map_err(|err| PluginError::Runtime(format!("serialize request: {err}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
        let _ = stdin.write_all(b"\n");
        let _ = stdin.flush();
        // Drop stdin to signal EOF for stateless one-shot plugins.
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| PluginError::Runtime("plugin stdout pipe unavailable".into()))?;
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let res = reader
            .read_line(&mut line)
            .map(|_| line)
            .map_err(|err| err.to_string());
        let _ = tx.send(res);
    });

    let remaining = deadline.saturating_duration_since(Instant::now());
    match rx.recv_timeout(remaining) {
        Ok(Ok(line)) => {
            // Bound child exit wait by the same deadline so a plugin that
            // writes a response and never exits cannot hang the caller.
            let status = match wait_child_until(&mut child, deadline) {
                Some(status) => status,
                None => {
                    terminate_process(&mut child, platform);
                    let _ = child.wait();
                    return Err(PluginError::Timeout(timeout));
                }
            };
            if line.trim().is_empty() {
                return Err(PluginError::Runtime(format!(
                    "plugin exited without JSON-RPC response (status={status:?})"
                )));
            }
            let resp: JsonRpcResponse = serde_json::from_str(line.trim()).map_err(|err| {
                PluginError::Runtime(format!("malformed JSON-RPC response: {err}"))
            })?;
            if let Some(err) = resp.error {
                return Err(PluginError::Runtime(format!(
                    "plugin error {}: {}",
                    err.code, err.message
                )));
            }
            let parsed = resp
                .result
                .map(|val| serde_json::from_value::<PluginExecutionResult>(val).unwrap_or_default())
                .unwrap_or_default();
            Ok(parsed)
        }
        Ok(Err(err)) => {
            terminate_process(&mut child, platform);
            let _ = child.wait();
            Err(PluginError::Runtime(format!("stdout read error: {err}")))
        }
        Err(_) => {
            terminate_process(&mut child, platform);
            let _ = child.wait();
            Err(PluginError::Timeout(timeout))
        }
    }
}

/// Poll `child.try_wait()` until `deadline`, returning `None` on timeout.
fn wait_child_until(
    child: &mut Child,
    deadline: Instant,
) -> Option<Option<std::process::ExitStatus>> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(Some(status)),
            Ok(None) => {
                if Instant::now() >= deadline {
                    return None;
                }
                let sleep_for = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(10));
                thread::sleep(sleep_for);
            }
            Err(_) => return Some(None),
        }
    }
}

fn terminate_process(child: &mut Child, platform: &dyn PlatformServices) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut kill = Command::new("taskkill");
        kill.args(["/PID", &pid, "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform.configure_background_command(&mut kill);
        let _ = kill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = platform;
    }
    let _ = child.kill();
}
