from __future__ import annotations

import fcntl
import hashlib
import json
import os
import shutil
import signal
import stat
import subprocess
from pathlib import Path

import pytest

from afdesk import harness


def _old_af_bin() -> Path:
    cand = Path("/var/tmp/afdesk/bin/af-4543c89")
    if "AF_OLD_BIN" not in os.environ and cand.is_file():
        return cand
    return harness.old_af_bin()


def _repo_id(common: Path) -> str:
    canonical = str(common.resolve())
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()[:12]


def _sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _spec_file(base: Path) -> Path:
    p = base / "spec.md"
    if not p.exists():
        p.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return p


def test_project_add_installs_kit(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    assert not (repo.common / "agent-flow" / "kit" / "bin" / "af").exists()

    res = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res.returncode == 0, res.stderr
    data = json.loads(res.stdout)
    assert data["kit"]["action"] == "installed"
    assert "afdesk/1" in data["kit"]["capabilities"]
    assert "afdesk/2" in data["kit"]["capabilities"]
    assert (repo.common / "agent-flow" / "kit" / "bin" / "af").is_file()

    res2 = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res2.returncode == 0, res2.stderr
    data2 = json.loads(res2.stdout)
    assert data2["kit"]["action"] == "current"

    repo_dis = harness.new_repo(tmp_path / "repo_dis", binary=af, state_root=state, home=home, install=False)
    res_dis = harness.run_af_env(
        ["project", "add"],
        cwd=repo_dis.path,
        state_root=state,
        home=home,
        binary=seam_af,
        env={"AF_TEST_DISABLE": "kit_check"},
    )
    assert res_dis.returncode == 0, res_dis.stderr
    assert not (repo_dis.common / "agent-flow" / "kit" / "bin" / "af").exists()


def test_first_start_installs_kit(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    assert not (repo.common / "agent-flow" / "kit" / "bin" / "af").exists()
    assert not (repo.common / "agent-flow" / "project.json").exists()

    for args, message in (
        (["--unknown-flag"], "unexpected argument"),
        (["--no-approval"], "CI principal"),
        (["--spec", "missing.md"], "missing.md"),
        (["--flow", "bugfix@1", "--reason", "ghp_" + "x" * 36], "secret-shaped"),
        (["--title", "ghp_" + "x" * 36], "secret-shaped"),
        (["--title", "x" * 65537], "64 KiB cap"),
        (["--title", "--host=" + "x" * 65537], "64 KiB cap"),
        (["--flow", "missing-flow@99", "--reason", "test"], "not in the kit routing table"),
        (["--composition", harness.DEFAULT_COMPOSITION, "--profile", ":bad"], "--profile takes <id>[:<root>]"),
        (["--composition", "kit-only@1", "--spec", str(_spec_file(tmp_path))], "no composition"),
    ):
        res_bad = harness.run_af_env(
            ["start", *args],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={"AF_HUMAN_SURFACE": "1"},
        )
        assert res_bad.returncode == 2, res_bad.stderr
        assert message in res_bad.stderr
        assert not (repo.common / "agent-flow" / "kit" / "bin" / "af").exists()
        assert not (repo.common / "agent-flow" / "project.json").exists()

    spec = _spec_file(repo.path)
    res = harness.run_af_env(
        ["start", "--allow-dirty", "--spec", str(spec), "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res.returncode == 0, res.stderr
    assert "af: kit installed" in res.stderr
    assert (repo.common / "agent-flow" / "kit" / "bin" / "af").is_file()
    assert (repo.common / "agent-flow" / "project.json").is_file()

    runs_dir = repo.common / "agent-flow" / "runs"
    assert runs_dir.is_dir()
    run_dirs = [d for d in runs_dir.iterdir() if d.is_dir()]
    assert len(run_dirs) == 1
    ledger = run_dirs[0] / "ledger.jsonl"
    assert ledger.is_file()
    lines = [json.loads(line) for line in ledger.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert len(lines) >= 1
    assert lines[0]["type"] == "run.created"

    repo_dis = harness.new_repo(tmp_path / "repo_dis", binary=af, state_root=state, home=home, install=False)
    spec_dis = _spec_file(repo_dis.path)
    res_dis = harness.run_af_env(
        ["start", "--allow-dirty", "--spec", str(spec_dis), "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo_dis.path,
        state_root=state,
        home=home,
        binary=seam_af,
        env={"AF_TEST_DISABLE": "kit_check"},
    )
    assert res_dis.returncode == 2, res_dis.stderr
    assert "no installation in" in res_dis.stderr
    assert not (repo_dis.common / "agent-flow" / "kit" / "bin" / "af").exists()


def test_old_kit_upgraded_when_idle(tmp_path: Path):
    af = harness.default_af_bin()
    old_af = _old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    curl = tmp_path / "pinned-curl"
    curl.write_text("#!/bin/sh\nprintf 'curl fixture\\n'\n", encoding="utf-8")
    curl.chmod(0o755)
    old_tools, new_tools = tmp_path / "old-tools", tmp_path / "new-tools"
    for directory in (old_tools, new_tools):
        directory.mkdir()
        node = directory / "node"
        node.write_text("#!/bin/sh\nprintf 'node fixture\\n'\n", encoding="utf-8")
        node.chmod(0o755)
    repo = harness.new_repo(
        tmp_path / "repo", binary=old_af, state_root=state, home=home,
        env={"PATH": f"{old_tools}:/usr/bin:/bin"},
        install_args=["--ci", "--toolchain", f"curl={curl}"],
    )

    kit_rec = json.loads((repo.common / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    assert "afdesk/1" not in kit_rec["kit"].get("capabilities", [])
    assert kit_rec["toolchain"]["curl"]["path"] == str(curl.resolve())
    assert kit_rec["toolchain"]["node"]["path"] == str((old_tools / "node").resolve())
    old_tools.rename(tmp_path / "retired-tools")

    res = harness.run_af_env(
        ["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af,
        env={"PATH": f"{new_tools}:/usr/bin:/bin"},
    )
    assert res.returncode == 0, res.stderr
    data = json.loads(res.stdout)
    assert data["kit"]["action"] == "upgraded"
    assert "afdesk/1" in data["kit"]["capabilities"]
    assert "afdesk/2" in data["kit"]["capabilities"]

    upgraded_rec = json.loads((repo.common / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    assert "afdesk/2" in upgraded_rec["kit"]["capabilities"]
    assert upgraded_rec["binary"]["sha256"] == hashlib.sha256(af.read_bytes()).hexdigest()
    assert upgraded_rec["toolchain"]["curl"] == kit_rec["toolchain"]["curl"]
    assert upgraded_rec["toolchain"]["node"]["path"] == str((new_tools / "node").resolve())


def test_executing_old_kit_blocks_upgrade_without_unfinished_runs(tmp_path: Path):
    af = harness.default_af_bin()
    old_af = _old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home, install=True)
    runtime = repo.common / "agent-flow"
    kit = runtime / "kit"
    binary = kit / "bin" / "af"
    journal = kit / "install.journal.json"
    record = kit / "kit.json"
    before = binary.stat()
    journal_before = journal.read_bytes()
    record_before = record.read_bytes()

    with harness.popen_af_env(
        ["hook", "guard-host-worktree"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=binary,
        stdin=subprocess.PIPE,
    ) as running:
        try:
            assert Path(f"/proc/{running.pid}/exe").samefile(binary)
            result = harness.run_af_env(
                ["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af
            )
            assert result.returncode == 78, result.stderr
            assert "a process is executing the installed kit" in result.stderr
            assert json.loads(result.stdout)["kit"]["action"] == "blocked"
            assert running.poll() is None
        finally:
            running.kill()
            running.communicate(timeout=10)

    after = binary.stat()
    assert (after.st_dev, after.st_ino, after.st_mode) == (before.st_dev, before.st_ino, before.st_mode)
    assert journal.read_bytes() == journal_before
    assert record.read_bytes() == record_before
    assert not (runtime / "project.json").exists()


def test_old_kit_with_unfinished_run_is_78(tmp_path: Path):
    af = harness.default_af_bin()
    old_af = _old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home, install=True)
    run = harness.start_run(repo, binary=old_af, state_root=state, home=home)

    kit_bin = repo.common / "agent-flow" / "kit" / "bin" / "af"
    initial_sha = hashlib.sha256(kit_bin.read_bytes()).hexdigest()

    spec = _spec_file(repo.path)
    res_start = harness.run_af_env(
        ["start", "--allow-dirty", "--spec", str(spec), "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_start.returncode == 78, res_start.stderr
    assert "kit_upgrade_blocked" in res_start.stderr
    assert hashlib.sha256(kit_bin.read_bytes()).hexdigest() == initial_sha

    res_add = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_add.returncode == 78, res_add.stderr
    assert "kit_upgrade_blocked" in res_add.stderr
    data_add = json.loads(res_add.stdout)
    assert data_add["kit"]["action"] == "blocked"
    assert hashlib.sha256(kit_bin.read_bytes()).hexdigest() == initial_sha

    res_abort = harness.run_af_env(["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_abort.returncode == 0, res_abort.stderr

    res_add2 = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_add2.returncode == 0, res_add2.stderr
    data2 = json.loads(res_add2.stdout)
    assert data2["kit"]["action"] == "upgraded"
    assert hashlib.sha256(kit_bin.read_bytes()).hexdigest() != initial_sha


def test_kit_difference_is_visible(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    assert _sha256_file(af) != _sha256_file(seam_af)
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home, install=True)

    harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    expected_id = _repo_id(repo.common)
    seam_sha = _sha256_file(seam_af)
    af_sha = _sha256_file(af)

    res_list = harness.run_af_env(["project", "list"], cwd=home, state_root=state, home=home, binary=af)
    assert res_list.returncode == 0, res_list.stderr
    data_list = json.loads(res_list.stdout)
    proj_entry = next(p for p in data_list["projects"] if p["id"] == expected_id)
    assert proj_entry["kit"]["differs_from_machine"] is True
    assert proj_entry["kit"]["digest"] == seam_sha

    res_doc = harness.run_af_env(["doctor", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert res_doc.returncode == 0, res_doc.stderr
    data_doc = json.loads(res_doc.stdout)
    assert data_doc["self"]["sha256"] == af_sha
    assert Path(data_doc["self"]["exe"]).resolve() == af.resolve()
    assert data_doc["self"]["version"]
    doc_entry = next(p for p in data_doc["projects"] if p["id"] == expected_id)
    assert doc_entry["project"] == {"id": expected_id, "registered": True}
    assert doc_entry["state_root"] == {
        "resolved": str(state), "source": "env", "pinned": str(state), "mismatch": False,
    }
    assert doc_entry["kit"]["differs_from_machine"] is True
    assert doc_entry["kit"]["digest"] == seam_sha
    assert doc_entry["kit"]["upgradable"] is True

    res_board = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)
    assert res_board.returncode == 0, res_board.stderr
    data_board = json.loads(res_board.stdout)
    board_entry = next(p for p in data_board["projects"] if p["id"] == expected_id)
    assert board_entry["kit"]["differs_from_machine"] is True

    res_single = harness.run_af_env(
        ["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af,
        env={"AF_MACHINE_SHA256": seam_sha},
    )
    assert res_single.returncode == 0, res_single.stderr
    data_single = json.loads(res_single.stdout)
    assert data_single["self"]["sha256"] == seam_sha
    assert data_single["self"]["sha256"] != af_sha
    assert data_single["kit"]["differs_from_machine"] is True

    kit_bin = repo.common / "agent-flow" / "kit" / "bin" / "af"
    for spoofed_sha in (af_sha, seam_sha, "0" * 64):
        direct = harness.run_af_env(
            ["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=kit_bin,
            env={"AF_MACHINE_SHA256": spoofed_sha},
        )
        assert direct.returncode == 0, direct.stderr
        direct_data = json.loads(direct.stdout)
        assert direct_data["self"]["sha256"] == seam_sha
        assert direct_data["kit"]["differs_from_machine"] is False

    spec = _spec_file(repo.path)
    res_start = harness.run_af_env(
        ["start", "--allow-dirty", "--spec", str(spec), "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_start.returncode == 0, res_start.stderr
    assert json.loads(res_start.stdout.splitlines()[0])["self"]["sha256"] == seam_sha

    res_after = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_after.returncode == 0, res_after.stderr
    data_after = json.loads(res_after.stdout)
    assert data_after["self"]["sha256"] == seam_sha


def test_install_all_skips_busy(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    old_af = _old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home, install=True)
    harness.run_af_env(["project", "add"], cwd=repo1.path, state_root=state, home=home, binary=af)

    repo2 = harness.new_repo(tmp_path / "repo2", binary=seam_af, state_root=state, home=home, install=True)
    harness.run_af_env(["project", "add"], cwd=repo2.path, state_root=state, home=home, binary=af)

    repo3 = harness.new_repo(tmp_path / "repo3", binary=old_af, state_root=state, home=home, install=True)
    harness.run_af_env(
        ["project", "add"],
        cwd=repo3.path,
        state_root=state,
        home=home,
        binary=seam_af,
        env={"AF_TEST_DISABLE": "kit_check"},
    )
    run3 = harness.start_run(repo3, binary=old_af, state_root=state, home=home)

    kit2_bin = repo2.common / "agent-flow" / "kit" / "bin" / "af"
    kit3_bin = repo3.common / "agent-flow" / "kit" / "bin" / "af"
    seam_sha = _sha256_file(seam_af)
    old_sha = _sha256_file(old_af)
    af_sha = _sha256_file(af)

    assert _sha256_file(kit2_bin) == seam_sha
    assert _sha256_file(kit3_bin) == old_sha

    res = harness.run_af_env(["install", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert res.returncode == 4, res.stderr
    data = json.loads(res.stdout)

    id1 = _repo_id(repo1.common)
    id2 = _repo_id(repo2.common)
    id3 = _repo_id(repo3.common)

    assert any(p["id"] == id1 for p in data["current"])
    assert any(p["id"] == id2 for p in data["upgraded"])
    skipped_3 = next((p for p in data["skipped"] if p["id"] == id3), None)
    assert skipped_3 is not None
    assert skipped_3["why"] == "kit_upgrade_blocked"
    assert run3.run_id in skipped_3["unfinished_runs"]

    assert _sha256_file(kit2_bin) == af_sha
    assert _sha256_file(kit3_bin) == old_sha


def test_pause_needs_afdesk_2(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home, install=True)
    run = harness.start_run(repo, binary=af, state_root=state, home=home)

    kit_json_path = repo.common / "agent-flow" / "kit" / "kit.json"
    kit_info = json.loads(kit_json_path.read_text(encoding="utf-8"))
    kit_info["kit"]["capabilities"] = ["afdesk/1"]
    kit_json_path.write_text(json.dumps(kit_info), encoding="utf-8")

    ledger_path = repo.common / "agent-flow" / "runs" / run.run_id / "ledger.jsonl"
    before_bytes = ledger_path.read_bytes()

    res_pause = harness.run_af_env(
        ["pause", "--run", run.run_id],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_pause.returncode == 78, res_pause.stderr
    assert "kit_too_old" in res_pause.stderr
    assert ledger_path.read_bytes() == before_bytes

    ctl_path = repo.common / "agent-flow" / "control.jsonl"
    before_control = ctl_path.read_bytes() if ctl_path.exists() else None
    claim = harness.run_af_env(
        ["host", "claim", "--origin", "card:kit", "--host", "desk"],
        cwd=repo.path, state_root=state, home=home, binary=af,
    )
    assert claim.returncode == 78, claim.stderr
    assert "kit_too_old" in claim.stderr
    assert (ctl_path.read_bytes() if ctl_path.exists() else None) == before_control

    res_dis = harness.run_af_env(
        ["pause", "--run", run.run_id],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=seam_af,
        env={"AF_TEST_DISABLE": "relay_capability"},
    )
    assert res_dis.returncode == 2, res_dis.stderr
    assert ledger_path.read_bytes() == before_bytes


    spec = _spec_file(repo.path)
    res_start = harness.run_af_env(
        ["start", "--allow-dirty", "--spec", str(spec), "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_start.returncode == 0, res_start.stderr
    assert json.loads(res_start.stdout.splitlines()[0])["self"]["sha256"] == _sha256_file(seam_af)


def test_install_matches_target_and_preserves_hosts(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)

    def invoke(args, cwd=tmp_path, binary=af):
        return harness.run_af_env(args, cwd=cwd, state_root=state, home=home, binary=binary)

    for args in (["install", "--help"], ["install", "--all", "--help"],
                 ["install", "--all", "--help", "--project"]):
        result = invoke(args)
        assert result.returncode == 0, result.stderr
        assert "usage:" in result.stdout.lower()
    result = invoke(["install", "--project", "missing", "--all"])
    assert result.returncode == 2, result.stderr
    assert "--all" in result.stderr

    result = invoke(["install", "--root", "repo", "--hosts", "codex", "--no-hooks"], binary=seam_af)
    assert result.returncode == 0, result.stderr
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(tmp_path / "linked"))
    assert wt.returncode == 0, wt.stderr
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
    before = kit_json.read_bytes()
    result = invoke(["install"], cwd=tmp_path / "linked")
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == f"worktree install skipped: {repo.path}"
    assert kit_json.read_bytes() == before
    assert json.loads(before)["binary"]["sha256"] == _sha256_file(seam_af)

    result = invoke(["install", "--project", str(repo.path)])
    assert result.returncode == 0, result.stderr
    record = json.loads(kit_json.read_bytes())
    assert record["binary"]["sha256"] == _sha256_file(af)
    assert set(record["host_registrations"]) == {"codex"}
    assert record["hooks"]["enabled"] is False


def test_current_kit_reinstall_preserves_hosts(tmp_path: Path):
    af = harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(
        tmp_path / "repo", binary=af, state_root=state, home=home,
        install_args=("--hosts", "codex", "--no-hooks"),
    )
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
    before = json.loads(kit_json.read_text(encoding="utf-8"))
    assert before["binary"]["sha256"] == _sha256_file(af)
    assert set(before["host_registrations"]) == {"codex"}
    assert before["hooks"]["enabled"] is False
    for args, cwd in (
        (["install", "--project", str(repo.path)], home),
        (["install"], repo.path),
        (["project", "add"], repo.path),
        (["install", "--all"], home),
    ):
        result = harness.run_af_env(args, cwd=cwd, binary=af, state_root=state, home=home)
        assert result.returncode == 0, result.stderr
        after = json.loads(kit_json.read_text(encoding="utf-8"))
        assert after["host_registrations"] == before["host_registrations"]
        assert after["hooks"] == before["hooks"]


def test_install_upgrades_after_corrupt_ledger_abort(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    old_af = _old_af_bin()
    assert _sha256_file(old_af) != _sha256_file(seam_af)
    assert _sha256_file(af) != _sha256_file(seam_af)
    state, home = tmp_path / "state", tmp_path / "home"
    fault_env = {"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"}

    repo_old = harness.new_repo(tmp_path / "repo_old", binary=old_af, state_root=state, home=home)
    run_old = harness.start_run(repo_old, binary=old_af, state_root=state, home=home)
    old_kit_bin = repo_old.common / "agent-flow" / "kit" / "bin" / "af"
    assert _sha256_file(old_kit_bin) == _sha256_file(old_af)

    pre_add = harness.run_af_env(
        ["project", "add"], cwd=repo_old.path, binary=seam_af, state_root=state, home=home,
        env=fault_env,
    )
    assert pre_add.returncode == 1, pre_add.stdout + pre_add.stderr
    assert _sha256_file(old_kit_bin) == _sha256_file(old_af)

    abort_old = harness.run_af_env(
        ["abort", "--run", run_old.run_id], cwd=repo_old.path, binary=seam_af,
        state_root=state, home=home, env=fault_env,
    )
    assert abort_old.returncode == 0, abort_old.stdout + abort_old.stderr
    assert harness.parse_report(abort_old)["action"] == "marker_written"
    marker_old = repo_old.common / "agent-flow" / "runs" / run_old.run_id / "aborted.json"
    assert json.loads(marker_old.read_text(encoding="utf-8"))["kind"] == "corrupt"

    post_add = harness.run_af_env(
        ["project", "add"], cwd=repo_old.path, binary=seam_af, state_root=state, home=home,
        env=fault_env,
    )
    assert post_add.returncode == 0, post_add.stdout + post_add.stderr
    assert json.loads(post_add.stdout)["kit"]["action"] == "upgraded"
    assert _sha256_file(old_kit_bin) == _sha256_file(seam_af)

    repo_new = harness.new_repo(tmp_path / "repo_new", binary=af, state_root=state, home=home)
    run_new = harness.start_run(repo_new, binary=af, state_root=state, home=home)
    new_kit_bin = repo_new.common / "agent-flow" / "kit" / "bin" / "af"
    assert _sha256_file(new_kit_bin) == _sha256_file(af)

    pre_install = harness.run_af_env(
        ["install", "--project", str(repo_new.path)], cwd=home, binary=seam_af,
        state_root=state, home=home, env=fault_env,
    )
    assert pre_install.returncode == 1, pre_install.stdout + pre_install.stderr
    assert _sha256_file(new_kit_bin) == _sha256_file(af)

    abort_new = harness.run_af_env(
        ["abort", "--run", run_new.run_id], cwd=repo_new.path, binary=seam_af,
        state_root=state, home=home, env=fault_env,
    )
    assert abort_new.returncode == 0, abort_new.stdout + abort_new.stderr
    assert harness.parse_report(abort_new)["action"] == "marker_written"
    marker_new = repo_new.common / "agent-flow" / "runs" / run_new.run_id / "aborted.json"
    assert json.loads(marker_new.read_text(encoding="utf-8"))["kind"] == "corrupt"

    post_install = harness.run_af_env(
        ["install", "--project", str(repo_new.path)], cwd=home, binary=seam_af,
        state_root=state, home=home, env=fault_env,
    )
    assert post_install.returncode == 0, post_install.stdout + post_install.stderr
    assert _sha256_file(new_kit_bin) == _sha256_file(seam_af)


def test_start_host_upgrades_afdesk_1_kit_only_when_idle(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    spec = _spec_file(tmp_path)
    for busy in (True, False):
        repo = harness.new_repo(tmp_path / str(busy), binary=seam_af, state_root=state, home=home)
        if busy:
            run = harness.start_run(repo, binary=seam_af, state_root=state, home=home)
        kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
        record = json.loads(kit_json.read_text(encoding="utf-8"))
        record["kit"]["capabilities"] = ["afdesk/1"]
        kit_json.write_text(json.dumps(record), encoding="utf-8")
        command = [
            "start", "--request-id", "0192f3a4-5b6c-7000-8000-000000000121",
            "--origin", "card:host", "--host", "desk",
            "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec),
        ]
        if busy:
            m2 = harness.run_af_env(
                [*command, "--exec-arg", "--project=/missing-target"], cwd=repo.path, binary=af,
                state_root=state, home=home,
            )
            assert m2.returncode == 78 and "kit_upgrade_blocked" in m2.stderr, m2
            assert json.loads(kit_json.read_text(encoding="utf-8")) == record
            result = harness.run_af_env(command, cwd=repo.path, binary=af, state_root=state, home=home)
            after = json.loads(kit_json.read_text(encoding="utf-8"))
            assert result.returncode == 78 and "kit_upgrade_blocked" in result.stderr, result
            assert run.run_id in result.stderr
            assert after == record
        else:
            result = harness.run_af_env(
                [*command, "--exec-arg", "--project=/missing-target"], cwd=repo.path, binary=af,
                state_root=state, home=home,
            )
            after = json.loads(kit_json.read_text(encoding="utf-8"))
            assert result.returncode == 0, result.stderr
            assert "kit upgraded" in result.stderr
            assert "afdesk/2" in after["kit"]["capabilities"]
            assert "afdesk/3" in after["kit"]["capabilities"]
            assert after["binary"]["sha256"] == _sha256_file(af)
            board = harness.run_af_env(
                ["status", "--board"], cwd=repo.path, binary=af, state_root=state, home=home,
            )
            card = json.loads(board.stdout)["cards"][0]
            assert card["host"] == "desk"
            assert card["exec_args"] == ["--project=/missing-target"]


def test_start_uses_d8_spec_path_before_install_and_in_plan(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(
        tmp_path / "repo", binary=af, state_root=state, home=home, install=False,
    )
    spec = repo.path / ".agent-flow" / "spec.md"
    spec.parent.mkdir(exist_ok=True)
    outside = _spec_file(tmp_path)
    command = [
        "start", "--allow-dirty", "--spec", "./x/../.agent-flow/spec.md",
        "--composition", harness.DEFAULT_COMPOSITION,
    ]
    log = tmp_path / "kit-check.log"
    spec.symlink_to(outside)
    for problem in ("symlink", "oversize"):
        if problem == "oversize":
            spec.unlink()
            spec.write_text(harness.DEFAULT_SPEC + "\n" * (1024 * 1024), encoding="utf-8")
        result = harness.run_af_env(
            command, cwd=repo.path, binary=af, state_root=state, home=home,
            env={"AF_HUMAN_SURFACE": "1", "AF_TEST_FAULT": "kit.checked:fail",
                 "AF_TEST_FAULT_LOG": str(log)},
        )
        assert result.returncode == 2, result.stderr
        assert harness.parse_report(result)["refused"] == "spec_invalid"
        assert not log.exists()
        assert not (repo.common / "agent-flow" / "kit" / "kit.json").exists()
        assert not (repo.common / "agent-flow" / "project.json").exists()
    spec.write_bytes(outside.read_bytes())
    result = harness.run_af_env(command, cwd=repo.path, binary=af, state_root=state, home=home)
    assert result.returncode == 0, result.stdout + result.stderr
    assert not (repo.path / "x").exists()


def test_start_rewrites_c0_spec_path_for_afdesk_1_relay(tmp_path: Path):
    af = harness.default_af_bin()
    old_af = _old_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home, install=True)
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
    record = json.loads(kit_json.read_text(encoding="utf-8"))
    record["kit"]["capabilities"] = ["afdesk/1"]
    kit_json.write_text(json.dumps(record), encoding="utf-8")

    spec = repo.path / ".agent-flow" / "spec.md"
    spec.parent.mkdir(exist_ok=True)
    outside = _spec_file(tmp_path)
    command = [
        "start", "--allow-dirty", "--spec", "./x/../.agent-flow/spec.md",
        "--composition", harness.DEFAULT_COMPOSITION,
    ]

    direct_old = harness.run_af_env(command, cwd=repo.path, binary=old_af, state_root=state, home=home)
    assert direct_old.returncode == 2, direct_old.stdout + direct_old.stderr
    assert harness.parse_report(direct_old)["refused"] == "spec_invalid"
    assert not (repo.common / "agent-flow" / "project.json").exists()

    refused_comp = harness.run_af_env(
        ["start", "--spec", str(outside), "--composition", "missing@1"],
        cwd=repo.path, binary=af, state_root=state, home=home,
    )
    assert refused_comp.returncode == 2, refused_comp.stdout + refused_comp.stderr
    assert harness.parse_report(refused_comp)["refused"] == "unknown_composition"
    assert not (state / "control.jsonl").exists()
    assert not (repo.common / "agent-flow" / "project.json").exists()
    assert not (repo.common / "agent-flow" / "control.jsonl").exists()
    assert not (repo.common / "agent-flow" / "kit-start.lock").exists()
    assert kit_json.read_text(encoding="utf-8") == json.dumps(record)

    spec.symlink_to(outside)
    refused_sym = harness.run_af_env(command, cwd=repo.path, binary=af, state_root=state, home=home)
    assert refused_sym.returncode == 2, refused_sym.stdout + refused_sym.stderr
    assert harness.parse_report(refused_sym)["refused"] == "spec_invalid"
    assert not (repo.common / "agent-flow" / "project.json").exists()

    spec.unlink()
    spec.write_bytes(outside.read_bytes())
    relayed = harness.run_af_env(command, cwd=repo.path, binary=af, state_root=state, home=home)
    assert relayed.returncode == 0, relayed.stdout + relayed.stderr
    assert not (repo.path / "x").exists()
    assert _sha256_file(repo.common / "agent-flow" / "kit" / "bin" / "af") == _sha256_file(old_af)
    assert (repo.common / "agent-flow" / "project.json").is_file()
    runs = [d for d in (repo.common / "agent-flow" / "runs").iterdir() if d.is_dir()]
    assert len(runs) == 1
    assert (runs[0] / "ledger.jsonl").is_file()


@pytest.mark.parametrize("capabilities", [["afdesk/1"], ["afdesk/1", "afdesk/2"]])
def test_installed_route_is_revalidated_before_registration(tmp_path: Path, capabilities: list[str]):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=_old_af_bin(), state_root=state, home=home)
    runtime = repo.common / "agent-flow"
    kit_json = runtime / "kit" / "kit.json"
    record = json.loads(kit_json.read_bytes())
    record["kit"]["capabilities"] = capabilities
    kit_json.write_text(json.dumps(record), encoding="utf-8")
    route = tmp_path / "route.json"
    doc = {"schema": 1, "choice": "bugfix@1", "considered": [], "reason": "test", "supersedes": None}
    route.write_text(json.dumps(doc), encoding="utf-8")
    log = tmp_path / "fault.log"
    lock = runtime / "kit-start.lock"
    args = ["start", "--composition", "bugfix@1", "--route", str(route), "--spec", str(_spec_file(tmp_path))]

    with lock.open("a") as held:
        os.link(lock, runtime / "kit-start.lock.anchor")
        fcntl.flock(held, fcntl.LOCK_EX)
        with harness.popen_af_env(
            args, cwd=repo.path, binary=af, state_root=state, home=home,
            env={"AF_TEST_FAULT_LOG": str(log)},
        ) as starter:
            try:
                assert harness.wait_fault(log, "kit.checked").pid == starter.pid
                route.write_text(json.dumps({**doc, "choice": "missing-flow@99"}), encoding="utf-8")
                fcntl.flock(held, fcntl.LOCK_UN)
                stdout, stderr = starter.communicate(timeout=10)
            finally:
                if starter.poll() is None:
                    starter.kill()
                    starter.communicate(timeout=10)
    assert starter.returncode == 2, stdout + stderr
    assert json.loads(stdout)["refused"] == "route_not_in_table"
    assert not (state / "control.jsonl").exists()
    assert not (runtime / "project.json").exists()
    assert not (runtime / "control.jsonl").exists()


@pytest.mark.parametrize("use_route_file", [False, True])
def test_compatible_kit_uses_its_own_route_catalog(tmp_path: Path, use_route_file: bool):
    machine, installed = harness.seam_af_bin(), harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=installed, state_root=state, home=home)
    kit = repo.common / "agent-flow" / "kit"
    record = json.loads((kit / "kit.json").read_bytes())
    assert "afdesk/2" in record["kit"]["capabilities"]
    assert record["binary"]["sha256"] == _sha256_file(installed) != _sha256_file(machine)
    args = ["start", "--spec", str(_spec_file(tmp_path))]
    if use_route_file:
        route = tmp_path / "route.json"
        route.write_text(json.dumps({
            "schema": 1, "choice": "bugfix@1", "considered": [], "reason": "test", "supersedes": None,
        }), encoding="utf-8")
        args += ["--composition", "bugfix@1", "--route", str(route)]
    else:
        args += ["--flow", "bugfix@1", "--reason", "test"]

    result = harness.run_af_env(
        args, cwd=repo.path, binary=machine, state_root=state, home=home,
        env={"AF_TEST_DISABLE": "embedded_routing_table"},
    )
    assert result.returncode == 0, result.stdout + result.stderr
    run = harness.parse_report(result)["run"]
    records = harness.ledger_records(repo.common, run)
    assert any(r["type"] == "route.recorded" and r["payload"]["choice"] == "bugfix@1" for r in records)
    assert (repo.common / "agent-flow" / "project.json").is_file()
    assert json.loads((kit / "kit.json").read_bytes()) == record


def test_compatible_kit_validates_direct_composition_with_implicit_version(tmp_path: Path):
    machine, installed = harness.seam_af_bin(), harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(
        tmp_path / "repo", binary=installed, state_root=state, home=home,
        files={".agent-flow/team.yaml": "schema: 1\ncomposition: {id: core-stage1, version: 1}\n"},
    )
    runtime = repo.common / "agent-flow"
    args = ["start", "--spec", str(_spec_file(tmp_path)), "--composition"]

    def invoke(selector):
        return harness.run_af_env(
            [*args, selector], cwd=repo.path, binary=machine, state_root=state, home=home,
            env={"AF_TEST_DISABLE": "embedded_routing_table"},
        )

    rejected = invoke("bugfix")
    assert rejected.returncode == 2, rejected.stdout + rejected.stderr
    assert "composition_conflicts_team_pin" in rejected.stdout + rejected.stderr
    for name in ("project.json", "control.jsonl", "runs"):
        assert not (runtime / name).exists()

    started = invoke("core-stage1")
    assert started.returncode == 0, started.stdout + started.stderr
    report = harness.parse_report(started)
    assert report["self"]["sha256"] == _sha256_file(installed) != _sha256_file(machine)
    assert report["composition"] == {"id": "core-stage1", "version": 1, "selected_by": "explicit"}


def test_single_doctor_relays_to_afdesk_1_kit(tmp_path: Path):
    af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    old_af = _old_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
    record = json.loads(kit_json.read_text(encoding="utf-8"))
    for caps in (["afdesk/1"], []):
        record["kit"]["capabilities"] = caps
        kit_json.write_text(json.dumps(record), encoding="utf-8")
        for command, cwd in (
            (["doctor"], repo.path),
            (["doctor", "--project", str(repo.path)], home),
        ):
            result = harness.run_af_env(command, cwd=cwd, binary=af, state_root=state, home=home)
            if caps:
                assert result.returncode == 1, result.stdout + result.stderr
                doctor = json.loads(result.stdout)["doctor"]
                assert doctor["self"]["sha256"] == _sha256_file(seam_af) != _sha256_file(af)
                assert doctor["kit"]["differs_from_machine"] is True
            else:
                assert result.returncode == 78 and "kit_too_old" in result.stderr, result

    state_old, home_old = tmp_path / "state_old", tmp_path / "home_old"
    repo_old = harness.new_repo(
        tmp_path / "repo_old", binary=old_af, state_root=state_old, home=home_old, install=True,
    )
    old_kit_json = repo_old.common / "agent-flow" / "kit" / "kit.json"
    old_rec = json.loads(old_kit_json.read_text(encoding="utf-8"))
    old_rec["kit"]["capabilities"] = ["afdesk/1"]
    old_kit_json.write_text(json.dumps(old_rec), encoding="utf-8")
    spec_old = repo_old.path / ".agent-flow" / "spec.md"
    spec_old.parent.mkdir(exist_ok=True)
    spec_old.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    (state_old / "control.lock").mkdir()
    started = harness.run_af_env(
        [
            "start", "--allow-dirty", "--spec", "./x/../.agent-flow/spec.md",
            "--composition", harness.DEFAULT_COMPOSITION,
        ],
        cwd=repo_old.path, binary=af, state_root=state_old, home=home_old,
    )
    assert started.returncode == 0, started.stdout + started.stderr
    warnings = [
        line for line in started.stderr.splitlines() if "warning: cannot record project registration" in line
    ]
    assert len(warnings) == 1, started.stderr
    assert not (repo_old.common / "agent-flow" / "project.json").exists()

    for command, cwd in (
        (["doctor"], repo_old.path),
        (["doctor", "--project", str(repo_old.path)], home_old),
    ):
        res_doc = harness.run_af_env(command, cwd=cwd, binary=af, state_root=state_old, home=home_old)
        assert res_doc.returncode == 1, res_doc.stdout + res_doc.stderr
        doc = json.loads(res_doc.stdout)["doctor"]
        assert doc["self"]["sha256"] == _sha256_file(old_af) != _sha256_file(af)
        assert doc["kit"]["differs_from_machine"] is True
        assert doc["kit"]["upgradable"] is False
        assert doc["project"] == {"id": _repo_id(repo_old.common), "registered": False}
        assert doc["state_root"] == {
            "resolved": str(state_old.resolve()),
            "source": "env",
            "pinned": None,
            "mismatch": False,
        }


def test_kit_checked_is_a_fault_barrier(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    spec = _spec_file(tmp_path)
    for command in (
        ["project", "add"],
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec)],
    ):
        log = tmp_path / (command[0] + ".log")
        result = harness.run_af_env(
            command, cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "kit.checked:fail", "AF_TEST_FAULT_LOG": str(log)},
        )
        assert result.returncode == 1, result.stderr
        point, pid, stamp = log.read_text(encoding="utf-8").split()
        assert point == "kit.checked"
        assert int(pid) > 0
        assert int(stamp) > 0
        assert not (repo.common / "agent-flow" / "kit" / "kit.json").exists()
        assert not (repo.common / "agent-flow" / "project.json").exists()


def test_abort_from_moved_registered_repository(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    added = harness.run_af_env(
        ["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af,
        env={"AF_TEST_DISABLE": "kit_check"},
    )
    assert added.returncode == 0, added.stdout + added.stderr
    pin = (repo.common / "agent-flow" / "project.json").read_bytes()
    global_ledger = state / "control.jsonl"
    registration = global_ledger.read_bytes()
    moved = repo.path.rename(tmp_path / "moved")
    common = moved / ".git"

    refused = harness.run_af_env(["start"], cwd=moved, state_root=state, home=home, binary=af)
    assert refused.returncode == 78 and "project.json" in refused.stderr, refused.stderr
    aborted = harness.run_af_env(
        ["abort", "--run", "0192f3a4-5b6c-7000-8000-000000000199"],
        cwd=moved, state_root=tmp_path / "other-state", home=home, binary=af,
    )
    assert aborted.returncode == 2 and "no such run" in aborted.stderr, aborted.stdout + aborted.stderr
    assert "using registered state root" in aborted.stderr
    assert (common / "agent-flow" / "project.json").read_bytes() == pin
    assert global_ledger.read_bytes() == registration


def test_reconcile_promotes_abort_intent_from_moved_registered_repository(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    disabled = "guard,sup_watch,timer,sweep"
    run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled})
    assert run.run_id
    moved = repo.path.rename(tmp_path / "moved")
    common = moved / ".git"
    other_state = tmp_path / "other-state"

    abort = harness.run_af_env(
        ["abort", "--run", run.run_id], cwd=moved, state_root=other_state, home=home, binary=af,
        env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": disabled},
    )
    assert abort.returncode == -9, abort.stdout + abort.stderr
    assert (common / "agent-flow" / "runs" / run.run_id / "abort.intent").is_file()
    reconcile = harness.run_af_env(
        ["reconcile", "--run", run.run_id], cwd=moved, state_root=other_state, home=home, binary=af,
    )
    assert reconcile.returncode == 4, reconcile.stdout + reconcile.stderr
    report = json.loads(reconcile.stdout)
    assert report["desired"] == "aborted"
    assert {"what": "index_lock", "why": "worktree_reverse_inode_mismatch"} in report["pending"]
    assert any(r["type"] == "run.aborted" for r in harness.ledger_records(common, run.run_id))


def test_all_targets_include_current_unregistered_only_for_reconcile(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    registered = harness.new_repo(tmp_path / "registered", binary=af, state_root=state, home=home)
    current = harness.new_repo(tmp_path / "current", binary=af, state_root=state, home=home)
    elsewhere = harness.new_repo(tmp_path / "elsewhere", binary=af, state_root=state, home=home)
    pending = {}
    for repo in (registered, current, elsewhere):
        disabled = "guard,sup_watch,timer,sweep"
        if repo != registered:
            disabled += ",auto_register"
        run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled})
        assert run.run_id
        pending[repo.path] = run.run_id

    for verb, args, field in (
        ("doctor", [], "projects"), ("status", ["--board"], "projects"), ("install", [], "current"),
    ):
        result = harness.run_af_env(
            [verb, "--all", *args], cwd=current.path, state_root=state, home=home, binary=af,
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert [p["id"] for p in json.loads(result.stdout)[field]] == [_repo_id(registered.common)]

    for repo in (registered, current, elsewhere):
        run = pending[repo.path]
        result = harness.run_af_env(
            ["abort", "--run", run], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer,sweep"},
        )
        intent = repo.common / "agent-flow" / "runs" / run / "abort.intent"
        assert result.returncode == -9 and intent.is_file(), result.stdout + result.stderr

    result = harness.run_af_env(
        ["reconcile", "--all"], cwd=current.path, state_root=state, home=home, binary=af,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    for repo in (registered, current, elsewhere):
        records = harness.ledger_records(repo.common, pending[repo.path])
        assert any(r["type"] == "run.aborted" for r in records) == (repo != elsewhere)


def test_reconcile_all_with_project_only_reconciles_target(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    current = harness.new_repo(tmp_path / "current", binary=af, state_root=state, home=home)
    target = harness.new_repo(tmp_path / "target", binary=af, state_root=state, home=home)
    pending = {}
    for repo in (current, target):
        disabled = "guard,sup_watch,timer,sweep" + (",auto_register" if repo == target else "")
        run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled})
        assert run.run_id
        pending[repo.path] = run.run_id
        result = harness.run_af_env(
            ["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer,sweep"},
        )
        intent = repo.common / "agent-flow" / "runs" / run.run_id / "abort.intent"
        assert result.returncode == -9 and intent.is_file(), result.stdout + result.stderr

    result = harness.run_af_env(
        ["reconcile", "--project", str(target.path), "--all"],
        cwd=current.path, state_root=state, home=home, binary=af,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    for repo in (current, target):
        run = pending[repo.path]
        records = harness.ledger_records(repo.common, run)
        assert any(r["type"] == "run.aborted" for r in records) == (repo == target)


def test_reconcile_all_reports_unavailable_project_and_converges_other_repos(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    registered, current, unavailable = [
        harness.new_repo(tmp_path / name, binary=af, state_root=state, home=home)
        for name in ("registered", "current", "unavailable")
    ]
    runs = {}
    for repo in (registered, current, unavailable):
        disabled = "guard,sup_watch,timer,sweep"
        if repo == current:
            disabled += ",auto_register"
        run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled})
        runs[repo.path] = run.run_id
        result = harness.run_af_env(
            ["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": disabled},
        )
        assert result.returncode == -9, result.stdout + result.stderr
        assert (repo.common / "agent-flow" / "runs" / run.run_id / "abort.intent").is_file()

    assert not (current.common / "agent-flow" / "project.json").exists()
    project_id = _repo_id(unavailable.common)
    moved = unavailable.path.rename(tmp_path / "offline")
    snapshot = _install_snapshot(moved)
    project_pin = registered.common / "agent-flow" / "project.json"
    strace = shutil.which("strace")
    assert strace is not None
    guard = subprocess.run(
        [
            strace, "-f", "-P", str(project_pin), "-e", "trace=openat,openat2",
            "-e", "inject=openat,openat2:error=EACCES", str(af), "reconcile", "--all",
        ],
        cwd=current.path,
        env=harness._build_env(None, state_root=state, home=home),
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert "EACCES" in guard.stderr and "(INJECTED)" in guard.stderr, guard.stderr
    assert guard.returncode == 2 and "in_scope: cannot resolve state_root" in guard.stderr, (
        guard.stdout + guard.stderr
    )
    for repo in (registered, current):
        assert not any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, runs[repo.path]))

    result = harness.run_af_env(
        ["reconcile", "--all"], cwd=current.path, state_root=state, home=home, binary=af,
    )
    assert result.returncode == 4, result.stdout + result.stderr
    report = json.loads(result.stdout)
    assert report["converged"] is False
    assert report["pending"] == [{
        "project": project_id,
        "what": "ledger_unreadable",
        "why": f'project:project path "{unavailable.path}": not inside a git repository',
    }]
    assert not unavailable.path.exists()
    assert _install_snapshot(moved) == snapshot
    for repo in (registered, current):
        assert any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, runs[repo.path]))


def test_reconcile_all_with_unreadable_registry_reconciles_current_repo(tmp_path: Path):
    af, machine = harness.seam_af_bin(), harness.default_af_bin()
    state, home = tmp_path / "registry-state", tmp_path / "home"
    registered = harness.new_repo(tmp_path / "hidden-repo", binary=af, state_root=state, home=home)
    current = harness.new_repo(tmp_path / "current", binary=af, state_root=state, home=home)
    runs = {}
    for repo in (registered, current):
        disabled = "guard,sup_watch,timer,sweep"
        if repo == current:
            disabled += ",auto_register"
        run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled})
        assert run.run_id
        runs[repo.path] = run.run_id
        aborted = harness.run_af_env(
            ["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": disabled},
        )
        assert aborted.returncode == -9, aborted.stdout + aborted.stderr
        assert (repo.common / "agent-flow" / "runs" / run.run_id / "abort.intent").is_file()
        assert not any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, run.run_id))

    assert not (current.common / "agent-flow" / "project.json").exists()
    assert (registered.common / "agent-flow" / "project.json").is_file()
    registry = state / "control.jsonl"
    registry_digest = _sha256_file(registry)
    strace = shutil.which("strace")
    assert strace is not None
    for cwd in (home, current.path):
        result = subprocess.run(
            [
                strace, "-f", "-P", str(registry), "-e", "trace=fstat",
                "-e", "inject=fstat:error=EACCES",
                str(machine), "reconcile", "--all", "--timeout", "5",
            ],
            cwd=cwd,
            env=harness._build_env(None, state_root=state, home=home),
            capture_output=True,
            text=True,
            timeout=15,
        )
        assert "EACCES" in result.stderr and "(INJECTED)" in result.stderr, result.stderr
        assert result.returncode == 4, result.stdout + result.stderr
        report = json.loads(result.stdout)
        assert report["run"] == report["desired"] == "all"
        assert report["converged"] is False
        assert len(report["pending"]) == 1
        assert report["pending"][0]["what"] == "ledger_unreadable"
        assert report["pending"][0]["why"].startswith("global_control_ledger:")
        for name in (registered.path.name, _repo_id(registered.common), state.name):
            assert name not in result.stdout
        assert not any(
            r["type"] == "run.aborted" for r in harness.ledger_records(registered.common, runs[registered.path])
        )
        assert any(
            r["type"] == "run.aborted" for r in harness.ledger_records(current.common, runs[current.path])
        ) == (cwd == current.path)
    assert _sha256_file(registry) == registry_digest


def test_reconcile_all_rearms_only_the_repo_with_the_unconverged_run(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    seed = tmp_path / "seed"
    seed.write_text("same-run-id", encoding="utf-8")
    disabled = "guard,sup_watch,timer,sweep,auto_register"
    run_dirs = []
    run_ids = []
    projects = {}
    for name in ("a", "b"):
        repo = harness.new_repo(tmp_path / name, binary=af, state_root=tmp_path / f"start-{name}", home=home)
        run = harness.start_run(repo, env={"AF_TEST_DISABLE": disabled, "AF_TEST_ID_SEED": str(seed)})
        run_ids.append(run.run_id)
        run_dirs.append(repo.common / "agent-flow" / "runs" / run.run_id)
        if name == "a":
            interrupted = harness.run_af_env(
                ["abort", "--run", run.run_id], cwd=repo.path, binary=af, state_root=repo.state_root, home=home,
                env={"AF_TEST_DISABLE": disabled, "AF_TEST_FAULT": "abort.intent_synced:kill"},
            )
            assert interrupted.returncode == -signal.SIGKILL, interrupted.stdout + interrupted.stderr
            assert (run_dirs[-1] / "abort.intent").is_file()
            assert not (run_dirs[-1] / "aborted.json").exists()
        added = harness.run_af_env(
            ["project", "add", str(repo.path)],
            cwd=home,
            binary=af,
            state_root=state,
            home=home,
            env={"AF_TEST_DISABLE": disabled},
        )
        assert added.returncode == 0, added.stdout + added.stderr
        assert json.loads(added.stdout)["added"] is True
        projects[_repo_id(repo.common)] = str(repo.path.resolve())
    listed = harness.run_af_env(["project", "list"], cwd=home, binary=af, state_root=state, home=home)
    assert listed.returncode == 0, listed.stdout + listed.stderr
    assert {item["id"]: item["path"] for item in json.loads(listed.stdout)["projects"]} == projects
    assert run_ids[0] == run_ids[1]
    assert not (run_dirs[1] / "abort.intent").exists()
    assert all(not (path / "guard.lock").exists() for path in run_dirs)

    log = tmp_path / "reconcile.log"
    result = harness.run_af_env(
        ["reconcile", "--all", "--rearm"], cwd=home, binary=af, state_root=state, home=home,
        env={
            "AF_TEST_DISABLE": "sup_watch,timer,sweep",
            "AF_TEST_FAULT": "reconcile.emptied:fail,guard.started:kill",
            "AF_TEST_FAULT_LOG": str(log),
        },
    )
    assert result.returncode == 4, result.stdout + result.stderr
    report = json.loads(result.stdout)
    assert report["converged"] is False
    assert report["pending"] == [{
        "run": run_ids[0], "what": "rmdir", "why": "injected fault: reconcile.emptied",
    }]
    points = [line.split()[0] for line in log.read_text(encoding="utf-8").splitlines()]
    assert points.count("reconcile.read") == 2
    assert (run_dirs[0] / "guard.lock").is_file()
    assert not (run_dirs[1] / "guard.lock").exists()


def test_project_add_rejects_state_root_alias(tmp_path: Path):
    af = harness.default_af_bin()
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=tmp_path / "state", home=home,
                            install=False)
    runtime = repo.common / "agent-flow"
    runtime.mkdir(exist_ok=True)
    alias = tmp_path / "alias"
    alias.symlink_to(runtime, target_is_directory=True)

    for state_root in (runtime, alias):
        result = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state_root,
                                    home=home, binary=af)
        assert result.returncode == 78, result.stderr
        assert "state_root_alias" in result.stderr
        assert not (runtime / "control.lock").exists()
        assert not (runtime / "project.json").exists()


def test_install_repairs_missing_or_non_executable_kit(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    initial = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state,
                                 home=home, binary=af)
    assert initial.returncode == 0, initial.stderr
    kit_bin = repo.common / "agent-flow" / "kit" / "bin" / "af"
    kit_bin.unlink()
    repaired = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state,
                                  home=home, binary=af)
    assert repaired.returncode == 0, repaired.stderr
    assert json.loads(repaired.stdout)["kit"]["action"] != "current"
    assert _sha256_file(kit_bin) == _sha256_file(af)

    journal_path = kit_bin.parents[1] / "install.journal.json"
    before = json.loads(journal_path.read_text(encoding="utf-8"))
    previous_inode = kit_bin.stat().st_ino
    kit_bin.chmod(0o644)
    result = harness.run_af_env(["install", "--all"], cwd=home, state_root=state, home=home,
                                binary=af)
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    assert not data["current"]
    assert data["upgraded"][0]["id"] == _repo_id(repo.common)
    assert os.access(kit_bin, os.X_OK)
    assert kit_bin.stat().st_ino != previous_inode
    journal = json.loads(journal_path.read_text(encoding="utf-8"))
    assert journal["state"] == "committed" and journal["generation"] == before["generation"] + 1
    assert {
        "path": ".git/agent-flow/kit/bin/af",
        "old_digest": _sha256_file(af),
        "new_digest": _sha256_file(af),
    } in journal["steps"]


def test_invalid_start_precedes_compatible_kit_check(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    log = tmp_path / "kit-check.log"
    spec = _spec_file(tmp_path)

    for args, diagnostic in (
        (["--no-approval"], "CI principal"),
        (["--spec", "missing.md"], "missing.md"),
        (["--flow", "bugfix@1", "--reason", "ghp_" + "x" * 36], "secret-shaped"),
        (["--title", "x" * 65537], "64 KiB cap"),
        (["--composition", harness.DEFAULT_COMPOSITION, "--profile", ":bad"], "--profile takes <id>[:<root>]"),
        (
            [
                "--request-id", "0192f3a4-5b6c-7000-8000-000000000199",
                "--origin", "card:badprof",
                "--composition", harness.DEFAULT_COMPOSITION,
                "--profile", ":bad",
            ],
            "--profile takes <id>[:<root>]",
        ),
        (["--composition", "kit-only@1", "--spec", str(spec)], 'no composition "kit-only@1"'),
    ):
        result = harness.run_af_env(
            ["start", *args], cwd=repo.path, binary=af, state_root=state, home=home,
            env={"AF_HUMAN_SURFACE": "1", "AF_TEST_FAULT": "kit.checked:fail",
                 "AF_TEST_FAULT_LOG": str(log)},
        )
        assert result.returncode == 2, result.stderr
        assert diagnostic in result.stderr
        assert not log.exists()
        assert not (repo.common / "agent-flow" / "control.jsonl").exists()
        assert not (repo.common / "agent-flow" / "project.json").exists()


def test_known_composition_in_legacy_kit_reaches_kit_check(tmp_path: Path):
    af, old_af = harness.seam_af_bin(), _old_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home)
    runtime = repo.common / "agent-flow"
    kit_json = runtime / "kit" / "kit.json"
    record = json.loads(kit_json.read_bytes())
    record["kit"]["capabilities"] = ["afdesk/1"]
    kit_json.write_text(json.dumps(record), encoding="utf-8")
    assert record["binary"]["sha256"] == _sha256_file(old_af) != _sha256_file(af)

    catalog = harness.run_af_env(
        ["kit", "assets", "--list"], cwd=repo.path, binary=old_af, state_root=state, home=home,
    )
    assert catalog.returncode == 0, catalog.stdout + catalog.stderr
    assert "compositions/core-stage1/1.yaml" in catalog.stdout.splitlines()

    spec = _spec_file(tmp_path)
    log = tmp_path / "kit-check.log"
    env = {
        "AF_TEST_DISABLE": "embedded_routing_table",
        "AF_TEST_FAULT": "kit.checked:fail",
        "AF_TEST_FAULT_LOG": str(log),
    }
    unknown = harness.run_af_env(
        ["start", "--composition", "kit-only@1", "--spec", str(spec)],
        cwd=repo.path, binary=af, state_root=state, home=home, env=env,
    )
    assert unknown.returncode == 2, unknown.stdout + unknown.stderr
    assert harness.parse_report(unknown)["refused"] == "unknown_composition"
    assert not log.exists()

    known = harness.run_af_env(
        ["start", "--composition", "core-stage1@1", "--spec", str(spec)],
        cwd=repo.path, binary=af, state_root=state, home=home, env=env,
    )
    assert known.returncode == 1, known.stdout + known.stderr
    assert "injected fault: kit.checked" in known.stderr
    assert log.read_text(encoding="utf-8").split()[0] == "kit.checked"
    assert json.loads(kit_json.read_bytes()) == record
    assert not (state / "control.jsonl").exists()
    assert not (runtime / "project.json").exists()
    assert not (runtime / "control.jsonl").exists()


def test_start_refuses_an_uncommitted_install(tmp_path: Path):
    af = harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    runtime = repo.common / "agent-flow"
    journal = runtime / "kit" / "install.journal.json"
    journal.parent.mkdir(parents=True)
    started = json.dumps({
        "generation": 1, "state": "started", "started": "2026-01-01T00:00:00Z", "steps": [],
    })
    journal.write_text(started, encoding="utf-8")

    result = harness.run_af_env(
        ["start", "--composition", harness.DEFAULT_COMPOSITION],
        cwd=repo.path, binary=af, state_root=state, home=home,
    )
    assert result.returncode == 2, result.stdout + result.stderr
    assert "install recovery pending" in result.stderr
    assert journal.read_text(encoding="utf-8") == started
    assert not (runtime / "project.json").exists()
    assert not (runtime / "control.jsonl").exists()
    assert not (runtime / "runs").exists()
    assert not (state / "control.jsonl").exists()


def test_uncommitted_reinstall_is_not_current(tmp_path: Path):
    af = harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    runtime = repo.common / "agent-flow"
    kit = runtime / "kit"
    journal = kit / "install.journal.json"
    record = (kit / "kit.json").read_bytes()
    installed = json.loads(journal.read_bytes())
    assert installed["state"] == "committed"

    def invoke(*args):
        return harness.run_af_env(args, cwd=repo.path, state_root=state, home=home, binary=af)

    added = invoke("project", "add")
    assert added.returncode == 0 and json.loads(added.stdout)["kit"]["action"] == "current"
    started = json.dumps({
        **installed, "generation": installed["generation"] + 1, "state": "started", "steps": [],
    }).encode()
    journal.write_bytes(started)

    for args in (("start", "--composition", harness.DEFAULT_COMPOSITION), ("project", "add")):
        refused = invoke(*args)
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert "install recovery pending" in refused.stderr
        assert journal.read_bytes() == started

    bulk = invoke("install", "--all")
    assert bulk.returncode == 4, bulk.stdout + bulk.stderr
    report = json.loads(bulk.stdout)
    assert report["current"] == report["upgraded"] == []
    assert [item["id"] for item in report["skipped"]] == [_repo_id(repo.common)]
    assert "install recovery pending" in report["skipped"][0]["why"]
    assert (kit / "kit.json").read_bytes() == record
    assert journal.read_bytes() == started

    resumed = invoke("install")
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    assert json.loads(journal.read_bytes())["state"] == "committed"
    current = invoke("install", "--all")
    assert current.returncode == 0, current.stdout + current.stderr
    assert [item["id"] for item in json.loads(current.stdout)["current"]] == [_repo_id(repo.common)]


def _install_snapshot(root: Path) -> dict:
    snapshot = {}
    for path in [root, *root.rglob("*")]:
        st = path.lstat()
        content = None
        if stat.S_ISREG(st.st_mode):
            content = _sha256_file(path)
        elif stat.S_ISLNK(st.st_mode):
            content = os.readlink(path)
        snapshot[path.relative_to(root)] = (
            st.st_ino, st.st_mode, st.st_dev, st.st_size, st.st_mtime_ns, st.st_ctime_ns, content,
        )
    return snapshot


def test_linked_install_skips_a_valid_leader_kit_with_different_digest(tmp_path: Path):
    af, leader_af = harness.default_af_bin(), harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=leader_af, state_root=state, home=home)
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit = repo.common / "agent-flow" / "kit"
    digest = json.loads((kit / "kit.json").read_bytes())["binary"]["sha256"]
    assert digest == _sha256_file(kit / "bin" / "af") == _sha256_file(leader_af)
    assert digest != _sha256_file(af)
    before = (_install_snapshot(repo.path), _install_snapshot(linked))
    for flags in ([], ["--recover"]):
        result = harness.run_af_env(
            ["install", *flags], cwd=linked, state_root=state, home=home, binary=af,
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert result.stdout.strip() == f"worktree install skipped: {repo.path}"
        assert (_install_snapshot(repo.path), _install_snapshot(linked)) == before


def test_install_from_linked_worktree_repairs_leader_kit(tmp_path: Path):
    af = harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"

    def invoke(*args):
        return harness.run_af_env(args, cwd=linked, state_root=state, home=home, binary=af)

    for flags in ([], ["--recover"]):
        absent = invoke("install", *flags)
        assert absent.returncode == 2, absent.stdout + absent.stderr
        assert f"install from the leader checkout: {repo.path}" in absent.stderr
        assert not kit_json.exists()
        assert not (linked / ".agent-flow").exists()

    installed = harness.run_af_env(["install", "--ci"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert installed.returncode == 0, installed.stderr
    assert json.loads(kit_json.read_bytes())["binary"]["sha256"] == _sha256_file(af)
    assert not (linked / ".agent-flow").exists()
    healthy_record = kit_json.read_bytes()
    healthy_recovery = invoke("install", "--recover")
    assert healthy_recovery.returncode == 0, healthy_recovery.stderr
    assert "worktree install skipped" in healthy_recovery.stdout
    assert kit_json.read_bytes() == healthy_record

    kit_json.write_bytes(b"{")
    refused = invoke("install")
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert "af install --recover" in refused.stderr
    assert kit_json.read_bytes() == b"{"
    assert not list(kit_json.parent.glob("corrupt-*"))

    recovered = invoke("install", "--recover")
    assert recovered.returncode == 0, recovered.stderr
    assert json.loads(kit_json.read_bytes())["binary"]["sha256"] == _sha256_file(af)
    [backup] = kit_json.parent.glob("corrupt-*/kit.json")
    assert backup.read_bytes() == b"{"
    assert not (linked / ".agent-flow").exists()


def test_linked_recover_resumes_after_archiving_damaged_kit(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit = repo.common / "agent-flow" / "kit"
    kit_json = kit / "kit.json"
    kit_json.write_bytes(b"{damaged")
    command = ["install", "--recover", "--ci"]

    interrupted = harness.run_af_env(
        command, cwd=linked, state_root=state, home=home, binary=af,
        env={"AF_TEST_INSTALL_FAIL_AT": "4"},
    )
    assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr
    assert "cannot move .git/agent-flow/kit/install.journal.json aside: injected crash" in interrupted.stderr
    assert not kit_json.exists()
    marker = kit / "recover.json"
    recovery = json.loads(marker.read_bytes())
    archived = kit / recovery["archive"] / "kit.json"
    assert archived.read_bytes() == b"{damaged"

    before = (_install_snapshot(repo.path), _install_snapshot(linked))
    normal = harness.run_af_env(["install"], cwd=linked, state_root=state, home=home, binary=af)
    assert normal.returncode == 2, normal.stdout + normal.stderr
    assert (_install_snapshot(repo.path), _install_snapshot(linked)) == before

    resumed = harness.run_af_env(command, cwd=linked, state_root=state, home=home, binary=af)
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    assert json.loads(kit_json.read_bytes())["binary"]["sha256"] == _sha256_file(af)
    journal = json.loads((kit / "install.journal.json").read_bytes())
    assert journal["generation"] == recovery["generation"] and journal["state"] == "committed"
    assert not marker.exists()
    assert list(kit.glob("corrupt-*")) == [archived.parent]
    assert archived.read_bytes() == b"{damaged"
    assert _install_snapshot(linked) == before[1]


@pytest.mark.parametrize("install_args,host,hooks", [
    (["--hosts", "codex", "--no-hooks"], "codex", False),
    (["--hosts", "claude", "--registration", "shared"], "claude", True),
])
@pytest.mark.parametrize("retry_from_leader", [False, True], ids=["linked", "leader"])
def test_linked_recover_preserves_archived_settings_and_cleans_up_committed_retry(
    tmp_path: Path, install_args: list[str], host: str, hooks: bool, retry_from_leader: bool,
):
    af, retry_af = harness.seam_af_bin(), harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    curl = tmp_path / "pinned-curl"
    curl.write_text("#!/bin/sh\nprintf 'curl fixture\\n'\n", encoding="utf-8")
    curl.chmod(0o755)
    repo = harness.new_repo(
        tmp_path / "repo", binary=af, state_root=state, home=home,
        install_args=[*install_args, "--toolchain", f"curl={curl}"],
    )
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit = repo.common / "agent-flow" / "kit"
    kit_json, marker, journal = (kit / name for name in ("kit.json", "recover.json", "install.journal.json"))
    original = kit_json.read_bytes()
    original_record = json.loads(original)
    original_journal = journal.read_bytes()
    assert list(original_record["host_registrations"]) == [host]
    assert original_record["hooks"]["enabled"] is hooks
    assert original_record["toolchain"]["curl"]["path"] == str(curl.resolve())
    settings = repo.path / original_record["host_registrations"][host]["file"]
    original_settings = settings.read_bytes()
    linked_before = _install_snapshot(linked)
    command = ["install", "--recover"]
    receipt = kit / "kit-assets.json"
    damaged_receipt = b"{damaged"
    receipt.write_bytes(damaged_receipt)

    interrupted = harness.run_af_env(
        command, cwd=linked, binary=af, state_root=state, home=home,
        env={"AF_TEST_INSTALL_FAIL_AT": "4"},
    )
    assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr
    assert "cannot move .git/agent-flow/kit/install.journal.json aside: injected crash" in interrupted.stderr
    marker_bytes = marker.read_bytes()
    recovery = json.loads(marker_bytes)
    assert not kit_json.exists()
    archive = kit / recovery["archive"]
    assert (archive / "kit.json").read_bytes() == original
    assert receipt.read_bytes() == damaged_receipt

    marker_unlink_cut = "13"
    committed = harness.run_af_env(
        command, cwd=repo.path if retry_from_leader else linked, binary=af, state_root=state, home=home,
        env={"AF_TEST_INSTALL_FAIL_AT": marker_unlink_cut},
    )
    assert committed.returncode == 1, committed.stdout + committed.stderr
    assert marker.read_bytes() == marker_bytes
    assert list(kit.glob("corrupt-*")) == [archive]
    assert (archive / "kit.json").read_bytes() == original
    assert (archive / "install.journal.json").read_bytes() == original_journal
    assert (archive / "kit-assets.json").read_bytes() == damaged_receipt
    reinstalled = json.loads(kit_json.read_bytes())
    assert reinstalled["generation"] == recovery["generation"] == json.loads(journal.read_bytes())["generation"]
    assert json.loads(journal.read_bytes())["state"] == "committed"
    assert json.loads(receipt.read_bytes())["generation"] == recovery["generation"]
    assert reinstalled["host_registrations"] == original_record["host_registrations"]
    assert reinstalled["hooks"] == original_record["hooks"]
    assert reinstalled["managed_hooks"] == original_record["managed_hooks"]
    assert reinstalled["toolchain"]["curl"] == original_record["toolchain"]["curl"]
    assert settings.read_bytes() == original_settings
    assert _sha256_file(kit / "bin" / "af") == _sha256_file(af) != _sha256_file(retry_af)
    assert "cannot remove recover.json: injected crash" in committed.stderr, committed.stderr

    runtime_rel = kit.parent.relative_to(repo.path)
    kit_rel = kit.relative_to(repo.path)
    marker_rel = marker.relative_to(repo.path)
    before = _install_snapshot(repo.path)
    for cwd in (linked, repo.path):
        denied = harness.run_af_env(
            command, cwd=cwd, binary=af, state_root=state, home=home,
            env={"AF_TEST_INSTALL_FAIL_AT": "1"},
        )
        assert denied.returncode == 1, denied.stdout + denied.stderr
        assert "cannot remove recover.json: injected crash" in denied.stderr, denied.stderr
        after_denied = _install_snapshot(repo.path)
        assert after_denied[runtime_rel][:3] == before[runtime_rel][:3]
        assert after_denied.keys() == before.keys()
        assert all(after_denied[path] == before[path] for path in before if path != runtime_rel)
    retry = harness.run_af_env(command, cwd=linked, state_root=state, home=home, binary=retry_af)
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert retry.stdout.strip() == f"worktree install skipped: {repo.path}"
    after = _install_snapshot(repo.path)
    assert after.keys() == before.keys() - {marker_rel}
    for path in (runtime_rel, kit_rel):
        assert after.pop(path)[:3] == before.pop(path)[:3]
    assert after == {path: entry for path, entry in before.items() if path != marker_rel}
    assert _install_snapshot(linked) == linked_before


def test_leader_recover_honors_explicit_options_over_archived_settings(tmp_path: Path):
    af = harness.seam_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    original_curl, explicit_curl = tmp_path / "original-curl", tmp_path / "explicit-curl"
    for curl in (original_curl, explicit_curl):
        curl.write_text("#!/bin/sh\nprintf 'curl fixture\\n'\n", encoding="utf-8")
        curl.chmod(0o755)
    repo = harness.new_repo(
        tmp_path / "repo", binary=af, state_root=state, home=home,
        install_args=["--hosts", "codex", "--no-hooks", "--toolchain", f"curl={original_curl}"],
    )
    kit = repo.common / "agent-flow" / "kit"
    kit_json = kit / "kit.json"
    original = kit_json.read_bytes()
    (kit / "kit-assets.json").write_bytes(b"{damaged")
    interrupted = harness.run_af_env(
        ["install", "--recover"], cwd=repo.path, binary=af, state_root=state, home=home,
        env={"AF_TEST_INSTALL_FAIL_AT": "4"},
    )
    assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr
    marker = kit / "recover.json"
    recovery = json.loads(marker.read_bytes())
    assert not kit_json.exists()
    assert (kit / recovery["archive"] / "kit.json").read_bytes() == original

    result = harness.run_af_env(
        ["install", "--recover", "--hosts=claude", "--registration=shared", f"--toolchain=curl={explicit_curl}"],
        cwd=repo.path, binary=af, state_root=state, home=home,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    record = json.loads(kit_json.read_bytes())
    assert record["generation"] == recovery["generation"]
    assert list(record["host_registrations"]) == ["claude"]
    assert record["host_registrations"]["claude"]["file"] == ".claude/settings.json"
    assert record["hooks"]["enabled"] is True
    assert record["toolchain"]["curl"]["path"] == str(explicit_curl.resolve())
    assert not marker.exists()


def test_linked_recover_requires_archived_kit_when_record_is_missing(tmp_path: Path):
    af = harness.default_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit = repo.common / "agent-flow" / "kit"
    kit.mkdir(parents=True)
    (kit / "recover.json").write_text(json.dumps({
        "archive": "corrupt-1", "generation": 1,
        "started": "2026-11-23T00:00:00Z", "unknown_origin": True,
    }), encoding="utf-8")

    before = (_install_snapshot(repo.path), _install_snapshot(linked))
    refused = harness.run_af_env(
        ["install", "--recover"], cwd=linked, state_root=state, home=home, binary=af,
    )
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert f"install from the leader checkout: {repo.path}" in refused.stderr
    assert (_install_snapshot(repo.path), _install_snapshot(linked)) == before


def test_linked_recover_does_not_replace_kit_repaired_by_leader(tmp_path: Path):
    af, old_af = harness.seam_af_bin(), _old_af_bin()
    state, home = tmp_path / "state", tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    linked = tmp_path / "linked"
    wt = harness.run_git(repo.path, "worktree", "add", "--detach", str(linked))
    assert wt.returncode == 0, wt.stderr
    kit_json = repo.common / "agent-flow" / "kit" / "kit.json"
    kit_json.write_bytes(b"{damaged")
    command = ["install", "--recover", "--ci"]
    log = tmp_path / "fault.log"

    with harness.popen_af_env(
        command, cwd=linked, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT": "kit.recover_selected:hang", "AF_TEST_FAULT_LOG": str(log)},
    ) as starter:
        try:
            assert harness.wait_fault(log, "kit.recover_selected").pid == starter.pid
            _, status = os.waitpid(starter.pid, os.WUNTRACED)
            assert os.WIFSTOPPED(status)
            repair = harness.run_af_env(command, cwd=repo.path, state_root=state, home=home, binary=old_af)
            assert repair.returncode == 0, repair.stdout + repair.stderr
            assert json.loads(kit_json.read_bytes())["binary"]["sha256"] == _sha256_file(old_af)
            before, linked_before = _install_snapshot(repo.path), _install_snapshot(linked)
            os.kill(starter.pid, signal.SIGCONT)
            stdout, stderr = starter.communicate(timeout=10)
        finally:
            if starter.poll() is None:
                starter.kill()
                starter.communicate(timeout=10)
    assert starter.returncode == 0, stdout + stderr
    assert stdout.strip() == f"worktree install skipped: {repo.path}"
    after = _install_snapshot(repo.path)
    runtime = Path(".git/agent-flow")
    owner = runtime / "kit-start.lock.owner"
    assert owner in before and owner not in after
    assert after[runtime][:2] == before[runtime][:2]
    changed = {path for path in before.keys() | after.keys() if before.get(path) != after.get(path)}
    assert changed == {runtime, owner}
    assert _install_snapshot(linked) == linked_before
