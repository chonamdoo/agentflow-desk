#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-no-fallback-model-flag}"

exec python3 -I - "$target" "$rule_id" <<'PY'
import json
import os
import re
import sys

root, rule = sys.argv[1], sys.argv[2]
token_re = re.compile(r"(?<![A-Za-z0-9_-])(?:--)?fallback-model(?![A-Za-z0-9_])")
roots = (
    ("server-rs/crates", (".rs",)),
    ("experiments/desk-gpui/crates", (".rs",)),
    ("app/apps", (".ts", ".tsx")),
)
skip_dirs = {"node_modules", "target", "dist", ".build", ".next"}

violations = []
for rel_root, exts in roots:
    base = os.path.join(root, rel_root)
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in skip_dirs)
        for name in sorted(filenames):
            if not name.endswith(exts):
                continue
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            with open(full, encoding="utf-8", errors="replace") as fh:
                for ln, line in enumerate(fh, 1):
                    if token_re.search(line):
                        violations.append((rel, ln))

violations.sort()
items = [
    {
        "ruleId": rule,
        "path": p,
        "line": ln,
        "fingerprint": p + ":" + str(ln),
        "message": "fallback-model flag token is forbidden",
    }
    for p, ln in violations
]
sys.stdout.write(json.dumps({"schemaVersion": "af-arch-check/1", "violations": items}, ensure_ascii=False, separators=(",", ":")) + "\n")
PY
