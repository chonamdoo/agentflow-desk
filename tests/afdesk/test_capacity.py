from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import uuid

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

import graph_helpers as gh
import ledger_fixture as lf
from afdesk import harness


def _req_id() -> str:
    return str(uuid.uuid4())


def _spec_file(base: Path) -> Path:
    path = base / "spec.md"
    if not path.exists():
        path.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return path


def _board(
    repo: harness.RepoContext,
    *,
    run_id: str | None = None,
    binary: Path | None = None,
    state_root: Path | None = None,
    home: Path | None = None,
) -> dict:
    args = ["status", "--board"]
    if run_id is not None:
        args.extend(["--run", run_id])
    res = harness.run_af_env(
        args,
        cwd=repo.path,
        binary=binary or repo.binary,
        state_root=state_root or repo.state_root,
        home=home or repo.home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    return json.loads(res.stdout.splitlines()[0])


def _project_set(
    repo: harness.RepoContext,
    limit: int,
    *,
    binary: Path | None = None,
    env: dict | None = None,
) -> subprocess.CompletedProcess[str]:
    merged = {"AF_HUMAN_SURFACE": "1"}
    if env:
        merged.update(env)
    return harness.run_af_env(
        ["project", "set", "--max-live-runs", str(limit)],
        env=merged,
        cwd=repo.path,
        binary=binary or repo.binary,
        state_root=repo.state_root,
        home=repo.home,
    )


def _worktree_paths(repo: harness.RepoContext) -> list[str]:
    out = harness.run_git(repo.path, "worktree", "list", "--porcelain")
    assert out.returncode == 0, out.stdout + out.stderr
    return [line[len("worktree ") :] for line in out.stdout.splitlines() if line.startswith("worktree ")]


def _setup_review_repo(
    base: Path,
    *,
    binary: Path,
    state_root: Path,
    home: Path,
    review_cfg: dict,
    policy_yaml: str = "",
) -> harness.RepoContext:
    fixtures = harness.write_fixture_reviewers(base / "fixture-bin", review_cfg)
    files: dict[str, str] = {
        "gate.py": harness.PASS_GATE_SCRIPT,
        ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
    }
    if policy_yaml:
        files[".agent-flow/team.yaml"] = policy_yaml
    return harness.new_repo(
        base / "repo",
        files=files,
        binary=binary,
        state_root=state_root,
        home=home,
        install_args=(
            "--ci",
            "--toolchain",
            f"claude={fixtures['claude']}",
            "--toolchain",
            f"codex={fixtures['codex']}",
        ),
    )


def _drive_work_and_handoff(
    repo: harness.RepoContext,
    run: harness.RunResult,
    base: Path,
    *,
    binary: Path,
) -> None:
    c1 = harness.run_af_env(
        ["continue", "--run", run.run_id],
        cwd=repo.path,
        binary=binary,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert c1.returncode == 0, c1.stdout + c1.stderr

    plan_path = base / f"plan-{run.run_id}.json"
    plan_path.write_text(
        json.dumps(
            {
                "schema": 1,
                "spec_rev": 1,
                "tasks": [
                    {
                        "task_id": "t1",
                        "title": "add flag",
                        "criteria": ["S1"],
                        "write_scope": ["**"],
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    sub = harness.run_af_env(
        ["plan", "submit", str(plan_path), "--run", run.run_id],
        cwd=repo.path,
        binary=binary,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert sub.returncode == 0, sub.stdout + sub.stderr

    c2 = harness.run_af_env(
        ["continue", "--run", run.run_id],
        cwd=repo.path,
        binary=binary,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert c2.returncode == 0, c2.stdout + c2.stderr

    ws = Path(run.ws_path)
    (ws / "flag.txt").write_text("ok\n", encoding="utf-8")
    assert harness.run_git(ws, "add", "-f", "--", "flag.txt", ".agent-flow/spec.md").returncode == 0
    cm = harness.run_git(
        ws,
        "-c",
        "user.name=w",
        "-c",
        "user.email=w@e",
        "commit",
        "-q",
        "-m",
        "add flag",
        commit_date=harness.DETERMINISTIC_COMMIT_DATE,
    )
    assert cm.returncode == 0, cm.stdout + cm.stderr
    head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()

    ev = harness.run_af_env(
        ["status", "--run", run.run_id, "--watch", "--events", "--timeout", "1"],
        cwd=repo.path,
        binary=binary,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert ev.returncode in (0, 1), ev.stdout + ev.stderr
    events = [json.loads(line) for line in ev.stdout.splitlines() if line.strip()]
    inv = [e["attributes"]["agent_flow.edge.to_invocation"] for e in events if e["name"] == "edge.taken"][-1]
    attempt = _board(repo, run_id=run.run_id, binary=binary)["runs"][0]["attempt"]["n"]
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(
        json.dumps(
            {
                "schema": 1,
                "binding": {
                    "invocation": inv,
                    "attempt": attempt,
                    "spec_rev": 1,
                    "plan_rev": 1,
                    "sha": head,
                },
                "objective": "add flag",
                "non_goals": [],
                "decisions": [],
                "open_decisions": [],
                "remaining_criteria": [],
                "blockers": [],
                "evidence_refs": [],
                "uncommitted_diff_digest": None,
            }
        ),
        encoding="utf-8",
    )


def _systemd_user_env() -> dict[str, str]:
    env = dict(os.environ)
    uid = os.getuid()
    env.setdefault("XDG_RUNTIME_DIR", f"/run/user/{uid}")
    bus = Path(env["XDG_RUNTIME_DIR"]) / "bus"
    if bus.exists():
        env.setdefault("DBUS_SESSION_BUS_ADDRESS", f"unix:path={bus}")
    return env


def _cgroup2_mount() -> Path:
    for line in Path("/proc/self/mountinfo").read_text(encoding="utf-8").splitlines():
        if " - cgroup2 " in line:
            return Path(line.split()[4])
    return Path("/sys/fs/cgroup")


def _pm_scope_parent(systemd_run: str) -> Path:
    unit = f"role-pm-cap-probe-{uuid.uuid4().hex[:8]}"
    probe = subprocess.run(
        [
            systemd_run,
            "--user",
            "--scope",
            "--quiet",
            f"--unit={unit}",
            "--",
            "cat",
            "/proc/self/cgroup",
        ],
        capture_output=True,
        text=True,
        env=_systemd_user_env(),
        timeout=15,
        check=False,
    )
    assert probe.returncode == 0, f"systemd-run --user unavailable: {probe.stderr}"
    rel = next(
        (line[3:].rstrip("\r\n") for line in probe.stdout.splitlines() if line.startswith("0::")),
        "",
    )
    assert rel.endswith(f"/{unit}.scope"), f"unexpected cgroup path: {probe.stdout!r}"
    return (_cgroup2_mount() / rel.lstrip("/")).parent


def _run_in_pm_leaf(
    systemd_run: str,
    af: Path,
    args: list[str],
    *,
    cwd: Path,
    state_root: Path,
    home: Path,
) -> subprocess.CompletedProcess[str]:
    unit = f"role-pm-cap-{uuid.uuid4().hex[:8]}"
    return subprocess.run(
        [
            systemd_run,
            "--user",
            "--scope",
            "--quiet",
            f"--unit={unit}",
            f"--working-directory={cwd}",
            f"--setenv=HOME={home}",
            f"--setenv=AGENT_FLOW_STATE_ROOT={state_root}",
            f"--setenv=PATH={os.environ.get('PATH', '/usr/bin:/bin')}",
            "--setenv=LC_ALL=C",
            "--setenv=AF_HUMAN_SURFACE=1",
            "--",
            str(af),
            *args,
        ],
        capture_output=True,
        text=True,
        env=_systemd_user_env(),
        umask=0o022,
        timeout=30,
        check=False,
    )


def test_waiting_kinds(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    outage_cfg = {
        "claude": {"exit": 0},
        "codex": {
            "exit": 1,
            "plain": True,
            "stdout": "",
            "stderr": "ERROR: unexpected status 429 Too Many Requests: try again in 30s\n",
        },
    }
    policy = "schema: 1\nprofile: fixture\npolicy_envelope:\n  provider_retry:\n    max: 3\n    backoff_s: [0]\n"
    repo = _setup_review_repo(
        tmp_path / "main",
        binary=seam_af,
        state_root=state,
        home=home,
        review_cfg=outage_cfg,
        policy_yaml=policy,
    )

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        run = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:wk-1",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        w_none = _board(repo, run_id=run.run_id, binary=seam_af)["runs"][0]["waiting"]
        assert w_none == {"kind": "none", "since": 0, "retry_at": None, "retries": 0, "argv": None}, w_none

        _drive_work_and_handoff(repo, run, tmp_path, binary=seam_af)
        killed = harness.run_af_env(
            ["continue", "--run", run.run_id],
            env={"AF_TEST_FAULT": "verify.unlocked:kill"},
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert killed.returncode != 0
        w_ctl = _board(repo, run_id=run.run_id, binary=seam_af)["runs"][0]["waiting"]
        assert w_ctl["kind"] == "controller", w_ctl
        assert w_ctl["since"] > 0, w_ctl
        assert w_ctl["retry_at"] is None, w_ctl
        assert w_ctl["argv"] == ["continue", "--run", run.run_id], w_ctl

        outage = harness.run_af_env(
            ["continue", "--run", run.run_id],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert outage.returncode == 2, outage.stdout + outage.stderr
        w_backoff = _board(repo, run_id=run.run_id, binary=seam_af)["runs"][0]["waiting"]
        assert w_backoff["kind"] == "provider_backoff", w_backoff
        assert w_backoff["since"] > 0, w_backoff
        assert w_backoff["retry_at"] == w_backoff["since"] + 30, w_backoff
        assert w_backoff["retries"] >= 1, w_backoff
        assert w_backoff["argv"] is None, w_backoff

        (repo.path / "README.md").write_text("leader edit for human wait\n", encoding="utf-8")
        drift = harness.run_af_env(
            ["continue", "--run", run.run_id],
            env={"CLAUDECODE": "1"},
            cwd=run.ws_path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert drift.returncode == 2, drift.stdout + drift.stderr
        row_human = _board(repo, run_id=run.run_id, binary=seam_af)["runs"][0]
        assert row_human["waiting_on"] == "human_approval", row_human
        assert row_human["waiting"]["kind"] == "human", row_human["waiting"]
        assert row_human["waiting"]["since"] > 0, row_human["waiting"]
        assert row_human["waiting"]["retry_at"] is None, row_human["waiting"]
        assert row_human["waiting"]["argv"] is None, row_human["waiting"]

    ci_repo_dir = gh.repo(seam_af, tmp_path / "ci-case")
    ci_rows = [
        lf.run_created(),
        lf.policy_pinned(),
        lf.node_entered("i1", "ci", "ci_watch"),
    ]
    ci_run = gh.Run(seam_af, ci_repo_dir, 1, ci_rows)
    ci_out = harness.run_af_env(
        ["status", "--board", "--run", ci_run.run],
        cwd=ci_repo_dir,
        binary=seam_af,
        state_root=tmp_path / "ci-state",
        home=tmp_path / "ci-home",
    )
    assert ci_out.returncode == 0, ci_out.stdout + ci_out.stderr
    ci_waiting = json.loads(ci_out.stdout.splitlines()[0])["runs"][0]["waiting"]
    assert ci_waiting["kind"] == "ci", ci_waiting
    assert ci_waiting["since"] > 0, ci_waiting
    assert ci_waiting["retry_at"] is None, ci_waiting
    assert ci_waiting["argv"] is None, ci_waiting


def test_start_at_capacity_leaves_request_queued(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    set_res = _project_set(repo, 1, binary=af)
    assert set_res.returncode == 0, set_res.stdout + set_res.stderr

    r1 = harness.start_run(
        repo,
        request_id=_req_id(),
        origin="card:cap1",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )
    wts_before = _worktree_paths(repo)
    assert len(wts_before) == 2

    req2 = _req_id()
    r2 = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req2,
            "--origin",
            "card:cap2",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r2.returncode == 2, r2.stdout + r2.stderr
    assert "at_capacity" in r2.stderr, r2.stderr

    board = _board(repo, binary=af)
    assert board["capacity"] == {"max_live_runs": 1, "counted": 1}, board["capacity"]
    assert [r["run"] for r in board["runs"]] == [r1.run_id], board["runs"]
    req_row = next(r for r in board["requests"] if r["request_id"] == req2)
    assert req_row["state"] == "queued", req_row
    assert req_row["card_state"] == "QUEUED", req_row
    assert _worktree_paths(repo) == wts_before


def test_waiting_runs_do_not_hold_slots(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    r1 = harness.start_run(repo, request_id=_req_id(), origin="card:w1", spec=spec, binary=af, state_root=state, home=home)
    r2 = harness.start_run(repo, request_id=_req_id(), origin="card:w2", spec=spec, binary=af, state_root=state, home=home)
    assert _board(repo, binary=af)["capacity"] == {"max_live_runs": 2, "counted": 2}

    (repo.path / "README.md").write_text("leader edit for both waiting runs\n", encoding="utf-8")
    for run in (r1, r2):
        c = harness.run_af_env(
            ["continue", "--run", run.run_id],
            env={"CLAUDECODE": "1"},
            cwd=run.ws_path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert c.returncode == 2, c.stdout + c.stderr
    assert harness.run_git(repo.path, "checkout", "--", "README.md").returncode == 0

    board_waiting = _board(repo, binary=af)
    assert board_waiting["capacity"] == {"max_live_runs": 2, "counted": 0}, board_waiting
    assert all(r["waiting"]["kind"] == "human" for r in board_waiting["runs"]), board_waiting["runs"]

    r3 = harness.start_run(repo, request_id=_req_id(), origin="card:w3", spec=spec, binary=af, state_root=state, home=home)
    board_after = _board(repo, binary=af)
    assert len(board_after["runs"]) == 3
    assert board_after["capacity"] == {"max_live_runs": 2, "counted": 1}, board_after["capacity"]
    assert any(r["run"] == r3.run_id for r in board_after["runs"])


def test_capacity_checked_under_control_lock(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    assert _project_set(repo, 1, binary=af).returncode == 0

    req_ids = [_req_id() for _ in range(3)]
    procs = [
        harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                rid,
                "--origin",
                f"card:race-{idx}",
            ],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        for idx, rid in enumerate(req_ids)
    ]
    results = []
    for proc in procs:
        out, err = proc.communicate(timeout=90)
        results.append((proc.returncode, out, err))

    oks = [r for r in results if r[0] == 0]
    denied = [r for r in results if r[0] == 2 and "at_capacity" in r[2]]
    assert len(oks) == 1, results
    assert len(denied) == 2, results

    board = _board(repo, binary=af)
    assert len(board["runs"]) == 1, board["runs"]
    assert board["capacity"] == {"max_live_runs": 1, "counted": 1}, board["capacity"]
    queued = [r for r in board["requests"] if r["state"] == "queued"]
    assert len(queued) == 2, board["requests"]


def test_plain_start_respects_capacity(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)

    assert _project_set(repo, 1, binary=seam_af).returncode == 0

    first = harness.run_af_env(
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec)],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert first.returncode == 0, first.stdout + first.stderr
    wts_after_first = _worktree_paths(repo)

    second = harness.run_af_env(
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec)],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert second.returncode == 2, second.stdout + second.stderr
    assert "at_capacity" in second.stderr, second.stderr
    assert _worktree_paths(repo) == wts_after_first
    assert len(_board(repo, binary=seam_af)["runs"]) == 1

    disabled = harness.run_af_env(
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec)],
        env={"AF_TEST_DISABLE": "start_common_checks"},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert disabled.returncode == 0, disabled.stdout + disabled.stderr
    assert len(_board(repo, binary=seam_af)["runs"]) == 2


def test_default_capacity_is_two_and_settable(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    assert _board(repo, binary=af)["capacity"] == {"max_live_runs": 2, "counted": 0}

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        r1 = harness.start_run(repo, request_id=_req_id(), origin="card:d1", spec=spec, binary=af, state_root=state, home=home)
        harness.start_run(repo, request_id=_req_id(), origin="card:d2", spec=spec, binary=af, state_root=state, home=home)

        d3_req_id = _req_id()
        third_denied = harness.run_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                d3_req_id,
                "--origin",
                "card:d3",
            ],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert third_denied.returncode == 2, third_denied.stdout + third_denied.stderr
        assert "at_capacity" in third_denied.stderr, third_denied.stderr

        worker_refused = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                r1.run_id,
                "--role",
                "worker",
                "--task",
                "t1",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                str(af),
                "project",
                "set",
                "--max-live-runs",
                "0",
            ],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert worker_refused.returncode == 2, worker_refused.stdout + worker_refused.stderr
        assert "forbidden_in_leaf" in worker_refused.stderr, worker_refused.stderr

        systemd_run = shutil.which("systemd-run")
        assert systemd_run, "systemd-run is required for PM leaf check"
        pm_parent = _pm_scope_parent(systemd_run)
        pm_state = tmp_path / "pm-state"
        pm_init = harness.run_af_env(
            ["scope", "init", "--root", str(pm_parent)],
            cwd=tmp_path,
            binary=af,
            state_root=pm_state,
            home=home,
        )
        assert pm_init.returncode == 0, pm_init.stdout + pm_init.stderr
        pm_refused = _run_in_pm_leaf(
            systemd_run,
            af,
            ["project", "set", "--max-live-runs", "0"],
            cwd=repo.path,
            state_root=pm_state,
            home=home,
        )
        assert pm_refused.returncode == 2, pm_refused.stdout + pm_refused.stderr
        assert "forbidden_role" in pm_refused.stderr, pm_refused.stderr

        set_zero = _project_set(repo, 0, binary=af)
        assert set_zero.returncode == 0, set_zero.stdout + set_zero.stderr
        assert _board(repo, binary=af)["capacity"] == {"max_live_runs": 0, "counted": 2}

        r3 = harness.start_run(repo, request_id=d3_req_id, origin="card:d3", spec=spec, binary=af, state_root=state, home=home)
        assert len(_board(repo, binary=af)["runs"]) == 3
        assert any(r["run"] == r3.run_id for r in _board(repo, binary=af)["runs"])


def test_retries_and_retry_at_from_provider_error(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    spec = _spec_file(tmp_path)
    outage_cfg = {
        "claude": {"exit": 0},
        "codex": {
            "exit": 1,
            "plain": True,
            "stdout": "",
            "stderr": "ERROR: unexpected status 429 Too Many Requests: try again in 1s\n",
        },
    }
    policy = "schema: 1\nprofile: fixture\npolicy_envelope:\n  provider_retry:\n    max: 3\n    backoff_s: [0]\n"
    repo = _setup_review_repo(
        tmp_path,
        binary=af,
        state_root=state,
        home=home,
        review_cfg=outage_cfg,
        policy_yaml=policy,
    )

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        run = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:retry-1",
            spec=spec,
            binary=af,
            state_root=state,
            home=home,
        )
        _drive_work_and_handoff(repo, run, tmp_path, binary=af)

        first = harness.run_af_env(
            ["continue", "--run", run.run_id],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert first.returncode == 2, first.stdout + first.stderr

        def _second_provider_error() -> tuple[bool, str]:
            res = harness.run_af_env(
                ["continue", "--run", run.run_id],
                cwd=repo.path,
                binary=af,
                state_root=state,
                home=home,
            )
            assert res.returncode == 2, res.stdout + res.stderr
            errs = [
                r for r in harness.ledger_records(repo.common, run.run_id) if r["type"] == "provider.error"
            ]
            return len(errs) == 2, f"provider.error count={len(errs)}"

        harness.wait_until(_second_provider_error, timeout_s=10.0, interval_s=0.25)

        errors = [
            r for r in harness.ledger_records(repo.common, run.run_id) if r["type"] == "provider.error"
        ]
        assert len(errors) == 2, errors
        last_err = errors[-1]
        assert last_err["payload"]["retry_after_s"] == 1, last_err

        waiting = _board(repo, run_id=run.run_id, binary=af)["runs"][0]["waiting"]
        assert waiting["kind"] == "provider_backoff", waiting
        assert waiting["retries"] == 2, waiting
        assert waiting["retry_at"] == waiting["since"] + 1, waiting
