//! Declarative, theme-agnostic UI protocol for Corallum plugins.
//!
//! Plugins running in either the `process` (JSON-RPC 2.0) or `wasm` (`wasmi`)
//! runtime may return a [`PluginUiView`] and structured [`PluginEffect`]s
//! inside [`crate::PluginExecutionResult`]. The UI host renders these nodes
//! natively with `gpui-component` widgets without `unsafe` code or arbitrary
//! native library loading.

use serde::{Deserialize, Serialize};

/// Maximum allowed nesting depth for a declarative UI tree.
pub const MAX_UI_DEPTH: usize = 16;
/// Maximum allowed total node count in a declarative UI tree.
pub const MAX_UI_NODES: usize = 500;
/// Maximum allowed data rows in a single [`UiNode::Table`].
pub const MAX_TABLE_ROWS: usize = 200;
/// Maximum allowed columns in a single [`UiNode::Table`].
pub const MAX_TABLE_COLS: usize = 16;
/// Minimum clamped dialog width (pixels).
pub const MIN_UI_WIDTH: u32 = 320;
/// Maximum clamped dialog width (pixels).
pub const MAX_UI_WIDTH: u32 = 1000;
/// Default dialog width when unspecified (pixels).
pub const DEFAULT_UI_WIDTH: u32 = 560;

/// Errors raised when validating a plugin-supplied [`PluginUiView`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UiValidationError {
    #[error("plugin UI tree exceeded maximum depth ({MAX_UI_DEPTH})")]
    MaxDepthExceeded,
    #[error("plugin UI tree exceeded maximum node count ({MAX_UI_NODES})")]
    MaxNodesExceeded,
    #[error("plugin UI table exceeded maximum rows ({MAX_TABLE_ROWS})")]
    MaxTableRowsExceeded,
    #[error("plugin UI table exceeded maximum columns ({MAX_TABLE_COLS})")]
    MaxTableColsExceeded,
}

/// Semantic color tone mapped onto the host's active light/dark theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTone {
    #[default]
    Default,
    Muted,
    Info,
    Success,
    Warning,
    Danger,
}

/// Visual style variant for [`UiNode::Button`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiButtonVariant {
    #[default]
    Outline,
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A single label/value row inside [`UiNode::KeyValue`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValueItem {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub tone: UiTone,
}

/// Top-level declarative UI view returned by a plugin command or action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginUiView {
    /// Dialog title shown in the host header.
    pub title: String,
    /// Optional preferred dialog width in pixels (clamped to `[320, 1000]`).
    #[serde(default)]
    pub width: Option<u32>,
    /// Root UI node of the view.
    pub root: UiNode,
}

impl PluginUiView {
    /// Effective dialog width clamped to [`MIN_UI_WIDTH`]..=[`MAX_UI_WIDTH`].
    pub fn clamped_width(&self) -> u32 {
        self.width
            .unwrap_or(DEFAULT_UI_WIDTH)
            .clamp(MIN_UI_WIDTH, MAX_UI_WIDTH)
    }

    /// Validate tree depth, node count, and table dimensions.
    pub fn validate(&self) -> Result<(), UiValidationError> {
        let mut node_count = 0usize;
        validate_node(&self.root, 1, &mut node_count)
    }
}

fn validate_node(
    node: &UiNode,
    depth: usize,
    node_count: &mut usize,
) -> Result<(), UiValidationError> {
    if depth > MAX_UI_DEPTH {
        return Err(UiValidationError::MaxDepthExceeded);
    }
    *node_count += 1;
    if *node_count > MAX_UI_NODES {
        return Err(UiValidationError::MaxNodesExceeded);
    }
    match node {
        UiNode::VStack { children, .. } | UiNode::HStack { children, .. } => {
            for child in children {
                validate_node(child, depth + 1, node_count)?;
            }
        }
        UiNode::Table { columns, rows } => {
            if columns.len() > MAX_TABLE_COLS {
                return Err(UiValidationError::MaxTableColsExceeded);
            }
            if rows.len() > MAX_TABLE_ROWS {
                return Err(UiValidationError::MaxTableRowsExceeded);
            }
            for row in rows {
                if row.len() > MAX_TABLE_COLS {
                    return Err(UiValidationError::MaxTableColsExceeded);
                }
            }
        }
        UiNode::Divider
        | UiNode::Text { .. }
        | UiNode::Heading { .. }
        | UiNode::Badge { .. }
        | UiNode::Code { .. }
        | UiNode::KeyValue { .. }
        | UiNode::Button { .. }
        | UiNode::Input { .. }
        | UiNode::Textarea { .. }
        | UiNode::Checkbox { .. }
        | UiNode::Select { .. } => {}
    }
    Ok(())
}

/// Declarative UI primitives rendered natively by Corallum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    VStack {
        #[serde(default)]
        children: Vec<UiNode>,
        #[serde(default)]
        gap: Option<u32>,
    },
    HStack {
        #[serde(default)]
        children: Vec<UiNode>,
        #[serde(default)]
        gap: Option<u32>,
    },
    Divider,
    Text {
        text: String,
        #[serde(default)]
        tone: UiTone,
    },
    Heading {
        text: String,
        #[serde(default)]
        level: Option<u8>,
    },
    Badge {
        label: String,
        #[serde(default)]
        tone: UiTone,
    },
    Code {
        code: String,
        #[serde(default)]
        language: Option<String>,
    },
    KeyValue {
        #[serde(default)]
        items: Vec<KeyValueItem>,
    },
    Table {
        #[serde(default)]
        columns: Vec<String>,
        #[serde(default)]
        rows: Vec<Vec<String>>,
    },
    Button {
        label: String,
        action_id: String,
        #[serde(default)]
        variant: UiButtonVariant,
    },
    Input {
        id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        value: Option<String>,
    },
    Textarea {
        id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        value: Option<String>,
        #[serde(default)]
        rows: Option<u32>,
    },
    Checkbox {
        id: String,
        label: String,
        #[serde(default)]
        checked: bool,
    },
    Select {
        id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        options: Vec<String>,
        #[serde(default)]
        value: Option<String>,
    },
}

/// Declarative UI theme & style customization emitted by a style plugin.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginThemeStyle {
    /// Human-readable style name (e.g. `"极夜赛博"`).
    #[serde(default)]
    pub name: Option<String>,
    /// Optional base theme mode (`"light"` or `"dark"`).
    #[serde(default)]
    pub mode: Option<String>,
    /// Optional hex accent/primary color (`"#RRGGBB"`).
    #[serde(default)]
    pub primary_color: Option<String>,
    /// Optional hex window background color (`"#RRGGBB"`).
    #[serde(default)]
    pub background_color: Option<String>,
    /// Optional hex foreground text color (`"#RRGGBB"`).
    #[serde(default)]
    pub foreground_color: Option<String>,
    /// Optional hex border color (`"#RRGGBB"`).
    #[serde(default)]
    pub border_color: Option<String>,
    /// Optional hex sidebar background color (`"#RRGGBB"`).
    #[serde(default)]
    pub sidebar_color: Option<String>,
    /// Optional corner radius for buttons/cards in pixels (clamped `0..=24`).
    #[serde(default)]
    pub radius_px: Option<f32>,
    /// Optional shadow toggle for elevated controls/cards.
    #[serde(default)]
    pub shadow: Option<bool>,
    /// Optional absolute local image path (`.png`/`.jpg`/`.jpeg`/`.webp`) drawn
    /// behind the main shell.
    #[serde(default)]
    pub background_image: Option<String>,
    /// Optional background image opacity (`0.05..=0.45`, default `0.16`).
    #[serde(default)]
    pub background_opacity: Option<f32>,
}

/// Structured host side-effect requested by a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginEffect {
    Notify {
        message: String,
        #[serde(default)]
        is_error: bool,
    },
    CopyToClipboard {
        text: String,
    },
    SetCommitMessage {
        message: String,
    },
    OpenUrl {
        url: String,
    },
    ShowMarkdownDialog {
        title: String,
        markdown: String,
    },
    ApplyTheme {
        style: Box<PluginThemeStyle>,
    },
    ResetTheme,
    RefreshRepo,
    CloseDialog,
}

/// Validate that a plugin-provided URL uses `http://` or `https://` strictly.
pub fn validate_http_url(url: &str) -> Result<&str, String> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        if trimmed.contains(char::is_whitespace) {
            return Err(format!("URL contains whitespace: {trimmed}"));
        }
        Ok(trimmed)
    } else {
        Err(format!(
            "blocked non-HTTP(S) URL scheme in plugin effect: {trimmed}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_ui_tree_round_trips_json_and_clamps_width() {
        let view = PluginUiView {
            title: "Commit Message 模板".into(),
            width: Some(2000),
            root: UiNode::VStack {
                gap: Some(8),
                children: vec![
                    UiNode::Heading {
                        text: "生成提交信息".into(),
                        level: Some(2),
                    },
                    UiNode::Badge {
                        label: "Ready".into(),
                        tone: UiTone::Success,
                    },
                    UiNode::Select {
                        id: "kind".into(),
                        label: Some("类型".into()),
                        options: vec!["feat".into(), "fix".into(), "chore".into()],
                        value: Some("feat".into()),
                    },
                    UiNode::Input {
                        id: "scope".into(),
                        label: Some("模块".into()),
                        placeholder: Some("render".into()),
                        value: None,
                    },
                    UiNode::Textarea {
                        id: "body".into(),
                        label: Some("正文".into()),
                        placeholder: None,
                        value: Some("details".into()),
                        rows: Some(3),
                    },
                    UiNode::Checkbox {
                        id: "breaking".into(),
                        label: "包含破坏性变更".into(),
                        checked: false,
                    },
                    UiNode::Table {
                        columns: vec!["Key".into(), "Value".into()],
                        rows: vec![vec!["Branch".into(), "main".into()]],
                    },
                    UiNode::HStack {
                        gap: Some(8),
                        children: vec![UiNode::Button {
                            label: "填入提交框".into(),
                            action_id: "apply".into(),
                            variant: UiButtonVariant::Primary,
                        }],
                    },
                ],
            },
        };
        assert_eq!(view.clamped_width(), MAX_UI_WIDTH);
        view.validate().expect("valid tree");
        let json = serde_json::to_string(&view).expect("serialize");
        let decoded: PluginUiView = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, view);
    }

    #[test]
    fn rejects_excessive_depth_nodes_and_table_size() {
        // Depth > MAX_UI_DEPTH
        let mut node = UiNode::Text {
            text: "leaf".into(),
            tone: UiTone::Default,
        };
        for _ in 0..=MAX_UI_DEPTH {
            node = UiNode::VStack {
                children: vec![node],
                gap: None,
            };
        }
        let deep_view = PluginUiView {
            title: "deep".into(),
            width: None,
            root: node,
        };
        assert_eq!(
            deep_view.validate(),
            Err(UiValidationError::MaxDepthExceeded)
        );

        // Node count > MAX_UI_NODES
        let wide_children = (0..MAX_UI_NODES)
            .map(|i| UiNode::Text {
                text: format!("n{i}"),
                tone: UiTone::Default,
            })
            .collect();
        let wide_view = PluginUiView {
            title: "wide".into(),
            width: None,
            root: UiNode::VStack {
                children: wide_children,
                gap: None,
            },
        };
        assert_eq!(
            wide_view.validate(),
            Err(UiValidationError::MaxNodesExceeded)
        );

        // Table rows > MAX_TABLE_ROWS
        let bad_rows = PluginUiView {
            title: "rows".into(),
            width: None,
            root: UiNode::Table {
                columns: vec!["a".into()],
                rows: vec![vec!["x".into()]; MAX_TABLE_ROWS + 1],
            },
        };
        assert_eq!(
            bad_rows.validate(),
            Err(UiValidationError::MaxTableRowsExceeded)
        );

        // Table cols > MAX_TABLE_COLS
        let bad_cols = PluginUiView {
            title: "cols".into(),
            width: None,
            root: UiNode::Table {
                columns: vec!["c".into(); MAX_TABLE_COLS + 1],
                rows: Vec::new(),
            },
        };
        assert_eq!(
            bad_cols.validate(),
            Err(UiValidationError::MaxTableColsExceeded)
        );
    }

    #[test]
    fn validate_http_url_allows_only_http_and_https() {
        assert_eq!(
            validate_http_url("https://example.com/pr/1"),
            Ok("https://example.com/pr/1")
        );
        assert_eq!(
            validate_http_url("http://localhost:8080/status"),
            Ok("http://localhost:8080/status")
        );
        assert!(validate_http_url("file:///C:/Windows/System32/cmd.exe").is_err());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("cmd://calc").is_err());
        assert!(validate_http_url("https://bad url/foo").is_err());
    }
}
