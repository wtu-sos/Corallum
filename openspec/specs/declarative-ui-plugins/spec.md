# declarative-ui-plugins Specification

## Purpose
Declarative JSON UI node protocol, structured host effects, safe URL validation, and native GPUI interactive dialog rendering for Corallum plugins.

## Requirements

### Requirement: Declarative `UiNode` schema and safety validation
`corallum-plugin` (UI-agnostic, zero `gpui` dependencies) SHALL define a versioned, serde-serializable declarative UI model (`PluginUiView { title, width, root: UiNode }`) supporting layout (`vstack`, `hstack`, `divider`), display (`text`, `heading`, `badge`, `code`, `key_value`, `table`), and interactive (`button`, `input`, `textarea`, `checkbox`, `select`) nodes with semantic tones and button variants. `PluginUiView::validate` SHALL reject trees exceeding maximum depth (`16`), maximum node count (`500`), maximum table rows (`200`), or maximum table columns (`16`).

#### Scenario: Valid declarative UI JSON deserializes and passes validation
- **WHEN** a plugin returns a `PluginUiView` containing nested `vstack`/`hstack`, `heading`, `badge`, `input`, `checkbox`, `select`, `table`, and `button` nodes within safety limits
- **THEN** `corallum-plugin` SHALL deserialize and validate the tree successfully for both `process` and `wasm` runtimes

#### Scenario: Oversized or deeply nested UI tree is rejected safely
- **WHEN** a plugin returns a `PluginUiView` exceeding `MAX_UI_DEPTH`, `MAX_UI_NODES`, `MAX_TABLE_ROWS`, or `MAX_TABLE_COLS`
- **THEN** validation SHALL return an explicit error and `corallum-ui` SHALL not attempt to render the tree

### Requirement: Structured `PluginEffect` host actions with safe URL enforcement
`PluginExecutionResult` SHALL support an optional `effects: Vec<PluginEffect>` list including `notify`, `copy_to_clipboard`, `set_commit_message`, `open_url`, `refresh_repo`, and `close_dialog`. `corallum-ui` SHALL validate `open_url` targets strictly to `http://` or `https://` schemes, gate `notify` effects on `PluginPermission::NotifyUi` when missing, and execute `set_commit_message` by updating the active repository's commit message composer draft without committing.

#### Scenario: Commit message effect populates active composer draft
- **WHEN** a plugin returns a `set_commit_message` effect and `close_dialog` effect
- **THEN** the host SHALL set the active `RepoView`'s commit message input value to the returned text and close the plugin UI dialog without executing `git commit`

#### Scenario: Unsafe URL scheme in `open_url` effect is blocked
- **WHEN** a plugin returns an `open_url` effect using a non-HTTP(S) scheme such as `file://` or `javascript:`
- **THEN** the host SHALL reject opening the URL and surface an error notice

### Requirement: Native GPUI plugin UI dialog and asynchronous `ui_action` round-trip
When a plugin command returns `ui: Some(view)`, `corallum-ui` SHALL open a scrollable native modal dialog rendering `view` with `gpui-component` widgets aligned to the active light/dark theme. Clicking a `button` node inside the dialog SHALL collect all current form field values into `PluginContext.inputs`, set `PluginContext.action_id`, execute the plugin asynchronously off the UI thread, apply returned `effects`, and replace the displayed `UiNode` tree in place when `res.ui` is returned.

#### Scenario: Interactive button click submits form inputs and updates dialog in place
- **WHEN** a user edits an `input` or toggles a `checkbox` inside an open plugin UI dialog and clicks a `button` node with `action_id = "preview"`
- **THEN** the host SHALL send `action_id = "preview"` and the current `inputs` map to the plugin in the background, show a loading indicator without blocking the UI thread, and update the dialog contents with the plugin's returned `ui` tree

#### Scenario: Plugin error or timeout during `ui_action` keeps host responsive
- **WHEN** a plugin crashes, times out, or returns invalid JSON during a `ui_action` callback
- **THEN** the dialog SHALL clear its loading indicator, display the error message inline, mark the plugin `Faulted`, and allow the user to close the dialog normally
