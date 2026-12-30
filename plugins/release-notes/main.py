#!/usr/bin/env python3
"""Official sample plugin demonstrating Markdown dialogs, mount points, and events."""

from __future__ import annotations

import json
import subprocess
import sys


def git_log(repo: str, limit: int = 20) -> list[str]:
    if not repo:
        return []
    try:
        proc = subprocess.run(
            ["git", "-C", repo, "log", f"-n{limit}", "--pretty=format:%h %s (%an)"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=5,
        )
        if proc.returncode == 0:
            return [line.strip() for line in proc.stdout.splitlines() if line.strip()]
    except Exception:
        pass
    return []


def main() -> int:
    raw = sys.stdin.read().lstrip("\ufeff")
    req = json.loads(raw) if raw.strip() else {}
    req_id = req.get("id", 1)
    params = req.get("params") or {}
    command_id = params.get("command_id") or "report"
    ctx = params.get("context") or {}

    repo = ctx.get("repo_path") or ""
    branch = ctx.get("branch") or "(detached)"
    commit = ctx.get("selected_commit") or ""
    selected_file = ctx.get("selected_file") or ""
    event = ctx.get("event")

    if event == "repo_opened":
        warn = ""
        if branch not in ("main", "master", "(detached)") and "/" not in branch and "_" not in branch:
            warn = f"（分支名 `{branch}` 建议使用 feature/xxx 或 release/xxx 前缀）"
        result = {
            "notify": f"已加载仓库，当前分支：{branch}{warn}",
        }
    elif command_id == "file_info":
        md = "\n".join(
            [
                f"# 文件上下文报告",
                "",
                f"- **仓库**: `{repo}`",
                f"- **分支**: `{branch}`",
                f"- **文件**: `{selected_file or '(未选中)'}`",
                "",
                "---",
                "你可以将此插件替换为在 Rider / VS Code 中精确定位打开文件。",
            ]
        )
        result = {
            "effects": [
                {"type": "show_markdown_dialog", "title": "文件信息报告", "markdown": md}
            ]
        }
    else:
        lines = git_log(repo, limit=15)
        items = "\n".join(f"- {l}" for l in lines) if lines else "- （未能读取最近提交）"
        header = [
            f"# 变更报告 — {branch}",
            "",
        ]
        if commit:
            header.append(f"- **选中提交**: `{commit[:10]}`")
        header.extend(
            [
                f"- **仓库路径**: `{repo}`",
                "",
                "## 最近提交（Top 15）",
                "",
                items,
                "",
                "---",
                "点击底部 **复制 Markdown** 即可直接粘贴到周报或 Release Notes。",
            ]
        )
        result = {
            "effects": [
                {
                    "type": "show_markdown_dialog",
                    "title": f"Release Notes ({branch})",
                    "markdown": "\n".join(header),
                }
            ]
        }

    resp = {"jsonrpc": "2.0", "id": req_id, "result": result}
    sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
