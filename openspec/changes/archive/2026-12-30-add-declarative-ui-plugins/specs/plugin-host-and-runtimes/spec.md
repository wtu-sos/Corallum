## MODIFIED Requirements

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
