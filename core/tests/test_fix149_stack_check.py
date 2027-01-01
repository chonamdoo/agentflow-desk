"""Guards for #149 P2-ux: `af stack check` parity with `start`, U5 dirty/untracked declaration banner, and out-of-root link banner."""

from __future__ import annotations

import json
import os
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh


def _stack_check(rp) -> tuple[int, dict]:
    res = sh.af(rp, "stack", "check")
    return res.returncode, json.loads(res.stdout)


def test_stack_check_matches_start_check_declared_findings(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P2-ux: `af stack check`는 `start`와 같은 `judge_rules::check_declared` 거부(`judge_inputs_undeclared`, `unsafe_path`)를 내고, 선언을 고치면 둘 다 통과한다."""
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={
            "svc/package.json": json.dumps({"name": "svc", "scripts": {"test": "node t.js"}}),
            "svc/package-lock.json": json.dumps({"name": "svc", "lockfileVersion": 3, "packages": {}}),
            "svc/t.js": "process.exit(0);\n",
        },
    )
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
        vh.profile_yaml([vh.gate("unit", ["npm", "test"])]),
    )
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    sh.commit_all(rp, "out-of-grammar npm without judge_inputs")

    rc, check_bad = _stack_check(rp)
    assert rc == 2, check_bad
    assert check_bad["ok"] is False
    codes = {e["code"] for e in check_bad["errors"]}
    assert "judge_inputs_undeclared" in codes, check_bad

    refused = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "judge_inputs_undeclared", refused

    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
        vh.profile_yaml([vh.gate("unit", ["npm", "test"])], judge_inputs=["svc/package.json"]),
    )
    os.symlink(".", rp.leader / "svc" / "bad_link")
    sh.commit_all(rp, "declare judge_inputs but add in-scope symlink")

    rc_sym, check_sym = _stack_check(rp)
    assert rc_sym == 2, check_sym
    assert any(e["code"] == "unsafe_path" for e in check_sym["errors"]), check_sym
    refused_sym = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused_sym["refused"] == "unsafe_path", refused_sym

    (rp.leader / "svc" / "bad_link").unlink()
    sh.commit_all(rp, "remove in-scope symlink")

    rc_ok, check_ok = _stack_check(rp)
    assert rc_ok == 0, check_ok
    assert check_ok["ok"] is True and check_ok["errors"] == [], check_ok


def test_u5_dirty_and_untracked_declaration_banner_in_stack_check_and_start(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P2-ux U5: 커밋되지 않았거나 추적되지 않은 선언 변경(`.agent-flow/team.yaml`, `profiles/*.yaml`)이 있으면 `af stack check`와 `start --allow-dirty`가 `W-DECL-DIRTY` 배너를 낸다."""
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": "pass\n"})
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
        vh.profile_yaml([vh.gate("unit", ["python3", "gate.py"])], judge_inputs=["gate.py"]),
    )
    sh.team(rp, "schema: 1\nstacks:\n  - {id: main, profile: fixture, root: .}\n")
    rp.git("add", "-f", ".agent-flow/profiles/fixture.yaml")
    sh.commit_all(rp, "clean declarations")

    rc_clean, check_clean = _stack_check(rp)
    assert rc_clean == 0, check_clean
    assert "W-DECL-DIRTY" not in {w["code"] for w in check_clean["warnings"]}, check_clean

    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture@main.local.yaml", "judge_inputs:\n  - gate.py\n")

    rc_dirty, check_dirty = _stack_check(rp)
    assert rc_dirty == 0, check_dirty
    dirty_warnings = [w for w in check_dirty["warnings"] if w["code"] == "W-DECL-DIRTY"]
    assert dirty_warnings, check_dirty
    assert "fixture@main.local.yaml" in dirty_warnings[0]["text"], dirty_warnings[0]

    body, _ = sh.ok_start(rp, "--allow-dirty", "--spec", str(sh.spec_file(rp)))
    dirty_banners = [b for b in body["banners"] if b["code"] == "W-DECL-DIRTY"]
    assert dirty_banners, body["banners"]
    assert "fixture@main.local.yaml" in dirty_banners[0]["text"], dirty_banners[0]


def test_out_of_root_link_banner_appears_without_refusal(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P2-ux: `LinkScope` 밖의 link가 `HEAD`/base에 있을 때 거부는 하지 않고 `af stack check`와 `start`에 `W-LINKS` 개수 배너를 낸다."""
    rp = sh.setup(af_bin, tmp_path, files={"svc/gate.py": "pass\n", "docs/readme.txt": "hi\n"})
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
        vh.profile_yaml([vh.gate("unit", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]),
    )
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n")
    os.symlink("readme.txt", rp.leader / "docs" / "ext_link")
    sh.commit_all(rp, "out-of-root link")

    rc, check = _stack_check(rp)
    assert rc == 0, check
    link_warnings = [w for w in check["warnings"] if w["code"] == "W-LINKS"]
    assert link_warnings and link_warnings[0]["text"].startswith("1 out-of-root link"), check

    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    link_banners = [b for b in body["banners"] if b["code"] == "W-LINKS"]
    assert link_banners and link_banners[0]["text"].startswith("1 out-of-root link"), body["banners"]
