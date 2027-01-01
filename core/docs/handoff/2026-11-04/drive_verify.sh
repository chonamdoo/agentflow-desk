#!/bin/sh
# No-model drive of one run to its first verify (handoff 2026-11-04):
# start → spec → plan → work → bind a session → trivial commit → handoff → verify.
#
#   sh drive_verify.sh <repo> <spec.md> [profile]
#
# <repo> is an installed leader (`af install` done, profile under
# .agent-flow/profiles/). Uses `af` on PATH (or $AF). Prints the run's
# handoff/verify/edge/blocked records. The bind step stands in for a host
# session: a handoff is accepted only from a session bound to the attempt.
set -eu
repo=$1; spec=$2; profile=${3:-lumi-app}
AF=${AF:-af}
cd "$repo"
for r in $(ls .git/agent-flow/runs 2>/dev/null); do "$AF" abort --run "$r" >/dev/null 2>&1 || true; done
start=$("$AF" start --composition core-stage1 --profile "$profile" --spec "$spec" 2>/dev/null | head -1)
run=$(printf '%s' "$start" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["run"])')
ws=$(printf '%s' "$start" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["ws"]["path"])')
echo "run=$run ws=$ws"
cd "$ws"
git add -f .agent-flow/spec.md && git -c user.name=w -c user.email=w@e commit -q -m spec
"$AF" continue --run "$run" >/dev/null 2>&1
echo '{"schema":1,"spec_rev":1,"tasks":[{"task_id":"t1","title":"smoke","criteria":["S1"],"write_scope":["**"]}]}' \
  | "$AF" plan submit - --run "$run" >/dev/null
out=$("$AF" continue --worktree "int-$run" 2>&1)
python3 -I - "$out" "$ws" "$run" > "$ws/../bind-$run.json" <<'PY'
import json, sys
out, ws, run = sys.argv[1:]
print(json.dumps({"session_id": "sess-smoke", "cwd": ws, "tool_name": "Bash", "hook_event_name": "PostToolUse",
                  "tool_use_id": "t1", "tool_input": {"command": f"af continue --worktree int-{run}"},
                  "tool_response": {"stdout": out + "\n", "stderr": "", "interrupted": False, "isImage": False}}))
PY
"$AF" hook bind-host-worktree --host claude < "$ws/../bind-$run.json" >/dev/null 2>&1
echo smoke >> SMOKE.md && git add SMOKE.md && git -c user.name=w -c user.email=w@e commit -q -m "smoke: trivial change"
ledger="$repo/.git/agent-flow/runs/$run/ledger.jsonl"
inv=$(python3 -I -c 'import json,sys; print([json.loads(l)["payload"]["invocation"] for l in open(sys.argv[1]) if json.loads(l)["type"]=="render.emitted"][-1])' "$ledger")
mkdir -p .agent-flow-scratch && printf '*\n' > .agent-flow-scratch/.gitignore
python3 -I -c 'import json,sys; print(json.dumps({"schema":1,"binding":{"invocation":sys.argv[1],"attempt":1,"spec_rev":1,"plan_rev":1,"sha":sys.argv[2]},"objective":"smoke: trivial change for the verify path","open_decisions":[]}))' \
  "$inv" "$(git rev-parse HEAD)" > .agent-flow-scratch/handoff.json
"$AF" continue --worktree "int-$run" || true
python3 -I - "$ledger" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    r = json.loads(line)
    if r["type"] in ("handoff.written", "evidence.verify", "run.blocked", "edge.taken"):
        p = r["payload"]
        print(r["seq"], r["type"], {k: p.get(k) for k in ("valid", "result", "reason", "class") if k in p})
PY
