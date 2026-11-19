"""Tests for `af scope init` (M0 K1, CONTRACTS.md §3.2, §4.1, §4.2, §14).

Self-contained black-box tests using `af_bin` from `tests/conftest.py` (until K8
harness lands). Never modifies ledger or cgroup files directly except creating a
temporary test directory under a delegated cgroup2 root for `--root` testing.
"""
from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import pytest


def _cgroup2_mount() -> Path | None:
    for line in Path("/proc/self/mountinfo").read_text("utf-8").splitlines():
        left, sep, right = line.partition(" - ")
        if not sep:
            continue
        if right.split()[0] != "cgroup2":
            continue
        fields = left.split()
        if len(fields) >= 5 and fields[3] == "/":
            return Path(fields[4])
    return None


def _writable_cgroup_parent() -> Path:
    mount = _cgroup2_mount()
    assert mount is not None, "cgroup v2 mount not found in /proc/self/mountinfo"
    for candidate in (mount / "afdesk-dev", mount):
        if candidate.is_dir():
            probe = candidate / f".pytest-probe-{os.getpid()}"
            try:
                probe.mkdir()
                probe.rmdir()
                return candidate
            except OSError:
                continue
    pytest.fail(f"no writable cgroup2 directory found under {mount}")


def _run_scope(
    af_bin: Path,
    args: list[str],
    *,
    state_root: Path,
    cwd: Path,
    extra_env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(state_root.parent),
        "LC_ALL": "C",
        "AGENT_FLOW_STATE_ROOT": str(state_root),
    }
    if extra_env:
        env.update(extra_env)
    return subprocess.run(
        [str(af_bin), "scope", *args],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def test_scope_init_with_root_writes_scope_json(af_bin: Path, tmp_path: Path):
    parent = _writable_cgroup_parent()
    cg_root = parent / f"afdesk-pytest-init-{os.getpid()}"
    nested = cg_root / "nested"
    state_root = tmp_path / "state"
    try:
        res = _run_scope(
            af_bin,
            ["init", "--root", str(nested)],
            state_root=state_root,
            cwd=tmp_path,
        )
        assert res.returncode == 0, f"stderr={res.stderr!r} stdout={res.stdout!r}"
        assert nested.is_dir()
        scope_file = state_root / "scope.json"
        assert scope_file.is_file()
        data = json.loads(scope_file.read_text("utf-8"))
        assert data == {"schema": 1, "root": str(nested), "grade": "A"}
        out = json.loads(res.stdout)
        assert out["schema"] == 1
        assert out["root"] == str(nested)
        assert out["grade"] == "A"

        # Re-running is idempotent.
        res2 = _run_scope(
            af_bin,
            ["init", "--root", str(nested)],
            state_root=state_root,
            cwd=tmp_path,
        )
        assert res2.returncode == 0, res2.stderr
        assert json.loads(scope_file.read_text("utf-8")) == data
    finally:
        for d in (nested, cg_root):
            try:
                d.rmdir()
            except OSError:
                pass


def test_scope_init_without_root_uses_parent_of_self_cgroup(af_bin: Path, tmp_path: Path):
    state_root = tmp_path / "state"
    mount = _cgroup2_mount()
    assert mount is not None
    probe = subprocess.run(
        ["systemd-run", "--user", "--scope", "--quiet", "--", "cat", "/proc/self/cgroup"],
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    assert probe.returncode == 0, f"systemd-run --user unavailable: {probe.stderr}"
    rel = probe.stdout.strip().removeprefix("0::")
    expected_root = mount / rel.lstrip("/")
    expected_afdesk = expected_root.parent / "afdesk"
    existed_before = expected_afdesk.exists()
    try:
        res = subprocess.run(
            [
                "systemd-run",
                "--user",
                "--scope",
                "--quiet",
                f"--setenv=AGENT_FLOW_STATE_ROOT={state_root}",
                f"--setenv=HOME={tmp_path}",
                "--",
                str(af_bin),
                "scope",
                "init",
            ],
            cwd=tmp_path,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        assert res.returncode == 0, f"stderr={res.stderr!r} stdout={res.stdout!r}"
        data = json.loads((state_root / "scope.json").read_text("utf-8"))
        assert data == {"schema": 1, "root": str(expected_afdesk), "grade": "A"}
    finally:
        if not existed_before:
            try:
                expected_afdesk.rmdir()
            except OSError:
                pass


def test_scope_init_refuses_non_cgroup2_with_exit_78(af_bin: Path, tmp_path: Path):
    not_cg = tmp_path / "regular-dir"
    not_cg.mkdir()
    state_root = tmp_path / "state"
    res = _run_scope(
        af_bin,
        ["init", "--root", str(not_cg)],
        state_root=state_root,
        cwd=tmp_path,
    )
    assert res.returncode == 78, f"expected 78, got {res.returncode}: {res.stderr}"
    assert res.stderr.splitlines()[0].startswith("af: no_scope:")
    assert not (state_root / "scope.json").exists()


def test_scope_init_refuses_unwritable_parent_with_exit_78(af_bin: Path, tmp_path: Path):
    if os.geteuid() == 0:
        pytest.fail("must test unprivileged denial as non-root")
    mount = _cgroup2_mount()
    assert mount is not None
    denied = mount / "user.slice" / f"afdesk-denied-{os.getpid()}"
    state_root = tmp_path / "state"
    res = _run_scope(
        af_bin,
        ["init", "--root", str(denied)],
        state_root=state_root,
        cwd=tmp_path,
    )
    assert res.returncode == 78, f"expected 78, got {res.returncode}: {res.stderr}"
    assert res.stderr.splitlines()[0].startswith("af: no_scope:")
    assert not (state_root / "scope.json").exists()


def test_scope_init_rejects_bad_args_with_exit_2(af_bin: Path, tmp_path: Path):
    state_root = tmp_path / "state"
    for bad in (["init", "--root", "relative/path"], ["init", "--bogus"], ["init", "--root"]):
        res = _run_scope(af_bin, bad, state_root=state_root, cwd=tmp_path)
        assert res.returncode == 2, f"args={bad} rc={res.returncode} stderr={res.stderr}"
        assert "installation could not be" not in res.stderr
        assert "usage:" in res.stderr
        assert not (state_root / "scope.json").exists()


def test_scope_does_not_relay(af_bin: Path, tmp_path: Path):
    repo = tmp_path / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    kit_dir = repo / ".git" / "agent-flow" / "kit"
    kit_dir.mkdir(parents=True)
    (kit_dir / "kit.json").write_text("{broken json", "utf-8")

    parent = _writable_cgroup_parent()
    cg_root = parent / f"afdesk-pytest-norelay-{os.getpid()}"
    state_root = tmp_path / "state"
    try:
        res = _run_scope(
            af_bin,
            ["init", "--root", str(cg_root)],
            state_root=state_root,
            cwd=repo,
        )
        assert res.returncode == 0, f"scope init must not relay: {res.stderr}"
        assert (state_root / "scope.json").is_file()
    finally:
        try:
            cg_root.rmdir()
        except OSError:
            pass
