#!/usr/bin/env python3
"""Interactive declarative UI plugin: Conventional Commits template generator."""

import json
import sys


TYPES = ["feat", "fix", "perf", "refactor", "docs", "test", "chore"]


def build_commit_message(inputs: dict) -> str:
    kind = (inputs.get("kind") or "feat").strip() or "feat"
    scope = (inputs.get("scope") or "").strip()
    summary = (inputs.get("summary") or "").strip() or "describe your change"
    ticket = (inputs.get("ticket") or "").strip()
    body = (inputs.get("body") or "").strip()
    breaking = str(inputs.get("breaking") or "").lower() == "true"

    bang = "!" if breaking else ""
    header = f"{kind}({scope}){bang}: {summary}" if scope else f"{kind}{bang}: {summary}"

    parts = [header]
    if body:
        parts.append("")
        parts.append(body)
    if breaking:
        parts.append("")
        parts.append("BREAKING CHANGE: 请在此补充兼容性影响说明")
    if ticket:
        parts.append("")
        parts.append(f"Refs: {ticket}")
    return "\n".join(parts)


def build_ui(ctx: dict, inputs: dict, preview_text: str | None = None) -> dict:
    branch = ctx.get("branch") or "(detached/none)"
    repo_path = ctx.get("repo_path") or "(no repo)"

    children = [
        {
            "type": "h_stack",
            "gap": 8,
            "children": [
                {"type": "heading", "text": "Conventional Commits 模板", "level": 2},
                {"type": "badge", "label": "Declarative UI", "tone": "info"},
            ],
        },
        {
            "type": "key_value",
            "items": [
                {"label": "当前仓库", "value": repo_path, "tone": "muted"},
                {"label": "当前分支", "value": branch, "tone": "success"},
            ],
        },
        {"type": "divider"},
        {
            "type": "select",
            "id": "kind",
            "label": "提交类型 (Type)",
            "options": TYPES,
            "value": inputs.get("kind") or "feat",
        },
        {
            "type": "input",
            "id": "scope",
            "label": "模块 / 范围 (Scope，可选)",
            "placeholder": "例如：render、ui、graph",
            "value": inputs.get("scope") or "",
        },
        {
            "type": "input",
            "id": "ticket",
            "label": "关联单号 (可选)",
            "placeholder": "例如：#1234",
            "value": inputs.get("ticket") or "",
        },
        {
            "type": "input",
            "id": "summary",
            "label": "标题摘要 (Summary)",
            "placeholder": "简短描述本次改动做了什么",
            "value": inputs.get("summary") or "",
        },
        {
            "type": "textarea",
            "id": "body",
            "label": "详细说明 (Body，可选)",
            "placeholder": "补充动机、背景或验证方式",
            "value": inputs.get("body") or "",
            "rows": 3,
        },
        {
            "type": "checkbox",
            "id": "breaking",
            "label": "包含破坏性变更 (BREAKING CHANGE / !)",
            "checked": str(inputs.get("breaking") or "").lower() == "true",
        },
    ]

    if preview_text is not None:
        children.append({"type": "divider"})
        children.append({"type": "text", "text": "预览结果：", "tone": "muted"})
        children.append({"type": "code", "code": preview_text, "language": "text"})

    children.append({"type": "divider"})
    children.append(
        {
            "type": "h_stack",
            "gap": 8,
            "children": [
                {
                    "type": "button",
                    "label": "实时预览",
                    "action_id": "preview",
                    "variant": "outline",
                },
                {
                    "type": "button",
                    "label": "复制文本",
                    "action_id": "copy",
                    "variant": "outline",
                },
                {
                    "type": "button",
                    "label": "填入提交框",
                    "action_id": "apply",
                    "variant": "primary",
                },
            ],
        }
    )

    return {
        "title": "Commit Message 模板生成器",
        "width": 560,
        "root": {"type": "v_stack", "gap": 8, "children": children},
    }


def main() -> int:
    raw = sys.stdin.read().lstrip("\ufeff")
    req = json.loads(raw) if raw.strip() else {}
    req_id = req.get("id", 1)
    params = req.get("params") or {}
    ctx = params.get("context") or {}
    action_id = ctx.get("action_id")
    inputs = ctx.get("inputs") or {}

    if action_id == "preview":
        msg = build_commit_message(inputs)
        result = {
            "ui": build_ui(ctx, inputs, preview_text=msg),
        }
    elif action_id == "copy":
        msg = build_commit_message(inputs)
        result = {
            "notify": "已复制 Commit Message 到剪贴板",
            "effects": [
                {"type": "copy_to_clipboard", "text": msg},
            ],
            "ui": build_ui(ctx, inputs, preview_text=msg),
        }
    elif action_id == "apply":
        msg = build_commit_message(inputs)
        result = {
            "notify": "已回填 Commit Message 到提交框",
            "effects": [
                {"type": "set_commit_message", "message": msg},
                {"type": "close_dialog"},
            ],
        }
    else:
        result = {
            "ui": build_ui(ctx, inputs),
        }

    resp = {"jsonrpc": "2.0", "id": req_id, "result": result}
    sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
