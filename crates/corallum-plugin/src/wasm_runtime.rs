//! Pure-Rust `wasmi` WebAssembly sandbox plugin runtime with Fuel metering and
//! permission-gated host imports.
//!
//! Guest ABI:
//! * Exports: `memory`, `corallum_execute() -> i32` (`0` = ok, non-zero = error).
//! * Imports (module `"corallum"`):
//!   - `host_read_context(ptr: i32, max_len: i32) -> i32` (requires `ReadRepo`)
//!   - `host_write_result(ptr: i32, len: i32) -> i32` (`notify` requires `NotifyUi`)
//!   - `host_log(ptr: i32, len: i32)`

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use wasmi::{Caller, Config, Engine, Linker, Module, Store};

use crate::host::{PluginContext, PluginError, PluginExecutionResult};
use crate::manifest::PluginPermission;

/// Default Fuel budget per WASM plugin invocation.
pub const DEFAULT_WASM_FUEL: u64 = 1_000_000;

/// Maximum bytes a WASM guest may transfer via a single `host_write_result` or
/// `host_log` call (guards against unbounded allocation from malicious/buggy
/// guests).
pub const MAX_HOST_IO_BYTES: usize = 1024 * 1024;

struct CachedWasmModule {
    modified: Option<SystemTime>,
    len: u64,
    engine: Engine,
    module: Module,
}

/// Thread-safe cache of compiled `(Engine, Module)` pairs keyed by file path
/// and validated against `(mtime, len)`.
#[derive(Default)]
pub struct WasmModuleCache {
    entries: Mutex<HashMap<PathBuf, CachedWasmModule>>,
}

impl WasmModuleCache {
    /// Create an empty module cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear all cached compiled modules.
    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// Number of modules currently cached.
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Returns `true` when no modules are cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get_or_compile(&self, entry: &Path) -> Result<(Engine, Module), PluginError> {
        let meta = std::fs::metadata(entry).map_err(|err| {
            PluginError::Runtime(format!("failed to stat {}: {err}", entry.display()))
        })?;
        let modified = meta.modified().ok();
        let len = meta.len();

        {
            let guard = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = guard.get(entry)
                && cached.modified == modified
                && cached.len == len
            {
                return Ok((cached.engine.clone(), cached.module.clone()));
            }
        }

        let bytes = std::fs::read(entry).map_err(|err| {
            PluginError::Runtime(format!("failed to read {}: {err}", entry.display()))
        })?;
        let (engine, module) = compile_wasm_bytes(&bytes)?;
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(
            entry.to_path_buf(),
            CachedWasmModule {
                modified,
                len,
                engine: engine.clone(),
                module: module.clone(),
            },
        );
        Ok((engine, module))
    }
}

fn compile_wasm_bytes(bytes: &[u8]) -> Result<(Engine, Module), PluginError> {
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes)
        .map_err(|err| PluginError::Runtime(format!("invalid wasm module: {err}")))?;
    Ok((engine, module))
}

struct HostState {
    context_json: Vec<u8>,
    permissions: Vec<PluginPermission>,
    result: PluginExecutionResult,
    logs: Vec<String>,
    permission_error: Option<String>,
}

/// Execute a `.wasm` file from disk inside a Fuel-limited `wasmi` sandbox.
pub fn execute_wasm_file(
    entry: &Path,
    permissions: &[PluginPermission],
    ctx: &PluginContext,
    fuel_limit: u64,
) -> Result<PluginExecutionResult, PluginError> {
    let bytes = std::fs::read(entry).map_err(|err| {
        PluginError::Runtime(format!("failed to read {}: {err}", entry.display()))
    })?;
    execute_wasm_bytes(&bytes, permissions, ctx, fuel_limit)
}

/// Execute a `.wasm` file using `cache` to avoid recompiling unchanged modules.
pub fn execute_wasm_file_cached(
    entry: &Path,
    permissions: &[PluginPermission],
    ctx: &PluginContext,
    fuel_limit: u64,
    cache: &WasmModuleCache,
) -> Result<PluginExecutionResult, PluginError> {
    let (engine, module) = cache.get_or_compile(entry)?;
    run_wasm_module(&engine, &module, permissions, ctx, fuel_limit)
}

/// Execute raw WASM (or WAT in `wasmi`'s default `wat` feature) bytes inside a
/// Fuel-limited sandbox.
pub fn execute_wasm_bytes(
    bytes: &[u8],
    permissions: &[PluginPermission],
    ctx: &PluginContext,
    fuel_limit: u64,
) -> Result<PluginExecutionResult, PluginError> {
    let (engine, module) = compile_wasm_bytes(bytes)?;
    run_wasm_module(&engine, &module, permissions, ctx, fuel_limit)
}

fn run_wasm_module(
    engine: &Engine,
    module: &Module,
    permissions: &[PluginPermission],
    ctx: &PluginContext,
    fuel_limit: u64,
) -> Result<PluginExecutionResult, PluginError> {
    let context_json = serde_json::to_vec(ctx)
        .map_err(|err| PluginError::Runtime(format!("serialize context: {err}")))?;
    let host_state = HostState {
        context_json,
        permissions: permissions.to_vec(),
        result: PluginExecutionResult::default(),
        logs: Vec::new(),
        permission_error: None,
    };
    let mut store = Store::new(engine, host_state);
    store
        .set_fuel(fuel_limit.max(1))
        .map_err(|err| PluginError::Runtime(format!("set fuel: {err}")))?;

    let mut linker: Linker<HostState> = Linker::new(engine);
    linker
        .func_wrap(
            "corallum",
            "host_read_context",
            |mut caller: Caller<'_, HostState>, ptr: i32, max_len: i32| -> i32 {
                if !caller
                    .data()
                    .permissions
                    .contains(&PluginPermission::ReadRepo)
                {
                    caller.data_mut().permission_error =
                        Some("permission denied: read_repo".to_string());
                    return -1;
                }
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -2;
                };
                if ptr < 0 || max_len < 0 {
                    return -3;
                }
                let (mem, data) = memory.data_and_store_mut(&mut caller);
                let src = &data.context_json;
                let write_len = src.len().min(max_len as usize);
                let start = ptr as usize;
                let Some(end) = start.checked_add(write_len) else {
                    return -4;
                };
                let Some(dst) = mem.get_mut(start..end) else {
                    return -4;
                };
                dst.copy_from_slice(&src[..write_len]);
                write_len as i32
            },
        )
        .map_err(|err| PluginError::Runtime(format!("link host_read_context: {err}")))?;

    linker
        .func_wrap(
            "corallum",
            "host_write_result",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> i32 {
                if ptr < 0 || len < 0 || (len as usize) > MAX_HOST_IO_BYTES {
                    return -1;
                }
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -2;
                };
                let mut buf = vec![0u8; len as usize];
                if memory.read(&caller, ptr as usize, &mut buf).is_err() {
                    return -3;
                }
                let parsed: PluginExecutionResult = match serde_json::from_slice(&buf) {
                    Ok(v) => v,
                    Err(_) => PluginExecutionResult {
                        notify: None,
                        output: Some(String::from_utf8_lossy(&buf).into_owned()),
                        logs: Vec::new(),
                        ui: None,
                        effects: Vec::new(),
                    },
                };
                if parsed.notify.is_some()
                    && !caller
                        .data()
                        .permissions
                        .contains(&PluginPermission::NotifyUi)
                {
                    caller.data_mut().permission_error =
                        Some("permission denied: notify_ui".to_string());
                    return -4;
                }
                caller.data_mut().result = parsed;
                0
            },
        )
        .map_err(|err| PluginError::Runtime(format!("link host_write_result: {err}")))?;

    linker
        .func_wrap(
            "corallum",
            "host_log",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| {
                if ptr < 0 || len < 0 || (len as usize) > MAX_HOST_IO_BYTES {
                    return;
                }
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return;
                };
                let mut buf = vec![0u8; len as usize];
                if memory.read(&caller, ptr as usize, &mut buf).is_ok() {
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    caller.data_mut().logs.push(line);
                }
            },
        )
        .map_err(|err| PluginError::Runtime(format!("link host_log: {err}")))?;

    let instance = linker
        .instantiate_and_start(&mut store, module)
        .map_err(|err| PluginError::Runtime(format!("wasm instantiate: {err}")))?;
    let entry = instance
        .get_typed_func::<(), i32>(&store, "corallum_execute")
        .map_err(|err| PluginError::Runtime(format!("missing corallum_execute export: {err}")))?;

    let code = entry.call(&mut store, ()).map_err(|err| {
        let msg = err.to_string();
        if msg.to_lowercase().contains("fuel") {
            PluginError::FuelExhausted
        } else {
            PluginError::Runtime(format!("wasm trap: {msg}"))
        }
    })?;

    let data = store.into_data();
    if let Some(perm_err) = data.permission_error {
        return Err(PluginError::PermissionDenied(perm_err));
    }
    if code != 0 {
        return Err(PluginError::Runtime(format!(
            "wasm plugin returned non-zero status {code}"
        )));
    }
    let mut result = data.result;
    result.logs.extend(data.logs);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_plugin_executes_and_writes_result_with_permissions() {
        let wat = r#"
(module
  (import "corallum" "host_write_result" (func $write (param i32 i32) (result i32)))
  (import "corallum" "host_log" (func $log (param i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "{\"notify\":\"hello from wasm\",\"output\":\"ok\"}")
  (data (i32.const 64) "wasm-log-entry")
  (func (export "corallum_execute") (result i32)
    (call $log (i32.const 64) (i32.const 14))
    (call $write (i32.const 0) (i32.const 42))
  )
)
"#;
        let ctx = PluginContext::default();
        let res = execute_wasm_bytes(
            wat.as_bytes(),
            &[PluginPermission::ReadRepo, PluginPermission::NotifyUi],
            &ctx,
            DEFAULT_WASM_FUEL,
        )
        .expect("wasm execution");
        assert_eq!(res.notify.as_deref(), Some("hello from wasm"));
        assert_eq!(res.output.as_deref(), Some("ok"));
        assert_eq!(res.logs, vec!["wasm-log-entry"]);

        // Missing NotifyUi permission is rejected cleanly.
        let denied = execute_wasm_bytes(
            wat.as_bytes(),
            &[PluginPermission::ReadRepo],
            &ctx,
            DEFAULT_WASM_FUEL,
        );
        assert!(matches!(denied, Err(PluginError::PermissionDenied(_))));
    }

    #[test]
    fn wasm_infinite_loop_halts_on_fuel_exhaustion() {
        let wat = r#"
(module
  (memory (export "memory") 1)
  (func (export "corallum_execute") (result i32)
    (loop $inf
      (br $inf)
    )
    (i32.const 0)
  )
)
"#;
        let res = execute_wasm_bytes(wat.as_bytes(), &[], &PluginContext::default(), 5000);
        assert!(matches!(res, Err(PluginError::FuelExhausted)));
    }

    #[test]
    fn wasm_host_rejects_oversized_guest_buffers_and_caches_modules() {
        // Guest tries to pass i32::MAX as len to host_write_result -> must return -1, not OOM.
        let wat = r#"
(module
  (import "corallum" "host_write_result" (func $write (param i32 i32) (result i32)))
  (import "corallum" "host_read_context" (func $read (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "corallum_execute") (result i32)
    (drop (call $read (i32.const 0) (i32.const 128)))
    (if (i32.eq (call $write (i32.const 0) (i32.const 2147483647)) (i32.const -1))
      (then (return (i32.const 0)))
    )
    (i32.const 1)
  )
)
"#;
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("plugin.wat");
        std::fs::write(&file, wat).unwrap();
        let cache = WasmModuleCache::new();
        let ctx = PluginContext {
            branch: "main".into(),
            ..Default::default()
        };
        let first = execute_wasm_file_cached(
            &file,
            &[PluginPermission::ReadRepo],
            &ctx,
            DEFAULT_WASM_FUEL,
            &cache,
        )
        .expect("oversized write rejected cleanly");
        assert!(first.notify.is_none());
        assert_eq!(cache.len(), 1);
        // Second call hits cache cleanly.
        execute_wasm_file_cached(
            &file,
            &[PluginPermission::ReadRepo],
            &ctx,
            DEFAULT_WASM_FUEL,
            &cache,
        )
        .expect("cached rerun");
        assert_eq!(cache.len(), 1);
    }
}
