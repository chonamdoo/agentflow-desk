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
BACKEND_FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "profiles" / "backend"
BACKEND_AF_CONFIG = BACKEND_FIXTURE_DIR / "af-config"
ITEM_SERVICE_REL = "src/main/java/com/example/backend/ItemService.java"
ITEM_CONTROLLER_REL = "src/main/java/com/example/backend/ItemController.java"
SPEC_TEXT = "# SPEC\n\n- S1: keep item API service and HTTP endpoints working (verify: test test_flag)\n"


def _java_home() -> Path:
    candidates: list[Path] = []
    for var in ("AF_TEST_JAVA_HOME", "JAVA_HOME"):
        val = os.environ.get(var, "").strip()
        if val:
            candidates.append(Path(val))
    candidates.append(Path("/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"))
    for jvm_root in (Path("/usr/lib/jvm"),):
        if jvm_root.is_dir():
            for pattern in ("java-17-openjdk*", "java-21-openjdk*", "default-java"):
                candidates.extend(sorted(jvm_root.glob(pattern)))
    found = shutil.which("java")
    if found:
        candidates.append(Path(found).resolve().parent.parent)
    for cand in candidates:
        resolved = cand.resolve()
        java_bin = resolved / "bin" / "java"
        if java_bin.is_file() and os.access(java_bin, os.X_OK):
            return resolved
    raise AssertionError("JDK 17+ is required for backend profile verification")


def _gradle_cache_dirs() -> tuple[Path, Path]:
    ro_override = os.environ.get("AF_TEST_GRADLE_RO_DEP_CACHE", "").strip()
    dists_override = os.environ.get("AF_TEST_GRADLE_WRAPPER_DISTS", "").strip()
    base_gradle = Path.home() / ".gradle"
    ro_cache = Path(ro_override).resolve() if ro_override else (base_gradle / "caches").resolve()
    wrapper_dists = Path(dists_override).resolve() if dists_override else (base_gradle / "wrapper" / "dists").resolve()
    assert ro_cache.is_dir(), f"Gradle read-only dependency cache missing: {ro_cache}"
    assert wrapper_dists.is_dir(), f"Gradle wrapper dists missing: {wrapper_dists}"
    return ro_cache, wrapper_dists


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


def _setup_backend_repo(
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
        ["sh", str(BACKEND_FIXTURE_DIR / "make.sh"), str(seed_dir)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert made.returncode == 0, made.stdout + made.stderr

    mutations = {
        "broken": (
            ITEM_SERVICE_REL,
            harness.run_git(seed_dir, "show", f"broken:{ITEM_SERVICE_REL}").stdout,
        ),
        "e2e-only": (
            ITEM_CONTROLLER_REL,
            harness.run_git(seed_dir, "show", f"e2e-only:{ITEM_CONTROLLER_REL}").stdout,
        ),
    }
    reset = harness.run_git(seed_dir, "checkout", "-q", "good")
    assert reset.returncode == 0, reset.stdout + reset.stderr
    tracked = harness.run_git(seed_dir, "ls-files").stdout.splitlines()

    files: dict[str, str | bytes] = {}
    for rel in tracked:
        if rel:
            files[rel] = (seed_dir / rel).read_bytes()

    assert BACKEND_AF_CONFIG.is_dir(), f"missing M6 P-backend af-config at {BACKEND_AF_CONFIG}"
    for src_file in sorted(BACKEND_AF_CONFIG.rglob("*")):
        if src_file.is_file():
            rel = f".agent-flow/{src_file.relative_to(BACKEND_AF_CONFIG).as_posix()}"
            data = src_file.read_bytes()
            if enforced_e2e and rel == ".agent-flow/profiles/spring.local.yaml":
                text = data.decode("utf-8")
                assert "mode: observe" in text
                data = text.replace("mode: observe", "mode: enforce\n    required: true").encode("utf-8")
            files[rel] = data

    java_home = _java_home()
    ro_cache, wrapper_dists = _gradle_cache_dirs()
    ctx = harness.new_repo(
        repo_dir,
        files=files,
        binary=af,
        state_root=state,
        home=home,
        install_args=("--ci", "--toolchain", f"java={java_home}"),
    )
    (ctx.home / ".gradle" / "wrapper").mkdir(parents=True, exist_ok=True)
    os.symlink(ro_cache, ctx.home / ".gradle" / "caches")
    os.symlink(wrapper_dists, ctx.home / ".gradle" / "wrapper" / "dists")

    gradlew = ctx.path / "gradlew"
    gradlew.chmod(0o755)
    chmod_res = harness.run_git(ctx.path, "update-index", "--chmod=+x", "gradlew")
    assert chmod_res.returncode == 0, chmod_res.stdout + chmod_res.stderr
    cm = harness.run_git(
        ctx.path,
        "-c",
        "user.name=w",
        "-c",
        "user.email=w@e",
        "commit",
        "-q",
        "-m",
        "chmod gradlew",
        commit_date=harness.DETERMINISTIC_COMMIT_DATE,
    )
    assert cm.returncode == 0, cm.stdout + cm.stderr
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
                        "title": "update backend service",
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
        "objective": "update backend service",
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
        timeout=600.0,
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
    ctx, _ = _setup_backend_repo(tmp_path, subdir="good")

    for args in (
        ["decl", "check", "profile-local", ".agent-flow/profiles/spring.local.yaml"],
        ["decl", "check", "team", ".agent-flow/team.yaml"],
        ["decl", "profile", "spring"],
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
        assert receipt["toolchain_probe"]["result"] == "ok", receipt
        assert receipt["provisioning"]["gradle"]["wrapper"]["available"] is True, receipt
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "green", by_id["test"]
        assert by_id["test"]["mode"] == "enforce", by_id["test"]
        assert by_id["test"]["junit_source"] == "gradle_test_results", by_id["test"]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "green", by_id["e2e"]
        assert by_id["e2e"]["junit_source"] == "gradle_test_results", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "green", "flaky": None}], summary

        records = harness.ledger_records(ctx.common, started.run_id)
        bundle = next(r["payload"] for r in records if r["type"] == "bundle.pinned")
        assert "stack-rules" in json.dumps(bundle["skills_placements"]), bundle["skills_placements"]


def test_broken_fails(tmp_path: Path):
    ctx, mutations = _setup_backend_repo(tmp_path, subdir="broken")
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
    ctx, mutations = _setup_backend_repo(tmp_path, subdir="e2e-only")
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "e2e-only", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "green", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "green"
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "green", by_id["test"]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "fail", "flaky": None}], summary


def test_e2e_enforced_blocks(tmp_path: Path):
    ctx, mutations = _setup_backend_repo(tmp_path, subdir="enforced", enforced_e2e=True)
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "enforced", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "fail", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "fail"
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "green", by_id["test"]
        assert by_id["e2e"].get("mode", "enforce") == "enforce", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [], summary


def test_worker_cannot_weaken_e2e(tmp_path: Path):
    e2e_rel = "src/e2eTest/java/com/example/backend/ItemE2ETest.java"
    weakened_e2e = (
        "package com.example.backend;\n"
        "import org.junit.jupiter.api.Test;\n"
        "import org.springframework.boot.test.context.SpringBootTest;\n"
        "@SpringBootTest(webEnvironment = SpringBootTest.WebEnvironment.RANDOM_PORT)\n"
        "public class ItemE2ETest {\n"
        "    @Test\n"
        "    public void testGetAndPostItems() {\n"
        "    }\n"
        "}\n"
    )
    ctx_test, _ = _setup_backend_repo(tmp_path, subdir="weaken-test")
    with harness.scope_root_ctx(
        binary=ctx_test.binary, state_root=ctx_test.state_root, home=ctx_test.home, repo=ctx_test
    ):
        started, _, _ = _drive_to_verify(
            ctx_test, tmp_path / "weaken-test", file_override=(e2e_rel, weakened_e2e)
        )
        integrity = [
            r["payload"]
            for r in harness.ledger_records(ctx_test.common, started.run_id)
            if r["type"] == "evidence.integrity"
        ]
        assert integrity, "expected evidence.integrity record"
        last = integrity[-1]
        assert last["ok"] is False, last
        assert e2e_rel in last["flags"].get("assert_weakened", {}).get("paths", []), last

    ctx_cfg, _ = _setup_backend_repo(tmp_path, subdir="weaken-cfg")
    tampered_gradle = (ctx_cfg.path / "build.gradle").read_text(encoding="utf-8") + "\ntasks.named('e2eTest') { enabled = false }\n"
    with harness.scope_root_ctx(
        binary=ctx_cfg.binary, state_root=ctx_cfg.state_root, home=ctx_cfg.home, repo=ctx_cfg
    ):
        started_cfg, _, _ = _drive_to_verify(
            ctx_cfg, tmp_path / "weaken-cfg", file_override=("build.gradle", tampered_gradle)
        )
        integrity_cfg = [
            r["payload"]
            for r in harness.ledger_records(ctx_cfg.common, started_cfg.run_id)
            if r["type"] == "evidence.integrity"
        ]
        assert integrity_cfg, "expected evidence.integrity record"
        last_cfg = integrity_cfg[-1]
        assert last_cfg["ok"] is False, last_cfg
        assert "build.gradle" in last_cfg["flags"].get("runner_tampered", {}).get("paths", []), last_cfg
