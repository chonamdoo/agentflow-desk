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
ANDROID_FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "profiles" / "android"
ANDROID_AF_CONFIG = ANDROID_FIXTURE_DIR / "af-config"
COUNTER_REL = "src/main/java/com/example/android/Counter.kt"
ACTIVITY_REL = "src/main/java/com/example/android/MainActivity.kt"
SPEC_TEXT = "# SPEC\n\n- S1: keep Android counter logic and MainActivity click screen working (verify: test test_flag)\n"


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
    raise AssertionError("JDK 17+ is required for android profile verification")


def _android_home() -> Path:
    candidates: list[Path] = []
    for var in ("AF_TEST_ANDROID_HOME", "ANDROID_HOME", "ANDROID_SDK_ROOT"):
        val = os.environ.get(var, "").strip()
        if val:
            candidates.append(Path(val))
    candidates.extend(
        [
            Path("/var/tmp/afdesk/android-sdk"),
            Path.home() / "Library" / "Android" / "sdk",
            Path.home() / "Android" / "Sdk",
        ]
    )
    for cand in candidates:
        if cand.is_dir() and (cand / "platforms").is_dir():
            return cand.resolve()
    raise AssertionError("Android SDK with platforms/ is required for android profile verification")


def _gradle_and_robolectric_dirs() -> tuple[Path, Path, Path, Path]:
    ro_override = os.environ.get("AF_TEST_GRADLE_RO_DEP_CACHE", "").strip()
    dists_override = os.environ.get("AF_TEST_GRADLE_WRAPPER_DISTS", "").strip()
    m2_override = os.environ.get("AF_TEST_M2_REPOSITORY", "").strip()
    robo_override = os.environ.get("AF_TEST_ROBOLECTRIC_DEP_DIR", "").strip()

    base_gradle = Path.home() / ".gradle"
    ro_cache = Path(ro_override).resolve() if ro_override else (base_gradle / "caches").resolve()
    wrapper_dists = Path(dists_override).resolve() if dists_override else (base_gradle / "wrapper" / "dists").resolve()
    m2_repo = Path(m2_override).resolve() if m2_override else (Path.home() / ".m2" / "repository").resolve()

    assert ro_cache.is_dir(), f"Gradle read-only dependency cache missing: {ro_cache}"
    assert wrapper_dists.is_dir(), f"Gradle wrapper dists missing: {wrapper_dists}"
    assert m2_repo.is_dir(), f"Maven repository missing for offline Robolectric: {m2_repo}"

    if robo_override:
        robo_dir = Path(robo_override).resolve()
    else:
        inst_root = m2_repo / "org" / "robolectric" / "android-all-instrumented"
        matches = sorted(inst_root.glob("15-robolectric-*"))
        assert matches, f"Robolectric SDK 35 instrumented jar directory missing under {inst_root}"
        robo_dir = matches[-1].resolve()
    assert any(robo_dir.glob("android-all-instrumented-*.jar")), f"No Robolectric jar in {robo_dir}"
    return ro_cache, wrapper_dists, m2_repo, robo_dir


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


def _setup_android_repo(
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
        ["sh", str(ANDROID_FIXTURE_DIR / "make.sh"), str(seed_dir)],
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
            ACTIVITY_REL,
            harness.run_git(seed_dir, "show", f"e2e-only:{ACTIVITY_REL}").stdout,
        ),
    }
    reset = harness.run_git(seed_dir, "checkout", "-q", "good")
    assert reset.returncode == 0, reset.stdout + reset.stderr
    tracked = harness.run_git(seed_dir, "ls-files").stdout.splitlines()

    files: dict[str, str | bytes] = {}
    for rel in tracked:
        if rel:
            files[rel] = (seed_dir / rel).read_bytes()

    assert ANDROID_AF_CONFIG.is_dir(), f"missing M6 P-android af-config at {ANDROID_AF_CONFIG}"
    for src_file in sorted(ANDROID_AF_CONFIG.rglob("*")):
        if src_file.is_file():
            rel = f".agent-flow/{src_file.relative_to(ANDROID_AF_CONFIG).as_posix()}"
            data = src_file.read_bytes()
            if enforced_e2e and rel == ".agent-flow/profiles/android.local.yaml":
                text = data.decode("utf-8")
                assert "mode: observe" in text
                data = text.replace("mode: observe", "mode: enforce\n    required: true").encode("utf-8")
            files[rel] = data

    java_home = _java_home()
    android_home = _android_home()
    ro_cache, wrapper_dists, m2_repo, robo_dir = _gradle_and_robolectric_dirs()
    ctx = harness.new_repo(
        repo_dir,
        files=files,
        binary=af,
        state_root=state,
        home=home,
        install_args=(
            "--ci",
            "--toolchain",
            f"java={java_home}",
            "--toolchain",
            f"android-sdk={android_home}",
        ),
    )
    (ctx.home / ".gradle" / "wrapper").mkdir(parents=True, exist_ok=True)
    os.symlink(ro_cache, ctx.home / ".gradle" / "caches")
    os.symlink(wrapper_dists, ctx.home / ".gradle" / "wrapper" / "dists")
    (ctx.home / ".m2").mkdir(parents=True, exist_ok=True)
    os.symlink(m2_repo, ctx.home / ".m2" / "repository")

    escaped_robo = str(robo_dir).replace("\\", "\\\\").replace("'", "\\'")
    (ctx.home / ".gradle" / "af-robolectric-offline.gradle").write_text(
        "allprojects {\n"
        "    tasks.withType(Test).configureEach {\n"
        "        systemProperty 'robolectric.offline', 'true'\n"
        f"        systemProperty 'robolectric.dependency.dir', '{escaped_robo}'\n"
        "    }\n"
        "}\n",
        encoding="utf-8",
    )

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
                        "title": "update android screen",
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
        "objective": "update android screen",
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
    ctx, _ = _setup_android_repo(tmp_path, subdir="good")

    for args in (
        ["decl", "check", "profile-local", ".agent-flow/profiles/android.local.yaml"],
        ["decl", "check", "team", ".agent-flow/team.yaml"],
        ["decl", "profile", "android"],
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
        assert by_id["lint"]["outcome"] == "green", by_id["lint"]
        assert by_id["lint"]["mode"] == "enforce", by_id["lint"]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "green", by_id["e2e"]
        assert by_id["e2e"]["junit_source"] == "gradle_test_results", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "green", "flaky": None}], summary

        records = harness.ledger_records(ctx.common, started.run_id)
        bundle = next(r["payload"] for r in records if r["type"] == "bundle.pinned")
        assert "stack-rules" in json.dumps(bundle["skills_placements"]), bundle["skills_placements"]


def test_broken_fails(tmp_path: Path):
    ctx, mutations = _setup_android_repo(tmp_path, subdir="broken")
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
    ctx, mutations = _setup_android_repo(tmp_path, subdir="e2e-only")
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "e2e-only", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "green", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "green"
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "green", by_id["test"]
        assert by_id["lint"]["outcome"] == "green", by_id["lint"]
        assert by_id["e2e"]["mode"] == "observe", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [{"gate": "e2e", "outcome": "fail", "flaky": None}], summary


def test_e2e_enforced_blocks(tmp_path: Path):
    ctx, mutations = _setup_android_repo(tmp_path, subdir="enforced", enforced_e2e=True)
    with harness.scope_root_ctx(binary=ctx.binary, state_root=ctx.state_root, home=ctx.home, repo=ctx):
        started, receipt, summary = _drive_to_verify(
            ctx, tmp_path / "enforced", file_override=mutations["e2e-only"]
        )
        assert receipt["result"] == "fail", receipt
        assert _latest_verify_edge(ctx, started.run_id) == "fail"
        by_id = {g["id"]: g for g in receipt["gates"]}
        assert by_id["test"]["outcome"] == "green", by_id["test"]
        assert by_id["lint"]["outcome"] == "green", by_id["lint"]
        assert by_id["e2e"].get("mode", "enforce") == "enforce", by_id["e2e"]
        assert by_id["e2e"]["outcome"] == "fail", by_id["e2e"]
        assert summary["summary"]["observed"] == [], summary


def test_worker_cannot_weaken_e2e(tmp_path: Path):
    screen_rel = "src/screenTest/java/com/example/android/MainActivityTest.kt"
    weakened_screen = (
        "package com.example.android\n"
        "import org.junit.Test\n"
        "class MainActivityTest {\n"
        "    @Test\n"
        "    fun testButtonClickUpdatesText() {\n"
        "    }\n"
        "}\n"
    )
    ctx_test, _ = _setup_android_repo(tmp_path, subdir="weaken-test")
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
        assert screen_rel in last["flags"].get("assert_weakened", {}).get("paths", []), last

    ctx_cfg, _ = _setup_android_repo(tmp_path, subdir="weaken-cfg")
    tampered_gradle = (ctx_cfg.path / "screen" / "build.gradle").read_text(encoding="utf-8") + "\ntasks.withType(Test).configureEach { enabled = false }\n"
    with harness.scope_root_ctx(
        binary=ctx_cfg.binary, state_root=ctx_cfg.state_root, home=ctx_cfg.home, repo=ctx_cfg
    ):
        started_cfg, _, _ = _drive_to_verify(
            ctx_cfg, tmp_path / "weaken-cfg", file_override=("screen/build.gradle", tampered_gradle)
        )
        integrity_cfg = [
            r["payload"]
            for r in harness.ledger_records(ctx_cfg.common, started_cfg.run_id)
            if r["type"] == "evidence.integrity"
        ]
        assert integrity_cfg, "expected evidence.integrity record"
        last_cfg = integrity_cfg[-1]
        assert last_cfg["ok"] is False, last_cfg
        assert "screen/build.gradle" in last_cfg["flags"].get("runner_tampered", {}).get("paths", []), last_cfg
