## 1. Declarative UI Protocol & Validation (`corallum-plugin`)

- [x] 1.1 Create `crates/corallum-plugin/src/ui.rs` defining `PluginUiView`, `UiNode` (14 primitives: `VStack`, `HStack`, `Divider`, `Text`, `Heading`, `Badge`, `Code`, `KeyValue`, `Table`, `Button`, `Input`, `Textarea`, `Checkbox`, `Select`), `UiTone`, `UiButtonVariant`, `KeyValueItem`, and `PluginEffect` (`Notify`, `CopyToClipboard`, `SetCommitMessage`, `OpenUrl`, `RefreshRepo`, `CloseDialog`)
- [x] 1.2 Implement `PluginUiView::validate` enforcing `MAX_UI_DEPTH` (`16`), `MAX_UI_NODES` (`500`), `MAX_TABLE_ROWS` (`200`), `MAX_TABLE_COLS` (`16`), and width clamping (`[320, 1000]`), plus `validate_http_url` allowing only `http://` and `https://`
- [x] 1.3 Extend `PluginContext` in `crates/corallum-plugin/src/host.rs` with `#[serde(default)] action_id: Option<String>` and `#[serde(default)] inputs: BTreeMap<String, String>`, and extend `PluginExecutionResult` with `#[serde(default)] ui: Option<PluginUiView>` and `#[serde(default)] effects: Vec<PluginEffect>`
- [x] 1.4 Run `PluginUiView::validate` inside `PreparedCommand::execute` (covering both `Process` and `Wasm` runtimes) and export the new UI types from `crates/corallum-plugin/src/lib.rs`
- [x] 1.5 Add unit and process-runtime integration tests verifying valid UI serialization/deserialization, backwards-compatible legacy payloads, safety limit rejections, URL validation, and a multi-step `ui_action` round-trip

## 2. Native GPUI Renderer & Effect Dispatch (`corallum-ui`)

- [x] 2.1 Create `crates/corallum-ui/src/main_shell/plugin_ui_dialog.rs` implementing stateful `PluginUiSession` (managing persistent `InputState`, `TextareaState`, `checkbox_values`, `select_values`, loading flag, error banner, and monotonic request `seq`) and recursive `render_ui_node` mapping every `UiNode` primitive to theme-aware `gpui-component` widgets inside a scrollable modal dialog
- [x] 2.2 Implement `MainShell::execute_plugin_effects` handling `Notify` (gated by `PluginPermission::NotifyUi`), `CopyToClipboard`, `SetCommitMessage` (updating the active `RepoView` composer draft without committing), `OpenUrl` (strictly `http://` / `https://` via platform opener), `RefreshRepo`, and `CloseDialog`
- [x] 2.3 Wire `command_palette.rs` so plugin invocations execute return `effects` and automatically open the interactive `PluginUiDialog` when `res.ui` is `Some(view)`
- [x] 2.4 Wire `Button` clicks inside `PluginUiDialog` to snapshot current form `inputs`, invoke `PreparedCommand::execute` off the UI thread with `action_id`, execute returned `effects`, update `PluginUiView` in place on `res.ui`, and isolate plugin faults/timeouts inline

## 3. Verification & Reference Sample

- [x] 3.1 Verify `corallum-plugin` remains zero-`gpui` and `unsafe_code = "forbid"` holds workspace-wide
- [x] 3.2 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --bin corallum`
- [x] 3.3 Provide an end-to-end reference test/example fixture (e.g., Commit Message template generator returning an interactive `PluginUiView` with `select` + `input` + `checkbox` + `button` and emitting `SetCommitMessage` + `CloseDialog`) and verify it passes
