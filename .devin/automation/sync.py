#!/usr/bin/env python3
"""创建或更新 pikna 的 Devin Automation。

dry-run 不需要凭证；真正写入时优先用 DEVIN_API_KEY，未设置则读取本机 devin auth login 保存的凭证。
"""

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

try:
    import tomllib
except ImportError:  # Python 3.10 及更早版本没有 tomllib
    tomllib = None

AUTOMATION_NAME = "pikna ready issue queue"
API_BASE = "https://api.devin.ai"
ROOT = Path(__file__).resolve().parents[2]
PREFLIGHT_PATH = ROOT / ".devin" / "automation" / "preflight.py"
PROMPT_PATH = ROOT / ".devin" / "automation" / "session-prompt.txt"
RRULE = "FREQ=HOURLY;INTERVAL=1"
REPO_FULL_NAME = "wenmin92/pikna"
REPO_MENTION = f"@{REPO_FULL_NAME}"
NET_POLICY_HOSTS = [
    "git-manager.devin.ai",
    "api.github.com",
    "github.com",
    "crates.io",
    "index.crates.io",
    "static.crates.io",
    "sh.rustup.rs",
    "static.rust-lang.org",
    "pypi.org",
    "files.pythonhosted.org",
]


def read_text(path):
    return path.read_text(encoding="utf-8")


def load_api_token():
    if os.environ.get("DEVIN_API_KEY"):
        return os.environ["DEVIN_API_KEY"]
    if tomllib is None:
        return None

    candidates = []
    if os.environ.get("DEVIN_CREDENTIALS"):
        candidates.append(Path(os.environ["DEVIN_CREDENTIALS"]))
    if os.environ.get("APPDATA"):
        candidates.append(Path(os.environ["APPDATA"]) / "devin" / "credentials.toml")
    candidates.append(Path.home() / ".config" / "devin" / "credentials.toml")

    for path in candidates:
        try:
            with path.open("rb") as file:
                data = tomllib.load(file)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        token = data.get("windsurf_api_key")
        if token:
            return token
    return None


def validate_prompt(prompt):
    pattern = rf"(?m)(?:^|\s){re.escape(REPO_MENTION)}(?:\s|$)"
    if not re.search(pattern, prompt):
        raise RuntimeError(f"session-prompt.txt 必须包含独立的仓库 mention（前后是空白）：{REPO_MENTION}")


def build_payload(enabled=None, run_as="creator", acu_limit=50, platform=None):
    preflight_source = read_text(PREFLIGHT_PATH)
    prompt = read_text(PROMPT_PATH)
    validate_prompt(prompt)

    payload = {
        "name": AUTOMATION_NAME,
        "run_as": {"type": run_as},
        "metadata": {
            "repository": REPO_FULL_NAME,
            "managed-by": ".devin/automation/sync.py",
            "tracking-issue": "59",
        },
        "triggers": [
            {
                "event_type": "schedule:recurring",
                "conditions": {
                    "any": [
                        {
                            "all": [
                                {
                                    "field": "rrule",
                                    "operator": "recurrence",
                                    "value": RRULE,
                                }
                            ]
                        }
                    ]
                },
            }
        ],
        "script_check": {
            "runtime": "python",
            "source": preflight_source,
            "timeout_seconds": 60,
        },
        "actions": [
            {
                "type": "start_session",
                "prompt": prompt,
                "session": {
                    "tags": ["pikna-auto-queue"],
                },
            }
        ],
        "session_settings": {
            "net_policy": {
                "allow": [{"hostname": hostname} for hostname in NET_POLICY_HOSTS],
            },
        },
        "concurrency": {
            "max_concurrent_runs": 1,
            "max_queue_depth": 10,
        },
        "limits": {
            "invocations": {
                "max_per_window": 10,
                "window_seconds": 3600,
            },
            "max_acu_limit": acu_limit,
        },
    }

    if enabled is not None:
        payload["enabled"] = enabled

    if platform:
        payload["actions"][0]["session"]["platform"] = platform

    return payload


def api_request(method, url, token, body=None):
    data = None
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "application/json",
        "User-Agent": "pikna-devin-automation-sync",
    }
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"

    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            if response.status == 204:
                return {}
            return json.load(response)
    except urllib.error.HTTPError as error:
        detail = error.read().decode("utf-8", errors="replace")
        if len(detail) > 2000:
            detail = detail[:2000] + "..."
        raise RuntimeError(f"{method} {url} 失败：HTTP {error.code}: {detail}") from error
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as error:
        raise RuntimeError(f"{method} {url} 失败：{error}") from error


def discover_org_id(api_base, token):
    response = api_request("GET", f"{api_base}/v3/self", token)
    return response.get("org_id")


def list_automations(api_base, org_id, token):
    items = []
    after = None
    for _ in range(20):
        query = ""
        if after:
            query = "?" + urllib.parse.urlencode({"after": after})
        response = api_request(
            "GET",
            f"{api_base}/v3/organizations/{urllib.parse.quote(org_id, safe='')}/automations{query}",
            token,
        )
        items.extend(response.get("items") or [])
        if not response.get("has_next_page"):
            break
        after = response.get("end_cursor")
        if not after:
            break
    return items


def find_automation(api_base, org_id, token):
    for automation in list_automations(api_base, org_id, token):
        if automation.get("name") == AUTOMATION_NAME:
            return automation
    return None


def derived_repos(response):
    actions = response.get("actions") or []
    if not actions:
        return []
    session = actions[0].get("session") or {}
    return session.get("repos") or []


def apply_payload(api_base, org_id, token, payload, existing):
    encoded_org = urllib.parse.quote(org_id, safe="")
    if existing:
        automation_id = existing.get("automation_id") or existing.get("id")
        if not automation_id:
            raise RuntimeError(f"找到同名 automation，但响应里没有 automation_id：{existing}")
        updated = api_request(
            "PATCH",
            f"{api_base}/v3/organizations/{encoded_org}/automations/{urllib.parse.quote(str(automation_id), safe='')}",
            token,
            payload,
        )
        return "updated", updated

    created = api_request(
        "POST",
        f"{api_base}/v3/organizations/{encoded_org}/automations",
        token,
        payload,
    )
    return "created", created


def parse_args():
    parser = argparse.ArgumentParser(description="创建或更新 pikna 的 Devin Automation")
    parser.add_argument("--apply", action="store_true", help="真正调用 Devin API；默认只打印 payload")
    parser.add_argument("--org-id", default=os.environ.get("DEVIN_ORG_ID"), help="Devin organization id；也可用 DEVIN_ORG_ID")
    parser.add_argument("--api-base", default=API_BASE, help=argparse.SUPPRESS)
    parser.add_argument("--run-as", choices=("organization", "creator"), default="creator", help="automation session 的运行身份；当前个人 org 用 creator")
    parser.add_argument("--acu-limit", type=int, default=50, help="单个 session 的 ACU 上限（1-1000）")
    parser.add_argument("--platform", default=None, help="可选：指定 cloud session 的 VM platform")

    enabled_group = parser.add_mutually_exclusive_group()
    enabled_group.add_argument("--enable", dest="enabled", action="store_true", help="创建/更新后启用")
    enabled_group.add_argument("--disable", dest="enabled", action="store_false", help="创建/更新后禁用")
    parser.set_defaults(enabled=None)
    return parser.parse_args()


def main():
    args = parse_args()
    if not 1 <= args.acu_limit <= 1000:
        raise SystemExit("--acu-limit 必须在 1 到 1000 之间")

    if not args.apply:
        enabled_for_dry_run = args.enabled if args.enabled is not None else False
        payload = build_payload(
            enabled=enabled_for_dry_run,
            run_as=args.run_as,
            acu_limit=args.acu_limit,
            platform=args.platform,
        )
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        print("\n dry-run：未调用 Devin API。加 --apply 才会创建或更新；加 --enable 才会启用。", file=sys.stderr)
        return 0

    token = load_api_token()
    if not token:
        raise SystemExit("缺少可用凭证；请设置 DEVIN_API_KEY，或先运行 devin auth login")
    org_id = args.org_id or discover_org_id(args.api_base, token)
    if not org_id:
        raise SystemExit("缺少 DEVIN_ORG_ID，且无法从 /v3/self 推断；请传 --org-id")

    existing = find_automation(args.api_base, org_id, token)
    if existing and args.enabled is None:
        # 更新时省略 enabled，避免误把已有 automation 关掉。
        enabled = None
    else:
        # 新建时默认禁用，必须显式传 --enable 才会启动。
        enabled = args.enabled if args.enabled is not None else False
    payload = build_payload(
        enabled=enabled,
        run_as=args.run_as,
        acu_limit=args.acu_limit,
        platform=args.platform,
    )

    action, response = apply_payload(args.api_base, org_id, token, payload, existing)
    automation_id = response.get("automation_id") or response.get("id")
    enabled = response.get("enabled")
    repo_attached = REPO_FULL_NAME in derived_repos(response)
    print(json.dumps({"result": action, "automation_id": automation_id, "enabled": enabled, "repo_attached": repo_attached}, ensure_ascii=False, indent=2))
    if not repo_attached:
        print(f"警告：API 没有从 prompt 派生出 {REPO_FULL_NAME}；session 可能不会挂载仓库。", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except RuntimeError as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
