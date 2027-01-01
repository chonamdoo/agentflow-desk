"""T6 M=4 — four integration workspaces created at once (design §19 T6, R13 r1 §6.1;
§32.x `feat/1b-multi` 6).

Four `af start` processes leave a barrier together (each waits for the same file, then
execs the installed binary). Every start succeeds with its own run, int ws path and branch;
the leader protected set is byte-identical (INV-3); the creation lock serialises them (no
start journal is left); `af status` lists the four runs and emits no binding line (D-M12).
The wall time of each start is measured; ``AF_T6_REPORT=<file>`` writes it as JSON (smoke —
no bound is asserted before the first measurement, R13 §6.1).

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path

import install_helpers as ih
import start_helpers as sh
import test_leader_protected_set as lp

M = 4
BARRIER = r'''#!/bin/sh
while [ ! -e "$AF_T6_GO" ]; do sleep 0.01; done
start=$(date +%s%N)
"$AF_T6_AF" start --composition core-stage1 > "$AF_T6_OUT.stdout" 2> "$AF_T6_OUT.stderr"
rc=$?
end=$(date +%s%N)
echo "$rc $start $end" > "$AF_T6_OUT.rc"
'''


def test_t6_four_concurrent_starts_get_unique_int_ws_and_leave_the_leader_clean(af_bin: Path, tmp_path: Path):
    """원장 #6·#153·#161 — 유지(중앙 ws 루트·유일 경로·생성 직렬화) — 설계 §19 T6·R13 r1 §6.1·§32.x `feat/1b-multi` 6: int ws M=4 동시 생성 + barrier — rc 0 ×4, run·경로·브랜치 서로 다름, worktree 4개 추가, leader 보호 집합 불변(INV-3), start journal 0, `status`는 4개 목록·binding 줄 0; 각 start wall time 측정(smoke)."""
    rp = sh.setup(af_bin, tmp_path)
    leader = lp.Leader(rp)
    before_wt = len(sh.worktree_list(rp))
    script = tmp_path / "barrier.sh"
    script.write_text(BARRIER)
    script.chmod(0o755)
    go = tmp_path / "go"
    procs = []
    for i in range(M):
        env = ih.env(rp.home, {"AF_T6_GO": str(go), "AF_T6_AF": str(rp.binary),
                               "AF_T6_OUT": str(tmp_path / f"start-{i}")})
        procs.append(subprocess.Popen([str(script)], cwd=rp.leader, env=env))
    time.sleep(0.3)
    go.write_text("go\n")
    for p in procs:
        assert p.wait(timeout=300) == 0
    bodies, walls = [], []
    for i in range(M):
        rc, start, end = (tmp_path / f"start-{i}.rc").read_text().split()
        out = (tmp_path / f"start-{i}.stdout").read_text()
        assert rc == "0", (out, (tmp_path / f"start-{i}.stderr").read_text())
        bodies.append(json.loads(out.splitlines()[0]))
        walls.append((int(end) - int(start)) / 1e9)
    runs = {b["run"] for b in bodies}
    paths = {b["ws"]["path"] for b in bodies}
    branches = {b["ws"]["branch"] for b in bodies}
    assert len(runs) == len(paths) == len(branches) == M
    assert len(sh.worktree_list(rp)) == before_wt + M
    assert lp._diff(leader.baseline, lp.protected_set(rp)) == []
    starts = rp.common / "agent-flow" / "starts"
    assert not starts.exists() or [p.name for p in starts.iterdir() if p.suffix == ".json"] == []
    status = sh.af(rp, "status")
    assert status.returncode == 0, status.stderr
    assert {r["run"] for r in json.loads(status.stdout.splitlines()[0])["runs"]} == runs
    assert not any(line.startswith(("status_json:", "next_command:")) for line in status.stdout.splitlines())
    walls.sort()
    report = {"m": M, "wall_s": walls, "p95_s": walls[min(len(walls) - 1, int(0.95 * len(walls)))],
              "max_s": walls[-1]}
    if os.environ.get("AF_T6_REPORT"):
        Path(os.environ["AF_T6_REPORT"]).write_text(json.dumps(report) + "\n")
