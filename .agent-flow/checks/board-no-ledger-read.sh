#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-board-no-ledger-read}"

exec python3 -I - "$target" "$rule_id" <<'PY'
import json
import os
import re
import sys

root, rule = sys.argv[1], sys.argv[2]
token_re = re.compile(
    r"ledger\.jsonl|control\.jsonl|AGENT_FLOW_STATE_ROOT|\.agent-flow/state|projection\.db"
    r"|(?<![A-Za-z0-9_])(?:read_ledger|af_state_root)\s*\("
)

files = []
orch = os.path.join(root, "server-rs/crates/af-desk-server/src/orchestration")
for dirpath, dirnames, filenames in os.walk(orch):
    dirnames.sort()
    for name in sorted(filenames):
        if name.endswith(".rs"):
            files.append(os.path.join(dirpath, name))
for rel_file in (
    "server-rs/crates/af-desk-db/src/pm_swarm.rs",
    "server-rs/crates/af-desk-db-sessions/src/pm_swarm.rs",
):
    pm = os.path.join(root, rel_file)
    if os.path.isfile(pm):
        files.append(pm)
for rel_dir in (
    "server-rs/crates/af-desk-db/src/pm_swarm",
    "server-rs/crates/af-desk-db-sessions/src/pm_swarm",
):
    pm_dir = os.path.join(root, rel_dir)
    for dirpath, dirnames, filenames in os.walk(pm_dir):
        dirnames.sort()
        for name in sorted(filenames):
            if name.endswith(".rs"):
                files.append(os.path.join(dirpath, name))

violations = []
for full in files:
    rel = os.path.relpath(full, root).replace(os.sep, "/")
    with open(full, encoding="utf-8", errors="replace") as fh:
        for ln, line in enumerate(fh, 1):
            m = token_re.search(line)
            if m:
                violations.append((rel, ln, m.group(0).rstrip("( \t")))

violations.sort()
items = [
    {
        "ruleId": rule,
        "path": p,
        "line": ln,
        "fingerprint": p + ":" + str(ln),
        "message": "board layer reads the af ledger directly (" + tok + ")",
    }
    for p, ln, tok in violations
]
sys.stdout.write(json.dumps({"schemaVersion": "af-arch-check/1", "violations": items}, ensure_ascii=False, separators=(",", ":")) + "\n")
PY
