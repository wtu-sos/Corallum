//! Zero-`unsafe` local loopback TCP IPC for activating `corallum.exe
//! --git-editor-ipc` during visual interactive rebase.
//!
//! Each rebase session binds `127.0.0.1:0` and generates a random 256-bit hex
//! authentication token. Requests and responses are single-line JSON messages.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Kind of editor callback invoked by `git rebase -i`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcEditorKind {
    /// `GIT_SEQUENCE_EDITOR` (`git-rebase-todo`).
    Sequence,
    /// `GIT_EDITOR` (commit message for `reword` / `squash`).
    CommitMsg,
}

impl IpcEditorKind {
    /// Parse CLI flag value (`sequence` or `commit-msg`).
    pub fn parse_cli(raw: &str) -> Option<Self> {
        match raw {
            "sequence" => Some(Self::Sequence),
            "commit-msg" | "commit_msg" => Some(Self::CommitMsg),
            _ => None,
        }
    }

    /// CLI flag value.
    pub fn as_cli_str(self) -> &'static str {
        match self {
            Self::Sequence => "sequence",
            Self::CommitMsg => "commit-msg",
        }
    }
}

/// JSON request sent by `--git-editor-ipc` helper to the main Corallum process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcRequest {
    /// Session authentication token.
    pub token: String,
    /// Callback kind.
    pub kind: IpcEditorKind,
    /// File path passed by `git.exe`.
    pub file_path: String,
}

/// Host decision sent back to the helper process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcDecision {
    /// Write completed; helper exits with code `0`.
    Ok,
    /// User cancelled or server closed; helper exits with code `1`.
    Abort,
}

/// JSON response returned by [`IpcServer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcResponse {
    /// Decision (`ok` or `abort`).
    pub decision: IpcDecision,
    /// Optional diagnostic message.
    #[serde(default)]
    pub message: Option<String>,
}

/// Generate a fresh random 256-bit hex authentication token.
pub fn generate_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

type IpcHandler = Arc<dyn Fn(IpcRequest) -> IpcDecision + Send + Sync + 'static>;

/// One-session loopback TCP IPC server.
pub struct IpcServer {
    endpoint: String,
    token: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    _handler_keep: Mutex<()>,
}

impl IpcServer {
    /// Bind an ephemeral `127.0.0.1:0` port and begin accepting authenticated
    /// requests until dropped or [`stop`](Self::stop) is called.
    pub fn start<F>(handler: F) -> std::io::Result<Self>
    where
        F: Fn(IpcRequest) -> IpcDecision + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let endpoint = listener.local_addr()?.to_string();
        let token = generate_token();
        let stop = Arc::new(AtomicBool::new(false));

        let thread_stop = Arc::clone(&stop);
        let expected_token = token.clone();
        let handler: IpcHandler = Arc::new(handler);
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let handler = Arc::clone(&handler);
                        let expected = expected_token.clone();
                        thread::spawn(move || handle_client(stream, &expected, &*handler));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            endpoint,
            token,
            stop,
            handle: Some(handle),
            _handler_keep: Mutex::new(()),
        })
    }

    /// Bound loopback endpoint (`127.0.0.1:<port>`).
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Authentication token required from clients.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Stop accepting new connections and join the accept thread.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_client(
    mut stream: TcpStream,
    expected_token: &str,
    handler: &(dyn Fn(IpcRequest) -> IpcDecision + Send + Sync),
) {
    let mut line = String::new();
    let read_ok = {
        let mut reader = BufReader::new(&stream);
        reader.read_line(&mut line).is_ok()
    };
    if !read_ok || line.trim().is_empty() {
        let _ = write_response(
            &mut stream,
            IpcResponse {
                decision: IpcDecision::Abort,
                message: Some("empty IPC request".to_string()),
            },
        );
        return;
    }

    let req: IpcRequest = match serde_json::from_str(line.trim()) {
        Ok(req) => req,
        Err(err) => {
            let _ = write_response(
                &mut stream,
                IpcResponse {
                    decision: IpcDecision::Abort,
                    message: Some(format!("invalid JSON: {err}")),
                },
            );
            return;
        }
    };

    if req.token != expected_token {
        let _ = write_response(
            &mut stream,
            IpcResponse {
                decision: IpcDecision::Abort,
                message: Some("invalid authentication token".to_string()),
            },
        );
        return;
    }

    let decision = handler(req);
    let _ = write_response(
        &mut stream,
        IpcResponse {
            decision,
            message: None,
        },
    );
}

fn write_response(stream: &mut TcpStream, resp: IpcResponse) -> std::io::Result<()> {
    let json = serde_json::to_string(&resp)?;
    stream.write_all(json.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

/// Client call executed by `corallum.exe --git-editor-ipc`.
pub fn ipc_client_send(endpoint: &str, request: &IpcRequest) -> Result<IpcDecision, String> {
    let mut stream =
        TcpStream::connect(endpoint).map_err(|err| format!("connect {endpoint}: {err}"))?;
    let json = serde_json::to_string(request).map_err(|err| format!("serialize: {err}"))?;
    stream
        .write_all(json.as_bytes())
        .map_err(|err| format!("write request: {err}"))?;
    stream
        .write_all(b"\n")
        .map_err(|err| format!("write newline: {err}"))?;
    stream.flush().map_err(|err| format!("flush: {err}"))?;

    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|err| format!("read response: {err}"))?;
    let resp: IpcResponse =
        serde_json::from_str(line.trim()).map_err(|err| format!("parse response: {err}"))?;
    Ok(resp.decision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_server_accepts_valid_token_and_rejects_wrong_token() {
        let server = IpcServer::start(|req| {
            assert_eq!(req.kind, IpcEditorKind::Sequence);
            assert_eq!(req.file_path, "C:/tmp/git-rebase-todo");
            IpcDecision::Ok
        })
        .expect("start ipc server");

        let bad = ipc_client_send(
            server.endpoint(),
            &IpcRequest {
                token: "WRONG".to_string(),
                kind: IpcEditorKind::Sequence,
                file_path: "C:/tmp/git-rebase-todo".to_string(),
            },
        )
        .expect("bad token response");
        assert_eq!(bad, IpcDecision::Abort);

        let ok = ipc_client_send(
            server.endpoint(),
            &IpcRequest {
                token: server.token().to_string(),
                kind: IpcEditorKind::Sequence,
                file_path: "C:/tmp/git-rebase-todo".to_string(),
            },
        )
        .expect("valid token response");
        assert_eq!(ok, IpcDecision::Ok);
    }
}
