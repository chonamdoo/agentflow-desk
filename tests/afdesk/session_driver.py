"""Session-mode run driver for agentflow-desk (M0 SPEC S37, K8).

Advances a started run through spec -> plan -> work -> verify -> review ->
spec_check -> run.done using only normal session verbs (`af continue`,
`af plan submit`, `af status`, `af verify-done`), git commits, controller-
rendered prompt files, and handoff attestation inside the worktree.
Never invokes `af run-tasks` and never reads `ledger.jsonl` directly.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Mapping

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness  # noqa: E402

_RENDER_HEADER_RE = re.compile(
    r"run\s+(?P<run>\S+)\s+·\s+node\s+(?P<node>\S+)\s+\((?P<phase>[^)]+)\)\s+·\s+"
    r"invocation\s+(?P<inv>\S+)\s+·\s+spec rev\s+(?P<spec_rev>\d+)\s+·\s+"
    r"plan rev\s+(?P<plan_rev>\d+|-)\s+·\s+attempt\s+(?P<task>[^/]+)/(?P<attempt>\d+)"
)


def _git(cwd: Path, *args: str, commit_date: str | None = None) -> str:
    res = harness.run_git(cwd, *args, commit_date=commit_date)
    assert res.returncode == 0, f"git {args} in {cwd} failed: {res.stdout}{res.stderr}"
    return res.stdout.strip()


def _common_dir(repo_or_ws: Path) -> Path:
    raw = _git(repo_or_ws, "rev-parse", "--git-common-dir")
    p = Path(raw)
    return p if p.is_absolute() else (repo_or_ws / p).resolve()


def _resolve_af_bin(
    af_bin: Path | str | None,
    common: Path,
    merged_env: Mapping[str, str | None],
) -> Path:
    if af_bin is not None:
        return Path(af_bin)
    env_bin = merged_env.get("AF_BIN") or os.environ.get("AF_BIN")
    if env_bin:
        return Path(env_bin)
    kit_bin = common / "agent-flow" / "kit" / "bin" / "af"
    if kit_bin.is_file() and os.access(kit_bin, os.X_OK):
        return kit_bin
    return harness.default_af_bin()


def _query_status(
    af_cmd,
    run_id: str | None,
    cwd: Path,
) -> tuple[str, dict]:
    args = ["status", "--run", run_id] if run_id else ["status"]
    res = af_cmd(*args, cwd=cwd)
    assert res.returncode == 0, res.stdout + res.stderr
    report = harness.parse_report(res)
    runs = report.get("runs") or []
    if run_id:
        matches = [r for r in runs if r.get("run") == run_id]
        assert len(matches) == 1, f"expected run {run_id!r} in status output, got {runs!r}"
        return run_id, matches[0]
    assert len(runs) == 1, f"expected 1 run when --run is omitted, got {runs!r}"
    return runs[0]["run"], runs[0]


def _render_binding_metadata(common: Path, run_id: str) -> dict:
    """Parse `{invocation, attempt, spec_rev, plan_rev}` from the latest controller render prompt."""
    render_dir = common / "agent-flow" / "runs" / run_id / "render"
    if not render_dir.is_dir():
        return {"invocation": "", "attempt": 1, "spec_rev": 1, "plan_rev": None}
    candidates = [p for p in render_dir.glob("*.md") if "-review-" not in p.name]

    def sort_key(path: Path) -> tuple[int, int, str]:
        m = re.match(r"^i(\d+)-(\d+)\.md$", path.name)
        if m:
            return (int(m.group(1)), int(m.group(2)), path.name)
        return (0, 0, path.name)

    for rfile in reversed(sorted(candidates, key=sort_key)):
        text = rfile.read_text(encoding="utf-8", errors="replace")
        m = _RENDER_HEADER_RE.search(text)
        if m:
            prev = m.group("plan_rev")
            return {
                "invocation": m.group("inv"),
                "attempt": int(m.group("attempt")),
                "spec_rev": int(m.group("spec_rev")),
                "plan_rev": int(prev) if prev.isdigit() else None,
            }
    return {"invocation": "", "attempt": 1, "spec_rev": 1, "plan_rev": None}


def _handoff_doc(ws_path: Path, meta: dict) -> dict:
    sha = _git(ws_path, "rev-parse", "HEAD")
    return {
        "schema": 1,
        "binding": {
            "invocation": meta["invocation"],
            "attempt": meta["attempt"],
            "spec_rev": meta["spec_rev"],
            "plan_rev": meta["plan_rev"] if meta["plan_rev"] is not None else 1,
            "sha": sha,
        },
        "objective": "the work",
        "non_goals": [],
        "decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": None,
        "open_decisions": [],
    }


def drive_session(
    repo_or_ws: Path | str,
    *,
    run_id: str | None = None,
    af_bin: Path | str | None = None,
    mode: str = "done",
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    timeout: float = 120.0,
    commit_date: str = harness.DETERMINISTIC_COMMIT_DATE,
) -> dict:
    assert mode in ("done", "first-continue"), f"unsupported mode: {mode!r}"
    anchor = Path(repo_or_ws).resolve()
    common = _common_dir(anchor)
    merged_env = harness.inherited_test_env(env)
    resolved_bin = _resolve_af_bin(af_bin, common, merged_env)

    env_state = merged_env.get("AGENT_FLOW_STATE_ROOT")
    resolved_state = (
        Path(state_root)
        if state_root is not None
        else (
            Path(env_state)
            if env_state
            else (Path(os.environ["AGENT_FLOW_STATE_ROOT"]) if os.environ.get("AGENT_FLOW_STATE_ROOT") else None)
        )
    )
    env_home = merged_env.get("HOME")
    resolved_home = (
        Path(home)
        if home is not None
        else (
            Path(env_home)
            if env_home
            else (Path(os.environ["HOME"]) if os.environ.get("HOME") else None)
        )
    )

    def af_cmd(*args: str, cwd: Path) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            args,
            env=merged_env,
            cwd=cwd,
            timeout=timeout,
            binary=resolved_bin,
            state_root=resolved_state,
            home=resolved_home,
        )

    rid = run_id or merged_env.get("AF_RUN") or os.environ.get("AF_RUN")
    rid, status_row = _query_status(af_cmd, rid, anchor)

    ws_info = status_row.get("ws") if isinstance(status_row.get("ws"), dict) else {}
    ws_raw = ws_info.get("path")
    ws_path = Path(ws_raw) if ws_raw else anchor

    decision_obj = status_row.get("decision") or {}
    if decision_obj.get("decision") == "done":
        vd = af_cmd("verify-done", "--run", rid, cwd=ws_path)
        assert vd.returncode == 0, vd.stdout + vd.stderr
        return {"run": rid, "ws": str(ws_path), "mode": mode, "decision": "done"}

    # 1. Commit .agent-flow/spec.md if present and dirty so plan/work stay clean.
    if (ws_path / ".agent-flow" / "spec.md").is_file():
        dirty = _git(ws_path, "status", "--porcelain", "--", ".agent-flow/spec.md")
        if dirty:
            _git(ws_path, "add", "-f", "--", ".agent-flow/spec.md")
            _git(
                ws_path,
                "-c",
                "user.name=w",
                "-c",
                "user.email=w@e",
                "commit",
                "-q",
                "-m",
                "spec",
                commit_date=commit_date,
            )

    # 2. Reach work node (`spec -> plan -> work`) using `af status` phase + `af continue` + `af plan submit`.
    phase = status_row.get("phase")
    if phase not in ("executing", "verifying", "reviewing", "done"):
        if phase != "planned":
            step1 = af_cmd("continue", "--run", rid, cwd=ws_path)
            assert step1.returncode == 0, step1.stdout + step1.stderr
            _, status_row = _query_status(af_cmd, rid, ws_path)
            phase = status_row.get("phase")

        if phase == "planned":
            meta = _render_binding_metadata(common, rid)
            scratch = ws_path / ".agent-flow-scratch"
            scratch.mkdir(parents=True, exist_ok=True)
            plan_file = scratch / f"driver-plan-{rid}.json"
            plan_doc = {
                "schema": 1,
                "spec_rev": meta["spec_rev"],
                "tasks": [
                    {
                        "task_id": "t1",
                        "title": "the work",
                        "criteria": ["S1"],
                        "write_scope": ["**"],
                    }
                ],
            }
            try:
                plan_file.write_text(json.dumps(plan_doc), encoding="utf-8")
                submitted = af_cmd("plan", "submit", str(plan_file), "--run", rid, cwd=ws_path)
                assert submitted.returncode == 0, submitted.stdout + submitted.stderr
            finally:
                plan_file.unlink(missing_ok=True)

            step2 = af_cmd("continue", "--run", rid, cwd=ws_path)
            assert step2.returncode == 0, step2.stdout + step2.stderr

    # 3. Commit work output (`flag.txt`) and bind handoff with open_decisions=[].
    flag_file = ws_path / "flag.txt"
    if not flag_file.exists():
        flag_file.write_text("x\n", encoding="utf-8")
    if _git(ws_path, "status", "--porcelain", "--", "flag.txt"):
        _git(ws_path, "add", "-f", "--", "flag.txt")
        _git(
            ws_path,
            "-c",
            "user.name=w",
            "-c",
            "user.email=w@e",
            "commit",
            "-q",
            "-m",
            "work",
            commit_date=commit_date,
        )

    meta = _render_binding_metadata(common, rid)
    assert meta["invocation"], f"could not parse invocation from controller render files for run {rid}"
    scratch = ws_path / ".agent-flow-scratch"
    scratch.mkdir(parents=True, exist_ok=True)
    (scratch / "handoff.json").write_text(
        json.dumps(_handoff_doc(ws_path, meta)),
        encoding="utf-8",
    )

    # 4. Run first continue (verify -> review -> spec_check -> done for fixture).
    cont = af_cmd("continue", "--run", rid, cwd=ws_path)
    if mode == "first-continue":
        decision = None
        if cont.stdout:
            try:
                decision = harness.parse_report(cont).get("decision", {}).get("decision")
            except json.JSONDecodeError:
                decision = None
        return {
            "run": rid,
            "ws": str(ws_path),
            "mode": mode,
            "continue_rc": cont.returncode,
            "decision": decision,
        }

    assert cont.returncode == 0, cont.stdout + cont.stderr
    decision = harness.parse_report(cont).get("decision", {}).get("decision")

    for _ in range(6):
        if decision == "done":
            break
        assert decision not in ("blocked", "aborted"), f"unexpected terminal non-done decision: {cont.stdout}"
        cont = af_cmd("continue", "--run", rid, cwd=ws_path)
        assert cont.returncode == 0, cont.stdout + cont.stderr
        decision = harness.parse_report(cont).get("decision", {}).get("decision")

    assert decision == "done", f"did not reach done: {cont.stdout}{cont.stderr}"
    vd = af_cmd("verify-done", "--run", rid, cwd=ws_path)
    assert vd.returncode == 0, vd.stdout + vd.stderr
    vd_body = harness.parse_report(vd)
    assert vd_body.get("verdict") == "done", vd_body
    return {"run": rid, "ws": str(ws_path), "mode": mode, "decision": "done"}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Drive an agent-flow run in session mode (S37).")
    parser.add_argument("--repo", default=".", help="Leader repo or worktree directory")
    parser.add_argument("--run", default=None, help="Run UUIDv7 (defaults to AF_RUN or single active run)")
    parser.add_argument("--af-bin", default=None, help="Path to af binary")
    parser.add_argument("--mode", choices=("done", "first-continue"), default="done")
    args = parser.parse_args(argv)

    result = drive_session(
        args.repo,
        run_id=args.run,
        af_bin=args.af_bin,
        mode=args.mode,
    )
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
