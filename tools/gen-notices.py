#!/usr/bin/env python3
"""Third-party notices and license policy for the pikna binary.

    python tools/gen-notices.py [--target TRIPLE] [--output FILE]

Takes the crates that really end up in the binary (the normal-dependency closure of `pikna` for the
target: no build scripts, no dev-dependencies, nothing meant for other platforms) and

  * fails (exit status 1) if one of them is under a license that is not on the allow-list below, so a
    copyleft dependency cannot sneak in unnoticed;
  * writes the attribution file that has to travel with the binary (MIT, Apache-2.0 and BSD all ask for
    the copyright notice and the license text to be included with binary copies); it also says where the
    source of pikna itself can be had, which MPL-2.0 section 3.2(a) asks of anyone passing on the binary.

Default output: target/THIRD-PARTY-NOTICES.txt
"""
import argparse
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# SPDX identifiers that may be linked into a closed-source-compatible, redistributable binary.
ALLOWED = {
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "IJG",
    "ISC",
    "MIT",
    "MIT-0",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Unlicense",
    "Zlib",
}

# Files that carry a license or a notice the license asks us to pass on.
LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|unlicense|notice)([-_. ].*)?$", re.IGNORECASE)
# Crates that embed data files (fonts, color profiles, CMaps) keep the license of that data in a folder next to it,
# under names like `LICENSE_FOXIT` or `CGATS_LICENSE.txt`.
EMBEDDED_DATA_DIRS = ("assets",)
EMBEDDED_LICENSE_FILE = re.compile(r"licen[cs]e|copying|notice", re.IGNORECASE)

# Code that was ported into pikna's own source, so no Cargo package carries its notice. `only` keeps the entry
# to the targets whose triple contains it: the Windows-only UserChoice hash is not in the Linux or macOS binary.
PORTED = [
    {
        "name": "PS-SFTA",
        "url": "https://github.com/DanysysTeam/PS-SFTA",
        "only": "windows",
        "license": "MIT",
        "used_for": (
            "the checksum Windows keeps next to a default-app choice, which `pikna set-default` has to write "
            "(crates/pikna/src/platform/assoc/userchoice.rs is a Rust port of the hash function in SFTA.ps1 1.2.0)"
        ),
        "credits": (
            "Hash algorithm by LMongrain (PureBasic version); the way it works was written up by Christoph Kolbicz, "
            "https://kolbi.cz/blog/2017/10/25/setuserfta-userchoice-hash-defeated-set-file-type-associations-per-user/"
        ),
        "notice": "Copyright (c) 2022 Danysys. <danysys.com>",
    },
]

# SPDX's MIT text without the copyright line (each ported entry brings its own).
MIT_TEXT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def host_triple() -> str:
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(line.split(":", 1)[1].strip() for line in out.splitlines() if line.startswith("host:"))


def license_allowed(expr: str) -> bool:
    """Evaluates an SPDX expression: OR needs one allowed side, AND needs both, `X WITH exception` is X."""
    tokens = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    if not tokens:
        return False  # no declared license: cannot be verified
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def eat():
        nonlocal pos
        token = tokens[pos]
        pos += 1
        return token

    def atom():
        token = eat()
        if token == "(":
            value = either()
            if eat() != ")":
                raise ValueError(f"unbalanced parentheses in {expr!r}")
            return value
        value = token.rstrip("+") in ALLOWED
        if peek() == "WITH":
            eat()
            eat()
        return value

    def both():
        value = atom()
        while peek() == "AND":
            eat()
            value = atom() and value
        return value

    def either():
        value = both()
        while peek() == "OR":
            eat()
            value = both() or value
        return value

    return either()


def linked_packages(target: str) -> tuple:
    """(`pikna` itself, the packages other than our own workspace members in its normal-dependency closure)."""
    raw = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        capture_output=True,
        check=True,
        cwd=ROOT,
    ).stdout
    meta = json.loads(raw)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    workspace = set(meta["workspace_members"])

    root = next(p["id"] for p in meta["packages"] if p["name"] == "pikna")
    seen = set()
    stack = [root]
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    linked = sorted((packages[i] for i in seen - workspace), key=lambda p: (p["name"], p["version"]))
    return packages[root], linked


def license_texts(package: dict) -> list:
    """(file name, text) for every license / notice file of the package, including the ones that sit next to
    data the crate embeds (hayro carries PDFium's standard fonts and Adobe's CMaps under their own BSD notices)."""
    folder = Path(package["manifest_path"]).parent
    paths = {f for f in folder.iterdir() if f.is_file() and LICENSE_FILE.match(f.name)}
    declared = package.get("license_file")
    if declared and (folder / declared).is_file():
        paths.add(folder / declared)
    for sub in EMBEDDED_DATA_DIRS:
        data = folder / sub
        if data.is_dir():
            paths.update(f for f in data.iterdir() if f.is_file() and EMBEDDED_LICENSE_FILE.search(f.name))
    found = []
    for path in sorted(paths, key=lambda p: (p.parent != folder, p.name)):
        text = path.read_bytes().decode("utf-8", errors="replace")
        text = "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").split("\n")).strip()
        if text:
            found.append((path.name, text))
    return found


def render(target: str, root: dict, packages: list) -> tuple:
    groups = defaultdict(list)  # text -> [package label]
    missing = []
    for package in packages:
        label = f"{package['name']} {package['version']}"
        texts = license_texts(package)
        if not texts:
            missing.append(package)
        for _name, text in texts:
            groups[text].append(label)

    rule = "=" * 78
    thin = "-" * 78
    # MPL-2.0 section 3.2(a): whoever receives the executable must be told that the source is available and how to get it.
    source = root.get("repository") or "the project's source repository"
    out = [
        "pikna is free software under the Mozilla Public License 2.0 (the LICENSE file that comes with it).",
        f"Its source code is available at {source}",
        "",
        f"pikna bundles the following third-party software (build for {target}).",
        "",
        rule,
        "Packages",
        rule,
        "",
    ]
    for package in packages:
        license = package.get("license") or "see license file"
        out.append(f"{package['name']} {package['version']}  --  {license}")
        if package.get("repository"):
            out.append(f"    {package['repository']}")
    ported = [entry for entry in PORTED if entry["only"] in target]
    if ported:
        out += ["", rule, "Code ported into pikna", rule, ""]
        for entry in ported:
            out += [f"{entry['name']}  --  {entry['license']}", f"    {entry['url']}"]
            out += [f"    Used for: {entry['used_for']}", f"    Credits: {entry['credits']}"]
    out += ["", rule, "License texts", rule]
    for text, labels in sorted(groups.items(), key=lambda item: item[1]):
        out += ["", thin, "Used by: " + ", ".join(sorted(set(labels))), thin, "", text]
    for entry in ported:
        # every ported entry is under MIT: the text is shared, the copyright line is the entry's own
        assert entry["license"] == "MIT", entry["name"]
        out += ["", thin, f"Used by: {entry['name']} (ported code)", thin, "", entry["notice"], "", MIT_TEXT]
    if missing:
        out += ["", rule, "Packages that ship no license file (license as declared by the crate)", rule, ""]
        for package in missing:
            authors = ", ".join(package.get("authors") or []) or "unknown authors"
            out.append(f"{package['name']} {package['version']}  --  {package.get('license')}  --  {authors}")
    return "\n".join(out) + "\n", missing


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--target", default=None, help="target triple (default: the host)")
    parser.add_argument("--output", default=None, help="where to write the notices")
    args = parser.parse_args()

    target = args.target or host_triple()
    root, packages = linked_packages(target)

    refused = [p for p in packages if not license_allowed(p.get("license") or "")]
    for package in refused:
        print(
            f"error: {package['name']} {package['version']} is under `{package.get('license')}`, "
            "which is not on the allow-list in tools/gen-notices.py",
            file=sys.stderr,
        )

    text, missing = render(target, root, packages)
    output = Path(args.output) if args.output else ROOT / "target" / "THIRD-PARTY-NOTICES.txt"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(text.encode("utf-8"))

    for package in missing:
        print(f"warning: {package['name']} {package['version']} ships no license file", file=sys.stderr)
    print(f"{len(packages)} third-party crates for {target}; notices written to {output}")
    return 1 if refused else 0


if __name__ == "__main__":
    sys.exit(main())
