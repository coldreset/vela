#!/usr/bin/env python3
"""Catch things that should not be in a public tree.

Rules, all of them narrow on purpose:

1. Credentials and machine-specific data: mailboxes, access tokens, host paths,
   device serial numbers.
2. Copy that argues about provenance instead of stating facts.

Run before committing (`python3 tools/privacy-lint.py`); CI runs it too.
A hit is always a real hit — fix the line, do not add an exception.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

RULES: list[tuple[str, str]] = [
    (
        "personal mailbox",
        r"[A-Za-z0-9._%+-]+@(?:gmail|qq|163|126|outlook|hotmail|icloud|yahoo)\.[A-Za-z]{2,}",
    ),
    ("access token", r"\bgh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}"),
    ("host path", r"\b[A-Za-z]:[\\/](?:Users|Documents|Desktop)[\\/]"),
    ("device serial", r"\badb\s+(?:-s\s+)?[0-9a-f]{8}\b|序列号\s*[:：]?\s*[0-9a-f]{8}\b"),
    ("provenance argument", r"(?:没有|并未|不)(?:引入|复制|参考|照搬)[^。\n]{0,16}(?:项目|代码|结构)"),
]

SKIP_DIRS = (".git", "target", ".adb-tmp", "assets/preview")


def tracked_files() -> list[str]:
    out = subprocess.run(
        ["git", "ls-files"], capture_output=True, check=True
    ).stdout.decode("utf-8")
    return [line for line in out.splitlines() if line]


def main() -> int:
    hits = 0
    for name in tracked_files():
        if any(name.startswith(d) for d in SKIP_DIRS):
            continue
        path = Path(name)
        if not path.is_file():
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        for label, pattern in RULES:
            for match in re.finditer(pattern, text):
                line_no = text.count("\n", 0, match.start()) + 1
                line = text.splitlines()[line_no - 1].strip()
                hits += 1
                print(f"{name}:{line_no}: {label}: {line[:120]}")
    if hits:
        print(f"\n{hits} finding(s). Fix them; do not add exceptions for new ones.")
        return 1
    print("privacy lint: clean")
    return 0


if __name__ == "__main__":
    sys.exit(main())
