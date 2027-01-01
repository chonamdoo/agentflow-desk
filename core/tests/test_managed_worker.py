"""Stop, fencing and Unknown contracts through the installed af binary."""
from __future__ import annotations
from contextlib import ExitStack
import json
import os
import shutil
import signal
import subprocess
from pathlib import Path
import pytest
import install_helpers as ih
import start_helpers as sh
import managed_helpers as mh
import graph_helpers as gh
import ledger_fixture as lf
from afdesk import harness
from afdesk import test_delegate as delegate
from afdesk.matrix.scenario import wait_report


@pytest.mark.parametrize("receipt_failure", [False, True], ids=["default", "receipt-write-failure"])
def test_reconcile_preserves_live_managed_task(af_bin: Path, tmp_path: Path, monkeypatch, receipt_failure):
    if receipt_failure:
        af_bin = harness.seam_af_bin()
    _, _, delegate_env = delegate._delegate_env(tmp_path / "delegate")
    manager_env = {
        key: delegate_env[key]
        for key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")
        if key in delegate_env
    }
    for key, value in manager_env.items():
        monkeypatch.setenv(key, value)
    original_env = ih.env

    def managed_env(home, extra=None, *, path="/usr/bin:/bin:/usr/local/bin"):
        return original_env(home, {**manager_env, **(extra or {})}, path=path)

    monkeypatch.setattr(ih, "env", managed_env)
    root = None
    expected_path = None
    with ExitStack() as cleanup:
        def configure(repo):
            nonlocal root, expected_path
            provider = tmp_path / "provider"
            env = managed_env(repo.home)
            resolved = delegate._assert_ok(ih.run(
                repo.binary, "tools", "resolve", "--af", str(repo.binary),
                "--claude", str(provider), "--codex", str(provider),
                home=repo.home, cwd=repo.leader,
            ))
            expected_path = json.loads(resolved.stdout)["path_env"]
            if (
                os.geteuid() != 0
                and not os.environ.get("AF_TEST_CGROUP_ROOT")
                and shutil.which("systemctl", path=env["PATH"])
                and delegate._run_cmd(
                    ["systemctl", "--user", "show-environment"], env=env,
                ).returncode == 0
            ):
                service = cleanup.enter_context(delegate.delegate_service_restored())
                root = delegate._init_delegate(service, repo.binary, env, repo.leader, tmp_path)
            else:
                root = harness.scope_root(
                    binary=repo.binary, state_root=repo.home / ".local/state/agent-flow",
                    home=repo.home, env=env,
                )
                cleanup.callback(harness.cleanup_scope_root, root)

        program = (
            "import socket\n"
            "runtime = Path(os.environ['XDG_RUNTIME_DIR'])\n"
            "empty = runtime.is_dir() and not any(runtime.iterdir())\n"
            "sock = socket.socket(socket.AF_UNIX)\n"
            "sock.bind(str(runtime / 'provider.sock'))\n"
            "Path('ready.json').write_text(json.dumps(dict(pid=os.getpid(), path=os.environ['PATH'], "
            "runtime=str(runtime), empty=empty, "
            "dbus='DBUS_SESSION_BUS_ADDRESS' in os.environ)))\n"
            "time.sleep(90)\n"
        )
        repo, started = mh.setup(af_bin, tmp_path, program, configure=configure)
        assert root is not None
        assert isinstance(expected_path, str) and expected_path
        run = started["run"]
        run_dir = repo.common / "agent-flow" / "runs" / run
        config = json.loads((run_dir / "scope.json").read_text())
        assert config["path_env"] == expected_path
        leaf = root / f"run-{run}" / "task-t1-1"
        runtime_parent = Path(started["ws"]["path"]).parent / f"task-{run}-t1-g1" / "scratch"
        cmd = [str(repo.binary), "run-tasks", "--run", run, "--provider", "codex"]
        launch_env = managed_env(repo.home, path=f"/usr/bin:/bin:{tmp_path / 'host-path'}")
        assert launch_env["PATH"] != expected_path
        abort = [str(repo.binary), "abort", "--run", run]
        try:
            runtime_parent.parent.mkdir()
            runtime_parent.touch()
            refused = delegate._run_cmd(cmd, env=launch_env, cwd=repo.leader)
            assert refused.returncode != 0 and "scratch is not a directory" in refused.stderr, refused
            assert not mh.records(repo, started, "managed.allocated")
            runtime_parent.unlink()

            receipt_path = run_dir / "scope" / "task-t1-1.json"
            receipt_path.parent.mkdir(exist_ok=True)
            receipt_path.write_text("invalid receipt\n")
            refused = delegate._run_cmd(cmd, env=launch_env, cwd=repo.leader)
            assert refused.returncode != 0, refused
            assert receipt_path.read_text() == "invalid receipt\n"
            assert not mh.records(repo, started, "managed.allocated")
            assert not mh.records(repo, started, "managed.started")
            assert not leaf.exists()
            receipt_path.unlink()

            if receipt_failure:
                injected = delegate._run_cmd(
                    cmd, env={**launch_env, "AF_TEST_FAULT": "scope.admitted:fail"}, cwd=repo.leader,
                )
                assert injected.returncode != 0 and "injected fault: scope.admitted" in injected.stderr, injected
                for kind in ("managed.allocated", "managed.started", "worker.started"):
                    assert not mh.records(repo, started, kind)
                journal = runtime_parent.parent / ".af-managed-task"
                assert (journal / "manifest.json").is_file()
                assert not (journal / "launch.json").exists()
                assert not (runtime_parent.parent / "checkout" / "ready.json").exists()
                assert not leaf.exists() and not receipt_path.exists()
                assert not any(runtime_parent.iterdir())

            cut = delegate._run_cmd(cmd, env={**launch_env, "AF_TEST_KILL_AFTER": "managed.allocated"}, cwd=repo.leader)
            assert cut.returncode != 0, cut
            [existing] = mh.records(repo, started, "managed.allocated")
            checkout = Path(existing["payload"]["path"])
            assert not (checkout / "ready.json").exists()
            journal = checkout.parent / ".af-managed-task"
            assert (journal / "manifest.json").is_file()
            assert not (journal / "launch.json").exists()
            assert not mh.records(repo, started, "managed.started")

            with delegate._running_command(cmd, launch_env, repo.leader) as (proc, _):
                allocation = mh.allocated(repo, started)
                worker = wait_report(Path(allocation["path"]) / "ready.json")
                assert mh.records(repo, started, "managed.allocated") == [existing]
                pid = worker["pid"]
                worker["all_pids"] = [pid]
                delegate._assert_worker_joined(proc, worker, leaf)
                assert worker["path"] == f"{repo.binary.parent}:{config['path_env']}"
                assert worker["empty"] and not worker["dbus"]
                runtime = Path(worker["runtime"])
                actual_runtime = runtime.resolve(strict=True)
                assert actual_runtime.parent == runtime_parent.resolve()
                assert (actual_runtime / "provider.sock").is_socket()
                receipt = json.loads(receipt_path.read_text())
                assert receipt["state"] == "admitted"
                assert (receipt["run"], receipt["task"], receipt["attempt"], receipt["leaf"]) == (run, "t1", 1, leaf.name)
                assert receipt["child"]["pid"] == pid
                assert receipt["supervisor"]["pid"] == proc.pid
                assert receipt["supervisor"]["start_time"] > 0
                reconcile = [str(repo.binary), "reconcile", "--run", run]
                result = delegate._assert_ok(delegate._run_cmd(reconcile, env=launch_env, cwd=repo.leader))
                assert json.loads(result.stdout.splitlines()[0])["desired"] == "live"
                delegate._assert_worker_joined(proc, worker, leaf)
                assert json.loads(receipt_path.read_text()) == receipt
                proc.kill()
                proc.wait(timeout=15)
                assert leaf.is_dir() and receipt_path.is_file()
                delegate._assert_ok(delegate._run_cmd(reconcile, env=launch_env, cwd=repo.leader))
                assert not leaf.exists() and not receipt_path.exists()
                assert not os.path.lexists(runtime) and not actual_runtime.exists()
        finally:
            delegate._assert_ok(delegate._run_cmd(abort, env=launch_env, cwd=repo.leader))


def test_project_selector_refuses_the_original_managed_checkout(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path, 'Path("ready").touch()\ntime.sleep(60)\n')
    process = mh.start(rp, body)
    try:
        checkout = Path(mh.allocated(rp, body)["path"])
        mh.wait(lambda: (checkout / "ready").exists())
        ledger = sh.ledger_path(rp, body["run"])
        before = ledger.read_bytes()
        ordinary = ih.make_repo(tmp_path / "ordinary")
        for binary in (rp.binary, ih.installed_binary(rp.leader)):
            for selector in (("--project", str(rp.leader)), (f"--project={ordinary}",)):
                for args in (("status",), ("project", "add")):
                    result = ih.run(binary, *selector, *args, cwd=checkout, home=rp.home)
                    assert result.returncode == 2 and "managed_task_workspace" in result.stderr, result.stdout + result.stderr
        assert ledger.read_bytes() == before
        assert not (ordinary / ".git" / "agent-flow").exists()
    finally:
        sh.af(rp, "cancel", "--run", body["run"], "--task", "t1")
        process.communicate(timeout=30)


def test_cancel_fences_late_output_and_preserves_user_leader(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + '\nPath("ready").write_text("ready")\ntime.sleep(60)\n')
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    checkout = Path(allocation["path"])
    mh.wait(lambda: (checkout / "ready").exists())
    (rp.leader / "README.md").write_text("user edit\n")
    result = sh.af(rp, "cancel", "--run", body["run"], "--task", "t1")
    assert result.returncode == 0, result.stdout + result.stderr
    process.communicate(timeout=30)
    assert not mh.records(rp, body, "managed.applied") and not mh.records(rp, body, "managed.collected")
    assert (rp.leader / "README.md").read_text() == "user edit\n"
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]
    assert checkout.is_dir()
    assert sh.af(rp, "run-tasks", "--collect", "--run", body["run"]).returncode == 2


@pytest.mark.parametrize("host", ["claude", "codex", "omp", "pi", "agy", "generic"])
def test_default_managed_single_task_applies_its_candidate_on_every_installed_host(af_bin: Path, tmp_path: Path, host: str):
    """C1 — 원장 해당 없음 — 설치된 host(claude·codex·omp·pi·generic)와 무관하게 기본 managed 단일 task(`af run-tasks`)는 후보를
    int ws에 적용한다(rc 0, int ws HEAD가 후보). 수집은 quarantine(`managed-quarantine/q-<nonce>`, `init --bare --template=`이라
    `info/exclude`가 없다)를 int ws의 `IntegrationTree` git-dir로 삼아 `clean`·`additions_absent`로 덮어써도 되는지 판단한다.
    codex·omp·pi 설치는 등록 사본을 int ws에 두고 설치기 exclude 블록이 그것을 `<common>/info/exclude`로만 가리므로, quarantine이
    그 규칙을 보지 못하면 rc 2 `managed integration has user changes; nothing overwritten`로 후보가 적용되지 않는다
    (claude·generic은 그런 사본이 없어 늘 통과)."""
    with sh.host_install(host):
        rp, body = mh.setup(af_bin, tmp_path)
    result = mh.finish(mh.start(rp, body))
    candidate = result["candidate"]
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == candidate
    assert len(mh.records(rp, body, "managed.applied")) == 1


def test_dead_supervisor_does_not_authorize_collection_or_relaunch(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + '\nPath("ready").write_text(str(os.getpid()))\ntime.sleep(60)\n')
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    checkout = Path(allocation["path"])
    child = int(mh.wait(lambda: (checkout / "ready").read_text() if (checkout / "ready").exists() else None))
    process.kill()
    process.communicate(timeout=10)
    try:
        collect = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
        assert collect.returncode == 2 and "unknown" in (collect.stdout + collect.stderr).lower()
        retry = sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "codex")
        assert retry.returncode == 2
        assert not mh.records(rp, body, "managed.stopped") and not mh.records(rp, body, "managed.applied")
        assert len(mh.records(rp, body, "worker.started")) == 1
        status = sh.report(sh.af(rp, "status", "--run", body["run"]))
        row = next(r for r in status["runs"] if r["run"] == body["run"])
        assert row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}
        assert row["recovery"]["class"] == "abort_only"
    finally:
        os.kill(child, signal.SIGKILL)


def test_descendant_outliving_provider_is_stopped_before_collection(af_bin: Path, tmp_path: Path):
    program = '''
child = subprocess.Popen([sys.executable, "-I", "-c", "import os,time; from pathlib import Path; Path('descendant').write_text(str(os.getpid())); time.sleep(60)"], start_new_session=True)
while not Path("descendant").exists(): time.sleep(.01)
''' + mh.FINISH
    rp, body = mh.setup(af_bin, tmp_path, program)
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    checkout = Path(allocation["path"])
    child = int(mh.wait(lambda: (checkout / "descendant").read_text() if (checkout / "descendant").exists() else None))
    process.communicate(timeout=30)
    stopped = mh.records(rp, body, "managed.stopped")[0]["payload"]
    assert stopped["quiescent"] and stopped["escaped"]
    assert not Path(f"/proc/{child}").exists()
    assert not mh.records(rp, body, "managed.applied")



def _paused(process):
    path = Path(f"/proc/{process.pid}/status")
    return path.exists() and any(line.startswith("State:") and "T" in line for line in path.read_text().splitlines())


@pytest.mark.parametrize("cut", ["stopped", "task_ref", "int_ref", "checkout"])
def test_stop_and_application_ack_loss_resumes_exact_candidate_once(af_bin: Path, tmp_path: Path, cut):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": cut})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    checkout = Path(allocation["path"])
    candidate = json.loads((checkout / "history.json").read_text())["sha"]
    assert mh.records(rp, body, "managed.stopped")[0]["payload"]["quiescent"]
    assert not mh.records(rp, body, "managed.applied")
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 0, result.stdout + result.stderr
    assert sh.report(result)["candidate"] == candidate
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == candidate
    types = [r["type"] for r in sh.records(rp, body["run"])]
    assert types.count("managed.applied") == types.count("worker.started") == 1
    assert types.count("managed.collected") == 1
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 0 and sh.report(result)["result"] == "already_applied"
    assert len(mh.records(rp, body, "managed.applied")) == 1
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == candidate


def test_changed_integration_head_is_preserved_instead_of_adopting_late_result(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "stopped"})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    ws = sh.ws_of(body)
    (ws / "user.txt").write_text("user work\n")
    rp.git("add", "user.txt", cwd=ws)
    rp.git("-c", "user.name=u", "-c", "user.email=u@e", "commit", "-q", "-m", "user change", cwd=ws)
    moved = ih.git(ws, "rev-parse", "HEAD")
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 2, result.stdout + result.stderr
    assert ih.git(ws, "rev-parse", "HEAD") == moved and (ws / "user.txt").read_text() == "user work\n"
    assert not mh.records(rp, body, "managed.applied")
    assert Path(allocation["path"]).is_dir()


def test_late_handoff_binding_cannot_be_adopted(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "stopped"})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    path = Path(allocation["path"]) / ".agent-flow-scratch/handoff.json"
    value = json.loads(path.read_text())
    value["binding"]["attempt"] -= 1
    path.write_text(json.dumps(value))
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]
    assert result.returncode == 2 and "stale_binding" in result.stdout
    closed = json.loads(result.stdout.splitlines()[0])
    assert (closed["result"], closed["cause"]) == ("closed", "invalid_output"), closed
    assert not mh.records(rp, body, "managed.collected") and not mh.records(rp, body, "managed.applied")
    row = next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])
    assert row["recovery"]["class"] == "abort_only" and row["recovery"]["state"] == "managed_unknown"


def test_continue_reports_a_stale_binding_close_in_collected(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "stopped"})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    path = Path(allocation["path"]) / ".agent-flow-scratch/handoff.json"
    value = json.loads(path.read_text())
    value["binding"]["attempt"] -= 1
    path.write_text(json.dumps(value))
    result = sh.af(rp, "continue", "--run", body["run"])
    report = json.loads(result.stdout.splitlines()[0]) if result.stdout else {}
    rows = report.get("collected")
    assert isinstance(rows, list) and len(rows) == 1, "collected is not exactly one row"
    row = rows[0]
    assert (row.get("result"), row.get("cause")) == ("closed", "invalid_output"), "collected row is not closed/invalid_output"
    assert "stale_binding" in str(row.get("detail")), "collected row detail lacks the stale_binding category"


def test_wrong_cancel_task_cannot_stop_or_reassign_the_worker(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path, 'Path("ready").write_text("ready")\ntime.sleep(60)\n')
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: (Path(allocation["path"]) / "ready").exists())
    try:
        result = sh.af(rp, "cancel", "--run", body["run"], "--task", "foreign")
        assert result.returncode == 2 and process.poll() is None
        assert not mh.records(rp, body, "attempt.cancelled")
        assert sh.af(rp, "continue", "--run", body["run"], "--worktree", f"int-{body['run']}", "--take-over").returncode == 2
        assert len(mh.records(rp, body, "worker.started")) == 1
    finally:
        sh.af(rp, "cancel", "--run", body["run"], "--task", "t1")
        process.communicate(timeout=30)


def test_managed_task_name_is_explicit_and_title_is_never_a_shell_program(af_bin: Path, tmp_path: Path):
    """원장 #144 유지: opaque task id, no lossy slug or shell delegation."""
    marker = tmp_path / "should-not-exist"
    title = f"로그인 화면 Figma 구현; touch {marker}"
    rp, body = mh.setup(af_bin, tmp_path, title=title)
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    mh.finish(process)
    assert allocation["task_ref"] == f"refs/heads/af/{body['run']}/t1/head"
    assert not marker.exists()
    assert not any("dropped" in str(r["payload"]) for r in sh.records(rp, body["run"]))


def test_worker_git_config_hooks_and_filters_are_not_executed_by_collection(af_bin: Path, tmp_path: Path):
    marker = tmp_path / "privileged-filter-executed"
    poison = f'''
git("config", "core.hooksPath", str(Path.cwd() / "evil-hooks"))
Path("evil-hooks").mkdir()
Path("evil-hooks/post-checkout").write_text("#!/bin/sh\\ntouch {marker}\\n")
Path("evil-hooks/post-checkout").chmod(0o755)
git("config", "filter.evil.smudge", "touch {marker}")
git("config", "filter.evil.clean", "cat")
Path(".gitattributes").write_text("result.txt filter=evil\\n")
git("add", ".gitattributes")
git("commit", "-q", "-m", "attributes are data")
sha = git("rev-parse", "HEAD")
binding["sha"] = sha
Path(".agent-flow-scratch/handoff.json").write_text(json.dumps({{"schema": 1, "binding": binding, "objective": "fixture work", "open_decisions": [], "final": True}}))
'''
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + poison)
    # A trusted controller config with the same filter name is deliberately
    # present too. Quarantine checkout must use /dev/null global config.
    config = rp.common / "agent-flow/gitconfig"
    config.write_text(config.read_text() + f'\n[filter "evil"]\n\tsmudge = touch {marker}\n')
    process = mh.start(rp, body)
    result = mh.finish(process)
    assert result["result"] == "applied" and not marker.exists()
    assert (sh.ws_of(body) / "result.txt").read_text() == "second\n"


def test_abort_after_durable_stop_never_applies_late_result(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "stopped"})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    (rp.leader / "README.md").write_text("user leader edit\n")
    result = sh.af(rp, "abort", "--run", body["run"])
    assert result.returncode == 0, result.stdout + result.stderr
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 2
    assert not mh.records(rp, body, "managed.applied")
    assert not mh.records(rp, body, "managed.collected")
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]
    assert Path(allocation["path"]).is_dir()
    assert (rp.leader / "README.md").read_text() == "user leader edit\n"


def test_ignored_user_file_after_ref_ack_loss_is_never_overwritten(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "int_ref"})
    allocation = mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    ws = sh.ws_of(body)
    exclude = rp.common / "info/exclude"
    exclude.write_text(exclude.read_text() + "\nresult.txt\n")
    (ws / "result.txt").write_text("user ignored bytes\n")
    candidate = ih.git(ws, "rev-parse", "HEAD")
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 2, result.stdout + result.stderr
    assert (ws / "result.txt").read_text() == "user ignored bytes\n"
    assert ih.git(ws, "rev-parse", "HEAD") == candidate
    assert not mh.records(rp, body, "managed.applied")
    assert Path(allocation["path"]).is_dir()


def test_collection_ack_recovery_observes_through_sterile_git_view(af_bin: Path, tmp_path: Path):
    global_marker = tmp_path / "global-filter"
    global_command = f"sh -c 'touch {global_marker}; cat'"
    def configure(rp):
        config = rp.common / "agent-flow/gitconfig"
        config.write_text(config.read_text() + f'\n[filter "global"]\n\tclean = {json.dumps(global_command)}\n\tsmudge = {json.dumps(global_command)}\n')
    poison = """
Path(".gitattributes").write_text("result.txt filter=global\\n")
git("add", ".gitattributes")
git("commit", "-q", "-m", "attributes remain data")
binding["sha"] = git("rev-parse", "HEAD")
Path(".agent-flow-scratch/handoff.json").write_text(json.dumps({"schema": 1, "binding": binding, "objective": "fixture work", "open_decisions": [], "final": True}))
"""
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + poison, configure=configure)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "checkout"})
    mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    assert not global_marker.exists()
    # Require a content recheck while preserving the exact candidate bytes.
    # A warm stat cache can otherwise hide an executable clean filter.
    result_path = sh.ws_of(body) / "result.txt"
    stat = result_path.stat()
    os.utime(result_path, ns=(stat.st_atime_ns, stat.st_mtime_ns + 2_000_000_000))
    index = Path(ih.git(sh.ws_of(body), "rev-parse", "--path-format=absolute", "--git-path", "index"))
    index_digest = ih.sha256(index)
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert not global_marker.exists(), "forbidden outside marker created by privileged Git while observing candidate attributes"
    assert result.returncode == 0, result.stdout + result.stderr
    assert ih.sha256(index) == index_digest, "read-only collection observation refreshed the actual integration index"
    assert len(mh.records(rp, body, "managed.applied")) == 1
    (sh.ws_of(body) / "result.txt").write_text("user dirty bytes\n")
    sh.af(rp, "continue", "--run", body["run"])
    assert not global_marker.exists()
    assert not mh.records(rp, body, "evidence.tree")[-1]["payload"]["clean"]


def _collected_then_dirtied(af_bin: Path, tmp_path: Path):
    """A managed run whose collection applied, with the integration workspace dirtied so `continue` reaches the render step."""
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body, {"AF_TEST_MANAGED_PAUSE": "checkout"})
    mh.allocated(rp, body)
    mh.wait(lambda: _paused(process))
    process.kill()
    process.communicate(timeout=10)
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert result.returncode == 0, result.stdout + result.stderr
    assert len(mh.records(rp, body, "managed.applied")) == 1
    (sh.ws_of(body) / "result.txt").write_text("user dirty bytes\n")
    return rp, body


def _managed_copy(rp, run: str) -> Path:
    """The run-directory copy the latest managed `render.emitted` records (`render_ref.path`): its per-launch name."""
    emitted = [r["payload"] for r in sh.of_type(rp, run, "render.emitted")
               if r["payload"]["render_ref"]["path"].rpartition("/")[2].startswith("managed")]
    assert emitted, sh.of_type(rp, run, "render.emitted")
    prefix = f"runs/{run}/render/"
    path = emitted[-1]["render_ref"]["path"]
    assert path.startswith(prefix) and "/" not in path[len(prefix):], path
    return sh.ledger_path(rp, run).parent / "render" / path[len(prefix):]


def test_continue_with_an_unrecomputable_managed_render_copy_is_blocked_bundle_invalid(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — managed render의 digest는 원장 prefix에서 다시 계산한 본문이 아니라 prefix + managed 접미부라, 그 `render.emitted`가
    기록한 `render_ref.path`의 사본(시작마다 따로 이름 붙은 `render/managed-<invocation>-<attempt>.md`)이 없어지면 `continue`는 사본을
    다시 만들지 못하고 그 판정으로는 원장에 아무것도 덧붙이지 않고(`continue`가 먼저 하는 dirty tree 관찰 `evidence.tree` 한 건만
    남는다) `blocked(bundle_invalid)`로 닫는다(fail-closed). 사본의 바이트를 되돌리면 같은 run은 `render`다.

    The one `evidence.tree` record appended is the work-tree observation `continue` makes before the
    render step (the control run appends the same one); it is not a render or blocked record.
    """
    rp, body = _collected_then_dirtied(af_bin, tmp_path)
    run = body["run"]
    ledger = sh.ledger_path(rp, run)
    managed = _managed_copy(rp, run)
    assert managed.name != "managed.md" and managed.name.startswith("managed-"), managed
    saved = managed.read_bytes()
    managed.unlink()
    before = ledger.read_bytes()
    blocked = sh.af(rp, "continue", "--run", run)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    assert sh.report(blocked)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}, blocked.stdout
    # `continue` first observes the dirtied tree (one `evidence.tree`, as in the control below);
    # the refusal itself appends nothing: no render, no bundle fact, no block record.
    after = ledger.read_bytes()
    assert after.startswith(before)
    assert [json.loads(line)["type"] for line in after[len(before):].splitlines()] == ["evidence.tree"], after[len(before):]
    assert len(sh.of_type(rp, run, "render.emitted")) == 2
    assert not managed.exists(), "the managed copy was recomputed from the ledger prefix"
    # Control: the same run with the recorded bytes back does not answer bundle_invalid.
    managed.write_bytes(saved)
    control = sh.af(rp, "continue", "--run", run)
    assert control.returncode == 0, control.stdout + control.stderr
    assert sh.report(control)["decision"] == {"decision": "render"}, control.stdout
    assert managed.read_bytes() == saved


def _as_old_format_ledger(rp, run: str) -> Path:
    """The same run as an older kit wrote it: the managed render's copy is the fixed-name `render/managed.md` and
    its `render.emitted.render_ref.path` says so (the ledger format is the same; only that value differs)."""
    copy = _managed_copy(rp, run)
    old = copy.with_name("managed.md")
    old_ref = f"runs/{run}/render/managed.md"
    rows = gh.strip(sh.records(rp, run))
    changed = 0
    for row in rows:
        ref = row["payload"].get("render_ref") if row["type"] == "render.emitted" else None
        if ref and ref["path"].rpartition("/")[2] == copy.name:
            ref["path"] = old_ref
            changed += 1
    assert changed == 1
    sh.ledger_path(rp, run).write_bytes(lf.ledger_bytes(lf.seal(run, rows)))
    copy.rename(old)
    return old


@pytest.mark.parametrize("copy", ["present", "missing"])
def test_continue_keeps_the_copy_or_blocked_behaviour_for_an_old_format_managed_render_ref(af_bin: Path, tmp_path: Path, copy):
    """원장 해당 없음 — 호환: 시작마다 이름을 붙이기 전 kit이 쓴 원장(`render.emitted.render_ref.path`가 `runs/<run>/render/managed.md`)은
    지금도 같은 규칙으로 읽는다. 사본이 있고 digest가 맞으면 `render`(사본 그대로), 없으면 `blocked(bundle_invalid)`이며 그 판정으로
    원장에 덧붙는 것은 `continue`의 dirty tree 관찰 `evidence.tree` 한 건뿐이다. 원장 형식은 같고 `render_ref.path`의 값만 다르다."""
    rp, body = _collected_then_dirtied(af_bin, tmp_path)
    run = body["run"]
    ledger = sh.ledger_path(rp, run)
    old = _as_old_format_ledger(rp, run)
    saved = old.read_bytes()
    assert sh.af(rp, "replay", "--run", run).returncode == 0
    if copy == "missing":
        old.unlink()
    before = ledger.read_bytes()
    result = sh.af(rp, "continue", "--run", run)
    after = ledger.read_bytes()
    assert after.startswith(before)
    assert [json.loads(line)["type"] for line in after[len(before):].splitlines()] == ["evidence.tree"], after[len(before):]
    if copy == "present":
        assert result.returncode == 0, result.stdout + result.stderr
        assert sh.report(result)["decision"] == {"decision": "render"}, result.stdout
        assert old.read_bytes() == saved
    else:
        assert result.returncode == 2, result.stdout + result.stderr
        assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}, result.stdout
        assert not old.exists(), "the managed copy was recomputed from the ledger prefix"


def test_controller_records_managed_handoff_for_existing_continuation(af_bin: Path, tmp_path: Path):
    rp, body = mh.setup(af_bin, tmp_path)
    process = mh.start(rp, body)
    mh.allocated(rp, body)
    result = mh.finish(process)
    checkpoints = mh.records(rp, body, "handoff.written")
    assert len(checkpoints) == 1
    assert checkpoints[0]["payload"]["valid"] and checkpoints[0]["payload"]["final"]
    assert any(r["payload"]["sha"] == result["candidate"] and r["payload"]["clean"]
               for r in mh.records(rp, body, "evidence.tree"))


@pytest.mark.parametrize("bad", ["missing", "schema"])
def test_stopped_invalid_handoff_is_abort_only_without_relaunch(af_bin: Path, tmp_path: Path, bad):
    tail = '\nPath(".agent-flow-scratch/handoff.json").unlink()\n' if bad == "missing" else '\nPath(".agent-flow-scratch/handoff.json").write_text("{")\n'
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + tail)
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    allocated_task = mh.records(rp, body, "managed.allocated")[0]["task"]
    process.communicate(timeout=45)
    assert process.returncode == 2
    assert mh.records(rp, body, "managed.stopped")[0]["payload"]["quiescent"]
    assert mh.records(rp, body, "task.failed")[0]["payload"]["cause"] == "invalid_output"
    row = next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])
    assert row["recovery"]["class"] == "abort_only" and row["recovery"]["state"] == "managed_unknown"
    repeat = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    assert repeat.returncode == 0, repeat.stdout + repeat.stderr
    assert json.loads(repeat.stdout.splitlines()[0]) == {"run": body["run"], "task": allocated_task, "attempt": allocation["attempt"], "result": "already_closed", "cause": "invalid_output"}
    assert sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "codex").returncode == 2
    assert len(mh.records(rp, body, "worker.started")) == 1
    assert not mh.records(rp, body, "managed.applied")
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]


def test_first_unit_open_decisions_refuses_before_publication(af_bin: Path, tmp_path: Path):
    tail = '''
path = Path(".agent-flow-scratch/handoff.json")
handoff = json.loads(path.read_text())
handoff["open_decisions"] = [{"id": "need-user", "question": "Choose behavior", "options": ["A", "B"], "blocking": True}]
path.write_text(json.dumps(handoff))
'''
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + tail)
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    out, err = process.communicate(timeout=45)
    # Refuse the unsupported declaration before either ref can publish it,
    # even if a later continuation would reject the now-open decision.
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]
    task_ref = subprocess.run(["/usr/bin/git", "show-ref", "--verify", "--quiet", allocation["task_ref"]], cwd=rp.leader, capture_output=True, timeout=10)
    assert task_ref.returncode == 1, "unsupported handoff published a task ref"
    assert process.returncode == 2, out + err
    report = json.loads(out.splitlines()[0])
    assert (report["result"], report["cause"], report["attempt"]) == ("closed", "invalid_output", allocation["attempt"]), report
    assert report["generation_preserved"] is True and "unsupported open_decisions" in report["detail"], report
    assert mh.records(rp, body, "managed.stopped")[0]["payload"]["quiescent"]
    assert mh.records(rp, body, "task.failed")[0]["payload"]["cause"] == "invalid_output"
    assert not mh.records(rp, body, "managed.collected")
    assert not mh.records(rp, body, "managed.applied")
    assert not mh.records(rp, body, "decision.opened")
    row = next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])
    assert row["recovery"]["class"] == "abort_only" and row["recovery"]["state"] == "managed_unknown"
    assert Path(allocation["path"]).is_dir()


def test_managed_worker_provider_gets_the_isolation_flags_that_stand_in_for_bare(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #12 K6′(2026-11-08): 구독 spawn 경로는 `--bare`(OAuth 미사용)를 쓰지 않는다. 대신 reviewer와 같은 provider launcher의 격리 플래그가 저장소 확장(사용자 config·project doc·skill 지시)을 끈다. Codex worker의 실제 argv에 그 플래그가 있어야 한다."""
    program = mh.FINISH.replace(
        'git("add", "result.txt")',
        'Path("argv.json").write_text(json.dumps(sys.argv[1:]))\ngit("add", "result.txt", "argv.json")', 1)
    rp, body = mh.setup(af_bin, tmp_path, program)
    process = mh.start(rp, body)
    mh.allocated(rp, body)
    result = mh.finish(process)
    argv = json.loads(subprocess.check_output(
        ["git", "--git-dir", str(rp.common), "show", f"{result['candidate']}:argv.json"], text=True))
    for flag in ("--ignore-user-config", "project_doc_max_bytes=0", "skills.include_instructions=false", "--ephemeral"):
        assert flag in argv, argv
