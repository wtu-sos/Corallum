# Corallum Official Sample Plugins

Copy any plugin folder below into your Corallum plugins directory (accessible via **Settings → Plugins → Open Folder**, e.g. `%APPDATA%\Corallum\plugins\` on Windows), then click **Reload**.

## Included Samples

| Folder | Name | Demonstrates |
| --- | --- | --- |
| `theme-switcher` | 主题与样式切换器 | `app_started` auto-rotation, `apply_theme` / `reset_theme`, button radius/shadow, generated PNG wallpapers, declarative UI form |
| `commit-template` | Commit Message 模板生成器 | Interactive `PluginUiView` (`select`, `input`, `textarea`, `checkbox`, `code`), `set_commit_message`, `copy_to_clipboard`, `close_dialog` |
| `release-notes` | Release Notes 与周报生成器 | `show_markdown_dialog`, `repo_opened` lifecycle event, and UI mount points (`toolbar`, `commit_menu`, `branch_menu`, `file_menu`) |
| `branch-lint` | 分支命名规范检查 | `branch_checked_out` event lint warning, `branch_menu`, and `inspector_tab` custom inline report |
| `large-file-audit` | 大文件与 LFS 审计 | Scans HEAD blobs >= 5 MiB against `.gitattributes` LFS rules, mounted in `toolbar` and `inspector_tab` |

## Supported Mount Points (`[[commands]] mount = [...]`)

- `toolbar`: Compact button in the repository toolbar
- `commit_menu`: Commit graph right-click context menu (receives `selected_commit`)
- `branch_menu`: Sidebar local & remote branch context menu (receives clicked `branch`)
- `file_menu`: Working-tree changed file context menu (receives clicked `selected_file`)
- `inspector_tab`: Dynamic tab inside the right-hand Inspector pane (max 4 shown, renders returned Markdown/logs inline)

## Supported Lifecycle Events (`events = [...]`)

- `app_started`
- `repo_opened`
- `commit_created`
- `branch_checked_out`
- `refs_changed`
- `operation_failed`

## Supported Host Effects (`result.effects`)

- `notify`, `copy_to_clipboard`, `set_commit_message`, `open_url` (HTTP/HTTPS only), `show_markdown_dialog`, `apply_theme`, `reset_theme`, `refresh_repo`, `close_dialog`
