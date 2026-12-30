#!/usr/bin/env python3
"""Official Corallum plugin: validate branch naming conventions."""

from __future__ import annotations

import json
import re
import subprocess
import sys

ALLOWED_RE = re.compile(
    r"^(main|master|develop|(feature|fix|bugfix|hotfix|release|chore|docs|refactor)/[a-z0-9._-]+)$"
)


def list_branches(repo: str) -> list[str]:
    if not repo:
        return []
    try:
        proc = subprocess.run(
            ["git", "-C", repo, "for-each-ref", "--format=%(refname:short)", "refs/heads"],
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
    ctx = params.get("context") or {}

    repo = ctx.get("repo_path") or ""
    branch = ctx.get("branch") or ""
    event = ctx.get("event")

    if event == "branch_checked_out":
        if branch and not ALLOWED_RE.match(branch):
            result = {
                "message": f"[branch-lint] 分支 '{branch}' 不符合命名规范",
                "logs": [f"checked branch={branch} status=warn"],
                "effects": [
                    {
                        "type": "notify",
                        "message": f"分支 '{branch}' 不符合规范（建议 feature/*、fix/*、release/*、hotfix/*）",
                        "is_error": False,
                    }
                ],
            }
        else:
            result = {
                "message": f"[branch-lint] 分支 '{branch}' 命名合规",
                "logs": [f"checked branch={branch} status=ok"],
                "effects": [],
            }
    else:
        branches = list_branches(repo)
        invalid = [b for b in branches if not ALLOWED_RE.match(b)]
        lines = [
            "# 分支命名规范检查",
            "",
            f"- 仓库：`{repo}`",
            f"- 本地分支总数：{len(branches)}",
            f"- 不合规分支：{len(invalid)}",
            "",
            "推荐格式：`main`、`master`、`develop` 或 `feature/*`、`fix/*`、`hotfix/*`、`release/*`、`chore/*`、`docs/*`、`refactor/*`。",
            "",
        ]
        if invalid:
            lines.append("## 待规范分支")
            lines.append("")
            for b in invalid[:50]:
                lines.append(f"- `{b}`")
        else:
            lines.append("所有本地分支命名均符合规范。")
        md = "\n".join(lines)
        result = {
            "message": md,
            "logs": [f"scanned={len(branches)} invalid={len(invalid)}"],
            "effects": [
                {
                    "type": "show_markdown_dialog",
                    "title": "分支命名规范检查",
                    "markdown": md,
                }
            ],
        }

    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}, ensure_ascii=False))
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
