# plugin-host-and-runtimes Specification

## Purpose
TBD - created by archiving change m4-plugins-and-distribution. Update Purpose after archive.
## Requirements
### Requirement: Plugin manifest discovery, permission model, CommandRegistry, and typed EventBus
`corallum-plugin` (UI-agnostic, zero `gpui` dependencies) SHALL scan `<config_dir>/plugins/*/plugin.toml` into `PluginManifest { id, name, version, description, runtime: PluginRuntimeKind::{Process, Wasm}, entry, permissions: Vec<PluginPermission>, commands: Vec<PluginCommandDescriptor>, events: Vec<PluginEventKind> }`. `PluginHost` SHALL:
1. Maintain a `CommandRegistry` exposing all commands contributed by `Active` plugins.
2. Maintain a typed `EventBus` broadcasting `PluginEvent::{RepoOpened, CommitCreated, BranchCheckedOut, RefsChanged, OperationFailed}` to subscribed `Active` plugins.
3. Enforce declared `PluginPermission` (`ReadRepo`, `RunGitRead`, `NotifyUi`, `WriteRepo`) before granting host capabilities, rejecting unauthorized requests with an explicit permission error.
4. Skip corrupted `plugin.toml` manifests gracefully without failing host initialization.
5. Support optional `action_id` and `inputs` fields on `PluginContext` (defaulting to `None` / empty map) and optional `ui` and `effects` fields on `PluginExecutionResult` (defaulting to `None` / empty list) so existing plugins remain fully compatible.

#### Scenario: Discovering valid and invalid plugin manifests isolates corrupted files
- **WHEN** `<plugins_dir>` contains one valid `plugin.toml` and one malformed `plugin.toml`
- **THEN** `PluginHost::discover` SHALL load the valid plugin, record the malformed plugin as `Faulted` (or skipped with diagnostic), and populate `CommandRegistry` with the valid plugin's commands

#### Scenario: Permission enforcement blocks undeclared host calls
- **WHEN** a plugin declares only `ReadRepo` and requests a `WriteRepo` host operation
- **THEN** `PluginHost` SHALL reject the call with a permission-denied error without mutating the repository

#### Scenario: Legacy plugin payloads without UI fields remain valid
- **WHEN** a plugin receives a `PluginContext` without `action_id`/`inputs` or returns a `PluginExecutionResult` containing only `notify`, `output`, and `logs`
- **THEN** `corallum-plugin` SHALL deserialize and execute it with `ui = None` and `effects = []`

### Requirement: JSON-RPC 2.0 stdio external process plugin runtime with timeout and crash isolation
`corallum-plugin` SHALL execute `runtime = "process"` plugins by spawning `<plugin_dir>/<entry>` (with `CREATE_NO_WINDOW` on Windows) and exchanging newline-delimited JSON-RPC 2.0 messages over stdin/stdout (`initialize`, `execute_command`, `on_event`, `shutdown`). Every invocation SHALL enforce a configurable timeout (default 10s), terminating hung child processes cleanly. If a plugin process crashes, returns malformed JSON, or times out, `PluginHost` SHALL mark that plugin `Faulted` and return an error without crashing or blocking the host application.

#### Scenario: Process plugin executes a command over JSON-RPC 2.0 and returns UI notification
- **WHEN** a `process` plugin receives an `execute_command` JSON-RPC request with repository context
- **THEN** `PluginHost` SHALL parse the JSON-RPC result (including optional `notify` message and `output` payload) and return it cleanly

#### Scenario: Hung or crashing process plugin is terminated and marked Faulted
- **WHEN** a `process` plugin exceeds the configured timeout or exits abnormally mid-request
- **THEN** `PluginHost` SHALL terminate the subprocess, transition the plugin status to `Faulted`, and keep other plugins operational

### Requirement: Pure-Rust wasmi WASM sandbox plugin runtime with Fuel limits
`corallum-plugin` SHALL execute `runtime = "wasm"` plugins using `wasmi` with Fuel metering enabled (configurable step budget, default `1_000_000` fuel units per invocation). Plugins SHALL export a standard entrypoint (e.g. `corallum_execute(cmd_ptr, cmd_len) -> i32`) and interact with the host solely through permission-checked host imports (`host_read_context`, `host_write_result`, `host_log`). Exhausting fuel or trapping inside WASM MUST fail cleanly with a sandbox error and mark the plugin `Faulted` without affecting the host process.

#### Scenario: Valid WASM plugin executes inside wasmi sandbox and returns result
- **WHEN** a `.wasm` plugin module is invoked via `PluginHost::execute_command`
- **THEN** `wasmi` SHALL execute it within the fuel budget and return the plugin's structured output

#### Scenario: Infinite-loop WASM plugin halts on fuel exhaustion
- **WHEN** a `.wasm` plugin enters an infinite loop during `execute_command`
- **THEN** `wasmi` SHALL trap when fuel reaches zero, return a timeout/fuel-exhausted error, and mark the plugin `Faulted`

