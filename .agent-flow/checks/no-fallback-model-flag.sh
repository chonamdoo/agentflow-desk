#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-no-fallback-model-flag}"

exec python3 -I - "$target" "$rule_id" <<'PY'
import json
import os
import re
import shutil
import subprocess
import sys

root, rule = sys.argv[1], sys.argv[2]
token_re = re.compile(r"(?<![A-Za-z0-9_-])(?:--)?fallback-model(?![A-Za-z0-9_])")
roots = (
    ("server-rs/crates", (".rs",)),
    ("experiments/desk-gpui/crates", (".rs",)),
    ("app/apps", (".ts", ".tsx")),
)
skip_dirs = {"node_modules", "target", "dist", ".build", ".next"}

candidates = []
rg_bin = shutil.which("rg")
if rg_bin:
    for rel_root, exts in roots:
        base = os.path.join(root, rel_root)
        if not os.path.isdir(base):
            continue
        cmd = [rg_bin, "-a", "-l", "-F", "--no-config", "--hidden", "--no-ignore"]
        for ext in exts:
            cmd.extend(["-g", "*" + ext])
        for sd in sorted(skip_dirs):
            cmd.extend(["-g", "!" + sd + "/**", "-g", "!**/" + sd + "/**"])
        cmd.extend(["--", "fallback-model", rel_root])
        res = subprocess.run(cmd, cwd=root, capture_output=True, text=True)
        if res.returncode not in (0, 1):
            sys.stderr.write(res.stderr)
            raise SystemExit(res.returncode)
        for line in res.stdout.splitlines():
            if line:
                rel = line.replace(os.sep, "/")
                candidates.append((rel, os.path.join(root, line)))
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames[:] = sorted(d for d in dirnames if d not in skip_dirs)
            for name in sorted(filenames):
                if not name.endswith(exts):
                    continue
                full = os.path.join(dirpath, name)
                if not os.path.islink(full):
                    continue
                try:
                    with open(full, "rb") as fh:
                        if b"fallback-model" not in fh.read():
                            continue
                except OSError:
                    continue
                rel = os.path.relpath(full, root).replace(os.sep, "/")
                candidates.append((rel, full))
else:
    for rel_root, exts in roots:
        base = os.path.join(root, rel_root)
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames[:] = sorted(d for d in dirnames if d not in skip_dirs)
            for name in sorted(filenames):
                if not name.endswith(exts):
                    continue
                full = os.path.join(dirpath, name)
                with open(full, "rb") as fh:
                    if b"fallback-model" not in fh.read():
                        continue
                rel = os.path.relpath(full, root).replace(os.sep, "/")
                candidates.append((rel, full))

violations = []
for rel, full in sorted(set(candidates)):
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
