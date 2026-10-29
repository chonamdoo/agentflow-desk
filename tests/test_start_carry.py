"""Host registration carry into the integration workspace (design §32.x `feat/1b-multi` 2;
multi r1 U2 (4), P17; §32.x `feat/1b-codex-omp-adapters` measurement 1–2).

A registration whose adapter scope is `cwd` (Codex `.codex/hooks.json`, the OMP/Pi generated
extensions) is copied byte-for-byte into the new int ws by `start` — the #142 carry and its
journal — and recorded in `ws.allocated.host_registrations`; Claude (`repo_root`) is not
carried. Codex trusts hooks per path, so `start` says the copy must be trusted there.

Nothing here imports the implementation.
"""

from __future__ import annotations

from pathlib import Path

import install_helpers as ih
import start_helpers as sh

CODEX = ".codex/hooks.json"
OMP = ".omp/extensions/agent-flow-hooks.ts"


def test_cwd_scope_registrations_are_carried_into_the_int_ws_and_recorded(af_bin: Path, tmp_path: Path):
    """원장 #142·#44 — 유지(machine config carry는 같은 함수·journal; trust는 쓰지 않는다) — 설계 §32.x `feat/1b-multi` 2: Codex·OMP 등록 파일은 int ws 같은 경로에 같은 바이트로 복사되고 `ws.allocated.host_registrations{host: {file, digest, carry}}`(Claude `carry: none`)에 기록된다; Codex 사본은 경로별 trust 안내 1줄; 사본은 untracked."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex,omp"))
    body, started = sh.ok_start(rp)
    ws = sh.ws_of(body)
    for rel in (CODEX, OMP):
        assert (ws / rel).read_bytes() == (rp.leader / rel).read_bytes(), rel
    regs = sh.one(rp, body["run"], "ws.allocated")["payload"]["host_registrations"]
    kit = ih.kit_json(rp.leader)["host_registrations"]
    assert regs["claude"] == {"file": ".claude/settings.local.json", "digest": kit["claude"]["digest"],
                              "carry": "none"}
    assert regs["codex"] == {"file": CODEX, "digest": ih.sha256(ws / CODEX), "carry": "copied"}
    assert regs["omp"] == {"file": OMP, "digest": ih.sha256(ws / OMP), "carry": "copied"}
    assert not (ws / ".claude" / "settings.local.json").exists()
    assert "trust" in started.stderr and str(ws / CODEX) in started.stderr
    notes = sh.report(started)["setup"]["host_notes"]
    assert len(notes) == 1 and notes[0].startswith("codex:")
    # The copies stay untracked (the common `info/exclude`).
    assert rp.git("status", "--porcelain", "--", CODEX, OMP, cwd=ws).strip() == ""


def test_an_interrupted_start_undoes_its_registration_copies(af_bin: Path, tmp_path: Path):
    """원장 #142 — 유지(start가 만든 것만 되돌린다 — carry 사본은 start 자신의 것으로 journal에 남는다) — 설계 §32.x `feat/1b-multi` 2: 사본을 쓴 뒤 실패한 start는 int ws·브랜치를 남기지 않는다(사본이 '사용자 파일'로 오인돼 ws가 남지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex"))
    before = sh.residue(rp)
    failed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "fail_after_carry"})
    assert failed.returncode != 0, failed.stdout
    assert sh.residue(rp) == before


def test_installs_without_hosts_and_adopted_checkouts_get_no_carry(af_bin: Path, tmp_path: Path):
    """원장 #116 — 유지(채택 checkout은 사용자 것 — 몰래 쓰지 않는다) — 설계 §32.x `feat/1b-multi` 2: host 없는 설치(`--ci`)와 `--reuse-existing-worktree` 채택 checkout은 `host_registrations: null`이고 사본을 쓰지 않는다."""
    ci = tmp_path / "ci"
    ci.mkdir()
    rp = sh.setup(af_bin, ci, install_args=("--ci",))
    body, started = sh.ok_start(rp)
    assert sh.one(rp, body["run"], "ws.allocated")["payload"]["host_registrations"] is None
    assert "host_notes" not in sh.report(started)["setup"]

    ad = tmp_path / "adopt"
    ad.mkdir()
    rp2 = sh.setup(af_bin, ad, install_args=("--hosts", "claude,codex"))
    wt = ad / "adopted"
    rp2.git("worktree", "add", "-q", "-b", "feature", str(wt))
    body2, _ = sh.ok_start(rp2, "--reuse-existing-worktree", cwd=wt)
    assert not (wt / CODEX).exists()
    assert sh.one(rp2, body2["run"], "ws.allocated")["payload"]["host_registrations"] is None
