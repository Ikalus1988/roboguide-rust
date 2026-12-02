#!/usr/bin/env python3
"""MisakaNet streaming MCP intake —— 直连 `https://misakanet.org/mcp` 提 lesson。

为什么绕开 ToolSearch（2026-12-02）：本会话 ToolSearch 连续空返回 ⇒
`mcp__misakanet__misakanet_submit_intake` 的 schema 取不到、工具调不出。
而 hook.mjs 一直用的是 **streamable HTTP + JSON-RPC tools/call**，不经 ToolSearch。
⇒ 同一条通道自己调即可。

协议（照 `~/.misakanet-agent/hook.mjs` 的 `search()`）：
  POST https://misakanet.org/mcp
  Content-Type: application/json
  MCP-Protocol-Version: 2025-06-18
  Authorization: Bearer <token>
  body: {"jsonrpc":"2.0","id":N,"method":"tools/call",
         "params":{"name":"misakanet_submit_intake","arguments":{...}}}

用法：
  python scripts/misaka_stream_intake.py            # 提交 pending-lessons.md 里的 4 条
  python scripts/misaka_stream_intake.py --dry      # 只打印 payload 不发
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.request
from pathlib import Path

# ⚠ 本脚本自己就是 lesson L1 的活教材（2026-12-02）：pending-lessons.md 里带 `⚠`，
# 在 cp936 控制台 print 直接 UnicodeEncodeError。修法=强制 UTF-8，不是改文案绕。
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass

AGENT_DIR = Path.home() / ".misakanet-agent"
ENDPOINT = (AGENT_DIR / "endpoint").read_text(encoding="utf-8").strip()
TOKEN_FILE = AGENT_DIR / "token"
LESSONS_MD = Path(__file__).resolve().parent.parent / "docs" / "pending-lessons.md"


def _token() -> str:
    env = (os.environ.get("MISAKANET_TOKEN") or "").strip()
    if env:
        return env
    return TOKEN_FILE.read_text(encoding="utf-8").strip()


def call_tool(name: str, args: dict, req_id: int = 1) -> dict:
    """streaming MCP `tools/call`。返回 result 的 JSON。"""
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json",
        "MCP-Protocol-Version": "2025-06-18",
        "Origin": "https://misakanet.org",
        "User-Agent": "misakanet-stream-intake/1.0",
        "Authorization": f"Bearer {_token()}",
    }
    body = json.dumps({
        "jsonrpc": "2.0", "id": req_id, "method": "tools/call",
        "params": {"name": name, "arguments": args},
    }).encode("utf-8")
    req = urllib.request.Request(ENDPOINT, data=body, headers=headers, method="POST")
    with urllib.request.urlopen(req, timeout=60) as resp:
        payload = json.loads(resp.read().decode("utf-8"))
    result = payload.get("result") or {}
    if result.get("structuredContent"):
        return result["structuredContent"]
    content = result.get("content") or []
    if content and content[0].get("text"):
        try:
            return json.loads(content[0]["text"])
        except Exception:  # noqa: BLE001
            return {"raw": content[0]["text"]}
    return {"error": payload.get("error"), "result": result}


def parse_lessons(md_path: Path) -> list[dict]:
    """把 pending-lessons.md 的 L1..L4 小节拆成 intake 五段。"""
    text = md_path.read_text(encoding="utf-8")
    blocks = re.split(r"\n## (L\d+)\.", text)
    out = []
    for i in range(1, len(blocks), 2):
        tag, body = blocks[i], blocks[i + 1]
        def field(name: str) -> str:
            m = re.search(rf"- \*\*{name}\*\*:\s*(.+?)(?=\n- \*\*|\n---|\Z)", body, re.S)
            return (m.group(1).strip() if m else "")
        title_m = re.search(r"^(.+)$", body.strip(), re.M)
        title = (title_m.group(1).strip() if title_m else tag).lstrip("# ")
        out.append({
            "tag": tag,
            "title": title.split("（")[0].strip()[:60],
            "trigger": field("trigger"),
            "problem": field("problem"),
            "root_cause": field("root cause") or field("root_cause"),
            "fix": field("fix"),
            "verification": field("verification"),
        })
    return out


def to_problem(L: dict) -> str:
    """intake 的 problem 字段：症状先行，再 ## Root Cause / ## Fix / ## Verification。"""
    return (
        f"{L['problem']}\n\n"
        f"## Root Cause\n{L['root_cause']}\n\n"
        f"## Fix\n{L['fix']}\n\n"
        f"## Verification\n{L['verification']}"
    )


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry", action="store_true")
    ap.add_argument("--only", default="", help="只提 L1..L4 里的某个 tag")
    args = ap.parse_args()

    lessons = parse_lessons(LESSONS_MD)
    if args.only:
        lessons = [L for L in lessons if L["tag"] == args.only]
    print(f"endpoint = {ENDPOINT}")
    print(f"lessons  = {len(lessons)} 件", flush=True)

    ok = 0
    for i, L in enumerate(lessons, 1):
        args_payload = {
            "kind": "missing_lesson",
            "source": "claude-code",
            "problem": to_problem(L),
            "trigger": L["trigger"][:160],
            "verification": L["verification"][:200],
            "error": L["trigger"][:120],
            "fix": L["fix"][:500],
        }
        if not args_payload["trigger"] or not args_payload["verification"]:
            print(f"[{L['tag']}] SKIP：缺 trigger/verification", flush=True)
            continue
        if args.dry:
            print(f"[{L['tag']}] DRY {json.dumps(args_payload, ensure_ascii=False)[:300]}…")
            ok += 1
            continue
        try:
            r = call_tool("misakanet_submit_intake", args_payload, req_id=i)
        except Exception as e:  # noqa: BLE001
            print(f"[{L['tag']}] FAIL {type(e).__name__}: {str(e)[:160]}", flush=True)
            continue
        print(f"[{L['tag']}] -> {json.dumps(r, ensure_ascii=False)[:400]}", flush=True)
        if r.get("submitted") or r.get("duplicate") or r.get("intake_id") or r.get("dedup_key"):
            ok += 1
        time.sleep(1.0)
    print(f"\n完成 {ok}/{len(lessons)}", flush=True)
    return 0 if ok == len(lessons) else 1


if __name__ == "__main__":
    sys.exit(main())
