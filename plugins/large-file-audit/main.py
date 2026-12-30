#!/usr/bin/env python3
"""Official Corallum plugin: audit large files in HEAD against LFS patterns."""

from __future__ import annotations

import fnmatch
import json
import os
import subprocess
import sys

THRESHOLD_BYTES = 5 * 1024 * 1024


def read_lfs_patterns(repo: str) -> list[str]:
    patterns: list[str] = []
    attr_path = os.path.join(repo, ".gitattributes")
    if not os.path.isfile(attr_path):
        return patterns
    try:
        with open(attr_path, "r", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                stripped = line.strip()
                if not stripped or stripped.startswith("#"):
                    continue
                if "filter=lfs" in stripped:
                    parts = stripped.split()
                    if parts:
                        patterns.append(parts[0])
    except Exception:
        pass
    return patterns


def scan_head_blobs(repo: str) -> list[tuple[int, str]]:
    if not repo:
        return []
    try:
        proc = subprocess.run(
            ["git", "-C", repo, "ls-tree", "-r", "-l", "HEAD"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=10,
        )
        if proc.returncode != 0:
            return []
        large: list[tuple[int, str]] = []
        for line in proc.stdout.splitlines():
            meta, sep, path = line.partition("\t")
            if not sep:
                continue
            parts = meta.split()
            if len(parts) < 4 or parts[1] != "blob" or parts[3] == "-":
                continue
            try:
                size = int(parts[3])
            except ValueError:
                continue
            if size >= THRESHOLD_BYTES:
                large.append((size, path))
        large.sort(reverse=True)
        return large
    except Exception:
        return []


def main() -> int:
    raw = sys.stdin.read().lstrip("\ufeff")
    req = json.loads(raw) if raw.strip() else {}
    req_id = req.get("id", 1)
    params = req.get("params") or {}
    ctx = params.get("context") or {}
    repo = ctx.get("repo_path") or ""

    patterns = read_lfs_patterns(repo)
    large = scan_head_blobs(repo)
    lines = [
        "# 大文件 / LFS 审计报告",
        "",
        f"- 仓库：`{repo}`",
        f"- 阈值：>= {THRESHOLD_BYTES // (1024 * 1024)} MiB",
        f"- `.gitattributes` LFS 规则数：{len(patterns)}",
        f"- 命中大文件数：{len(large)}",
        "",
    ]
    if large:
        lines.append("## 大文件清单")
        lines.append("")
        for size, path in large[:50]:
            mb = size / (1024 * 1024)
            tracked = any(fnmatch.fnmatch(path, pat) or fnmatch.fnmatch(os.path.basename(path), pat) for pat in patterns)
            tag = "LFS" if tracked else "未追踪"
            lines.append(f"- `{path}` — {mb:.2f} MiB [{tag}]")
    else:
        lines.append("当前 HEAD 中未发现超过 5 MiB 的大文件。")

    md = "\n".join(lines)
    result = {
        "message": md,
        "logs": [f"large_files={len(large)} lfs_patterns={len(patterns)}"],
        "effects": [
            {
                "type": "show_markdown_dialog",
                "title": "大文件 / LFS 审计报告",
                "markdown": md,
            }
        ],
    }
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}, ensure_ascii=False))
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
