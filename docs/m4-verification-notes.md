# M4（插件生态 + 安装包与跨平台分发）实测记录

> 记录时间：2026-12-29
> 环境：Windows 11 Enterprise `10.0.26300` · Rust/Cargo `1.100.1` · MSVC (VS Community 2022) · Git `2.56.1.windows.1`
> 范围：双运行时插件宿主 + 插件管理 UI + 非打扰更新检查 + 跨平台平台层与打包/Release CI（不含托管平台 PR/CI 与 VS Code 扩展）

## 1. 新增 Crate 与依赖（零 `unsafe`）

| 项 | 版本 / 位置 | 用途 |
|----|------------|------|
| `corallum-plugin` | `crates/corallum-plugin/` | 独立 UI 无关双运行时插件宿主（零 `gpui` 依赖） |
| `wasmi` | `2.0.6`（纯 Rust，含 `wat`） | WebAssembly 沙箱执行与 Fuel 步数限流 |
| `semver` | `1.0.28`（已在 `Cargo.lock`） | `corallum-workspace::update` 版本比对 |

`unsafe_code = "forbid"` 在整个 workspace 保持生效；`cargo tree -p corallum-platform -p corallum-core -p corallum-workspace -p corallum-plugin -e normal` 确认 **4 个非 UI crate 零 `gpui` / `gpui-component` 依赖**。

## 2. 静态检查与自动化测试

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告、零错误
- `cargo test --workspace`：**137 个测试全部通过，0 失败**
  - `corallum-core`：87 个（M0–M3 全量回归通过）
  - `corallum-platform`：15 个（新增 `macos.rs` / `linux.rs` 跨主机路径、Reveal、终端与工具列表单元测试）
  - `corallum-plugin`：6 个
    - `manifest` 2 个（合法 `wasm`/`process` `plugin.toml` 解析与损坏/缺字段拒绝）
    - `host` 1 个（发现隔离损坏 manifest、权限白名单拒绝、启用/禁用动态更新 `CommandRegistry` 与 `EventBus`）
    - `wasm_runtime` 2 个（`wasmi` 执行并写入 JSON 结果与日志 + 缺少 `NotifyUi` 权限拦截；死循环触发 Fuel 耗尽中断）
    - `tests/process_runtime.rs` 1 个（真实 Windows JSON-RPC 2.0 进程执行、非法 JSON 隔离标记 `Faulted`、800ms 超时终止子进程树且不影响健康插件）
  - `corallum-workspace`：27 个（新增 `update.rs` `Stable`/`Beta`/`Disabled`/`UpToDate` 版本比对与本地 manifest 读取/损坏 JSON 拦截）
  - `corallum-ui`：2 个

## 3. Windows 便携包打包实测（`installer/windows/package-portable.ps1`）

使用 `target\release\corallum.exe` 实测执行：
- `corallum-0.1.0-x86_64-windows-portable.zip`：`13,505,003` 字节（约 12.9 MiB）
- `SHA256SUMS.txt`：`5e96d31dfd18698ccf93a4c6249968ff86e04f2ba9d0a16d410e2ff6c4036eeb  corallum-0.1.0-x86_64-windows-portable.zip`
- `latest.json`：`schema_version: 1`，含 `stable.version = "0.1.0"` 与对应 SHA-256 及下载 URL

同时已交付：
- `installer/windows/corallum.nsi`（免 UAC 当前用户 NSIS 安装/卸载脚本，可选桌面快捷方式与 HKCU 右键菜单）
- `installer/windows/corallum.wxs`（WiX v4 MSI 企业静默部署模板）
- `installer/winget/`（Winget manifest 三件套模板）
- `installer/macos/bundle.sh`（`.app` + `.dmg` 打包脚本）
- `installer/linux/package.sh`（`.desktop` + `.tar.gz` 打包脚本）
- `.github/workflows/release.yml`（Windows / macOS / Linux 三端 Release CI）

## 4. Windows 11 GUI 端到端实测（release 构建）

- 启动 `target\release\corallum.exe`，`ERR_SIZE=0`
- UIA 打开 `设置`：`SETTINGS_OPENED=True`
- 插件管理区：`HAS_PLUGIN_MGR=True`（`重载插件`、`打开目录`）
- 更新检查区：`HAS_UPD_CONTROLS=True`（`Stable`、`Beta`、`Disabled`、`检查更新`）

## 5. 与并发性能优化变更的兼容性

- 本轮实施期间发现并行性能优化改动触及 `crates/corallum-ui/src/repo_view/graph.rs`（`theme.border` 在 `repo.update(cx, ...)` 之后的借用冲突），仅将该 `let border = theme.border;` 提前至 borrow 结束前 1 行以保持 workspace 编译通过，未改动任何其它优化逻辑。

## 6. 建议后续人工/CI 验证项

- 在 GitHub Actions `macos-latest` 与 `ubuntu-latest` runner 上实测 `.app`/`.dmg` 与 `.tar.gz` 构建脚本（本机为 Windows 11，无法原生执行 `hdiutil` / `apt-get`）。
- 在安装 NSIS (`makensis`) / WiX (`wix`) 的发布机上验证安装器编译与卸载清理流程。
- 在 `%APPDATA%\Corallum\plugins\` 放入实际 `.wasm` 或进程插件并在 `Ctrl+P` 命令面板端到端触发，确认命令日志记录与 notice 提示表现。
