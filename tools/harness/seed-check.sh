#!/usr/bin/env bash
# Property check (harness spec S1, S2, S3, S8-real, S10, S11, S12) over real ledgers.
#
# For the coordinator: run it on private ledgers, e.g.
#   tools/harness/seed-check.sh /srv/.../runs/*/ledger.jsonl
# Arguments are ledger files (checked whatever their name) or directories
# (searched recursively for ledger.jsonl), optionally preceded by --run-id ID for
# explicit files. The run id is the ledger's parent directory name (for a file not
# called ledger.jsonl: the run of its first record). Output is one JSON line per
# ledger (index + run id, never the file path) plus a totals line with a "status"
# and contains NO ledger content (only seq, record kind, property id,
# Decision/Blocked reason names). Exit 0 only for status "ok"; 1 on violations;
# 2 for no ledgers (also: a directory argument with none) / unreadable ledger /
# unwalkable path / inconsistent ledger (envelope disagrees with payload); 3 if the cargo build of the tool failed.
# `--run-id ID` is global (the last one wins) and applies only to explicit files not
# named ledger.jsonl; it never overrides a directory binding.
#
# With no arguments it generates this repo's e2e seed ledgers by running a pytest
# subset into a kept scratch dir (HARNESS_SEED_DIR, default a mktemp dir), then
# checks them. The seed check runs even if pytest fails, but pytest's failure (or a
# strict XPASS) makes the script exit non-zero. Only pytest's summary counts are
# printed, reassembled from a strict parse (no tracebacks or other text: they may carry
# ledger payloads).
# HARNESS_DEBUG (env) makes the tool print debug lines (record kinds, seq, decision names):
# debug-only, never use it or share its output for results on private ledgers.
# Needs target/x86_64-unknown-linux-musl/release/af for the pytest path.
set -u
ORIG=$PWD
CDPATH= cd -- "$(dirname -- "$0" 2>/dev/null)/../.." >/dev/null 2>&1 || { echo "cd failed" >&2; exit 2; }
ROOT=$PWD
if ! cargo build -p af-cli --example harness_seeds -j 2 >/dev/null 2>&1; then
  echo "build failed" >&2
  exit 3
fi
EX=$ROOT/target/debug/examples/harness_seeds
if [ "$#" -gt 0 ]; then
  CDPATH= cd -- "$ORIG" >/dev/null 2>&1 || { echo "cd failed" >&2; exit 2; }
  if [ ! -x "$EX" ]; then
    echo "exec failed" >&2
    exit 3
  fi
  shopt -s execfail
  exec "$EX" "$@"
  echo "exec failed" >&2
  exit 3
fi
if [ -n "${HARNESS_SEED_DIR:-}" ]; then
  BASE=$HARNESS_SEED_DIR
else
  BASE=$(mktemp -d -t harness-seeds.XXXXXX 2>/dev/null) || {
    echo "seed dir unavailable" >&2
    exit 2
  }
fi
if ! mkdir -p -- "$BASE" 2>/dev/null; then
  echo "seed dir unavailable" >&2
  exit 2
fi
echo "seed dir set" >&2
out=$("${PYTEST:-pytest}" -q --tb=no -rN -p no:cacheprovider --basetemp "$BASE/pytest" \
  tests/test_parallel.py tests/test_fanout_revision.py tests/test_fanout_provider_error.py \
  tests/test_orchestrate.py tests/test_figure_out.py tests/test_spec_revision_fanout.py 2>&1)
prc=$?
# Reassemble only the count/status tokens of pytest's last line (never its other text).
last=$(printf '%s\n' "$out" | tail -n 1 | python3 -c '
import re, sys
line = sys.stdin.read().strip()
tok = r"[0-9]+ (?:passed|failed|errors?|xfailed|xpassed|skipped|deselected|warnings?)"
m = re.fullmatch(r"=*\s*((?:" + tok + r")(?:, (?:" + tok + r"))*) in ([0-9.]+)s(?: \([0-9:]+\))?\s*=*", line)
print(m.group(1) + " in " + m.group(2) + "s" if m else "<no pytest summary>")
')
printf 'pytest rc=%s: %s\n' "$prc" "$last" >&2
"$EX" "$BASE"
rc=$?
if [ "$rc" -eq 0 ] && [ "$prc" -ne 0 ]; then
  echo "pytest failed (rc=$prc): seed ledgers are clean but the suites are not" >&2
  rc=1
fi
exit "$rc"
