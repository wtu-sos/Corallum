# Corallum Release 冒烟检查清单

每次发布（打 `v*` tag）前，使用 **Release 构建**（`cargo build --release --bin corallum`）执行以下检查，并对比 `%LOCALAPPDATA%\Corallum\cache\logs\perf.log`：

## 1. 构建与打包
- [ ] `cargo fmt --all -- --check` 通过
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` 通过
- [ ] `cargo test --workspace` 全量通过（含 `tests/edge_cases.rs`）
- [ ] `cargo build --release --bin corallum` 成功，产物可执行
- [ ] `installer/windows/package-portable.ps1` 产出 `.zip`、`SHA256SUMS.txt` 与 `latest.json`，SHA-256 与文件内容一致
- [ ] Windows 任务栏、标题栏、资源管理器 EXE 与顶栏均显示珊瑚礁图标

## 2. 启动与工作区
- [ ] 启动耗时（`perf.log` 中 `startup::app_init_to_window`）处于正常毫秒/秒级（不再记录整个进程存活时长）
- [ ] 切换 / 新建 / 导入 / 删除命名工作区时，顶部仓库标签页严格跟随工作区变化
- [ ] `NeoX` / `managed3rdparty` 等大仓打开时，无重复并发 `git status`（每个打开标签仅 1 次）

## 3. 核心高频路径
- [ ] 提交图首屏 200 条秒开，后台平滑补齐至 1,200 条，滚动到底续载正常
- [ ] 点击提交查看变更文件列表走 `gix` tree diff（`< 20ms`），点击新增/删除文件无冗余 `diff --raw` 扫描
- [ ] `Ctrl+F` 在提交图 / Reflog / 文件树下分别聚焦对应搜索框；输入 7–40 位 SHA 回车直达提交
- [ ] 分支右键 `Jump to Latest Commit` 自动显示并居中滚动到目标提交
- [ ] Stash 创建/应用/弹出、Fixup! + Autosquash、冲突解决与 `abort` 恢复正常
- [ ] `Ctrl+Z` 撤销上次提交/切分支/删分支（不抢占输入框内文字撤销）
- [ ] 词级 Diff 高亮在含中文字符行上无 panic；图片 Diff 并排/卷帘拖动丝滑、大图超限返回提示
- [ ] Reflog 默认隐藏 `reset: moving to HEAD`，时序连接线与单行精准高亮正常

## 4. 插件与更新
- [ ] `Ctrl+P` 触发插件命令并记录在命令日志面板
- [ ] 托管平台链接：GitHub/GitLab/Gitee remote 下提交/分支右键可跳转浏览器，本地路径 remote 自动隐藏
- [ ] 设置 → 检查更新能正确解析 Release 上的 `latest.json`
