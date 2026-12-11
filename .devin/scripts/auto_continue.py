#!/usr/bin/env python3
"""本地 Stop hook 的实验性自动续跑器。

默认什么也不做；先运行 --arm 后，Stop hook 才会在队列非空时阻止过早停止。
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

REPO = "wenmin92/pikna"
READY_LABEL = "devin-ready"
BLOCKING_LABELS = {"needs-decision", "devin-blocked", "devin-running"}
TRUSTED_AUTHOR_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
TRUSTED_AUTHOR_LOGINS = {"wenmin92"}
DEFAULT_MAX_BLOCKS = 3


def state_path():
    override = os.environ.get("PIKNA_AUTO_CONTINUE_STATE")
    if override:
        return Path(override)
    base = os.environ.get("LOCALAPPDATA")
    if not base:
        base = tempfile.gettempdir()
    return Path(base) / "pikna" / "devin-auto-continue.json"


def read_state():
    path = state_path()
    try:
        with path.open(encoding="utf-8") as file:
            state = json.load(file)
    except (OSError, json.JSONDecodeError):
        state = {}
    if not isinstance(state, dict):
        state = {}
    state.setdefault("sessions", {})
    return state


def write_state(state):
    path = state_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    with temporary.open("w", encoding="utf-8") as file:
        json.dump(state, file, ensure_ascii=False, indent=2)
    temporary.replace(path)


def label_names(issue):
    names = set()
    for label in issue.get("labels") or []:
        if isinstance(label, dict):
            name = label.get("name")
        else:
            name = str(label)
        if name:
            names.add(name)
    return names


def trusted_author(issue):
    association = str(issue.get("author_association") or "").upper()
    if association in TRUSTED_AUTHOR_ASSOCIATIONS:
        return True
    author = issue.get("author") or issue.get("user") or {}
    if isinstance(author, dict):
        return author.get("login") in TRUSTED_AUTHOR_LOGINS
    return False


def milestone_sort_key(issue):
    milestone = issue.get("milestone") or {}
    title = milestone.get("title") or ""
    match = re.search(r"(\d+)\.(\d+)\.(\d+)", title)
    if match:
        version = tuple(int(part) for part in match.groups())
        return (0, version, issue.get("number", 0))
    if milestone:
        return (1, milestone.get("number", 999999), issue.get("number", 0))
    return (2, 999999, issue.get("number", 0))


def filter_ready_issues(issues):
    ready = []
    for issue in issues:
        if not isinstance(issue, dict) or "pull_request" in issue:
            continue
        labels = label_names(issue)
        if READY_LABEL not in labels or labels & BLOCKING_LABELS:
            continue
        if not trusted_author(issue):
            continue
        ready.append(issue)
    return sorted(ready, key=milestone_sort_key)


def fetch_with_gh():
    if not shutil.which("gh"):
        return None
    command = [
        "gh",
        "issue",
        "list",
        "--repo",
        REPO,
        "--state",
        "open",
        "--label",
        READY_LABEL,
        "--limit",
        "100",
        "--json",
        "number,title,url,author,labels,milestone",
    ]
    result = subprocess.run(command, capture_output=True, text=True, timeout=20, check=False)
    if result.returncode != 0:
        return None
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError:
        return None


def fetch_with_public_api():
    query = urllib.parse.urlencode({"state": "open", "labels": READY_LABEL, "per_page": 100})
    request = urllib.request.Request(
        f"https://api.github.com/repos/{REPO}/issues?{query}",
        headers={
            "Accept": "application/vnd.github+json",
            "User-Agent": "pikna-devin-auto-continue",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    with urllib.request.urlopen(request, timeout=15) as response:
        return json.load(response)


def next_ready_issue():
    try:
        issues = fetch_with_gh()
        if issues is None:
            issues = fetch_with_public_api()
    except (OSError, subprocess.SubprocessError, urllib.error.URLError, urllib.error.HTTPError, TimeoutError, json.JSONDecodeError):
        return None
    ready = filter_ready_issues(issues)
    return ready[0] if ready else None


def arm(max_blocks):
    state = read_state()
    state["armed"] = True
    state["armed_at"] = datetime.now(timezone.utc).isoformat()
    state["max_blocks"] = max_blocks
    state["sessions"] = {}
    write_state(state)
    print(f"自动续跑已启用：每个 session 最多自动接续 {max_blocks} 次。状态文件：{state_path()}")


def disarm():
    state = read_state()
    state["armed"] = False
    write_state(state)
    print("自动续跑已停用")


def status():
    state = read_state()
    print(json.dumps({"state_file": str(state_path()), **state}, ensure_ascii=False, indent=2))


def hook_mode():
    try:
        payload = json.load(sys.stdin)
    except json.JSONDecodeError:
        payload = {}

    state = read_state()
    if not state.get("armed"):
        return 0

    session_id = str(payload.get("session_id") or "unknown")
    sessions = state.setdefault("sessions", {})
    session_state = sessions.setdefault(session_id, {"blocks": 0})
    max_blocks = int(state.get("max_blocks") or DEFAULT_MAX_BLOCKS)
    blocks = int(session_state.get("blocks") or 0)
    if blocks >= max_blocks:
        return 0

    issue = next_ready_issue()
    if not issue:
        return 0

    session_state["blocks"] = blocks + 1
    session_state["last_issue"] = issue.get("number")
    write_state(state)

    number = issue.get("number")
    title = str(issue.get("title") or "").strip()
    reason = (
        f"本地自动续跑队列里还有 issue #{number}：{title}。"
        "请不要现在停止；先按 AGENTS.md 与 .devin/skills/issue-tracking/SKILL.md 处理这一个问题。"
        "如果它带 needs-decision、需求不清、需要凭证/破坏性操作，或当前工作有未解决阻塞，"
        "就在 issue 里记录证据并标记阻塞，不要硬闯。"
        f"这是本 session 第 {blocks + 1}/{max_blocks} 次自动接续。"
    )
    print(json.dumps({"decision": "block", "reason": reason}, ensure_ascii=False))
    return 0


def parse_args():
    parser = argparse.ArgumentParser(description="pikna 本地 Devin Stop hook 自动续跑器")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--arm", action="store_true", help="启用自动续跑")
    group.add_argument("--disarm", action="store_true", help="停用自动续跑")
    group.add_argument("--status", action="store_true", help="查看状态")
    group.add_argument("--hook", action="store_true", help="Stop hook 调用模式")
    parser.add_argument("--max-blocks", type=int, default=DEFAULT_MAX_BLOCKS, help="每个 session 最多自动接续次数")
    return parser.parse_args()


def main():
    args = parse_args()
    if args.max_blocks < 1:
        raise SystemExit("--max-blocks 必须大于 0")
    if args.arm:
        arm(args.max_blocks)
    elif args.disarm:
        disarm()
    elif args.status:
        status()
    else:
        return hook_mode()
    return 0


if __name__ == "__main__":
    sys.exit(main())
