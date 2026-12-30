#!/usr/bin/env python3
"""Declarative UI theme & wallpaper switcher plugin for Corallum.

Features:
* 5 distinct visual presets (colors, light/dark mode, button corner radius,
  shadows, and generated abstract PNG wallpapers).
* Subscribes to `app_started` so every launch automatically rotates to a fresh
  style when `auto_rotate` is enabled (persisted in `state.json`).
* Interactive declarative UI dialog to pick a preset, randomize, toggle
  auto-rotate, or reset back to the default neutral theme.
"""

from __future__ import annotations

import json
import os
import random
import struct
import sys
import zlib
from pathlib import Path

PLUGIN_DIR = Path(__file__).resolve().parent
WALLPAPER_DIR = PLUGIN_DIR / "wallpapers"
STATE_FILE = PLUGIN_DIR / "state.json"

PRESETS = [
    {
        "key": "cyber",
        "label": "极夜赛博 (Cyber Neon)",
        "mode": "dark",
        "primary_color": "#A855F7",
        "background_color": "#0F1020",
        "foreground_color": "#F3F4F6",
        "border_color": "#2E2B4F",
        "sidebar_color": "#14152B",
        "radius_px": 10.0,
        "shadow": True,
        "wallpaper": "cyber.png",
        "background_opacity": 0.30,
        "desc": "深空蓝紫暗色 · 圆角 10px · 阴影 · 极光壁纸",
    },
    {
        "key": "matcha",
        "label": "森屿抹茶 (Forest Matcha)",
        "mode": "light",
        "primary_color": "#059669",
        "background_color": "#F5FAF7",
        "foreground_color": "#14261E",
        "border_color": "#C9DFD2",
        "sidebar_color": "#ECF6F0",
        "radius_px": 8.0,
        "shadow": False,
        "wallpaper": "matcha.png",
        "background_opacity": 0.24,
        "desc": "柔和翡翠浅色 · 圆角 8px · 扁平 · 晨雾森影",
    },
    {
        "key": "sunset",
        "label": "落日琥珀 (Sunset Amber)",
        "mode": "light",
        "primary_color": "#D97706",
        "background_color": "#FFF9F2",
        "foreground_color": "#2B1E12",
        "border_color": "#EAD5BC",
        "sidebar_color": "#FDF1E3",
        "radius_px": 14.0,
        "shadow": True,
        "wallpaper": "sunset.png",
        "background_opacity": 0.26,
        "desc": "暖光米白 · 大圆角 14px · 阴影 · 落日渐变",
    },
    {
        "key": "arctic",
        "label": "冰川锐利 (Arctic Sharp)",
        "mode": "light",
        "primary_color": "#0284C7",
        "background_color": "#F4F9FC",
        "foreground_color": "#0F1E2B",
        "border_color": "#C3D8E6",
        "sidebar_color": "#EBF4F9",
        "radius_px": 0.0,
        "shadow": False,
        "wallpaper": "arctic.png",
        "background_opacity": 0.24,
        "desc": "冷冽冰青 · 锐利直角 0px · 建筑网格",
    },
    {
        "key": "rose_dark",
        "label": "暗夜樱桃 (Cherry Night)",
        "mode": "dark",
        "primary_color": "#F43F5E",
        "background_color": "#160F14",
        "foreground_color": "#F8EEF2",
        "border_color": "#3A2431",
        "sidebar_color": "#1D131A",
        "radius_px": 12.0,
        "shadow": True,
        "wallpaper": "cherry.png",
        "background_opacity": 0.28,
        "desc": "暗黑酒红 · 圆角 12px · 阴影 · 柔光氛围",
    },
]


def _png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def _write_gradient_png(
    path: Path,
    c1: tuple[int, int, int],
    c2: tuple[int, int, int],
    accent: tuple[int, int, int],
    grid: bool = False,
    width: int = 320,
    height: int = 200,
) -> None:
    """Generate a smooth gradient + radial glow PNG using only Python stdlib."""
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type 0
        ty = y / max(height - 1, 1)
        for x in range(width):
            tx = x / max(width - 1, 1)
            t = 0.55 * tx + 0.45 * ty
            r = c1[0] + (c2[0] - c1[0]) * t
            g = c1[1] + (c2[1] - c1[1]) * t
            b = c1[2] + (c2[2] - c1[2]) * t

            # Soft radial accent glow in top-right quadrant.
            dx = (tx - 0.78) * 1.4
            dy = ty - 0.22
            glow = max(0.0, 1.0 - (dx * dx + dy * dy) * 2.1)
            glow = glow * glow * 0.55
            r = r + (accent[0] - r) * glow
            g = g + (accent[1] - g) * glow
            b = b + (accent[2] - b) * glow

            if grid and (x % 32 == 0 or y % 32 == 0):
                r = r * 0.88 + accent[0] * 0.12
                g = g * 0.88 + accent[1] * 0.12
                b = b * 0.88 + accent[2] * 0.12

            raw.extend((int(min(255, max(0, r))), int(min(255, max(0, g))), int(min(255, max(0, b)))))

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", zlib.compress(bytes(raw), level=6))
        + _png_chunk(b"IEND", b"")
    )
    path.write_bytes(png)


def ensure_wallpapers() -> None:
    WALLPAPER_DIR.mkdir(parents=True, exist_ok=True)
    specs = {
        "cyber.png": ((16, 18, 48), (45, 22, 82), (168, 85, 247), False),
        "matcha.png": ((230, 247, 237), (186, 228, 206), (5, 150, 105), False),
        "sunset.png": ((255, 242, 224), (252, 204, 156), (217, 119, 6), False),
        "arctic.png": ((228, 243, 252), (186, 222, 242), (2, 132, 199), True),
        "cherry.png": ((28, 14, 24), (66, 22, 44), (244, 63, 94), False),
    }
    for fname, (c1, c2, accent, grid) in specs.items():
        p = WALLPAPER_DIR / fname
        if not p.is_file():
            _write_gradient_png(p, c1, c2, accent, grid=grid)


def load_state() -> dict:
    if STATE_FILE.is_file():
        try:
            return json.loads(STATE_FILE.read_text("utf-8-sig"))
        except Exception:
            pass
    return {"auto_rotate": True, "current_key": PRESETS[0]["key"]}


def save_state(state: dict) -> None:
    STATE_FILE.write_text(json.dumps(state, ensure_ascii=False, indent=2), "utf-8")


def find_preset(label_or_key: str | None) -> dict:
    if label_or_key:
        for p in PRESETS:
            if p["key"] == label_or_key or p["label"] == label_or_key:
                return p
    return PRESETS[0]


def pick_different_preset(current_key: str | None) -> dict:
    candidates = [p for p in PRESETS if p["key"] != current_key] or PRESETS
    return random.choice(candidates)


def to_theme_style(preset: dict) -> dict:
    wp_path = str((WALLPAPER_DIR / preset["wallpaper"]).resolve())
    return {
        "name": preset["label"],
        "mode": preset["mode"],
        "primary_color": preset["primary_color"],
        "background_color": preset["background_color"],
        "foreground_color": preset["foreground_color"],
        "border_color": preset["border_color"],
        "sidebar_color": preset["sidebar_color"],
        "radius_px": preset["radius_px"],
        "shadow": preset["shadow"],
        "background_image": wp_path,
        "background_opacity": preset["background_opacity"],
    }


def build_ui(state: dict) -> dict:
    current = find_preset(state.get("current_key"))
    rows = [
        [p["label"], "深色" if p["mode"] == "dark" else "浅色", p["desc"]]
        for p in PRESETS
    ]
    return {
        "title": "主题与样式切换器",
        "width": 580,
        "root": {
            "type": "v_stack",
            "gap": 10,
            "children": [
                {
                    "type": "h_stack",
                    "gap": 8,
                    "children": [
                        {"type": "heading", "text": "动态 UI 样式插件", "level": 2},
                        {"type": "badge", "label": current["label"], "tone": "info"},
                    ],
                },
                {
                    "type": "text",
                    "text": "可实时切换配色、浅色/深色模式、按钮圆角/阴影以及背景壁纸。",
                    "tone": "muted",
                },
                {
                    "type": "table",
                    "columns": ["样式名称", "模式", "视觉特征"],
                    "rows": rows,
                },
                {"type": "divider"},
                {
                    "type": "select",
                    "id": "preset",
                    "label": "选择要应用的样式",
                    "options": [p["label"] for p in PRESETS],
                    "value": current["label"],
                },
                {
                    "type": "checkbox",
                    "id": "auto_rotate",
                    "label": "每次打开 Corallum 时自动随机切换样式与壁纸",
                    "checked": bool(state.get("auto_rotate", True)),
                },
                {"type": "divider"},
                {
                    "type": "h_stack",
                    "gap": 8,
                    "children": [
                        {
                            "type": "button",
                            "label": "随机换一套",
                            "action_id": "random",
                            "variant": "primary",
                        },
                        {
                            "type": "button",
                            "label": "应用所选样式",
                            "action_id": "apply",
                            "variant": "outline",
                        },
                        {
                            "type": "button",
                            "label": "恢复默认样式",
                            "action_id": "reset",
                            "variant": "ghost",
                        },
                    ],
                },
            ],
        },
    }


def main() -> int:
    ensure_wallpapers()
    state = load_state()

    raw = sys.stdin.read().lstrip("\ufeff")
    req = json.loads(raw) if raw.strip() else {}
    req_id = req.get("id", 1)
    params = req.get("params") or {}
    ctx = params.get("context") or {}
    event = ctx.get("event")
    action_id = ctx.get("action_id")
    inputs = ctx.get("inputs") or {}

    if "auto_rotate" in inputs:
        state["auto_rotate"] = str(inputs["auto_rotate"]).lower() == "true"

    if event == "app_started":
        if state.get("auto_rotate", True):
            chosen = pick_different_preset(state.get("current_key"))
            state["current_key"] = chosen["key"]
            save_state(state)
            result = {
                "notify": f"已自动切换样式：{chosen['label']}",
                "effects": [{"type": "apply_theme", "style": to_theme_style(chosen)}],
            }
        else:
            save_state(state)
            result = {}
    elif action_id == "random":
        chosen = pick_different_preset(state.get("current_key"))
        state["current_key"] = chosen["key"]
        save_state(state)
        result = {
            "notify": f"已切换样式：{chosen['label']}",
            "effects": [{"type": "apply_theme", "style": to_theme_style(chosen)}],
            "ui": build_ui(state),
        }
    elif action_id == "apply":
        chosen = find_preset(inputs.get("preset"))
        state["current_key"] = chosen["key"]
        save_state(state)
        result = {
            "notify": f"已应用样式：{chosen['label']}",
            "effects": [{"type": "apply_theme", "style": to_theme_style(chosen)}],
            "ui": build_ui(state),
        }
    elif action_id == "reset":
        state["auto_rotate"] = False
        save_state(state)
        result = {
            "notify": "已恢复默认样式（已关闭启动自动轮换）",
            "effects": [{"type": "reset_theme"}],
            "ui": build_ui(state),
        }
    else:
        save_state(state)
        result = {"ui": build_ui(state)}

    resp = {"jsonrpc": "2.0", "id": req_id, "result": result}
    sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
