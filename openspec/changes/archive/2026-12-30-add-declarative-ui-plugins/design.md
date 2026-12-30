## Context

Corallum already ships a dual-runtime, UI-agnostic plugin host (`crates/corallum-plugin`) supporting:
- External executables via newline-delimited JSON-RPC 2.0 over stdio (`process_runtime.rs`, default 10s timeout, `CREATE_NO_WINDOW`).
- Sandboxed WebAssembly modules via `wasmi = "2.0"` with Fuel metering (`wasm_runtime.rs`, cached modules, `MAX_HOST_IO_BYTES` limits).

The workspace enforces `unsafe_code = "forbid"` and zero `gpui` dependencies in `corallum-plugin`. Dynamic `.dll` UI plugins are therefore ruled out by ABI safety and `unsafe` prohibitions, and embedding WebView2 would add significant memory, packaging, and Windows z-order complexity. A declarative JSON UI tree rendered natively with `gpui-component` widgets aligns cleanly with Corallum's architecture, theme system, and security boundaries.

## Goals / Non-Goals

**Goals:**
- Provide a compact, versioned, serde-serializable `UiNode` tree (14 primitives covering layout, data display, and form inputs) in `corallum-plugin` with zero `gpui` dependencies.
- Support bidirectional interactive dialogs: button clicks send `(action_id, inputs)` back to the plugin asynchronously and replace the rendered `UiNode` tree in place without blocking the UI thread.
- Provide structured `PluginEffect` host actions (`Notify`, `CopyToClipboard`, `SetCommitMessage`, `OpenUrl`, `RefreshRepo`, `CloseDialog`) with safe URL validation and permission checks.
- Stay 100% backwards-compatible with existing plugins that return only `notify`, `output`, and `logs`.
- Enforce strict bounds (max tree depth, max total nodes, max table rows/columns) to guard against malformed or hostile plugin payloads.

**Non-Goals:**
- Arbitrary 2D canvas drawing, custom shaders, or WebView2/HTML/JS panels inside plugins.
- Native dynamic library (`.dll` / `.so` / `.dylib`) UI plugins.
- Inspector custom tabs, toolbar slots, or right-click menu mounting (planned as a follow-up phase once the MVP dialog protocol is proven).
- Full `EventBus` lifecycle broadcasting to plugins (can be layered independently).

## Decisions

### 1. Declarative `UiNode` Protocol (`crates/corallum-plugin/src/ui.rs`)
Represent UI as a tagged serde enum (`#[serde(tag = "type", rename_all = "snake_case")]`) wrapped in `PluginUiView`:
- `PluginUiView { title: String, width: Option<u32>, root: UiNode }`
- Layout: `VStack { children, gap }`, `HStack { children, gap }`, `Divider`
- Display: `Text { text, tone }`, `Heading { text, level }`, `Badge { label, tone }`, `Code { code, language }`, `KeyValue { items: Vec<KeyValueItem> }`, `Table { columns: Vec<String>, rows: Vec<Vec<String>> }`
- Interactive: `Button { label, action_id, variant }`, `Input { id, label, placeholder, value }`, `Textarea { id, label, placeholder, value, rows }`, `Checkbox { id, label, checked }`, `Select { id, label, options, value }`
- Semantic tones (`UiTone::{Default, Muted, Info, Success, Warning, Danger}`) and button variants (`UiButtonVariant::{Primary, Secondary, Outline, Ghost, Danger}`) map cleanly onto `cx.theme()` colors in both light and dark modes.

*Alternative considered*: Embedding HTML/WebView2 (`wry`). Rejected for MVP due to heavier runtime footprint, Windows overlay/z-order quirks over GPUI surfaces, and dual-theme synchronization complexity.

### 2. Bounded Validation (`PluginUiView::validate`)
Before a UI tree reaches `corallum-ui`, validate it against hard safety limits:
- `MAX_UI_DEPTH = 16`
- `MAX_UI_NODES = 500`
- `MAX_TABLE_ROWS = 200`, `MAX_TABLE_COLS = 16`
- `width` clamped to `[320, 1000]` (default `560`).
Validation runs inside `corallum-plugin` on both `Process` and `Wasm` execution paths so callers never render pathological trees.

### 3. Host Effects & Safety (`PluginEffect`)
`PluginExecutionResult` gains two optional `#[serde(default)]` fields:
- `ui: Option<PluginUiView>`
- `effects: Vec<PluginEffect>`
Supported effects:
- `Notify { message, is_error }`
- `CopyToClipboard { text }`
- `SetCommitMessage { message }`
- `OpenUrl { url }` (restricted to `http://` and `https://` schemes to prevent arbitrary protocol execution)
- `RefreshRepo`
- `CloseDialog`

*Permission rules*:
- `Notify` requires `PluginPermission::NotifyUi` (when not granted, skipped with a warning log rather than crashing the UI).
- `RefreshRepo` triggers a read-only refresh (`RefreshScope::ALL`) and is safe without `WriteRepo`.
- `SetCommitMessage` only populates the composer draft without committing, keeping the user in control.

### 4. Interactive Round-Trip via `PluginContext`
Extend `PluginContext` with optional `#[serde(default)]` fields:
- `action_id: Option<String>`
- `inputs: BTreeMap<String, String>`
When a user clicks a `UiNode::Button` inside `PluginUiDialog`:
1. Collect current form values from the dialog's input state map (`Input` / `Textarea` strings, `Checkbox` `"true"`/`"false"`, `Select` selected option value).
2. Set `loading = true`, capture `seq` (monotonic generation counter) to discard stale replies if another action fires or the dialog closes.
3. Dispatch `prepared.execute(&*platform, &next_ctx)` on `cx.background_executor()`, releasing the `PluginHost` lock immediately so slow plugins never stall the UI thread.
4. On completion, execute returned `effects` on the foreground app context, and if `res.ui` is `Some(next_view)`, replace the view and rebuild stateful GPUI input entities for any changed/new input IDs while preserving focus/scroll smoothly.

### 5. Stateful GPUI Renderer (`crates/corallum-ui/src/main_shell/plugin_ui_dialog.rs`)
Because `gpui-component`'s `Input` and `Textarea` require persistent `Entity<InputState>` / `Entity<TextareaState>`, create a dedicated `PluginUiSession` state holder owned by the dialog (or `MainShell::plugin_ui_session: Option<Entity<PluginUiSession>>`).
- On `load_view(view, window, cx)`: create/update `InputState` / `TextareaState` entities keyed by input `id`, initialize `checkbox_values: BTreeMap<String, bool>`, and `select_values: BTreeMap<String, String>`.
- Render `view.root` recursively inside a `max_h(px(540.))` scrollable dialog container (`overflow_y_scrollbar()`), displaying a compact inline spinner/status bar while an action is in flight and inline error banner on plugin timeout/failure.
- Clicking a `Select` option cycles or opens compact inline choice pills (consistent with Settings dialog patterns, zero extra popup z-order complexity).

## Risks / Trade-offs

- **[Risk] Slow or hanging plugin during `ui_action` blocks user or orphans dialog state** → Mitigation: Run all plugin calls on `cx.background_executor()` with existing 10s process timeout / WASM fuel cap, discard stale replies via monotonic `seq`, and allow closing the dialog at any time.
- **[Risk] Malicious `OpenUrl` payload launching `file://`, `cmd://`, or arbitrary Windows URI handlers** → Mitigation: Strictly allow only `http://` and `https://` URLs before delegating to the OS URL opener.
- **[Risk] Huge plugin-generated UI trees degrading GPUI frame time** → Mitigation: Reject trees exceeding `MAX_UI_DEPTH` / `MAX_UI_NODES` / `MAX_TABLE_ROWS` / `MAX_TABLE_COLS` inside `corallum-plugin::ui::validate`.
- **[Risk] Breaking existing plugins that don't know about `ui`/`effects`/`action_id`/`inputs`** → Mitigation: Every new field uses `#[serde(default)]` and stays optional; existing `execute_command` payloads continue working verbatim.
