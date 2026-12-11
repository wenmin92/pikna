#!/usr/bin/env python3
"""Devin Automation 的 Preflight 脚本：把带 devin-ready 的 issue 变成串行队列项。"""

import html
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

REPO = "wenmin92/pikna"
READY_LABEL = "devin-ready"
RUNNING_LABEL = "devin-running"
BLOCKING_LABELS = {"needs-decision", "devin-blocked"}
TRUSTED_AUTHOR_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
TRUSTED_AUTHOR_LOGINS = {"wenmin92"}
MAX_ITEMS_PER_RUN = 5
MAX_ATTEMPTS_PER_ISSUE = 2
ITEM_ID_PREFIX = "pikna-issue-"


def read_json_file(env_name, default):
    path = os.environ.get(env_name)
    if not path:
        return default
    try:
        with open(path, encoding="utf-8") as file:
            return json.load(file)
    except (OSError, json.JSONDecodeError):
        return default


def write_json_file(env_name, value):
    path = os.environ.get(env_name)
    if not path:
        raise RuntimeError(f"缺少环境变量 {env_name}")
    with open(path, "w", encoding="utf-8") as file:
        json.dump(value, file, ensure_ascii=False)


def github_api_headers():
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "pikna-devin-automation-preflight",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    token = os.environ.get("PIKNA_GITHUB_TOKEN") or os.environ.get("GITHUB_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"
    return headers


def fetch_ready_issues_api():
    query = urllib.parse.urlencode(
        {
            "state": "open",
            "labels": READY_LABEL,
            "per_page": 100,
        }
    )
    request = urllib.request.Request(
        f"https://api.github.com/repos/{REPO}/issues?{query}",
        headers=github_api_headers(),
    )
    with urllib.request.urlopen(request, timeout=20) as response:
        return json.load(response)


def html_issue_to_api_shape(issue):
    number = issue.get("number")
    if not isinstance(number, int):
        return None
    labels = []
    for label in issue.get("labels") or []:
        if isinstance(label, dict) and label.get("name"):
            labels.append({"name": label["name"]})
    return {
        "number": number,
        "title": issue.get("title") or "",
        "html_url": issue.get("permalink") or f"https://github.com/{REPO}/issues/{number}",
        "author": issue.get("author") or {},
        "labels": labels,
        "milestone": None,
    }


def fetch_ready_issues_html():
    collected = []
    page = 1
    total_pages = 1
    while page <= min(total_pages, 4):
        query = urllib.parse.urlencode(
            {
                "q": f"is:issue is:open label:{READY_LABEL}",
                "page": page,
            }
        )
        request = urllib.request.Request(
            f"https://github.com/{REPO}/issues?{query}",
            headers={
                "Accept": "text/html",
                "User-Agent": "pikna-devin-automation-preflight",
            },
        )
        with urllib.request.urlopen(request, timeout=20) as response:
            document = response.read().decode("utf-8", "replace")
        match = re.search(
            r'<script[^>]*data-target="react-app\.embeddedData"[^>]*>(.*?)</script>',
            document,
            re.DOTALL,
        )
        if not match:
            raise RuntimeError("GitHub HTML 队列页里没有嵌入的 issue 数据")
        data = json.loads(html.unescape(match.group(1)).strip())
        route = (data.get("payload") or {}).get("issuesIndexContentRoute") or {}
        page_info = route.get("pageInfo") or {}
        total_pages = int(page_info.get("totalPages") or 1)
        for result in route.get("results") or []:
            issue = (result or {}).get("issue") or {}
            if issue.get("state") != "REPO_ISSUE_STATE_OPEN":
                continue
            if issue.get("repoNameWithOwner") not in (None, "", REPO):
                continue
            shaped = html_issue_to_api_shape(issue)
            if shaped:
                collected.append(shaped)
        page += 1
    return collected


def fetch_ready_issues_with_source():
    try:
        return fetch_ready_issues_api(), "api"
    except (urllib.error.URLError, urllib.error.HTTPError, TimeoutError, json.JSONDecodeError) as api_error:
        try:
            return fetch_ready_issues_html(), "html-fallback"
        except Exception:
            raise api_error


def fetch_ready_issues():
    return fetch_ready_issues_with_source()[0]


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


def last_run_entries(last_run):
    if isinstance(last_run, list):
        return last_run
    if not isinstance(last_run, dict):
        return []
    for key in ("items", "runs", "results"):
        value = last_run.get(key)
        if isinstance(value, list):
            return value
    return []


def entry_item_key(entry):
    if not isinstance(entry, dict):
        return ""
    return str(entry.get("key") or entry.get("item_id") or entry.get("id") or "")


def issue_number_from_item_key(key):
    match = re.fullmatch(re.escape(ITEM_ID_PREFIX) + r"(\d+)(?:-g\d+)?", key)
    if not match:
        return None
    return int(match.group(1))


def update_queue_generations(state, issues):
    queue = state.setdefault("queue", {})
    ready_numbers = {
        issue.get("number")
        for issue in issues
        if isinstance(issue, dict) and isinstance(issue.get("number"), int)
    }
    ready_keys = {str(number) for number in ready_numbers}
    for key, entry in queue.items():
        if isinstance(entry, dict) and str(key) not in ready_keys:
            entry["ready_present"] = False
    generations = {}
    for number in ready_numbers:
        key = str(number)
        entry = queue.setdefault(key, {})
        if not isinstance(entry, dict):
            entry = {}
            queue[key] = entry
        if not entry.get("ready_present"):
            entry["generation"] = int(entry.get("generation", 0)) + 1
            entry["ready_present"] = True
        generations[number] = int(entry.get("generation", 1))
    return generations


def update_attempts_from_last_run(state, last_run):
    attempts = state.setdefault("attempts", {})
    counted_failures = state.setdefault("counted_failures", {})
    active_issue_numbers = set()
    failed_issue_numbers = set()

    for entry in last_run_entries(last_run):
        key = entry_item_key(entry)
        issue_number = issue_number_from_item_key(key)
        if issue_number is None or not isinstance(entry, dict):
            continue

        status = str(entry.get("status") or "").lower()
        issue_key = str(issue_number)
        if status in {"running", "pending", "queued", "dispatched"}:
            active_issue_numbers.add(issue_number)
            continue
        if status not in {"failed", "error", "errored", "cancelled", "canceled"}:
            continue

        failed_issue_numbers.add(issue_number)
        marker_parts = {
            name: entry.get(name)
            for name in ("session_id", "run_id", "finished_at", "updated_at", "status")
            if entry.get(name) is not None
        }
        marker = json.dumps(marker_parts, sort_keys=True, ensure_ascii=False)
        if counted_failures.get(issue_key) == marker:
            continue

        attempts[issue_key] = int(attempts.get(issue_key, 0)) + 1
        counted_failures[issue_key] = marker

    return active_issue_numbers, failed_issue_numbers


def eligible_issues(issues, active_issue_numbers, attempts, failed_issue_numbers=None):
    failed_issue_numbers = failed_issue_numbers or set()
    eligible = []
    for issue in issues:
        if not isinstance(issue, dict) or "pull_request" in issue:
            continue
        number = issue.get("number")
        if not isinstance(number, int):
            continue
        labels = label_names(issue)
        if READY_LABEL not in labels or labels & BLOCKING_LABELS:
            continue
        if RUNNING_LABEL in labels and number not in failed_issue_numbers:
            continue
        if not trusted_author(issue):
            continue
        if number in active_issue_numbers:
            continue
        if int(attempts.get(str(number), 0)) >= MAX_ATTEMPTS_PER_ISSUE:
            continue
        eligible.append(issue)
    return sorted(eligible, key=milestone_sort_key)


def make_item(issue, generation):
    number = issue["number"]
    title = str(issue.get("title") or "").strip()
    if len(title) > 120:
        title = title[:117] + "..."
    milestone = issue.get("milestone") or {}
    return {
        "id": f"{ITEM_ID_PREFIX}{number}-g{generation}",
        "title": f"#{number} {title}",
        "issue_number": number,
        "url": issue.get("html_url") or f"https://github.com/{REPO}/issues/{number}",
        "milestone": milestone.get("title"),
        "milestone_number": milestone.get("number"),
    }


def main():
    state = read_json_file("STATE_FILE", {})
    if not isinstance(state, dict):
        state = {}
    last_run = read_json_file("LAST_RUN_FILE", {})
    active_issue_numbers, failed_issue_numbers = update_attempts_from_last_run(state, last_run)
    attempts = state.setdefault("attempts", {})

    try:
        issues, queue_source = fetch_ready_issues_with_source()
    except (urllib.error.URLError, urllib.error.HTTPError, TimeoutError, json.JSONDecodeError) as error:
        write_json_file(
            "OUTPUT_FILE",
            {"items": [], "reason": f"读取 GitHub issue 队列失败：{error}"},
        )
        write_json_file("STATE_FILE", state)
        return 0

    generations = update_queue_generations(state, issues)
    ready = eligible_issues(issues, active_issue_numbers, attempts, failed_issue_numbers)
    items = [make_item(issue, generations.get(issue["number"], 1)) for issue in ready[:MAX_ITEMS_PER_RUN]]
    reason = f"找到 {len(ready)} 个可自动处理的 issue，本轮发射 {len(items)} 个（{queue_source}）"
    write_json_file("OUTPUT_FILE", {"items": items, "reason": reason})
    write_json_file("STATE_FILE", state)
    return 0


if __name__ == "__main__":
    sys.exit(main())
