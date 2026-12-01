"""agy (Google Antigravity CLI) host adapter, stage 1 (design §8.1 build gate, §8.2 agy column, §8.3 agy delivery,
§33.8 agy column, §33.15; docs/handoff/agy-host/LEDGER.md).

Everything is black-box: the installed ``af``, the files it leaves and the bytes a hook prints. Payloads are the
documented examples under ``tests/fixtures/host/conformance/agy/`` (``source: documented``): no agy was run, so no
check here claims a measurement (§33.15 M-1..M-18 are all unmeasured).
"""

from __future__ import annotations

import json
import re
import shlex
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import conformance_ld as cl
import host_cli as hc
import install_helpers as ih
import start_helpers as sh

FILE = ".agents/hooks.json"
GROUP = "agent-flow"
NAMES = ("run_command", "write_file", "edit_file", "read_file")
SESSION = "6f1c2d3e-0000-4000-8000-000000000001"
USER_TURN = "PRIVATE-USER-TURN"
FIXTURES = cl.CONFORMANCE / "agy"
DECISION_KEYS = {"decision", "reason"}
HOST_NAMES = ("claude", "codex", "omp", "pi", "agy", "generic")


def _payload(fixture: str, **values: str) -> dict:
    base = {"SESSION": SESSION, "HOME": "/home/u", "CWD": "/repo", "COMMAND": "pytest -q", "PATH": "/repo/a.txt"}
    return cl.payload(f"agy/{fixture}.json", {**base, **values})


def _status(repo: bh.Repo) -> dict:
    result = ih.run(repo.binary, "status", cwd=repo.leader, home=repo.home)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout.splitlines()[0])


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, check=False)


def _hook(repo: bh.Repo, name: str, data: dict | bytes, cwd: Path, *, binary: Path | None = None
          ) -> subprocess.CompletedProcess[str]:
    raw = data if isinstance(data, bytes) else json.dumps(data).encode()
    result = subprocess.run([str(binary or repo.binary), "hook", name, "--host", "agy"], cwd=cwd,
                            env=ih.env(repo.home), input=raw, capture_output=True, timeout=60, check=False)
    return subprocess.CompletedProcess(result.args, result.returncode, result.stdout.decode(), result.stderr.decode())


def _out(result: subprocess.CompletedProcess[str]) -> dict:
    assert result.returncode == 0 and result.stderr == "", (result.returncode, result.stderr)
    assert result.stdout.endswith("\n") and result.stdout.count("\n") == 1, result.stdout
    return json.loads(result.stdout)


def _group(leader: Path) -> dict:
    return json.loads((leader / FILE).read_text("utf-8"))[GROUP]


def _commands(leader: Path) -> list[str]:
    return [h["command"] for blocks in _group(leader).values() for b in blocks for h in b["hooks"]]


def _agy_install(af_bin: Path, tmp_path: Path, **kw) -> tuple[bh.Repo, subprocess.CompletedProcess[str]]:
    repo = sh.setup(af_bin, tmp_path, **kw)
    return repo, ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy")


def test_agy_adapter_declaration_is_unmeasured_and_degraded(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(host 등급은 표시 전용이고 session host를 거부하는 등급은 없다; agy session available·degraded) — 설계 §8.2 agy 선언: `provides`는 hook_events·post_tool_failure_event·local_registration_file·session_id·headless뿐이고 `post_tool_output`(결속)·`inject_render_hook`·`transcript_usage`·`reviewer_isolation`은 없다 — worker(1단계)·reviewer는 unavailable, session만 available. registered는 PreToolUse뿐이고 declared가 그보다 크며 `degraded_delta`는 `pre_block`만 뺀 10항, `usage`는 null."""
    caps = hc.capabilities(af_bin, tmp_path, "agy")
    assert caps["host"] == "agy" and caps["known_hosts"] == caps["adapters"] == list(HOST_NAMES)
    assert caps["provides"] == ["hook_events", "post_tool_failure_event", "local_registration_file", "session_id",
                                "headless"]
    assert [caps["roles"][r]["available"] for r in ("session", "worker", "reviewer")] == [True, False, False]
    assert caps["roles"]["session"]["required"] == []
    assert caps["registration"] == [{"file": FILE, "form": "machine_local", "scope": "cwd", "local_only": False,
                                     "exclude_needed": True, "skill_links": []}]
    assert caps["events"] == {"registered": ["pre_tool"],
                              "declared": ["pre_tool", "post_tool", "post_tool_failure", "stop", "session_start"]}
    assert caps["degraded_delta"] == ["tripwire", "spool", "binding", "takeover_exclusivity", "guidance",
                                      "render_reinject", "stop_notice", "usage_budget", "r2", "skill_export"]
    assert caps["usage"] is None and caps["session_id"] == "payload" and caps["block_signal"] == "json_decision_deny"
    assert caps["post_tool_result"] == "host_reported"
    assert caps["command_tools"] == ["run_command"] and caps["command_matcher"] == "|".join(NAMES)
    assert (caps["write_tools"], caps["edit_tools"], caps["read_tools"]) == (["write_file"], ["edit_file"],
                                                                             ["read_file"])
    row = cl.asset()["hosts"]["agy"]
    assert row["grades"] == {"session": "degraded", "worker": "unsupported", "reviewer": "unsupported"}


def test_system_message_placement_belongs_to_agy_alone(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 agy (5)·§31(Q2): placement `system_message`는 agy의 `injectSteps[].systemMessage` 층이라 agy만 선언하고(레코드 스키마·필드 불변) 재주입 목록 `reinject_on`은 비어 있다."""
    placements = {h: hc.capabilities(af_bin, tmp_path, h)["inject_render"] for h in HOST_NAMES}
    assert {h for h, p in placements.items() if p["placement"] == "system_message"} == {"agy"}
    assert placements["agy"] == {"placement": "system_message", "max_bytes": None, "reinject_on": []}


def test_agy_spawn_gate_and_provider_set_are_unchanged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.1 빌드 게이트·§31(agy spawn 빌드 게이트): `--provider`의 닫힌 집합은 `claude|codex` 그대로이고 `agy`는 `start`도 `run-tasks`도 거부한다(P-b2 launcher는 `AGY_SPAWN_ENABLED = false`로만 병합)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "agy"))
    result = sh.af(rp, "start", "--composition", "figure-out@1", "--provider", "agy")
    assert result.returncode != 0
    assert "must be `claude` or `codex`" in result.stdout + result.stderr
    assert not (rp.common / "agent-flow" / "runs").exists() or list((rp.common / "agent-flow" / "runs").iterdir()) == []
    refused = sh.af(rp, "run-tasks", "--run", "0190a7a0-0000-7000-8000-000000000001", "--provider", "agy")
    assert refused.returncode == 2 and "unknown or unsupported command" in refused.stderr
    assert "af run-tasks --run <uuidv7> --provider claude|codex " in refused.stderr
    assert "claude|codex|agy" not in refused.stderr


def test_agy_payload_fixtures_are_documented_examples_for_every_event_and_decision():
    """원장 #195 — 유지(host별 payload 모양을 fixture로 고정; agy 도구 이름·키는 문서 예시이고 M-4·M-5 캡처 전까지 `[추정]`) — 설계 §33.15·§8.2 agy 선언: agy fixture는 모두 `source: documented`이고 SessionStart·PreToolUse(네 도구)·PostToolUse(성공·실패)·PreInvocation·PostInvocation·Stop(세 상태)과 결정 출력 전부를 갖는다 — 실측으로 오인될 표지는 없다."""
    names = {p.stem for p in FIXTURES.glob("*.json")}
    assert names == {"session_start", "pre_tool_use_run_command", "pre_tool_use_write_file", "pre_tool_use_edit_file",
                     "pre_tool_use_read_file", "post_tool_use", "post_tool_use_failure", "pre_invocation",
                     "post_invocation", "stop", "stop_busy", "stop_continuing", "decisions"}
    for path in FIXTURES.glob("*.json"):
        doc = json.loads(path.read_text("utf-8"))
        assert doc["source"] == "documented", path.name
        assert "captured" not in doc["_about"].lower() or "not captured" in doc["_about"].lower() or path.stem == "decisions"
    events = {json.loads((FIXTURES / f"{n}.json").read_text("utf-8"))["payload"]["hookEventName"]
              for n in names - {"decisions"}}
    assert events == {"SessionStart", "PreToolUse", "PostToolUse", "PreInvocation", "PostInvocation", "Stop"}
    decisions = json.loads((FIXTURES / "decisions.json").read_text("utf-8"))["decisions"]
    assert decisions["pre_tool_allow"] == {"decision": "allow"}
    assert set(decisions["pre_tool_deny"]) == DECISION_KEYS and decisions["pre_tool_deny"]["decision"] == "deny"
    assert decisions["post_tool"] == decisions["pre_invocation"] == {}
    assert decisions["stop_idle_busy_or_continuing"] == {"decision": "allow"}


def test_agy_adapter_normalizes_documented_payloads(af_bin: Path, tmp_path: Path):
    """원장 #319·#196·#326·#102·#162 — 유지(agy 어휘에만 명령 키 `CommandLine`·경로 키 `Path`; 성공 신호를 0으로 접지 않고 `error`가 정확히 `exit status N`일 때만 exit code; hook 값은 untrusted·라우팅 전용; 사용자 발화 `lastUserInput`은 정규화 결과에 싣지 않는다) — 설계 §8.2 agy 칸: 중첩 `toolCall{id,name,args}`, session id = `conversationId`, PostToolUse는 `error`가 비면 성공 보고(exit `null`), 비어 있지 않으면 `PostToolFailure`, `PreInvocation`·`PostInvocation`은 이벤트가 아니다(`unknown_event`)."""
    def norm(fixture: str, **values: str) -> dict:
        return hc.normalize(af_bin, tmp_path, "agy", _payload(fixture, **values))

    run = norm("pre_tool_use_run_command", COMMAND="rm -rf /x", CWD="/repo")
    assert (run["event"], run["tool"], run["command"], run["host"]) == (
        "pre_tool", {"class": "command", "name_raw": "run_command"}, "rm -rf /x", "agy")
    assert (run["session_id"], run["tool_use_id"], run["cwd"]) == (SESSION, "call-1", "/repo")
    assert run["transcript_path"].endswith("/.system_generated/logs/transcript.jsonl")
    assert run["unrecognized_payload"] is None and run["agent_id"] is None and run["permission_mode"] is None
    assert (run["exit_code"], run["exit_source"], run["host_reported_success"]) == (None, "none", None)
    for fixture, cls in (("write_file", "write"), ("edit_file", "edit"), ("read_file", "read")):
        event = norm(f"pre_tool_use_{fixture}", PATH="/repo/a.txt")
        assert (event["tool"]["class"], event["tool"]["name_raw"], event["paths"], event["command"]) == (
            cls, fixture, ["/repo/a.txt"], None)
    ok = norm("post_tool_use")
    assert (ok["event"], ok["exit_code"], ok["exit_source"], ok["host_reported_success"]) == (
        "post_tool", None, "none", True)
    failed = norm("post_tool_use_failure")
    assert (failed["event"], failed["exit_code"], failed["exit_source"], failed["host_reported_success"]) == (
        "post_tool_failure", 1, "failure_error", False)
    assert failed["output_lines"] == [] and ok["output_lines"] == []
    for error, code in (("exit status 7", 7), ("boom", None), ("exit status 1\nmore", None), ("Exit code 7", None),
                        ("exit status 999", None), ("exit status -1", None)):
        event = hc.normalize(af_bin, tmp_path, "agy", {**_payload("post_tool_use"), "error": error})
        assert (event["event"], event["exit_code"]) == ("post_tool_failure", code), error
        assert (event["exit_source"] == "failure_error") == (code is not None), error
    stop = norm("stop")
    assert (stop["event"], stop["session_id"], stop["session_source"]) == ("stop", SESSION, None)
    assert norm("session_start")["event"] == "session_start"
    for fixture in ("pre_invocation", "post_invocation"):
        event = norm(fixture)
        assert event["event"] == "unknown" and event["unrecognized_payload"]["reason"] == "unknown_event", fixture
    foreign = hc.normalize(af_bin, tmp_path, "agy",
                           {**_payload("pre_tool_use_run_command"), "toolCall": {"id": "t", "name": "list_dir",
                                                                                  "args": {}}})
    assert foreign["tool"]["class"] == "other" and foreign["unrecognized_payload"]["reason"] == "unknown_tool"
    every = [norm(p.stem) for p in sorted(FIXTURES.glob("*.json")) if p.stem != "decisions"]
    assert USER_TURN not in json.dumps(every) and "lastUserInput" not in json.dumps(every)
    flat = hc.normalize(af_bin, tmp_path, "agy", {"hookEventName": "PreToolUse", "name": "run_command",
                                                  "args": {"CommandLine": "ls"}})
    assert flat["tool"]["class"] == "none" and flat["command"] is None


def test_agy_user_turn_is_never_read_stored_or_logged(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(사용자 발화를 판정·저장하는 hook 경로를 만들지 않는다) — 설계 §33.8 agy 칸 공통 입력: `lastUserInput`을 담은 agy payload를 모든 hook이 받은 뒤 leader·runtime root·HOME 어디에도 그 문자열이 남지 않는다(진단·spool·ledger 포함)."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)
    for name, fixture in (("guard-host-worktree", "pre_tool_use_write_file"),
                          ("guard-protected-branch", "pre_tool_use_run_command"),
                          ("bind-host-worktree", "post_tool_use"), ("spool-command-run", "post_tool_use_failure"),
                          ("worktree-tripwire", "post_tool_use"), ("session-render", "session_start"),
                          ("stop-gate", "stop"), ("session-compacting", "pre_invocation")):
        data = cl.payload(f"agy/{fixture}.json", {**ctx, "CWD": str(run.path), "COMMAND": "git status",
                                                  "PATH": f"{repo.leader}/README.md"})
        assert data["lastUserInput"] == USER_TURN
        assert _hook(repo, name, data, run.path).returncode == 0, name
    seen = [p for p in tmp_path.rglob("*") if p.is_file() and USER_TURN.encode() in p.read_bytes()]
    assert seen == []


def test_agy_pre_tool_guard_answers_decision_json(af_bin: Path, tmp_path: Path):
    """원장 #203·#87·#88·#89 — 유지(판정기 오류·판정 불가는 allow, 사전 차단은 두 규칙뿐) — 설계 §8.2 차단 신호·§33.8 agy 칸: agy PreToolUse 출력은 rc 0 + stdout JSON이고 필수 필드 `decision`이 `allow`·`deny` 둘뿐이다(`deny`만 `reason` 동반; `auto_approve`·`overwrite`·`permissionOverrides`·`injectSteps` 0). 결속 없는 agy 세션도 run이 활성이면 보호 경로 쓰기·파괴 명령 도달을 `deny`하고 읽기·자기 ws 쓰기·일반 명령은 `allow`다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)

    def guard(fixture: str, **values: str) -> dict:
        data = cl.payload(f"agy/{fixture}.json", {**ctx, "CWD": str(run.path), **values})
        return _out(_hook(repo, "guard-host-worktree", data, run.path))

    for body in (
        guard("pre_tool_use_write_file", PATH=f"{repo.leader}/README.md"),
        guard("pre_tool_use_edit_file", PATH=f"{repo.leader}/README.md"),
    ):
        assert set(body) == DECISION_KEYS and body["decision"] == "deny"
        assert "[protected_path_literal]" in body["reason"]
    destructive = guard("pre_tool_use_run_command", COMMAND=f"rm -rf {repo.leader}")
    assert destructive["decision"] == "deny" and "[destructive_command_reach]" in destructive["reason"]
    for body in (
        guard("pre_tool_use_read_file", PATH=f"{repo.leader}/README.md"),
        guard("pre_tool_use_write_file", PATH=str(tmp_path / "outside" / "own.txt")),
        guard("pre_tool_use_run_command", COMMAND="git status"),
    ):
        assert body == {"decision": "allow"}
    branch = _out(_hook(repo, "guard-protected-branch",
                        cl.payload("agy/pre_tool_use_run_command.json", {**ctx, "CWD": str(run.path),
                                                                          "COMMAND": "git status"}), run.path))
    assert branch == {"decision": "allow"}
    for body in (destructive, branch):
        assert set(body) <= DECISION_KEYS and body["decision"] in ("allow", "deny")


def test_agy_judge_failure_is_allow_with_the_required_decision_field(af_bin: Path, tmp_path: Path):
    """원장 #203 — 유지(판정기의 예외·판정 불가·검증되지 않은 설치는 차단이 아니라 allow이고 hook은 비정상 종료로 죽지 않는다) — 설계 §8.2 차단 신호: 읽을 수 없는 payload·JSON이 아닌 입력·kit이 설치하지 않은 바이너리·알 수 없는 도구·알 수 없는 이벤트 모두 PreToolUse hook에서 `{\"decision\":\"allow\"}`(rc 0, stderr 있어도 stdout은 그 한 줄)다. 필드가 빠지면 agy가 hook 결과를 거부하므로 stdout은 비어 있지 않다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)
    allow = '{"decision":"allow"}\n'
    garbage = [b"not json", b"[1, 2]", b"", b'{"hookEventName":"PreToolUse"}']
    for raw in garbage:
        result = _hook(repo, "guard-host-worktree", raw, run.path)
        assert (result.returncode, result.stdout) == (0, allow), (raw, result.stderr)
    unknown_tool = {**cl.payload("agy/pre_tool_use_run_command.json", {**ctx, "CWD": str(run.path)}),
                    "toolCall": {"id": "t", "name": "list_dir", "args": {}}}
    unknown_event = {**unknown_tool, "hookEventName": "PreInvocation"}
    for data in (unknown_tool, unknown_event):
        result = _hook(repo, "guard-host-worktree", data, run.path)
        assert (result.returncode, result.stdout) == (0, allow)
    (ih.kit_dir(repo.leader) / "kit.json").unlink()
    foreign = _hook(repo, "guard-host-worktree", cl.payload("agy/pre_tool_use_write_file.json",
                                                            {**ctx, "CWD": str(run.path),
                                                             "PATH": f"{repo.leader}/README.md"}), run.path)
    assert (foreign.returncode, foreign.stdout) == (0, allow), "an unverified installation judges nothing"
    assert "no judgement made" in foreign.stderr


def test_agy_non_pre_tool_hooks_answer_empty_json_and_bind_nothing(af_bin: Path, tmp_path: Path):
    """원장 #102·#291·#327 — 유지(PostToolUse 출력은 `{}`·exit 0이고 에이전트 자기 신고·도구 출력으로 결속하지 않는다; agy는 결속을 낼 도구 출력이 없다) — 설계 §33.8 agy 칸 PostToolUse(bind·tripwire·spool)·SessionStart: 어떤 hook 이름이든 agy PostToolUse·SessionStart에는 `{}`를 내고, lifecycle 줄이 든 호출 형태에서도 binding 0·spool 0이다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)
    bind_data = cl.payload("agy/post_tool_use.json", {**ctx, "CWD": str(run.path),
                                                      "COMMAND": f"af continue --worktree {run.ws}"})
    bind_data["toolCall"]["args"]["Output"] = ctx["LIFECYCLE"] + ctx["RECEIPT_CONTINUE"]
    bind_data["toolOutput"] = ctx["LIFECYCLE"] + ctx["RECEIPT_CONTINUE"]
    for name in ("bind-host-worktree", "spool-command-run", "worktree-tripwire", "comment-checker"):
        assert _out(_hook(repo, name, bind_data, run.path)) == {}, name
    assert _out(_hook(repo, "session-render", cl.payload("agy/session_start.json",
                                                         {**ctx, "CWD": str(run.path)}), run.path)) == {}
    assert cl.live_count(repo, run) == 0 and bh.spool_records(run.path) == []


def test_agy_stop_is_notice_only_and_never_blocks(af_bin: Path, tmp_path: Path):
    """원장 #228·#102 — 유지(Stop 안내는 시간 상한 안에서 읽기 전용이고 Stop은 완료 증거가 아니다) — 설계 §33.8 agy 칸 Stop: agy Stop 출력은 알림 전용이다 — `fullyIdle`이 거짓이거나 `continuationActive`가 참이면 `{\"decision\":\"allow\"}`이고, 막기 형태(`block`)는 어느 입력에서도 없다. 제어기 단계가 남은 run(`pending: verify`)에서도 결속 없는 agy 세션은 막히지 않는다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy", "verify")
    ctx = cl.context(repo, run)
    for fixture in ("stop", "stop_busy", "stop_continuing"):
        data = cl.payload(f"agy/{fixture}.json", {**ctx, "CWD": str(run.path)})
        result = _hook(repo, "stop-gate", data, run.path)
        assert (result.returncode, result.stdout) == (0, '{"decision":"allow"}\n'), fixture
        assert "block" not in result.stdout and "continue" not in result.stdout
    assert cl.live_count(repo, run) == 0


def test_agy_pre_invocation_reinjection_stays_off_and_fails_closed(af_bin: Path, tmp_path: Path):
    """원장 #327·#162·#223 — 유지(매 호출 상태 주입 금지; 이미 낸 render를 한 번 더 넘길지의 읽기 전용 판정은 M-7 전까지 항상 `{}`) — 설계 §8.3 agy (3)·§33.8 agy 칸 PreInvocation: 압축 단계를 식별하는 필드가 미확정이라 재주입은 기본 OFF·fail closed다 — transcript에 `CHECKPOINT` 단계가 있고 af 표지가 없어도, attempt token이 env에 있어도 출력은 `{}`이며 `injectSteps`가 없고, 선언 `reinject_on`은 비어 있고 설치기는 PreInvocation·PostInvocation·SessionStart·Stop·PostToolUse를 등록하지 않는다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)
    transcript = tmp_path / "transcript.jsonl"
    transcript.write_text(json.dumps({"stepType": "CHECKPOINT"}) + "\n" + json.dumps({"stepIdx": 4}) + "\n",
                          encoding="utf-8")
    data = {**cl.payload("agy/pre_invocation.json", {**ctx, "CWD": str(run.path)}), "transcriptPath": str(transcript),
            "invocationNum": 5}
    for env_extra in ({}, {"AF_ATTEMPT_TOKEN": "x" * 32}):
        result = subprocess.run([str(repo.binary), "hook", "session-render", "--host", "agy"], cwd=run.path,
                                env=ih.env(repo.home, env_extra), input=json.dumps(data).encode(),
                                capture_output=True, timeout=60, check=False)
        assert (result.returncode, result.stdout) == (0, b"{}\n"), result.stderr
    assert "injectSteps" not in json.dumps(_out(_hook(repo, "session-render", data, run.path)))
    assert hc.capabilities(af_bin, tmp_path, "agy")["inject_render"]["reinject_on"] == []
    registered = set(_group(repo.leader))
    assert registered == {"PreToolUse"}
    text = json.dumps(_group(repo.leader))
    for event in ("PreInvocation", "PostInvocation", "SessionStart", "Stop", "PostToolUse"):
        assert event not in text, event


def test_install_registers_one_named_group_untracked(af_bin: Path, tmp_path: Path):
    """원장 #42·#164·#50 — 유지(host당 1회·cwd 독립 절대 경로·기계 로컬·untracked, 전역 사용자 파일로 중앙화하지 않는다) — 설계 §8.2 agy 칸 등록: `--hosts claude,agy`는 `<checkout>/.agents/hooks.json`에 이름 그룹 `agent-flow` 하나만 쓰고 PreToolUse 한 이벤트(정확 일치 matcher 네 이름·timeout 20)에 가드 둘만 등록한다 — Stop·PostToolUse·SessionStart·PreInvocation은 1단계 미등록. 명령은 설치 바이너리 + `--host agy`, `info/exclude`가 파일을 가려 `git status`는 깨끗하고, 재설치는 바이트를 바꾸지 않으며 `hook_integrity`는 ok다. HOME 아래는 쓰지 않는다."""
    repo, result = _agy_install(af_bin, tmp_path)
    leader = repo.leader
    assert "agy: trust this folder in agy" in result.stdout
    data = json.loads((leader / FILE).read_text("utf-8"))
    assert list(data) == [GROUP] and list(data[GROUP]) == ["PreToolUse"]
    [block] = data[GROUP]["PreToolUse"]
    assert block["matcher"] == "|".join(NAMES)
    for name in NAMES:
        assert re.fullmatch(block["matcher"], name), name
    for other in ("run_command_x", "Bash", "write", ""):
        assert not re.fullmatch(block["matcher"], other), other
    binary = str(ih.installed_binary(leader))
    assert [(shlex.split(h["command"]), h["type"], h["timeout"]) for h in block["hooks"]] == [
        ([binary, "hook", "guard-host-worktree", "--host", "agy"], "command", 20),
        ([binary, "hook", "guard-protected-branch", "--host", "agy"], "command", 20)]
    kit = ih.kit_json(leader)
    assert kit["hooks"] == {"enabled": True, "hosts": ["claude", "agy"]}
    assert kit["host_registrations"]["agy"]["file"] == FILE
    assert re.fullmatch(r"[0-9a-f]{64}", kit["host_registrations"]["agy"]["digest"])
    assert sorted(kit["managed_hooks"]["guard-host-worktree"]["hosts"]) == ["agy", "claude"]
    assert "/.agents/hooks.json" in ih.exclude_lines(leader)
    assert _git(leader, "status", "--porcelain").stdout == ""
    assert _git(leader, "check-ignore", "-q", FILE).returncode == 0
    assert _git(leader, "ls-files", "--", FILE).stdout == ""
    before = (leader / FILE).read_bytes()
    ih.ok_install(af_bin, leader, repo.home, "--hosts", "claude,agy")
    assert (leader / FILE).read_bytes() == before
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}
    assert not (repo.home / ".gemini").exists()


def test_agy_declared_registered_events_are_exactly_the_installed_hooks(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(등록·선언만으로 관측·전달을 주장하지 않는다) — 설계 §33.8 (3)(선언 = 등록 사실): `af host capabilities --host agy`의 `events.registered`는 설치기가 `.agents/hooks.json`에 실제로 등록한 이벤트와 같고 PostToolUse·Stop을 등록하면 이 guard가 실패한다; `command_matcher`는 등록한 matcher와 같다."""
    repo, _ = _agy_install(af_bin, tmp_path)
    caps = hc.capabilities(af_bin, tmp_path, "agy")
    installed = {"PreToolUse": "pre_tool", "PostToolUse": "post_tool", "Stop": "stop", "SessionStart": "session_start"}
    assert sorted(installed[e] for e in _group(repo.leader)) == sorted(caps["events"]["registered"])
    [block] = _group(repo.leader)["PreToolUse"]
    assert block["matcher"] == caps["command_matcher"]


def test_agy_group_merge_keeps_other_groups(af_bin: Path, tmp_path: Path):
    """원장 #42·#164 — 유지(사용자 그룹·키 보존, managed 항목만 merge) — 설계 §8.2 agy 칸: 이미 있는 `.agents/hooks.json`의 다른 이름 그룹은 의미가 그대로 남고, 우리 그룹 `agent-flow`는 정확히 한 벌이며(낡은 항목은 교체), 재설치는 바이트를 바꾸지 않고, 사용자가 자기 그룹에 항목을 덧붙여도 integrity 위반이 아니다."""
    repo = sh.setup(af_bin, tmp_path)
    theirs = {"theirs": {"Stop": [{"hooks": [{"type": "command", "command": "echo mine"}]}],
                         "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command",
                                                                              "command": "echo also-mine"}]}]},
              GROUP: {"PreToolUse": [{"hooks": [{"type": "command", "command": "stale"}]}]}}
    file = repo.leader / FILE
    file.parent.mkdir()
    file.write_text(json.dumps(theirs), encoding="utf-8")
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy")
    data = json.loads(file.read_text("utf-8"))
    assert data["theirs"] == theirs["theirs"]
    assert len(_commands(repo.leader)) == 2 and all(" hook " in c for c in _commands(repo.leader))
    assert "stale" not in file.read_text("utf-8")
    once = file.read_bytes()
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy")
    assert file.read_bytes() == once
    data["theirs"].setdefault("PostToolUse", []).append({"hooks": [{"type": "command", "command": "echo more"}]})
    file.write_text(json.dumps(data), encoding="utf-8")
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy", "--no-hooks")
    assert json.loads(file.read_text("utf-8")) == {k: v for k, v in data.items() if k != GROUP}


def test_tracked_or_symlinked_agents_leaves_agy_unregistered(af_bin: Path, tmp_path: Path):
    """원장 #197·#321 — 유지(repository-supplied 등록 파일·symlink는 등록하지 않는다, `JSON_REGISTRATION_FILES` 불변) — 설계 §8.2 agy 칸: `.agents/hooks.json`이 이미 git 추적 중이면 agy만 등록 0(rc 0, 파일 바이트 불변, degraded 안내)이고, `.agents`가 symlink여도 같다 — 링크 대상은 건드리지 않는다."""
    tracked = sh.setup(af_bin, tmp_path / "tracked", files={FILE: "{}\n"})
    result = ih.ok_install(af_bin, tracked.leader, tracked.home, "--hosts", "claude,agy")
    assert "degraded: agy — .agents/hooks.json is tracked by git" in result.stdout
    assert (tracked.leader / FILE).read_text() == "{}\n"
    kit = ih.kit_json(tracked.leader)
    assert kit["hooks"]["hosts"] == ["claude"] and set(kit["host_registrations"]) == {"claude"}
    assert "/.agents/hooks.json" not in ih.exclude_lines(tracked.leader)
    linked = sh.setup(af_bin, tmp_path / "linked")
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    (linked.leader / ".agents").symlink_to(elsewhere, target_is_directory=True)
    result = ih.ok_install(af_bin, linked.leader, linked.home, "--hosts", "claude,agy")
    assert "degraded: agy — .agents is a symlink or not a directory" in result.stdout
    assert list(elsewhere.iterdir()) == []
    assert ih.kit_json(linked.leader)["hooks"]["hosts"] == ["claude"]
    broken = sh.setup(af_bin, tmp_path / "broken")
    (broken.leader / ".agents").mkdir()
    (broken.leader / FILE).write_text("not json", encoding="utf-8")
    result = ih.ok_install(af_bin, broken.leader, broken.home, "--hosts", "claude,agy")
    assert "degraded: agy — .agents/hooks.json is not JSON" in result.stdout
    assert (broken.leader / FILE).read_text() == "not json"


def test_install_never_writes_agy_trust_or_home(af_bin: Path, tmp_path: Path):
    """원장 #44·#62 — 유지(workspace trust를 af가 기록하지 않는다, HOME의 host 설정 불변) — 설계 §8.2 agy 칸·§13: `--hosts agy` install은 `$HOME`·`~/.gemini` 아래를 읽어 바꾸지도 쓰지도 않고 어떤 파일에도 `trustedWorkspaces`·trust 키를 남기지 않으며, trust는 사용자가 agy에서 부여한다고 안내만 한다."""
    repo = sh.setup(af_bin, tmp_path)
    settings = repo.home / ".gemini" / "antigravity-cli" / "settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"trustedWorkspaces": ["/somewhere"], "permissions": {"allow": []}}),
                        encoding="utf-8")
    global_hooks = repo.home / ".gemini" / "config" / "hooks.json"
    global_hooks.parent.mkdir(parents=True)
    global_hooks.write_text("{}\n", encoding="utf-8")
    before = ih.tree_state(repo.home)
    result = ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "agy")
    assert ih.tree_state(repo.home) == before
    assert "trust this folder in agy" in result.stdout
    written = [repo.leader / FILE, ih.kit_dir(repo.leader) / "kit.json"]
    for path in written:
        text = path.read_text("utf-8")
        assert "trustedWorkspaces" not in text and "trust_level" not in text, path
    assert "/.agents/hooks.json" in ih.exclude_lines(repo.leader)


def test_no_source_reads_or_writes_agy_trust_or_settings(repo: Path):
    """원장 #44·#62 — 유지(af는 agy의 trust·설정 파일을 읽지도 쓰지도 않는다) — 설계 §8.1·§8.2 agy 칸·§13: 어떤 크레이트 소스도 agy의 `trustedWorkspaces`·전역 `~/.gemini/config/hooks.json`을 다루지 않고, `antigravity-cli`와 `.gemini` 문자열은 오직 sandbox 쓰기 거부·보호 설정 상수 선언 파일(`af-sandbox/src/protect.rs`·`af-host/src/launcher.rs`·`af-boundary/src/comment.rs`)에만 있으며 파일 읽기·쓰기 호출이 없다."""
    sources = [p for p in (repo / "crates").rglob("*.rs") if "/target/" not in p.as_posix()]
    assert sources
    for needle in ("trustedWorkspaces", "trusted_workspaces", "gemini/config"):
        assert [p.relative_to(repo).as_posix() for p in sources if needle in p.read_text("utf-8")] == [], needle
    agy_state = sorted(p.relative_to(repo).as_posix() for p in sources if "antigravity-cli" in p.read_text("utf-8"))
    assert agy_state == ["crates/af-sandbox/src/protect.rs"]
    protect_src = (repo / "crates/af-sandbox/src/protect.rs").read_text("utf-8").split("#[cfg(test)]")[0]
    for forbidden_io in ("fs::read_to_string(", "fs::write(", "File::open(", "File::create("):
        assert forbidden_io not in protect_src, forbidden_io
    assert [
        line.strip()
        for line in protect_src.splitlines()
        if "fs::read(" in line and "/proc/self/" not in line
    ] == []
    gemini = sorted(p.relative_to(repo).as_posix() for p in sources if '".gemini"' in p.read_text("utf-8"))
    assert gemini == [
        "crates/af-boundary/src/comment.rs",
        "crates/af-host/src/launcher.rs",
        "crates/af-sandbox/src/protect.rs",
    ]


def test_agy_registration_tampering_is_an_integrity_violation(af_bin: Path, tmp_path: Path):
    """원장 #295·#100·#103 — 유지(어느 host든 같은 integrity 판정; 기록과 다르면 위반·자동 복구 없음; 복구 명령은 통과) — 설계 §32.x host 등록 integrity 동형: agy 그룹의 managed 명령이 기록과 다르거나 파일이 사라지면 `status`의 `hook_integrity`가 실패이고 `status`는 rc 0으로 계속 돈다; 재설치가 고친다."""
    repo, _ = _agy_install(af_bin, tmp_path)
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}
    path = repo.leader / FILE
    data = json.loads(path.read_text("utf-8"))
    data[GROUP]["PreToolUse"][0]["hooks"][0]["command"] += " --extra"
    path.write_text(json.dumps(data), encoding="utf-8")
    integrity = _status(repo)["install"]["hook_integrity"]
    assert integrity["state"] == "failed" and any(FILE in d for d in integrity["detail"]), integrity
    data = json.loads(path.read_text("utf-8"))
    data[GROUP]["PreToolUse"][0]["matcher"] = ".*"
    data[GROUP]["PreToolUse"][0]["hooks"][0]["command"] = _commands(repo.leader)[0].removesuffix(" --extra")
    path.write_text(json.dumps(data), encoding="utf-8")
    assert _status(repo)["install"]["hook_integrity"]["state"] == "failed", "the matcher is part of the registration"
    path.unlink()
    integrity = _status(repo)["install"]["hook_integrity"]
    assert integrity["state"] == "failed" and any(FILE in d for d in integrity["detail"]), integrity
    assert bh.af(repo, "status").returncode == 0
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy")
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}


def test_uninstall_removes_only_the_agent_flow_group(af_bin: Path, tmp_path: Path):
    """원장 #42 — 유지(uninstall은 managed 항목만 걷고 사용자 그룹·키는 그대로) — 설계 §8.2 agy 칸 등록: agy 등록을 걷으면 `.agents/hooks.json`에서 `agent-flow` 그룹만 사라지고 다른 그룹은 남으며, 우리 그룹만 있던 파일은 파일과 빈 `.agents`가 함께 사라진다; 추적 중인 파일은 건드리지 않는다."""
    repo = sh.setup(af_bin, tmp_path / "shared")
    file = repo.leader / FILE
    file.parent.mkdir()
    theirs = {"theirs": {"Stop": [{"hooks": [{"type": "command", "command": "echo mine"}]}]}}
    file.write_text(json.dumps(theirs), encoding="utf-8")
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,agy")
    assert GROUP in json.loads(file.read_text("utf-8"))
    gone = ih.run(af_bin, "uninstall", cwd=repo.leader, home=repo.home)
    assert gone.returncode == 0, gone.stdout + gone.stderr
    assert json.loads(file.read_text("utf-8")) == theirs
    assert "/.agents/hooks.json" not in ih.exclude_lines(repo.leader)
    alone = sh.setup(af_bin, tmp_path / "alone")
    ih.ok_install(af_bin, alone.leader, alone.home, "--hosts", "claude,agy")
    assert (alone.leader / FILE).is_file()
    gone = ih.run(af_bin, "uninstall", cwd=alone.leader, home=alone.home)
    assert gone.returncode == 0, gone.stdout + gone.stderr
    assert not (alone.leader / FILE).exists() and not (alone.leader / ".agents").exists()
    assert _git(alone.leader, "status", "--porcelain", "--", ".agents").stdout == ""


def test_registered_agy_command_blocks_a_leader_write_as_the_host_runs_it(af_bin: Path, tmp_path: Path):
    """원장 #195 — 유지(matcher는 host 도구 이름의 정확 일치; 무발화는 설치 → 발화로 검증, multi r1 C20) — 설계 §32.x C20 L-D(agy 판): install이 등록한 명령 문자열을 host처럼 `/bin/sh -c`로 실행하면 보호 경로 쓰기에 `deny`, 일반 명령에 `allow`를 낸다. spool 단계는 결속이 필요해 agy에 없다(C20 `degraded`)."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    [block] = _group(repo.leader)["PreToolUse"]
    assert all(re.fullmatch(block["matcher"], name) for name in NAMES)
    ctx = cl.context(repo, run)
    by_name = {shlex.split(h["command"])[2]: h["command"] for h in block["hooks"]}
    assert set(by_name) == {"guard-host-worktree", "guard-protected-branch"}

    def fire(name: str, fixture: str, **values: str) -> dict:
        data = cl.payload(f"agy/{fixture}.json", {**ctx, "CWD": str(run.path), **values})
        result = subprocess.run(["/bin/sh", "-c", by_name[name]], cwd=run.path, env=ih.env(repo.home),
                                input=json.dumps(data).encode(), capture_output=True, timeout=60, check=False)
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    assert fire("guard-host-worktree", "pre_tool_use_write_file", PATH=f"{repo.leader}/README.md")["decision"] == "deny"
    assert fire("guard-host-worktree", "pre_tool_use_run_command", COMMAND="git status") == {"decision": "allow"}
    assert fire("guard-protected-branch", "pre_tool_use_run_command", COMMAND="git status") == {"decision": "allow"}


def test_start_records_agy_as_a_degraded_session_host(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(등급은 표시만, run 허용 불변) — 설계 §8.2 agy 칸·§32.x `start`: agy만 등록한 checkout의 `run.created.host_compat`은 host `agy`·registered·역할 `session` 하나·등급 `degraded`·`last_verified_version: null`이고, 어떤 agy 행도 측정으로 올라가지 않았다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "agy"))
    body, _ = sh.ok_start(rp)
    compat = sh.one(rp, body["run"], "run.created")["host_compat"]
    assert compat["host"] == "agy" and compat["registered"] is True and compat["roles"] == ["session"]
    assert compat["grade"] == "degraded" and compat["last_verified_version"] is None


def test_agy_session_has_no_binding_and_usage_is_unobserved(af_bin: Path, tmp_path: Path):
    """원장 #291·#260 — 유지(binding은 도구 출력의 줄 머리에서만, 미관측 usage는 null이지 0이 아니다) — 설계 §8.2 agy 칸 session id·usage·§16.2: agy는 session id(`conversationId`)는 있으나 결속할 수 없고(worker 1단계 unavailable), host 세션 usage는 transcript가 측정되기 전까지 `unobserved`(토큰·usd 모두 `null`)이다."""
    repo, run = cl.setup(af_bin, tmp_path, "agy")
    ctx = cl.context(repo, run)
    data = cl.payload("agy/post_tool_use.json", {**ctx, "CWD": str(run.path),
                                                 "COMMAND": f"af continue --worktree {run.ws}"})
    assert hc.normalize(af_bin, tmp_path, "agy", data)["session_id"] == cl.SESSION
    assert _out(_hook(repo, "bind-host-worktree", data, run.path)) == {}
    assert cl.live_count(repo, run) == 0
    transcript = tmp_path / "transcript.jsonl"
    transcript.write_text(json.dumps({"usage": {"input_tokens": 9}}) + "\n", encoding="utf-8")
    view = hc.transcript(af_bin, tmp_path, transcript, "2026-12-01T00:00:00Z", "2026-12-02T00:00:00Z", host="agy")
    assert view["usage"]["status"] == "unobserved" and view["usage"]["usd"] is None
    assert view["usage"]["input_tokens"] is None


def test_doctor_says_agy_trust_is_not_read_and_warns_about_codex_skill_copies(af_bin: Path, tmp_path: Path):
    """원장 #295·#44 — 유지(host 진단은 표시만·host 설정 읽기 전용) — 설계 §8.2 agy 칸 skill 사본·§31(Q4)·C22: `doctor`는 agy 등록에 trust 안내 info 행 1개(trust를 읽지 않으므로 trust 미부여와 hook 미발화를 구별하지 못한다)를 내고 쓰기 0이다; Codex가 `.agents/skills` 사본을 둔 checkout에서는 `skill_export_visible_to: agy` 경고만(차단 0)을 더한다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "agy"))
    before = ih.tree_state(rp.tmp)
    result = ih.run(af_bin, "doctor", cwd=rp.leader, home=rp.home)
    assert ih.tree_state(rp.tmp) == before
    checks = json.loads(result.stdout)["doctor"]["checks"]
    trust = [c for c in checks if c["id"] == "host.trust"]
    assert [(c["subject"], c["severity"]) for c in trust] == [("agy", "info")]
    assert "neither reads nor writes agy's trust" in trust[0]["message"]
    assert not [c for c in checks if c["id"] == "host.registration"]
    assert not [c for c in checks if "skill_export_visible_to" in c["message"]]
    both = sh.setup(af_bin, tmp_path / "both", install_args=("--hosts", "codex,agy"))
    (both.leader / ".agents" / "skills").mkdir(parents=True)
    result = ih.run(af_bin, "doctor", cwd=both.leader, home=both.home)
    checks = json.loads(result.stdout)["doctor"]["checks"]
    [warn] = [c for c in checks if "skill_export_visible_to: agy" in c["message"]]
    assert warn["severity"] == "warning"
    installed = ih.ok_install(af_bin, both.leader, both.home, "--hosts", "codex,agy")
    assert "skill_export_visible_to: agy" in installed.stdout and installed.returncode == 0
    assert (both.leader / FILE).is_file()


def test_agy_conformance_row_is_unmeasured_and_degraded(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(측정하지 않은 것은 측정으로 올리지 않는다; 미실행은 미실행) — 설계 §33.15·§8.2 agy 칸: `assets/conformance.json`의 agy 행은 `measured: false`·`last_verified_version: null`·측정 기록 0이고 모든 check의 `lh`가 `unmeasured`이며, 세 신규 check(C22 trust 게이트·C23 sandbox 안 af 쓰기·C24 취소 뒤 후손)가 있고 등급은 session `degraded`·worker·reviewer `unsupported`다; C11은 `none`, C05·C20은 `degraded` 기대다."""
    row = cl.asset()["hosts"]["agy"]
    assert row["measured"] is False and row["last_verified_version"] is None and row["measurements"] == []
    assert set(row["checks"]) == {f"C{i:02d}" for i in range(1, 25)}
    assert {c["lh"] for c in row["checks"].values()} == {"unmeasured"}
    assert row["grades"] == {"session": "degraded", "worker": "unsupported", "reviewer": "unsupported"}
    cat = cl.catalog()["checks"]
    assert [cat[c]["hosts"]["agy"]["expect"] for c in ("C05", "C11", "C20")] == ["degraded", "none", "degraded"]
    assert cat["C11"]["hosts"]["agy"]["ld"] == "not_applicable"
    for cid in ("C22", "C23", "C24"):
        cells = cat[cid]["hosts"]
        assert cells["agy"]["lh"] == "unmeasured"
        assert {h: c["ld"] for h, c in cells.items() if h != "agy"} == {h: "not_applicable" for h in HOST_NAMES
                                                                          if h != "agy"}
    assert cat["C15"]["hosts"]["agy"]["ld"] == cat["C16"]["hosts"]["agy"]["ld"] == "deferred"
    assert cl.derive(row, cl.capabilities(af_bin, tmp_path, "agy"))["grades"] == row["grades"]


def test_agy_completion_path_is_host_independent(af_bin: Path, tmp_path: Path):
    """원장 #326·#102 — 유지(완료는 제어기 verify의 `run.done`뿐, host 종류·hook 유무로 완료·경계 판정이 달라지지 않는다) — 설계 §33.8·AGENTS.md 환경: 같은 run을 `--hosts agy`로 설치한 checkout과 `--hosts none`(generic)으로 설치한 checkout에서 돌리면 둘 다 `done`에 닿고 투영 schema 1이 같다(`tests/test_conformance.py::test_ld_c18_claude_and_generic_runs_reach_done_with_one_projection`이 전 과정을 비교한다); 여기서는 agy 등록이 run 시작·`status`에 영향이 없음만 본다."""
    plain = sh.setup(af_bin, tmp_path / "plain", install_args=("--hosts", "none"))
    agy = sh.setup(af_bin, tmp_path / "agy", install_args=("--hosts", "agy"))
    shapes = []
    for rp in (plain, agy):
        body, _ = sh.ok_start(rp)
        status = sh.af(rp, "status", "--run", body["run"])
        assert status.returncode == 0, status.stderr
        report = json.loads(status.stdout.splitlines()[0])
        shapes.append((report["install"]["hook_integrity"]["state"] if "install" in report else None,
                       sorted(report)))
    assert shapes[0][1] == shapes[1][1]
    assert shapes[1][0] in (None, "ok")


def test_supported_hosts_share_uniform_diagnostics_and_parity_contract(af_bin: Path, tmp_path: Path):
    """원장 #181·#203·#295 — 유지(단일 루프 호스트 동등성 계약: Claude·Codex·agy는 공통 진단·사전 차단·capability·conformance 표면을 공유한다) — 설계 §8.2 호스트 동등성·온보딩 계약(v2.10.36)·§37.4: 지원 기준선 세 호스트(`claude`, `codex`, `agy`) 전부를 한 루프로 순회해 (1) 잘못된 JSON hook 입력의 fail-open 및 §37 `hook_error/invalid_payload_json` 기록과 `runtime.host_kind == host`, (2) PreToolUse 파괴 명령 차단(`guard_host_worktree_blocked`, `outcome: Block`, `exit_code`, `runtime.host_kind == host`)과 `host_session_id` 비노출, (3) `af status` run 행 `hook_diagnostics` 스키마 동일성 및 `af status --diagnostics` 읽기 전용성, (4) `af host capabilities`·`assets/conformance.json` C01–C24 일관성을 동등 검증한다."""
    import time

    matrix = (
        ("claude", "claude/pre_tool_use_bash.json", b"", 2),
        ("codex", "codex/pre_tool_use_bash.json", b"", 2),
        ("agy", "agy/pre_tool_use_run_command.json", b'{"decision":"allow"}\n', 0),
    )
    row_keys: list[list[str]] = []
    for host, fixture, expected_fallback, expected_block_rc in matrix:
        rp = sh.setup(af_bin, tmp_path / host, install_args=("--hosts", host))
        body, _ = sh.ok_start(rp)
        run = body["run"]

        caps = hc.capabilities(af_bin, tmp_path, host)
        assert caps["roles"]["session"]["available"] is True, host
        assert caps["registration"], host
        assert "pre_tool" in caps["events"]["registered"], host
        assert set(cl.asset()["hosts"][host]["checks"]) == {f"C{i:02d}" for i in range(1, 25)}, host

        bad = subprocess.run(
            [str(rp.binary), "hook", "guard-host-worktree", "--host", host],
            cwd=rp.leader,
            env=ih.env(rp.home),
            input=b"{not json",
            capture_output=True,
            timeout=60,
            check=False,
        )
        assert (bad.returncode, bad.stdout) == (0, expected_fallback), (host, bad.stderr)

        payload = cl.payload(
            fixture,
            {
                "SESSION": SESSION,
                "HOME": str(rp.home),
                "CWD": str(rp.leader),
                "COMMAND": f"rm -rf {rp.leader}",
                "PATH": f"{rp.leader}/README.md",
            },
        )
        blocked = subprocess.run(
            [str(rp.binary), "hook", "guard-host-worktree", "--host", host],
            cwd=rp.leader,
            env=ih.env(rp.home),
            input=json.dumps(payload).encode(),
            capture_output=True,
            timeout=60,
            check=False,
        )
        assert blocked.returncode == expected_block_rc, (host, blocked.stdout, blocked.stderr)

        deadline = time.monotonic() + 20
        err_events = []
        block_events = []
        shown = None
        while time.monotonic() < deadline and (not err_events or not block_events):
            diag_res = sh.af(rp, "status", "--diagnostics", "--run", run)
            assert diag_res.returncode == 0, diag_res.stderr
            shown = json.loads(diag_res.stdout)["diagnostics"]
            listed = [e for s in shown["streams"] for e in s["listed"]]
            err_events = [
                e
                for e in listed
                if e["verdict_category"] == "hook_error" and e["reason_code"] == "invalid_payload_json"
            ]
            block_events = [e for e in listed if e["reason_code"] == "guard_host_worktree_blocked"]
            if not err_events or not block_events:
                time.sleep(0.15)
        assert err_events and block_events, (host, shown)
        assert err_events[-1]["outcome"] == "Allow" and err_events[-1]["exit_code"] == 0, (host, err_events[-1])
        assert (
            block_events[-1]["outcome"] == "Block" and block_events[-1]["exit_code"] == expected_block_rc
        ), (host, block_events[-1])
        assert SESSION not in json.dumps(shown), host

        diag_root = rp.common / "agent-flow" / "diagnostics"
        raw_events = [
            json.loads(line)
            for path in diag_root.rglob("*.jsonl")
            for line in path.read_text("utf-8").splitlines()
            if line.strip()
        ]
        for reason in ("invalid_payload_json", "guard_host_worktree_blocked"):
            matched = [e for e in raw_events if e.get("reason_code") == reason]
            assert matched and matched[-1]["runtime"]["host_kind"] == host, (host, reason, matched)

        before_store = ih.tree_state(diag_root)
        status_res = sh.af(rp, "status", "--run", run)
        assert status_res.returncode == 0, status_res.stderr
        run_row = {r["run"]: r for r in sh.report(status_res)["runs"]}[run]
        row_keys.append(sorted(run_row["hook_diagnostics"]))
        assert sh.af(rp, "status", "--diagnostics", "--run", run).returncode == 0
        assert ih.tree_state(diag_root) == before_store, host

    assert row_keys[0] == row_keys[1] == row_keys[2]
