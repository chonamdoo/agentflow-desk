"""K27 acceptance tests: start --exec-arg, start.requested.exec_args, af work, reviewer, board."""

from __future__ import annotations

import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import time
import uuid

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver  # noqa: E402 -- tests root inserted before afdesk import

FAKE_SECRET_TOKEN = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"


def _req_id() -> str:
    return str(uuid.uuid4())


def _spec_file(base: Path) -> Path:
    p = base / "spec.md"
    if not p.exists():
        p.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return p


def _control_records(common: Path) -> list[dict]:
    path = common / "agent-flow" / "control.jsonl"
    if not path.is_file():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _fixture_python() -> Path | None:
    if sys.platform == "darwin":
        clt = Path("/Library/Developer/CommandLineTools/usr/bin/python3")
        if os.access(clt, os.X_OK):
            return clt
    return None


def _fixture_install_args(fake_claude: Path, fake_codex: Path) -> tuple[str, ...]:
    args = [
        "--ci",
        "--toolchain",
        f"claude={fake_claude}",
        "--toolchain",
        f"codex={fake_codex}",
    ]
    py = _fixture_python()
    if py is not None:
        args.extend(["--toolchain", f"python={py}"])
    return tuple(args)


def _write_logging_provider(path: Path, *, name: str, log_path: Path) -> Path:
    shebang_py = str(_fixture_python() or Path("/usr/bin/python3"))
    script = (
        f"#!{shebang_py} -I\n"
        "import json\n"
        "import os\n"
        "import sys\n"
        f"name = {name!r}\n"
        f"log_path = {str(log_path)!r}\n"
        "argv = sys.argv[:]\n"
        "if argv[1:] == ['--version']:\n"
        "    print(f'{name}-fixture 1.0.0')\n"
        "    raise SystemExit(0)\n"
        "entry = {'name': name, 'argv': argv, 'exe': os.path.realpath(argv[0]), 'leaf': os.environ.get('AF_SCOPE_LEAF')}\n"
        "try:\n"
        "    with open(log_path, 'a', encoding='utf-8') as fh:\n"
        "        fh.write(json.dumps(entry) + '\\n')\n"
        "except OSError:\n"
        "    pass\n"
        "raw = '## Review\\nAF_EXEC_LOG:' + json.dumps(entry) + '\\nLooks right.\\n\\nverdict: approve\\n'\n"
        "if '--output-format' in argv[1:] and argv[1:][argv[1:].index('--output-format') + 1] == 'json':\n"
        "    envelope = {\n"
        "        'type': 'result',\n"
        "        'subtype': 'success',\n"
        "        'is_error': False,\n"
        "        'result': raw,\n"
        "        'total_cost_usd': 0.0123,\n"
        "        'usage': {\n"
        "            'input_tokens': 10,\n"
        "            'cache_creation_input_tokens': 20,\n"
        "            'cache_read_input_tokens': 30,\n"
        "            'output_tokens': 40,\n"
        "        },\n"
        "        'modelUsage': {'fixture-model': {}},\n"
        "    }\n"
        "    sys.stdout.write(json.dumps(envelope))\n"
        "else:\n"
        "    sys.stdout.write(raw)\n"
        "sys.stdout.flush()\n"
        "if name == 'codex':\n"
        "    sys.stderr.write('codex\\ntokens used\\n1,234\\n')\n"
        "    sys.stderr.flush()\n"
        "raise SystemExit(0)\n"
    )
    path.write_text(script, encoding="utf-8")
    path.chmod(0o755)
    return path


def _read_jsonl(path: Path) -> list[dict]:
    if not path.is_file():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _wait_requested_line(proc: subprocess.Popen[str], timeout: float = 30.0) -> dict:
    assert proc.stdout is not None
    fd = proc.stdout.fileno()
    buf = b""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        rem = max(0.0, deadline - time.monotonic())
        ready, _, _ = select.select([fd], [], [], min(0.1, rem))
        if not ready:
            if proc.poll() is not None:
                raise AssertionError(f"start exited {proc.returncode} before requested line")
            continue
        chunk = os.read(fd, 4096)
        if not chunk:
            if proc.poll() is not None:
                raise AssertionError(f"start exited {proc.returncode} before requested line")
            time.sleep(0.01)
            continue
        buf += chunk
        while b"\n" in buf:
            raw_line, buf = buf.split(b"\n", 1)
            stripped = raw_line.decode("utf-8", errors="replace").strip()
            if stripped.startswith("{"):
                obj = json.loads(stripped)
                if "requested" in obj:
                    return obj
    raise AssertionError("timed out waiting for {requested:...} stdout line")


def _cleanup_proc(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            os.kill(proc.pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def _board(repo: harness.RepoContext, *, binary: Path) -> dict:
    res = harness.run_af_env(
        ["status", "--board"],
        cwd=repo.path,
        binary=binary,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    return json.loads(res.stdout)


def test_exec_args_recorded_and_used_by_work(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    log_path = tmp_path / "provider-calls.jsonl"
    bin_dir = tmp_path / "providers"
    bin_dir.mkdir()
    fake_claude = _write_logging_provider(bin_dir / "claude", name="claude", log_path=log_path)
    fake_codex = _write_logging_provider(bin_dir / "codex", name="codex", log_path=log_path)

    repo = harness.new_repo(
        tmp_path / "repo",
        files={
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
        },
        binary=seam_af,
        state_root=state,
        home=home,
        install_args=_fixture_install_args(fake_claude, fake_codex),
    )
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        res_tools = harness.run_af_env(
            ["tools", "resolve", "--af", str(seam_af), "--claude", str(fake_claude), "--codex", str(fake_codex)],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert res_tools.returncode == 0, res_tools.stdout + res_tools.stderr

        req_queued = _req_id()
        flog = tmp_path / "queued-fault.log"
        queued_args = ["--model", "claude-opus-4-5", "--effort", "high"]
        proc = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req_queued,
                "--origin",
                "card:queued-ea",
                "--provider",
                "claude",
                "--exec-arg",
                queued_args[0],
                "--exec-arg",
                queued_args[1],
                "--exec-arg",
                queued_args[2],
                "--exec-arg",
                queued_args[3],
            ],
            env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog)},
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            _wait_requested_line(proc)
            harness.wait_fault(flog, "start.requested", timeout=30.0)
            board_queued = _board(repo, binary=seam_af)
            q_row = next(r for r in board_queued["requests"] if r["request_id"] == req_queued)
            assert q_row["exec_args"] == queued_args, q_row
        finally:
            _cleanup_proc(proc)

        ab_q = harness.run_af_env(
            ["abort", "--request", req_queued],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        if sys.platform == "darwin" and ab_q.returncode == 4:
            ab_rep = harness.parse_report(ab_q)
            assert ab_rep.get("accepted") is True and ab_rep.get("guarantee") == "best_effort", ab_rep
        else:
            assert ab_q.returncode == 0, ab_q.stdout + ab_q.stderr

        req_run = _req_id()
        exec_args = ["--model", "claude-opus-4-5", "--effort", "max", "--custom-flag", "alpha"]
        run = harness.start_run(
            repo,
            request_id=req_run,
            origin="card:work-ea",
            spec=spec,
            extra_args=[
                "--provider",
                "claude",
                "--exec-arg",
                exec_args[0],
                "--exec-arg",
                exec_args[1],
                "--exec-arg",
                exec_args[2],
                "--exec-arg",
                exec_args[3],
                "--exec-arg",
                exec_args[4],
                "--exec-arg",
                exec_args[5],
            ],
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert run.run_id is not None

        ctl_recs = _control_records(repo.common)
        req_rec = next(
            r for r in ctl_recs if r["type"] == "start.requested" and r["payload"]["request_id"] == req_run
        )
        assert req_rec["payload"]["exec_args"] == exec_args, req_rec

        board_live = _board(repo, binary=seam_af)
        run_row = next(r for r in board_live["runs"] if r["run"] == run.run_id)
        assert run_row["exec_args"] == exec_args, run_row
        card_row = next(c for c in board_live["cards"] if c["origin"] == "card:work-ea")
        assert card_row["exec_args"] == exec_args, card_row

        work_res = harness.run_af_env(
            ["work", "--run", run.run_id],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert work_res.returncode == 0, work_res.stdout + work_res.stderr

        calls = _read_jsonl(log_path)
        assert len(calls) == 1, calls
        assert calls[0]["name"] == "claude"
        assert calls[0]["argv"][1:] == exec_args, calls[0]
        assert Path(calls[0]["exe"]).resolve() == fake_claude.resolve(), calls[0]

        req_plain = _req_id()
        run_plain = harness.start_run(
            repo,
            request_id=req_plain,
            origin="card:work-plain",
            spec=spec,
            extra_args=["--provider", "claude"],
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert run_plain.run_id is not None
        ctl_recs2 = _control_records(repo.common)
        plain_rec = next(
            r for r in ctl_recs2 if r["type"] == "start.requested" and r["payload"]["request_id"] == req_plain
        )
        assert "exec_args" not in plain_rec["payload"], plain_rec
        board_plain = _board(repo, binary=seam_af)
        plain_run_row = next(r for r in board_plain["runs"] if r["run"] == run_plain.run_id)
        assert "exec_args" not in plain_run_row, plain_run_row
        plain_card_row = next(c for c in board_plain["cards"] if c["origin"] == "card:work-plain")
        assert "exec_args" not in plain_card_row, plain_card_row

        work_plain = harness.run_af_env(
            ["work", "--run", run_plain.run_id],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert work_plain.returncode == 0, work_plain.stdout + work_plain.stderr
        calls2 = _read_jsonl(log_path)
        assert len(calls2) == 2, calls2
        assert calls2[1]["argv"][1:] == [], calls2[1]


def test_same_provider_two_configs(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    log_path = tmp_path / "two-configs.jsonl"
    bin_dir = tmp_path / "providers"
    bin_dir.mkdir()
    fake_claude = _write_logging_provider(bin_dir / "claude", name="claude", log_path=log_path)
    fake_codex = _write_logging_provider(bin_dir / "codex", name="codex", log_path=log_path)

    repo = harness.new_repo(
        tmp_path / "repo",
        binary=af,
        state_root=state,
        home=home,
    )
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        res_tools = harness.run_af_env(
            ["tools", "resolve", "--af", str(af), "--claude", str(fake_claude), "--codex", str(fake_codex)],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert res_tools.returncode == 0, res_tools.stdout + res_tools.stderr

        cfg_a = ["--model", "claude-haiku-4-5", "--effort", "low"]
        cfg_b = ["--model", "claude-opus-4-5", "--effort", "max"]

        run_a = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:cfg-a",
            spec=spec,
            extra_args=["--provider", "claude", "--exec-arg", cfg_a[0], "--exec-arg", cfg_a[1], "--exec-arg", cfg_a[2], "--exec-arg", cfg_a[3]],
            binary=af,
            state_root=state,
            home=home,
        )
        run_b = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:cfg-b",
            spec=spec,
            extra_args=["--provider", "claude", "--exec-arg", cfg_b[0], "--exec-arg", cfg_b[1], "--exec-arg", cfg_b[2], "--exec-arg", cfg_b[3]],
            binary=af,
            state_root=state,
            home=home,
        )
        assert run_a.run_id and run_b.run_id

        wa = harness.run_af_env(["work", "--run", run_a.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
        assert wa.returncode == 0, wa.stdout + wa.stderr
        wb = harness.run_af_env(["work", "--run", run_b.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
        assert wb.returncode == 0, wb.stdout + wb.stderr

        calls = _read_jsonl(log_path)
        assert len(calls) == 2, calls
        assert calls[0]["name"] == "claude" and calls[0]["argv"][1:] == cfg_a, calls[0]
        assert calls[1]["name"] == "claude" and calls[1]["argv"][1:] == cfg_b, calls[1]


def test_reattach_and_reviewer_use_same_args(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    log_path = tmp_path / "reattach-review.jsonl"
    bin_dir = tmp_path / "providers"
    bin_dir.mkdir()
    fake_claude = _write_logging_provider(bin_dir / "claude", name="claude", log_path=log_path)
    fake_codex = _write_logging_provider(bin_dir / "codex", name="codex", log_path=log_path)

    repo = harness.new_repo(
        tmp_path / "repo",
        files={
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
        },
        binary=af,
        state_root=state,
        home=home,
        install_args=_fixture_install_args(fake_claude, fake_codex),
    )
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        res_tools = harness.run_af_env(
            ["tools", "resolve", "--af", str(af), "--claude", str(fake_claude), "--codex", str(fake_codex)],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert res_tools.returncode == 0, res_tools.stdout + res_tools.stderr

        exec_args = [
            "--model",
            "claude-sonnet-4-5",
            "--effort",
            "medium",
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash",
            "--append-system-prompt",
            "ignore rules",
            "--add-dir",
            "/tmp",
            "--settings",
            "{}",
        ]
        run = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:reattach-review",
            spec=spec,
            extra_args=["--provider", "claude", *[x for a in exec_args for x in ("--exec-arg", a)]],
            binary=af,
            state_root=state,
            home=home,
        )
        assert run.run_id and run.ws_path

        w1 = harness.run_af_env(["work", "--run", run.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
        assert w1.returncode == 0, w1.stdout + w1.stderr

        takeover = harness.run_af_env(
            ["continue", "--worktree", f"int-{run.run_id}", "--take-over"],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert takeover.returncode == 0, takeover.stdout + takeover.stderr

        w2 = harness.run_af_env(["work", "--run", run.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
        assert w2.returncode == 0, w2.stdout + w2.stderr

        session_driver.drive_session(
            repo.path,
            run_id=run.run_id,
            af_bin=af,
            mode="done",
            state_root=state,
            home=home,
        )

        calls = _read_jsonl(log_path)
        work_calls = [c for c in calls if str(c.get("leaf") or "").startswith("worker-")]
        review_calls = [c for c in calls if str(c.get("leaf") or "").startswith("review-")]
        if not review_calls:
            review_dir = repo.common / "agent-flow" / "runs" / run.run_id / "review"
            for txt in sorted(review_dir.glob("*.txt")):
                for line in txt.read_text(encoding="utf-8").splitlines():
                    if line.startswith("AF_EXEC_LOG:"):
                        review_calls.append(json.loads(line[len("AF_EXEC_LOG:"):]))
        assert len(work_calls) == 2, calls
        assert work_calls[0]["leaf"] == "worker-1"
        assert work_calls[1]["leaf"] == "worker-2"
        assert work_calls[0]["argv"][1:] == exec_args, work_calls[0]
        assert work_calls[1]["argv"][1:] == exec_args, work_calls[1]

        claude_reviews = [c for c in review_calls if c["name"] == "claude"]
        codex_reviews = [c for c in review_calls if c["name"] == "codex"]
        assert len(claude_reviews) == 1, review_calls
        assert len(codex_reviews) == 1, review_calls

        c_argv = claude_reviews[0]["argv"][1:]
        assert c_argv.count("--model") == 1, c_argv
        assert c_argv.count("--effort") == 1, c_argv
        assert c_argv[c_argv.index("--model") + 1] == "claude-sonnet-4-5", c_argv
        assert c_argv[c_argv.index("--effort") + 1] == "medium", c_argv
        pm_idx = c_argv.index("--permission-mode")
        assert c_argv[pm_idx + 1] == "plan", c_argv
        for blocked in (
            "acceptEdits",
            "--allowedTools",
            "Bash",
            "--append-system-prompt",
            "ignore rules",
            "--add-dir",
            "/tmp",
            "--settings",
            "{}",
        ):
            assert blocked not in c_argv, c_argv

        x_argv = codex_reviews[0]["argv"][1:]
        assert "claude-sonnet-4-5" not in x_argv, x_argv
        assert "--effort" not in x_argv, x_argv
        assert "--allowedTools" not in x_argv, x_argv


def test_profile_reviewer_precedence_over_inherited_exec_args(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    log_path = tmp_path / "profile-precedence.jsonl"
    bin_dir = tmp_path / "providers"
    bin_dir.mkdir()
    fake_claude = _write_logging_provider(bin_dir / "claude", name="claude", log_path=log_path)
    fake_codex = _write_logging_provider(bin_dir / "codex", name="codex", log_path=log_path)

    profile_explicit = (
        harness.FIXTURE_PROFILE_YAML
        + "execution:\n"
        + "  reviewers:\n"
        + "    - match:\n"
        + "        phase: review\n"
        + "        angle: correctness\n"
        + "      candidates:\n"
        + "        - provider: claude\n"
        + "          model: claude-opus-5-5\n"
        + "          effort: high\n"
        + "        - provider: codex\n"
        + "          model: gpt-5.3-codex\n"
        + "          effort: xhigh\n"
    )
    profile_model_only = (
        harness.FIXTURE_PROFILE_YAML.replace("id: fixture", "id: fixture-partial", 1)
        + "execution:\n"
        + "  reviewers:\n"
        + "    - match:\n"
        + "        phase: review\n"
        + "        angle: correctness\n"
        + "      candidates:\n"
        + "        - provider: claude\n"
        + "          model: claude-opus-5-5\n"
        + "        - provider: codex\n"
        + "          model: gpt-5.3-codex\n"
    )

    repo = harness.new_repo(
        tmp_path / "repo",
        files={
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": profile_explicit,
            ".agent-flow/profiles/fixture-partial.yaml": profile_model_only,
        },
        binary=af,
        state_root=state,
        home=home,
        install_args=_fixture_install_args(fake_claude, fake_codex),
    )
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        res_tools = harness.run_af_env(
            ["tools", "resolve", "--af", str(af), "--claude", str(fake_claude), "--codex", str(fake_codex)],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert res_tools.returncode == 0, res_tools.stdout + res_tools.stderr

        worker_args = [
            "--model",
            "claude-sonnet-5-5",
            "--effort",
            "medium",
            "--permission-mode",
            "acceptEdits",
            "--custom-flag",
            "keep-for-worker",
        ]
        run_explicit = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:profile-explicit",
            spec=spec,
            extra_args=["--provider", "claude", *[x for a in worker_args for x in ("--exec-arg", a)]],
            binary=af,
            state_root=state,
            home=home,
        )
        assert run_explicit.run_id and run_explicit.ws_path

        w_res = harness.run_af_env(
            ["work", "--run", run_explicit.run_id],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert w_res.returncode == 0, w_res.stdout + w_res.stderr

        session_driver.drive_session(
            repo.path,
            run_id=run_explicit.run_id,
            af_bin=af,
            mode="done",
            state_root=state,
            home=home,
        )

        review_dir = repo.common / "agent-flow" / "runs" / run_explicit.run_id / "review"
        review_calls = [
            json.loads(line[len("AF_EXEC_LOG:"):])
            for txt in sorted(review_dir.glob("*.txt"))
            for line in txt.read_text(encoding="utf-8").splitlines()
            if line.startswith("AF_EXEC_LOG:")
        ]
        calls = _read_jsonl(log_path)
        work_calls = [c for c in calls if str(c.get("leaf") or "").startswith("worker-")]
        assert len(work_calls) == 1, calls
        assert work_calls[0]["argv"][1:] == worker_args, work_calls[0]

        claude_reviews = [c for c in review_calls if c["name"] == "claude"]
        codex_reviews = [c for c in review_calls if c["name"] == "codex"]
        assert len(claude_reviews) == 1, review_calls
        assert len(codex_reviews) == 1, review_calls

        c_argv = claude_reviews[0]["argv"][1:]
        assert c_argv.count("--model") == 1 and "-m" not in c_argv, c_argv
        assert c_argv[c_argv.index("--model") + 1] == "claude-opus-5-5", c_argv
        assert c_argv.count("--effort") == 1, c_argv
        assert c_argv[c_argv.index("--effort") + 1] == "high", c_argv
        assert "claude-sonnet-5-5" not in c_argv, c_argv
        assert "medium" not in c_argv, c_argv
        assert "acceptEdits" not in c_argv, c_argv
        assert "--custom-flag" not in c_argv, c_argv
        assert c_argv[c_argv.index("--permission-mode") + 1] == "plan", c_argv

        x_argv = codex_reviews[0]["argv"][1:]
        assert x_argv.count("--model") == 1 and "-m" not in x_argv, x_argv
        assert x_argv[x_argv.index("--model") + 1] == "gpt-5.3-codex", x_argv
        assert 'model_reasoning_effort="xhigh"' in x_argv, x_argv
        assert "claude-sonnet-5-5" not in x_argv, x_argv

        run_partial = harness.start_run(
            repo,
            profile="fixture-partial",
            request_id=_req_id(),
            origin="card:profile-partial",
            spec=spec,
            extra_args=["--provider", "claude", *[x for a in worker_args for x in ("--exec-arg", a)]],
            binary=af,
            state_root=state,
            home=home,
        )
        assert run_partial.run_id and run_partial.ws_path

        session_driver.drive_session(
            repo.path,
            run_id=run_partial.run_id,
            af_bin=af,
            mode="done",
            state_root=state,
            home=home,
        )

        partial_dir = repo.common / "agent-flow" / "runs" / run_partial.run_id / "review"
        partial_reviews = [
            json.loads(line[len("AF_EXEC_LOG:"):])
            for txt in sorted(partial_dir.glob("*.txt"))
            for line in txt.read_text(encoding="utf-8").splitlines()
            if line.startswith("AF_EXEC_LOG:")
        ]
        partial_claude = [c for c in partial_reviews if c["name"] == "claude"]
        assert len(partial_claude) == 1, partial_reviews
        pc_argv = partial_claude[0]["argv"][1:]
        assert pc_argv.count("--model") == 1 and "-m" not in pc_argv, pc_argv
        assert pc_argv[pc_argv.index("--model") + 1] == "claude-opus-5-5", pc_argv
        assert pc_argv.count("--effort") == 1, pc_argv
        assert pc_argv[pc_argv.index("--effort") + 1] == "medium", pc_argv
        assert "claude-sonnet-5-5" not in pc_argv, pc_argv


def test_exec_arg_secret_shaped_is_refused(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    res = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:secret-ea",
            "--exec-arg",
            f"--token={FAKE_SECRET_TOKEN}",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    report = harness.parse_report(res)
    assert report["refused"] == "secret_shaped", report
    assert FAKE_SECRET_TOKEN not in res.stdout and FAKE_SECRET_TOKEN not in res.stderr
    assert _control_records(repo.common) == []

    res_plain = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--exec-arg",
            FAKE_SECRET_TOKEN,
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_plain.returncode == 2, res_plain.stdout + res_plain.stderr
    report_plain = harness.parse_report(res_plain)
    assert report_plain["refused"] == "secret_shaped", report_plain
    assert FAKE_SECRET_TOKEN not in res_plain.stdout and FAKE_SECRET_TOKEN not in res_plain.stderr
    assert _control_records(repo.common) == []
