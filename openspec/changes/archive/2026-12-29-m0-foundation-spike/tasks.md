## 1. 仓库与 Cargo Workspace 初始化

- [x] 1.1 初始化 Git 仓库，创建 `.gitignore`（忽略 `target/`、IDE 临时文件、本地构建产物）与 `rustfmt.toml`
- [x] 1.2 创建根 `Cargo.toml`（配置 5 个 workspace member、统一 `[workspace.dependencies]` 与 `[workspace.lints]`）及 5 个 crate 目录骨架：`simplegit-platform`、`simplegit-core`、`simplegit-workspace`、`simplegit-ui`、`simplegit-app`
- [x] 1.3 确认并锁定可在 Windows 11 + Rust `1.100.1` + MSVC 2022 下顺利编译的 `gpui` 与 `gpui-component` 兼容版本，生成 `Cargo.lock` 并跑通空壳 `cargo check --workspace`

## 2. 平台抽象层（simplegit-platform）

- [x] 2.1 定义跨平台 `PlatformServices` trait（`config_dir`、`cache_dir`、`normalize_repo_path`、`repo_path_key`、`configure_background_command`）及默认工厂函数
- [x] 2.2 实现 Windows 平台 `WindowsPlatformServices`：基于 `directories::ProjectDirs` 解析配置目录、剥离 `\\?\` 扩展前缀并统一路径索引键、为子进程注入 `CREATE_NO_WINDOW`（`0x08000000`）
- [x] 2.3 添加非 Windows 平台基础实现桩，并编写 `simplegit-platform` 单元测试（覆盖 `\\?\` 剥离、大小写路径键一致性与目录解析）

## 3. Workspace 核心领域模型桩（simplegit-workspace）

- [x] 3.1 在 `simplegit-workspace` 中定义可序列化的 `Workspace`、`RepoGroup`、`RepoEntry`、`RepoBadgeSummary`、`RepoOperationState` 数据结构及配置目录路径辅助方法
- [x] 3.2 编写 JSON 序列化/反序列化往返单元测试，验证所有字段无损保留且不引入任何 UI 依赖

## 4. 统一 Git CLI 执行器（simplegit-core::cli）

- [x] 4.1 设计并实现 `CliRunner` 核心结构、错误类型 `CliError`、`CommandMode`（`Read` / `Write`）与 `CommandRecord` 审计日志记录（支持内存环形缓冲或事件订阅）
- [x] 4.2 实现统一命令构造逻辑：自动前置 `-c core.quotepath=false -c i18n.logOutputEncoding=utf-8 -c color.ui=never`、`GIT_TERMINAL_PROMPT=0`、调用 `PlatformServices::configure_background_command`，并对 `Read` 命令自动附加 `--no-optional-locks`
- [x] 4.3 实现按规范化仓库路径隔离的每仓库 FIFO 写锁队列、流式 stdout/stderr 采集以及基于取消令牌的子进程终止机制
- [x] 4.4 编写基于真实临时 Git 仓库的集成测试：验证中文文件名与 UTF-8 提交信息无八进制转义、非零退出码错误封装、同仓库并发 `Write` 命令无 `index.lock` 冲突、`CommandRecord` 记录完整性以及运行中命令取消

## 5. gix 只读引擎原型（simplegit-core::gix_repo）

- [x] 5.1 在 `simplegit-core` 中引入裁剪后（禁用网络传输特性）的 `gix` 依赖，实现 `GixRepo`（持有 `gix::ThreadSafeRepository`）与 `RepoError`
- [x] 5.2 实现 `GixRepo::discover`（支持从子目录发现标准仓库与 Git worktree，非仓库路径返回 `RepoError::NotARepository`）
- [x] 5.3 实现 `head_info`（覆盖常规分支、detached HEAD 与空仓库 unborn HEAD）及 `list_refs`（本地分支、远端追踪分支、Tag）
- [x] 5.4 实现分页 `revwalk_page`（返回 `CommitSummary` 批次与下一页状态，含 merge 提交多父节点）与 `get_commit` 单提交完整详情查询
- [x] 5.5 编写基于真实临时仓库（含空仓库、多分支合并历史、Tag、worktree）的集成测试，并增加分页遍历耗时基线测试

## 6. GPUI + gpui-component Windows 11 验证壳（simplegit-ui & simplegit-app）

- [x] 6.1 在 `simplegit-ui` 中建立 `ui_kit` 适配薄层，初始化 `gpui-component` 主题系统（Light / Dark 运行时切换）与 Windows 中英/等宽字体配置
- [x] 6.2 实现 `simplegit-app` 入口早分发逻辑：检测到 `--git-editor-ipc` 时跳过 GPUI 初始化直接输出 M3 占位提示并以非零码退出；否则解析可选仓库路径参数并启动主窗口
- [x] 6.3 实现主验证壳界面：支持多标签页新建/切换/关闭并保留每 Tab 独立输入与仓库状态、支持触发“新窗口”并验证副窗口关闭不影响主窗口
- [x] 6.4 实现 UI 冒烟与端到端联调区：提供中文 IME 测试输入框、中英+等宽 SHA 混排展示区、仓库路径输入与加载按钮，异步调用 `GixRepo`（展示 HEAD/分支与首批提交摘要）与 `CliRunner`（执行 `git status --porcelain=v2` 并展示 `CommandRecord` 日志）

## 7. 全量校验与 M0 冒烟验证

- [x] 7.1 运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets`、`cargo test --workspace` 并验证无报错、无警告
- [x] 7.2 通过 `cargo tree` 校验 `simplegit-platform`、`simplegit-core`、`simplegit-workspace` 零 `gpui` / `gpui-component` 依赖
- [x] 7.3 实测 `simplegit.exe --git-editor-ipc` 无 GUI 快速退出，并在 Windows 11 上启动 `simplegit.exe` 完成 DX11 渲染、深浅主题、多标签/多窗口、HiDPI 字体、中文 IME 与真实本地仓库加载验证，将实测结论（含锁定版本与已知注意项）记录至 `docs/m0-spike-notes.md`
