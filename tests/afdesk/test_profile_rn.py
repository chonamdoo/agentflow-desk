from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
RN_FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "profiles" / "rn"
RN_AF_CONFIG = RN_FIXTURE_DIR / "af-config"
COUNTER_REL = "src/Counter.ts"
APP_REL = "src/App.tsx"
SPEC_TEXT = "# SPEC\n\n- S1: keep React Native counter screen working (verify: test test_flag)\n"


def _node_bin() -> Path:
    found = shutil.which("node")
    assert found, "node is required for react-native profile verification"
    resolved = Path(found).resolve()
    assert resolved.is_file() and os.access(resolved, os.X_OK), f"invalid node binary: {resolved}"
    return resolved


def _status_events(ctx: harness.RepoContext, run_id: str) -> list[dict]:
    result = harness.run_af_env(
        ["status", "--run", run_id, "--watch", "--events", "--timeout", "1"],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert result.returncode == 0 or (
        result.returncode == 1 and "status --watch: timeout after 1s at seq" in result.stderr
    ), result.stdout + result.stderr
    return [json.loads(line) for line in result.stdout.splitlines() if line.strip()]


def _latest_verify_receipt(ctx: harness.RepoContext, run_id: str) -> dict:
    events = _status_events(ctx, run_id)
    verify_dir = ctx.common / "agent-flow" / "runs" / run_id / "verify"
    paths = [
        verify_dir / f"{e['attributes']['agent_flow.seq']}.json"
        for e in events
        if e["name"] == "evidence.verify"
    ]
    receipts = [json.loads(p.read_text(encoding="utf-8")) for p in paths if p.is_file()]
    assert receipts, f"no verify receipt found for {run_id}"
    return receipts[-1]


def _setup_rn_repo(
    tmp_path: Path,
    *,
    subdir: str,
    enforced_e2e: bool = False,
) -> tuple[harness.RepoContext, dict[str, tuple[str, str]]]:
    af = harness.default_af_bin()
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    seed_dir = base / "seed"
    repo_dir = base / "repo"
    home = base / "home"
    state = base / "state"

    made = subprocess.run(
        ["sh", str(RN_FIXTURE_DIR / "make.sh"), str(seed_dir)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert made.returncode == 0, made.stdout + made.stderr

    mutations = {
        "broken": (
            COUNTER_REL,
            harness.run_git(seed_dir, "show", f"broken:{COUNTER_REL}").stdout,
        ),
        "e2e-only": (
            APP_REL,
            harness.run_git(seed_dir, "show", f"e2e-only:{APP_REL}").stdout,
        ),
    }
    reset = harness.run_git(seed_dir, "checkout", "-q", "good")
    assert reset.returncode == 0, reset.stdout + reset.stderr
    tracked = harness.run_git(seed_dir, "ls-files").stdout.splitlines()

    files: dict[str, str | bytes] = {}
    for rel in tracked:
        if rel:
            files[rel] = (seed_dir / rel).read_bytes()

    assert RN_AF_CONFIG.is_dir(), f"missing M6 P-rn af-config at {RN_AF_CONFIG}"
    for src_file in sorted(RN_AF_CONFIG.rglob("*")):
        if src_file.is_file():
            rel = f".agent-flow/{src_file.relative_to(RN_AF_CONFIG).as_posix()}"
            data = src_file.read_bytes()
            if enforced_e2e and rel == ".agent-flow/profiles/react-native.local.yaml":
                text = data.decode("utf-8")
                assert "mode: observe" in text
                data = text.replace("mode: observe", "mode: enforce\n    required: true").encode("utf-8")
            files[rel] = data

    node = _node_bin()
    ctx = harness.new_repo(
        repo_dir,
        files=files,
        binary=af,
        state_root=state,
        home=home,
        install_args=("--ci", "--toolchain", f"node={node}"),
    )
    return ctx, mutations


def _drive_to_verify(
    ctx: harness.RepoContext,
    base: Path,
    *,
    file_override: tuple[str, str] | None = None,
) -> tuple[harness.RunResult, dict, dict]:
    started = harness.start_run(ctx, spec_text=SPEC_TEXT, binary=ctx.binary)
    ws = Path(started.ws_path)

    c1 = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert c1.returncode == 0, c1.stdout + c1.stderr

    plan_file = base / "plan.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema": 1,
                "spec_rev": 1,
                "tasks": [
                    {
                        "task_id": "t1",
                        "title": "update counter screen",
                        "criteria": ["S1"],
                        "write_scope": ["**"],
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    sub = harness.run_af_env(
        ["plan", "submit", str(plan_file), "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert sub.returncode == 0, sub.stdout + sub.stderr

    c2 = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert c2.returncode == 0, c2.stdout + c2.stderr

    if file_override is None:
        note = ws / "WORK_NOTE.txt"
        note.write_text("ok\n", encoding="utf-8")
        harness.run_git(ws, "add", "-f", "--", "WORK_NOTE.txt", ".agent-flow/spec.md")
    else:
        rel, content = file_override
        (ws / rel).write_text(content, encoding="utf-8")
        harness.run_git(ws, "add", "-f", "--", rel, ".agent-flow/spec.md")
    cm = harness.run_git(
        ws,
        "-c",
        "user.name=w",
        "-c",
        "user.email=w@e",
        "commit",
        "-q",
        "-m",
        "work",
        commit_date=harness.DETERMINISTIC_COMMIT_DATE,
    )
    assert cm.returncode == 0, cm.stdout + cm.stderr
    head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()

    events = _status_events(ctx, started.run_id)
    invocation = [
        e["attributes"]["agent_flow.edge.to_invocation"] for e in events if e["name"] == "edge.taken"
    ][-1]
    board = harness.run_af_env(
        ["status", "--board", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert board.returncode == 0, board.stdout + board.stderr
    attempt = next(r for r in json.loads(board.stdout)["runs"] if r["run"] == started.run_id)["attempt"]["n"]
    handoff = {
        "schema": 1,
        "binding": {
            "invocation": invocation,
            "attempt": attempt,
            "spec_rev": 1,
            "plan_rev": 1,
            "sha": head,
        },
        "objective": "update counter screen",
        "non_goals": [],
        "decisions": [],
        "open_decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": None,
    }
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(handoff), encoding="utf-8")

    c3 = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
        timeout=300.0,
    )
    assert c3.returncode in (0, 2), c3.stdout + c3.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    ab = harness.run_af_env(
        ["abort", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert ab.returncode == 0, ab.stdout + ab.stderr
    summary = harness.run_af_env(
        ["status", "--run", started.run_id, "--summary"],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert summary.returncode == 0, summary.stdout + summary.stderr
    return started, receipt, json.loads(summary.stdout)


def _latest_verify_edge(ctx: harness.RepoContext, run_id: str) -> str:
    events = _status_events(ctx, run_id)
    edges = [
        e["attributes"]["agent_flow.edge.key"]
        for e in events
        if e["name"] == "edge.taken" and e["attributes"].get("agent_flow.node") == "verify"
    ]
    assert edges, f"no verify edge.taken found for {run_id}"
    return edges[-1]


def test_good_is_green(tmp_path: Path):
    ctx, _ = _setup_rn_repo(tmp_path, subdir="good")

    for args in (
        ["decl", "check", "profile-local", ".agent-flow/profiles/react-native.local.yaml"],
        ["decl", "check", "team", ".agent-flow/team.yaml"],
        ["decl", "profile", "react-native"],
        ["skill", "check"],
        ["stack", "check"],
    ):
        chk = harness.run_af_env(args, cwd=ctx.path, binary=ctx.binary, home=ctx.home, state_root=ctx.state_root)
        assert chk.returncode == 0, f"{args}: {chk.stdout}{chk.stderr}"
    assert (
        json.loads(
            harness.run_af_env(
                ["stack", "check"], cwd=ctx.path, binary=ctx.binary, home=ctx.home, state_root=ctx.state_root
            ).stdout
        )["ok"]
        is True
    )

    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(ctx, tmp_path / "good")
        assert receipt["result"] == "green", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "green"
        by_id = {g["id"]: g for g in receipt["gates"]}
        for required_gate in ("test", "lint", "type"):
            assert by_id[required_gate]["outcome"] == "green", by_id[required_gate]
            assert by_id[required_gate]["mode"] == "enforce", by_id[required_gate]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "green", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "green", "flaky": None}], summary

        records = harness.ledger_records(ctx.common, started.run_id)
        bundle = next(r["payload"] for r in records if r["type"] == "bundle.pinned")
        assert "stack-rules" in json.dumps(bundle["skills_placements"]), bundle["skills_placements"]


def test_broken_fails(tmp_path: Path):
    ctx, mutations = _setup_rn_repo(tmp_path, subdir="broken")
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "broken", file_override=mutations["broken"]
        )
        assert receipt["result"] == "fail", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "fail"
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "fail", by_id["test"]
        assert "e2e" not in by_id, by_id
        assert summary["summary"]["observed"] == [], summary


def test_e2e_only_is_caught_by_e2e(tmp_path: Path):
    ctx, mutations = _setup_rn_repo(tmp_path, subdir="e2e-only")
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "e2e-only", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "green", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "green"
        by_id = {g["id"]: g for g in receipt["gates"]}
        for required_gate in ("test", "lint", "type"):
            assert by_id[required_gate]["outcome"] == "green", by_id[required_gate]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "fail", "flaky": None}], summary


def test_e2e_enforced_blocks(tmp_path: Path):
    ctx, mutations = _setup_rn_repo(tmp_path, subdir="enforced", enforced_e2e=True)
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "enforced", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "fail", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "fail"
        by_id = {g["id"]: g for g in receipt["gates"]}
        for required_gate in ("test", "lint", "type"):
            assert by_id[required_gate]["outcome"] == "green", by_id[required_gate]
        assert by_id["e2e"].get("mode", "enforce") == "enforce", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [], summary


def test_worker_cannot_weaken_e2e(tmp_path: Path):
    screen_rel = "src/screens/__tests__/AppScreen.test.tsx"
    weakened_screen = (
        'test("pressing increment button updates count text", () => {\n'
        "})\n"
    )
    ctx_test, _ = _setup_rn_repo(tmp_path, subdir="weaken-test")
    with harness.scope_root_ctx(
        binary=ctx_test.binary, state_root=ctx_test.state_root, home=ctx_test.home, repo=ctx_test
    ):
        started, _, _ = _drive_to_verify(
            ctx_test, tmp_path / "weaken-test", file_override=(screen_rel, weakened_screen)
        )
        integrity = [
            r["payload"]
            for r in harness.ledger_records(ctx_test.common, started.run_id)
            if r["type"] == "evidence.integrity"
        ]
        assert integrity, "expected evidence.integrity record"
        last = integrity[-1]
        assert last["ok"] is False, last
        assert screen_rel in last["flags"].get("runner_tampered", {}).get("paths", []), last

    ctx_cfg, _ = _setup_rn_repo(tmp_path, subdir="weaken-cfg")
    tampered_jest = (
        (ctx_cfg.path / "jest.config.js").read_text(encoding="utf-8")
        + '\nmodule.exports.testPathIgnorePatterns = ["screens"]\n'
    )
    with harness.scope_root_ctx(
        binary=ctx_cfg.binary, state_root=ctx_cfg.state_root, home=ctx_cfg.home, repo=ctx_cfg
    ):
        started_cfg, _, _ = _drive_to_verify(
            ctx_cfg, tmp_path / "weaken-cfg", file_override=("jest.config.js", tampered_jest)
        )
        integrity_cfg = [
            r["payload"]
            for r in harness.ledger_records(ctx_cfg.common, started_cfg.run_id)
            if r["type"] == "evidence.integrity"
        ]
        assert integrity_cfg, "expected evidence.integrity record"
        last_cfg = integrity_cfg[-1]
        assert last_cfg["ok"] is False, last_cfg
        assert "jest.config.js" in last_cfg["flags"].get("runner_tampered", {}).get("paths", []), last_cfg
