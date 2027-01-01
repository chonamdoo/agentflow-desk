"""1b `prompt-context` as a measurement treatment only (design §32.x
`feat/1b-prompt-context`, §8.3 R11 (5), §17 C-mid H2).

H2 is undecided (smoke only), so the hook is not adopted: a default install
registers no `UserPromptSubmit` hook (#162 kept). `af install
--prompt-context` registers it for Claude as the C-mid 1b treatment; it then
speaks only to the bound owner session of the latest attempt, carries the
phase, the decision, the pending SPEC delta as `<kind> <spec_id>` and the
allowed verbs — never `next_command`, never a requirement text, a confirm
command or a digest — and writes nothing.
"""

from __future__ import annotations

import json
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import start_helpers as sh

OPEN = "<<<af prompt-context>>>"
CLOSE = "<<<end af prompt-context>>>"
MAX = 1024


def _prompt(rp, ws: Path, session: str, text: str = "실패 횟수도 응답에 넣어줘"):
    payload = {"session_id": session, "cwd": str(ws), "hook_event_name": "UserPromptSubmit",
               "prompt": text, "prompt_id": "p-1", "permission_mode": "acceptEdits",
               "transcript_path": str(rp.tmp / "transcript.jsonl")}
    return bh.hook(rp, "prompt-context", payload, cwd=ws)


def _owned_work(af_bin: Path, tmp_path: Path, *install_args: str):
    rp = sh.setup(af_bin, tmp_path, install_args=install_args)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    owner = sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")
    assert owner.returncode == 0, owner.stderr
    return rp, run, ws


def _writes(rp, run: str, ws: Path) -> tuple:
    return (sh.ledger_path(rp, run).read_bytes(), ih.tree_state(ws, skip=(".git",)),
            ih.tree_state(sh.state_root(rp)))


def _context(result) -> str:
    assert result.returncode == 0, result.stderr
    out = json.loads(result.stdout)["hookSpecificOutput"]
    assert out["hookEventName"] == "UserPromptSubmit"
    return out["additionalContext"]


def test_default_install_registers_no_prompt_context(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(H2 미판정: 발화 hook 미채택 — 기본 설치에 `UserPromptSubmit` 등록·기록 0) — 설계 §32.x `feat/1b-prompt-context`·§1 원칙 6."""
    rp = sh.setup(af_bin, tmp_path)
    assert "UserPromptSubmit" not in ih.claude_settings(rp.leader).get("hooks", {})
    kit = ih.kit_json(rp.leader)
    assert "prompt_context" not in kit["hooks"]
    assert "prompt-context" not in kit["managed_hooks"]


def test_prompt_context_opt_in_registers_one_claude_hook_and_is_not_sticky(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(opt-in treatment만; 기본값으로 번지지 않음) / #181 — 유지(선언 = 등록 사실) — 설계 §32.x `feat/1b-prompt-context`: `af install --prompt-context`는 Claude `UserPromptSubmit`에 managed block 하나(`timeout: 4`)를 등록하고 `kit.json`에 기록하며 `hook_integrity`는 그대로 맞는다; 플래그 없는 재설치가 등록을 지우고, `--no-hooks`·Claude 없는 host 집합과 함께면 rc 2·쓰기 0이다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--prompt-context",))
    installed = ih.installed_binary(rp.leader)
    [block] = ih.claude_settings(rp.leader)["hooks"]["UserPromptSubmit"]
    assert "matcher" not in block
    assert block["hooks"] == [{"type": "command", "timeout": 4,
                               "command": f"{installed} hook prompt-context --host claude"}]
    kit = ih.kit_json(rp.leader)
    assert kit["hooks"]["prompt_context"] is True
    assert kit["managed_hooks"]["prompt-context"] == {"events": ["UserPromptSubmit"], "hosts": ["claude"]}
    status = json.loads(sh.af(rp, "status").stdout)
    assert status["install"]["hook_integrity"]["state"] == "ok", status["install"]

    again = ih.ok_install(af_bin, rp.leader, rp.home)
    assert "prompt-context" not in again.stdout
    assert "UserPromptSubmit" not in ih.claude_settings(rp.leader).get("hooks", {})
    assert "prompt_context" not in ih.kit_json(rp.leader)["hooks"]
    assert json.loads(sh.af(rp, "status").stdout)["install"]["hook_integrity"]["state"] == "ok"

    before = ih.tree_state(rp.leader, skip=(".git",))
    for args in (("--prompt-context", "--no-hooks"), ("--prompt-context", "--hosts", "codex")):
        refused = ih.install(af_bin, rp.leader, rp.home, *args)
        assert refused.returncode == 2, (args, refused.stdout, refused.stderr)
        assert "--prompt-context" in refused.stderr
        assert ih.tree_state(rp.leader, skip=(".git",)) == before


def test_prompt_context_speaks_only_to_the_bound_owner_and_omits_next_command(af_bin: Path, tmp_path: Path):
    """원장 #327·#328 — 유지(`guidance_eligible` 세션만 — 명시적 `continue`로 결속된 최신 attempt의 owner) / #162 — 유지(발화 저장·승인 판정 0) — 설계 §8.3 (5)·§32.x `feat/1b-prompt-context`: owner 세션의 `UserPromptSubmit`은 phase·decision·`allowed now`를 담은 블록(≤ 1,024 B, `next_command` 없음)을 받고, 다른 세션은 출력 0이며, 어느 쪽도 ledger·ws·상태 루트에 쓰지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path, "--prompt-context")
    before = _writes(rp, run, ws)
    context = _context(_prompt(rp, ws, "sess-owner"))
    assert context.startswith(OPEN) and context.rstrip().endswith(CLOSE)
    assert len(context.encode()) <= MAX
    assert f"run {run}" in context and "node work" in context and "decision render" in context
    assert "not the user's words" in context and "allowed now:" in context
    assert "next:" not in context and "next_command" not in context
    assert "실패 횟수" not in context  # the prompt is never echoed or stored
    other = _prompt(rp, ws, "sess-other")
    assert other.returncode == 0 and other.stdout == "", other.stdout
    assert _writes(rp, run, ws) == before
    sh.af(rp, "abort", "--run", run)
    ended = _prompt(rp, ws, "sess-owner")
    assert ended.returncode == 0 and ended.stdout == ""


def test_prompt_context_carries_the_pending_delta_without_its_text(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(delta는 사용자 확인 뒤 recorder로만 — hook은 확정·확인 명령을 싣지 않는다) — 설계 §8.3 (5)·§32.x `feat/1b-prompt-context`(R11): pending SPEC delta는 `<kind> <spec_id>`와 관측 seq만으로 실리고 요구문·`af spec confirm`·delta digest는 없으며, hook은 아무것도 기록하지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path, "--prompt-context")
    (ws / sh.SPEC_PATH).write_text((ws / sh.SPEC_PATH).read_text() + "- S9: counts the failures (verify: test test_fail)\n")
    observed = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert sh.report(observed)["observed"]["spec"] == "recorded"
    [pending] = [r["payload"] for r in sh.records(rp, run) if r["type"] == "spec.observed"]
    before = _writes(rp, run, ws)
    context = _context(_prompt(rp, ws, "sess-owner"))
    assert "pending:" in context and "added S9" in context
    assert "counts the failures" not in context
    assert "af spec confirm" not in context and pending["delta_digest"] not in context
    assert "ask the user" in context
    assert _writes(rp, run, ws) == before


def test_prompt_context_is_silent_without_the_opt_in(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지 — 설계 §32.x `feat/1b-prompt-context`: opt-in이 기록되지 않은 설치본에서는 hook을 직접 불러도 owner 세션에 출력 0이다(등록 파일을 손으로 고쳐 기본값으로 번지지 않는다)."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    result = _prompt(rp, ws, "sess-owner")
    assert result.returncode == 0 and result.stdout == "", result.stdout


def test_prompt_context_is_local_form_only_and_uninstall_removes_it(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(clone별 opt-in이 공유 파일로 번지지 않음) / #42 — 유지(uninstall은 managed 항목만 지운다) — 설계 §32.x `feat/1b-prompt-context`·§31(1b-multi 합성): `--prompt-context --registration shared`는 rc 2·쓰기 0, shared로 기록된 checkout에서 `--prompt-context`만 주어도 거부되며, local opt-in 설치본의 `uninstall`은 `UserPromptSubmit` 항목까지 지운다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--prompt-context",))
    before = ih.tree_state(rp.leader, skip=(".git",))
    both = ih.install(af_bin, rp.leader, rp.home, "--prompt-context", "--registration", "shared")
    assert both.returncode == 2 and "--prompt-context" in both.stderr, both.stderr
    assert ih.tree_state(rp.leader, skip=(".git",)) == before
    done = ih.run(af_bin, "uninstall", cwd=rp.leader, home=rp.home)
    assert done.returncode == 0, done.stdout + done.stderr
    settings = rp.leader / ".claude" / "settings.local.json"
    if settings.exists():
        assert "UserPromptSubmit" not in json.loads(settings.read_text()).get("hooks", {})
        assert "prompt-context" not in settings.read_text()

    shared = sh.setup(af_bin, tmp_path / "shared", install_args=("--registration", "shared"))
    before = ih.tree_state(shared.leader, skip=(".git",))
    refused = ih.install(af_bin, shared.leader, shared.home, "--prompt-context")
    assert refused.returncode == 2 and "--prompt-context" in refused.stderr, refused.stdout + refused.stderr
    assert ih.tree_state(shared.leader, skip=(".git",)) == before
