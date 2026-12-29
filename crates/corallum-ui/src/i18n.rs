//! Lightweight built-in localization (`zh-CN` default and `en-US`).

use corallum_workspace::AppLanguage;

/// Look up a localized string for `key` in `lang`.
///
/// Falls back to `zh-CN` and finally the raw key so missing entries are easy
/// to spot during development.
pub fn t(lang: AppLanguage, key: &str) -> &'static str {
    match lang {
        AppLanguage::ZhCn => zh_cn(key).unwrap_or("…"),
        AppLanguage::EnUs => en_us(key).or_else(|| zh_cn(key)).unwrap_or("…"),
    }
}

fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "app.badge" => "M2 工作区",
        "common.cancel" => "取消",
        "common.ok" => "确定",
        "common.save" => "保存",
        "common.close" => "关闭",
        "common.delete" => "删除",
        "common.create" => "创建",
        "common.refresh" => "刷新",
        "header.repositories" => "仓库列表",
        "header.manager" => "仓库管理",
        "header.palette" => "命令面板 (Ctrl+P)",
        "header.settings" => "设置",
        "header.workspace_none" => "无工作区",
        "header.theme_to_light" => "切换到浅色主题",
        "header.theme_to_dark" => "切换到深色主题",
        "header.new_window" => "新窗口",
        "header.close_window" => "关闭窗口",
        "header.primary_window" => "主窗口",
        "header.secondary_window" => "副窗口",
        "header.open_repo" => "+ 打开仓库",
        "ws.panel_title" => "工作区仓库",
        "ws.search_placeholder" => "筛选仓库（名称/路径）…",
        "ws.ungrouped" => "未分组",
        "ws.missing" => "目录缺失",
        "ws.clone" => "克隆",
        "ws.pin" => "固定",
        "ws.unpin" => "取消固定",
        "ws.new_win" => "新窗",
        "ws.new_ws" => "+ 新建工作区",
        "ws.import" => "导入 .gitworkspace",
        "ws.export" => "导出 .gitworkspace",
        "ws.add_repo" => "+ 添加仓库",
        "ws.new_group" => "+ 新建分组",
        "ws.empty" => "当前没有仓库。可在“仓库管理”中打开或添加仓库。",
        "palette.placeholder" => "输入关键字搜索仓库、工作区、分支、命令或脚本…",
        "palette.empty" => "没有匹配的结果。",
        "palette.cat_repo" => "仓库",
        "palette.cat_ws" => "工作区",
        "palette.cat_branch" => "分支",
        "palette.cat_action" => "命令",
        "palette.cat_script" => "脚本",
        "settings.title" => "设置（语言 · 外部工具 · 自定义脚本）",
        "settings.language" => "界面语言",
        "settings.diff_tool" => "外部 Diff 工具",
        "settings.merge_tool" => "外部 Merge 工具",
        "settings.editor_tool" => "外部编辑器",
        "settings.scripts" => "自定义脚本",
        "settings.add_script" => "+ 添加脚本",
        "settings.detected" => "已探测到的本机工具",
        "tab.graph" => "提交图",
        "tab.changes" => "工作区变更",
        "tab.reflog" => "Reflog",
        "inspector.details" => "详情与 Diff",
        "inspector.history" => "文件历史",
        "inspector.blame" => "Blame",
        "inspector.tree" => "文件树",
        "op.continue" => "继续 (--continue)",
        "op.skip" => "跳过 (--skip)",
        "op.abort" => "中止 (--abort)",
        "conflict.external_merge" => "外部合并",
        "conflict.ours" => "采纳 Ours",
        "conflict.theirs" => "采纳 Theirs",
        "conflict.resolved" => "标记已解决",
        "log.title" => "命令日志",
        "log.errors_only" => "仅看错误",
        "log.show_all" => "显示全部",
        "log.clear" => "清空",
        "log.copy" => "复制",
        _ => return None,
    })
}

fn en_us(key: &str) -> Option<&'static str> {
    Some(match key {
        "app.badge" => "M2 Workspace",
        "common.cancel" => "Cancel",
        "common.ok" => "OK",
        "common.save" => "Save",
        "common.close" => "Close",
        "common.delete" => "Delete",
        "common.create" => "Create",
        "common.refresh" => "Refresh",
        "header.repositories" => "Repositories",
        "header.manager" => "Manager",
        "header.palette" => "Palette (Ctrl+P)",
        "header.settings" => "Settings",
        "header.workspace_none" => "No Workspace",
        "header.theme_to_light" => "Light Theme",
        "header.theme_to_dark" => "Dark Theme",
        "header.new_window" => "New Window",
        "header.close_window" => "Close Window",
        "header.primary_window" => "Primary",
        "header.secondary_window" => "Secondary",
        "header.open_repo" => "+ Open Repo",
        "ws.panel_title" => "Workspace Repos",
        "ws.search_placeholder" => "Filter repos (name/path)…",
        "ws.ungrouped" => "Ungrouped",
        "ws.missing" => "Missing",
        "ws.clone" => "Clone",
        "ws.pin" => "Pin",
        "ws.unpin" => "Unpin",
        "ws.new_win" => "Win",
        "ws.new_ws" => "+ New Workspace",
        "ws.import" => "Import .gitworkspace",
        "ws.export" => "Export .gitworkspace",
        "ws.add_repo" => "+ Add Repo",
        "ws.new_group" => "+ New Group",
        "ws.empty" => "No repositories yet. Open or add one from Repository Manager.",
        "palette.placeholder" => "Search repos, workspaces, branches, actions, or scripts…",
        "palette.empty" => "No matching items.",
        "palette.cat_repo" => "Repo",
        "palette.cat_ws" => "Workspace",
        "palette.cat_branch" => "Branch",
        "palette.cat_action" => "Action",
        "palette.cat_script" => "Script",
        "settings.title" => "Settings (Language · Tools · Scripts)",
        "settings.language" => "Language",
        "settings.diff_tool" => "External Diff Tool",
        "settings.merge_tool" => "External Merge Tool",
        "settings.editor_tool" => "External Editor",
        "settings.scripts" => "Custom Scripts",
        "settings.add_script" => "+ Add Script",
        "settings.detected" => "Detected Tools",
        "tab.graph" => "Graph",
        "tab.changes" => "Changes",
        "tab.reflog" => "Reflog",
        "inspector.details" => "Details & Diff",
        "inspector.history" => "File History",
        "inspector.blame" => "Blame",
        "inspector.tree" => "File Tree",
        "op.continue" => "Continue",
        "op.skip" => "Skip",
        "op.abort" => "Abort",
        "conflict.external_merge" => "Merge Tool",
        "conflict.ours" => "Accept Ours",
        "conflict.theirs" => "Accept Theirs",
        "conflict.resolved" => "Mark Resolved",
        "log.title" => "Command Log",
        "log.errors_only" => "Errors Only",
        "log.show_all" => "Show All",
        "log.clear" => "Clear",
        "log.copy" => "Copy",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_zh_cn_and_en_us_labels() {
        assert_eq!(t(AppLanguage::ZhCn, "header.manager"), "仓库管理");
        assert_eq!(t(AppLanguage::EnUs, "header.manager"), "Manager");
        assert_eq!(t(AppLanguage::ZhCn, "common.cancel"), "取消");
        assert_eq!(t(AppLanguage::EnUs, "common.cancel"), "Cancel");
    }
}
