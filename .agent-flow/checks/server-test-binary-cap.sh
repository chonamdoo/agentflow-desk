#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-server-test-binary-cap}"

cd "$target"

cap_file=".agent-flow/checks/server-test-binary-cap.txt"
tests_dir="server-rs/crates/af-desk-server/tests"
cargo_toml="server-rs/crates/af-desk-server/Cargo.toml"

if [ ! -d "$tests_dir" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

if [ ! -f "$cap_file" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[{"ruleId":"%s","path":"%s","line":1,"fingerprint":"%s:missing-cap","message":"missing cap file %s while %s exists"}]}\n' \
    "$rule_id" "$cap_file" "$rule_id" "$cap_file" "$tests_dir"
  exit 0
fi

cap=$(tr -d ' \t\r\n' < "$cap_file")
case "$cap" in
  ''|*[!0-9]*)
    printf '{"schemaVersion":"af-arch-check/1","violations":[{"ruleId":"%s","path":"%s","line":1,"fingerprint":"%s:invalid-cap","message":"invalid numeric cap in %s"}]}\n' \
      "$rule_id" "$cap_file" "$rule_id" "$cap_file"
    exit 0
    ;;
esac

python3 -I - "$rule_id" "$tests_dir" "$cargo_toml" "$cap" <<'PY'
import json
import posixpath
import re
import sys
from pathlib import Path

rule_id, tests_dir, cargo_toml, cap = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]), int(sys.argv[4])

declared = []
autotests = True
table = ""
manifest = cargo_toml.read_text("utf-8", errors="ignore") if cargo_toml.is_file() else ""
for raw in manifest.splitlines():
    line = raw.strip()
    if line.startswith("["):
        table = line.split("#", 1)[0].strip()
        if table == "[[test]]":
            declared.append({})
        continue
    if table == "[package]" and re.match(r"autotests\s*=\s*false\b", line):
        autotests = False
    if table == "[[test]]":
        m = re.match(r"""(name|path)\s*=\s*["']([^"']+)["']""", line)
        if m:
            declared[-1][m.group(1)] = m.group(2)

names = {t["name"] for t in declared if "name" in t}
paths = {posixpath.normpath(t["path"]) for t in declared if "path" in t}
discovered = []
if autotests:
    discovered = [(f.stem, f) for f in tests_dir.glob("*.rs") if f.is_file()]
    discovered += [(f.parent.name, f) for f in tests_dir.glob("*/main.rs") if f.is_file()]
auto_count = sum(
    1
    for name, f in discovered
    if name not in names and f.relative_to(cargo_toml.parent).as_posix() not in paths
)
count = auto_count + len(declared)

violations = []
if count > cap:
    violations.append({
        "ruleId": rule_id,
        "path": tests_dir.as_posix(),
        "line": 1,
        "fingerprint": f"{rule_id}:cap-exceeded",
        "message": f"af-desk-server integration test binary count {count} (auto={auto_count}, cargo_test={len(declared)}) exceeds cap {cap}; add cases to an existing domain suite instead of creating a new test binary",
    })
print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
PY
