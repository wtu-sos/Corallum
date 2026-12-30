//! UI-agnostic dual-runtime plugin host for Corallum.
//!
//! Supports:
//! * **External process plugins** speaking newline-delimited JSON-RPC 2.0 over
//!   stdin/stdout with timeout and crash isolation.
//! * **Sandboxed WASM plugins** executed by pure-Rust `wasmi` with Fuel
//!   metering and permission-gated host imports.

pub mod host;
pub mod manifest;
pub mod process_runtime;
pub mod ui;
pub mod wasm_runtime;

pub use host::{
    CommandRegistry, EventBus, LoadedPlugin, PluginContext, PluginError, PluginExecutionResult,
    PluginHost, PluginStatus, PreparedCommand, RegisteredPluginCommand,
};
pub use manifest::{
    ManifestError, PluginCommandDescriptor, PluginEventKind, PluginManifest, PluginMountPoint,
    PluginPermission, PluginRuntimeKind,
};
pub use process_runtime::{DEFAULT_PLUGIN_TIMEOUT, call_process_plugin};
pub use ui::{
    DEFAULT_UI_WIDTH, KeyValueItem, MAX_TABLE_COLS, MAX_TABLE_ROWS, MAX_UI_DEPTH, MAX_UI_NODES,
    MAX_UI_WIDTH, MIN_UI_WIDTH, PluginEffect, PluginThemeStyle, PluginUiView, UiButtonVariant,
    UiNode, UiTone, UiValidationError, validate_http_url,
};
pub use wasm_runtime::{
    DEFAULT_WASM_FUEL, MAX_HOST_IO_BYTES, WasmModuleCache, execute_wasm_bytes, execute_wasm_file,
    execute_wasm_file_cached,
};
