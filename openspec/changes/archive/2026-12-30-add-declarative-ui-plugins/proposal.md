## Why

Corallum's existing plugin system (`corallum-plugin`) executes `process` (JSON-RPC 2.0) and `wasm` (`wasmi`) plugins from the Command Palette, but plugins can only return a plain `notify` string and dump text into the bottom Command Log. Without declarative UI and actionable host effects, plugins cannot present structured reports, interactive forms (e.g., Commit Message generators, branch cleanup wizards, issue/CI panels), or write back to the host UI while respecting the workspace's `unsafe_code = "forbid"` guarantee.

## What Changes

- **Declarative `UiNode` schema in `corallum-plugin`**: Introduce a versioned, theme-agnostic JSON UI tree (`vstack`, `hstack`, `divider`, `text`, `heading`, `badge`, `code`, `key_value`, `table`, `button`, `input`, `textarea`, `checkbox`, `select`) with strict nesting/node count bounds so malformed or oversized payloads fail safely.
- **Structured `PluginEffect` actions**: Extend `PluginExecutionResult` (keeping full backwards compatibility with `notify`/`output`/`logs`) with optional `ui: Option<PluginUiView>` and `effects: Vec<PluginEffect>` (`Notify`, `CopyToClipboard`, `SetCommitMessage`, `OpenUrl`, `RefreshRepo`, `CloseDialog`), gated by plugin permissions where appropriate (`NotifyUi`, `WriteRepo`).
- **Interactive UI round-trip (`ui_action`)**: Extend `PluginContext` with optional `action_id` and `inputs: BTreeMap<String, String>` so clicking a plugin button inside a rendered view sends the current form state back to the plugin asynchronously and replaces the rendered `UiNode` tree in place.
- **Native GPUI renderer (`PluginUiDialog` / `PluginUiRenderer`)**: Build a reusable renderer in `corallum-ui` that renders any `PluginUiView` using native `gpui-component` widgets following Corallum's dark/light theme, font family, and scroll containers, executing plugin actions off the UI thread with loading/error states.
- **Command Palette & example plugin verification**: When a plugin command returns `ui`, `MainShell` automatically opens the interactive `PluginUiDialog` (instead of dumping JSON into the Command Log). Add unit/integration tests covering schema validation, bounds, round-trip `ui_action` updates, effect dispatch, and a reference sample plugin manifest/test fixture demonstrating a Commit Message template generator.

## Capabilities

### New Capabilities
- `declarative-ui-plugins`: Declarative JSON UI node protocol (`UiNode`), host effect actions (`PluginEffect`), asynchronous `ui_action` round-trip execution, native GPUI rendering in modal plugin dialogs, and safety/size bounds.

### Modified Capabilities
- `plugin-host-and-runtimes`: Extend `PluginContext` (optional `action_id` and form `inputs`) and `PluginExecutionResult` (optional `ui` view and `effects` list) in a backwards-compatible manner while preserving existing manifest, permission, timeout, and WASM fuel guarantees.

## Impact

- **`crates/corallum-plugin`**: Add `ui.rs` (`UiNode`, `PluginUiView`, `PluginEffect`, validation limits), extend `host.rs` (`PluginContext`, `PluginExecutionResult`), and cover both `Process` and `Wasm` runtimes cleanly without adding `gpui` or `unsafe`.
- **`crates/corallum-ui`**: Add `main_shell/plugin_ui_dialog.rs` (native GPUI `PluginUiRenderer` + stateful interactive dialog entity) and wire `command_palette.rs` to open the dialog and execute `PluginEffect`s cleanly (e.g., `SetCommitMessage` on the active `RepoView`, `CopyToClipboard`, `OpenUrl`, `RefreshRepo`, `Notify`, `CloseDialog`).
- **Dependencies**: None added; preserves `unsafe_code = "forbid"` and zero-`gpui` boundary on `corallum-plugin`.
