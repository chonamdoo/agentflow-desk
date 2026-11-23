"""Guards for U22 (라) runtime symmetric `R-S1`, `RL1′-RL5′`, `RL7` run, `RL8`, `RL9` run, and `C-L1`."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh


def _setup_svc_repo(af_bin: Path, tmp_path: Path, *, extra_files: dict[str, str] | None = None, links: dict[str, str] | None = None):
    files = {"svc/gate.py": rh.PASS_GATE, "svc/x.txt": "1\n", "README.md": "base\n", **(extra_files or {})}
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=rh.install_args(paths))
    for rel, target in (links or {}).items():
        p = rp.leader / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, p)
    if links:
        sh.commit_all(rp, "base links")
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    sh.team(rp, f"schema: 1\nstacks:\n  - {{id: svc, profile: {vh.PROFILE}, root: svc}}\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, rh.SPEC)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    return rp, body, rh.config(tmp_path, {})


def _run_worker(rp, body, env, mutate):
    ws = vh.ws(body)
    mutate(ws)
    (ws / "flag.txt").write_text("x\n", encoding="utf-8")
    (ws / "svc/flag.txt").write_text("x\n", encoding="utf-8")
    rp.git("add", "-A", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "worker", cwd=ws)
    vh.attest_handoff(rp, body)
    head = rp.git("rev-parse", "HEAD", cwd=ws)
    res = vh.cont(rp, body, extra_env=env)
    [integrity] = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    return head, res, integrity


@pytest.mark.parametrize("rel,target", [("shared/a", "../README.md"), ("shared/b", "missing"), ("svc/linked", ".")])
def test_rl1_prime_to_rl5_prime_and_rl7_added_symlinks_flag_runner_tampered(
    af_bin: Path, tmp_path: Path, rel: str, target: str
):
    """원장 해당 없음 — #149 RL1′–RL5′·RL7 run 변형: root 밖 `shared/`와 root 안 `svc/`에 추가·변경된 symlink는 대칭 R-S1로 `runner_tampered`가 된다."""
    rp, body, env = _setup_svc_repo(af_bin, tmp_path)

    def mutate(ws: Path):
        link = ws / rel
        link.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, link)

    _, res, integrity = _run_worker(rp, body, env, mutate)
    assert integrity["ok"] is False
    assert rel in integrity["flags"].get("runner_tampered", {}).get("paths", []), integrity
    assert vh.decision(res) != {"decision": "done"}


@pytest.mark.parametrize("kind", ["delete", "type_change"])
def test_rl8_deleting_or_replacing_base_symlink_outside_link_scope_flags_runner_tampered(
    af_bin: Path, tmp_path: Path, kind: str
):
    """원장 해당 없음 — #149 RL8(변이 i3 대상): LinkScope 밖 base symlink `docs/x`를 삭제(D)하거나 일반 파일(T)로 바꾸면 base mode `120000` 대칭 R-S1로 `runner_tampered`다."""
    rp, body, env = _setup_svc_repo(af_bin, tmp_path / kind, links={"docs/x": "../README.md"})

    def mutate(ws: Path):
        target = ws / "docs/x"
        target.unlink()
        if kind == "type_change":
            target.write_text("regular\n", encoding="utf-8")

    _, res, integrity = _run_worker(rp, body, env, mutate)
    assert integrity["ok"] is False
    assert "docs/x" in integrity["flags"].get("runner_tampered", {}).get("paths", []), integrity
    assert vh.decision(res) != {"decision": "done"}


def test_rl9_run_gitlink_added_outside_root_flags_runner_tampered(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 RL9 run 변형: stack root 밖 gitlink 추가·변경도 R-S1로 `runner_tampered`다."""
    sub = tmp_path / "ext-sub"
    sub.mkdir()
    subprocess.run(["git", "init", "-q"], cwd=sub, check=True)
    (sub / "f").write_text("1\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=sub, check=True)
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "sub"], cwd=sub, check=True)
    oid = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=sub, text=True).strip()

    rp, body, env = _setup_svc_repo(af_bin, tmp_path / "repo")
    ws = vh.ws(body)
    (ws / "flag.txt").write_text("x\n", encoding="utf-8")
    (ws / "svc/flag.txt").write_text("x\n", encoding="utf-8")
    rp.git("update-index", "--add", "--cacheinfo", f"160000,{oid},shared/submod", cwd=ws)
    rp.git("add", "flag.txt", "svc/flag.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "gitlink", cwd=ws)
    (ws / "shared/submod").mkdir(parents=True, exist_ok=True)
    vh.attest_handoff(rp, body)
    head = rp.git("rev-parse", "HEAD", cwd=ws)
    res = vh.cont(rp, body, extra_env=env)
    [integrity] = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    assert "shared/submod" in integrity["flags"].get("runner_tampered", {}).get("paths", []), integrity
    assert vh.decision(res) != {"decision": "done"}


def test_cl1_run_untouched_out_of_root_base_symlink_reaches_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 C-L1 대조군: LinkScope 밖 base symlink를 건드리지 않은 정상 run은 `run.done`에 도달한다."""
    rp, body, env = _setup_svc_repo(af_bin, tmp_path, links={"docs/x": "../README.md"})

    def mutate(ws: Path):
        (ws / "svc/x.txt").write_text("2\n", encoding="utf-8")

    _, res, integrity = _run_worker(rp, body, env, mutate)
    assert integrity["ok"] is True and integrity["flags"] == {}, integrity
    assert vh.decision(res) == {"decision": "done"}
