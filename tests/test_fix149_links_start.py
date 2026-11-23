"""Guards for U22 (라) start symlink/gitlink checks: `RealDirs`, `LinkScope` (`R-S2(c)`), and loader no-follow."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh


def _commit_symlink(rp, rel: str, target: str) -> None:
    link = rp.leader / rel
    link.parent.mkdir(parents=True, exist_ok=True)
    if link.exists() or link.is_symlink():
        link.unlink()
    os.symlink(target, link)
    rp.git("add", "-f", rel)
    rp.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", f"symlink {rel}")


def _commit_gitlink(rp, rel: str) -> None:
    sub = rp.tmp / "submod"
    sub.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "-q"], cwd=sub, check=True)
    (sub / "f.txt").write_text("sub\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=sub, check=True)
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "sub"], cwd=sub, check=True)
    oid = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=sub, text=True).strip()
    rp.git("update-index", "--add", "--cacheinfo", f"160000,{oid},{rel}")
    rp.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", f"gitlink {rel}")
    (rp.leader / rel).mkdir(parents=True, exist_ok=True)


def test_rl6_base_and_worktree_profile_symlinks_are_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 RL6 + 로더 no-follow: 커밋된 profile symlink와 미커밋 worktree profile symlink 모두 `start`에서 거부된다."""
    rp1 = sh.setup(af_bin, tmp_path / "base", files={"data/profile.yaml": vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["gate.py"]), "gate.py": "pass\n"})
    _commit_symlink(rp1, ".agent-flow/profiles/fixture.local.yaml", "../../data/profile.yaml")
    res1 = sh.start(rp1, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp1)))
    assert res1.returncode == 2, res1.stdout + res1.stderr

    rp2 = sh.setup(af_bin, tmp_path / "dirty", files={"data/profile.yaml": "gates: []\n", "gate.py": "pass\n"})
    untracked = rp2.leader / ".agent-flow" / "profiles" / "fixture.local.yaml"
    untracked.parent.mkdir(parents=True, exist_ok=True)
    os.symlink("../../data/profile.yaml", untracked)
    res2 = sh.start(rp2, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp2)))
    assert res2.returncode == 2, res2.stdout + res2.stderr
    assert "symbolic link" in res2.stderr or "symlink" in res2.stderr, res2.stderr


def test_rl7_and_rl9_in_root_base_links_and_gitlinks_are_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 RL7·RL9 start: stack root 안의 base symlink와 base gitlink는 `start`에서 `unsafe_path`로 거부된다."""
    rp_sym = sh.setup(af_bin, tmp_path / "sym", files={"svc/gate.py": "pass\n"})
    sh.write(rp_sym.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]))
    sh.team(rp_sym, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    _commit_symlink(rp_sym, "svc/tests/linked", ".")
    r1 = sh.refused(sh.start(rp_sym, "--spec", str(sh.spec_file(rp_sym))))
    assert r1["refused"] == "unsafe_path", r1

    rp_git = sh.setup(af_bin, tmp_path / "gitlink", files={"svc/gate.py": "pass\n"})
    sh.write(rp_git.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]))
    sh.team(rp_git, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    _commit_gitlink(rp_git, "svc/submod")
    r2 = sh.refused(sh.start(rp_git, "--spec", str(sh.spec_file(rp_git))))
    assert r2["refused"] == "unsafe_path", r2


def test_s10_real_dirs_refuses_symlinked_provision_root_in_base_tree(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 S10 RealDirs: base 트리에서 `provision_root`가 symlink이면 `start`가 거부된다."""
    rp = sh.setup(af_bin, tmp_path, files={"real_svc/gate.py": "pass\n", "real_deps/.keep": ""})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["real_svc/gate.py"]))
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: real_svc, provision_root: deps}\n")
    _commit_symlink(rp, "deps", "real_deps")
    refused_wt = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused_wt["refused"] == "declaration", refused_wt
    (rp.leader / "deps").unlink()
    (rp.leader / "deps").mkdir()
    refused = sh.refused(sh.start(rp, "--allow-dirty", "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "unsafe_path", refused


def test_rl10_unloaded_agent_flow_symlink_is_caught_by_link_scope(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 RL10(변이 l7′ 대상): `decl` 로더가 읽지 않는 `.agent-flow/notes/x` symlink도 base `LinkScope` 검사로 start 거부된다."""
    rp = sh.setup(af_bin, tmp_path, files={"svc/gate.py": "pass\n", "README.md": "ok\n"})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]))
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    _commit_symlink(rp, ".agent-flow/notes/x", "../../README.md")
    refused = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "unsafe_path" and ".agent-flow/notes/x" in refused["message"], refused


def test_cl1_and_cl2_out_of_root_base_symlinks_are_allowed_to_start(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 C-L1·C-L2 대조군: stack root `svc/` 밖 `docs/`의 base symlink는 `LinkScope` 밖이므로 start가 허용된다."""
    rp = sh.setup(af_bin, tmp_path, files={"svc/gate.py": "pass\n", "README.md": "ok\n"})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]))
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    _commit_symlink(rp, "docs/readme-link", "../README.md")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    assert sh.af(rp, "abort", "--run", body["run"]).returncode == 0
