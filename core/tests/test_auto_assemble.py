"""`/agent-flow` auto-assembly, first stage (proposal ``docs/design/proposals/auto-assemble.md`` §3): the user only
says what they want; the skill's C0 procedure assembles spec → stack → flow choice → ``af start``.

Here the test code plays the *fake agent* that follows SKILL C0 — no model is called. For each request it does what
the skill says and nothing more:

    1. read the flows with ``af composition list --routing --brief`` (one tab-separated line per table entry) and pick
       one by ``use_when``;
    2. write ``.agent-flow/spec.md`` in the leader checkout (the install keeps it trackable on purpose, so the leader
       shows exactly that one path as dirty);
    3. ``af start --flow <id>@<v> --reason "<why>" --spec .agent-flow/spec.md`` — the controller builds the route
       record itself (``{schema 1, choice, considered [], reason, supersedes null}``); no ``--profile``, ``--managed``
       or ``--model``;
    4. on a refusal, read the machine-readable keys and do what they say, with no per-code knowledge: an ``ask`` →
       every choice put at once (here answered with its ``recommended``), then the commands of ``then`` run in order as
       argv lists (no shell), each ``{"answer_of": key}`` element replaced by that answer (an answer ``stop`` runs
       nothing); a ``retry`` argv list → run it. (A leader whose only dirt is the spec just written starts: ``start`` itself
       exempts the one fixed path ``.agent-flow/spec.md`` from its dirty check; the ledger gets no new field — the
       exemption is derived from ``leader.observed`` and ``spec.baselined``.)

The scenarios drive the real binary like ``test_router.py`` and read only its report, the ledger and what a refused
start leaves on disk.
"""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
from pathlib import Path

import pytest
import yaml

import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n", "src/lib.py": "ANSWER = 42\n"}
NEXT_ROOT = {"package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}
SPEC_PATH = ".agent-flow/spec.md"
ROUTING = Path(__file__).resolve().parent.parent / "assets" / "compositions" / "routing.yaml"
TEAM_PIN = "schema: 1\ncomposition: {id: core-stage1, version: 1}\n"
CUSTOM_PIN = ("schema: 1\ncomposition: {path: .agent-flow/compositions/ours.yaml, blob_digest: " + "a" * 64 + "}\n")
REASON = "a reproducible login defect; a failing test can be written before the fix"


# --- the fake agent ---------------------------------------------------------------------------------

SECRET = "ghp_" + "a1B2c3D4e5" * 4


def _agent_writes_spec(rp) -> None:
    """C0: the confirmed spec, in the leader checkout."""
    sh.write(rp.leader / SPEC_PATH, sh.SPEC)


def _flow_args(flow: str, reason: str = REASON) -> tuple[str, ...]:
    return ("--flow", flow, "--reason", reason, "--spec", SPEC_PATH)


def _agent_starts(rp, flow: str, reason: str = REASON) -> subprocess.CompletedProcess[str]:
    """C0 step: the one start command of the skill (never `--profile`, `--managed` or `--model`)."""
    return sh.af(rp, "start", *_flow_args(flow, reason))


def _run_argv(rp, argv: list[str]) -> subprocess.CompletedProcess[str]:
    """Run a guidance argv list (`retry`, or `then` after substitution) with the installed af: no shell."""
    assert argv[:1] == ["af"] and all(isinstance(a, str) for a in argv), argv
    return sh.af(rp, *argv[1:])


def _answer(ask: dict, answers: dict[str, str] | None = None, *, strict: bool = True) -> list[list[str]] | None:
    """The agent's step on an `ask`: every choice is put at once (here answered with its `recommended`, or with
    `answers`); the commands of `then` come back with each `{"answer_of": key}` element replaced by that answer, one
    element each; an answer `stop` runs nothing (None)."""
    choices = {c["key"]: c for c in ask["choices"]}
    assert isinstance(ask["question"], str) and "\n" not in ask["question"] and choices, ask
    given = {k: (answers or {}).get(k, c["recommended"]) for k, c in choices.items()}
    for key, c in choices.items():
        assert (not strict or given[key] in c["options"]) and c["recommended"] in c["options"], (key, c)
    if "stop" in given.values():
        return None
    assert ask["then"] and all(isinstance(cmd, list) for cmd in ask["then"]), ask
    return [[given[a["answer_of"]] if isinstance(a, dict) else a for a in command] for command in ask["then"]]


def _run_commands(rp, commands: list[list[str]]) -> subprocess.CompletedProcess[str]:
    """`then`, in order, each as one argv list with the installed af; stops at the first command that fails."""
    result = None
    for command in commands:
        result = _run_argv(rp, command)
        if result.returncode != 0:
            break
    assert result is not None
    return result


def _refusal(result: subprocess.CompletedProcess[str], code: str) -> dict:
    """A refused start: rc 2, the expected stable code, the one-line JSON report."""
    body = sh.refused(result)
    assert body["refused"] == code, body
    return body


def _no_residue(rp, before: dict) -> None:
    assert sh.residue(rp) == before


def _assert_unregistered(rp) -> None:
    runtime = rp.common / "agent-flow"
    assert not (runtime / "project.json").exists()
    assert not (runtime / "control.jsonl").exists()
    assert not (sh.state_root(rp) / "control.jsonl").exists()


def _stack_pins(rp, run: str) -> list[dict]:
    return sh.one(rp, run, "bundle.pinned")["profile"]["stacks"]


def _stack_pin(rp, run: str) -> dict:
    [stack] = _stack_pins(rp, run)
    return stack


def _routing_entries(rp) -> list[dict]:
    listed = sh.af(rp, "composition", "list", "--routing")
    assert listed.returncode == 0, listed.stdout + listed.stderr
    return yaml.safe_load(listed.stdout)["entries"]


# --- 1. a defect: "로그인 버그 고쳐줘" ----------------------------------------------------------------------

def test_a_bug_request_assembles_into_a_bugfix_run_with_the_stack_pinned_by_detection(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3·§3.5 1·§3.6 D8: 사용자가 "로그인 버그 고쳐줘"만 말하면 가짜 에이전트가 spec을 leader
    checkout `.agent-flow/spec.md`에 쓰고 `--profile`·`--managed`·`--model` 없이 `af start --flow bugfix@1 --reason … --spec …`를
    부른다 → 첫 start가 rc 0(spec 하나만 더러운 leader는 `--spec` 경로를 더러움 검사에서 면제한다), 원장에 제어기가 만든
    `route.recorded`(choice `bugfix@1`, considered [], 에이전트의 사유, supersedes null), bundle graph `selected_by: agent`, stack은
    탐지가 pin(`selected_by: auto`, profile python, root `.`)이고 `spec.baselined`에 새 필드가 없다(원장 스키마 불변 — 면제는 `test_the_exemption_is_derived_from_existing_records`가 도출한다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    assert rp.git("status", "--porcelain", "--untracked-files=all") == f"?? {SPEC_PATH}"
    result = _agent_starts(rp, "bugfix@1")
    assert result.returncode == 0, result.stdout + result.stderr
    body = sh.report(result)
    assert body["composition"] == {"id": "bugfix", "version": 1, "selected_by": "agent"}, body
    run = body["run"]
    route = sh.one(rp, run, "route.recorded")
    assert route == {"schema": 1, "choice": "bugfix@1", "considered": [], "reason": REASON, "supersedes": None}, route
    graph = sh.one(rp, run, "bundle.pinned")["graph"]
    assert (graph["id"], graph["version"], graph["selected_by"]) == ("bugfix", 1, "agent")
    stack = _stack_pin(rp, run)
    assert (stack["profile"], stack["root"], stack["selected_by"]) == ("python", ".", "auto"), stack
    assert "leader_dirty_exempt" not in sh.one(rp, run, "spec.baselined")


def test_the_spec_exemption_is_one_lexical_path_and_nothing_else(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 D8(A): 더러운 경로가 정확히 하나이고 그것이 C0 고정 경로 `.agent-flow/spec.md`이며 `--spec`이
    어휘상 그 경로로 풀릴 때만 면제한다(cwd 기준 `.`·`..` 처리, canonicalize 없음). (a) 절대 경로와 `./x/../.agent-flow/spec.md`는
    면제되어 시작된다. (b) spec과 다른 더러운 파일이 함께 있으면 `dirty_leader`(`retry`·`ask` 없음). (c) 깨끗한 커밋된 spec을 가리키는
    미추적 symlink `alias`만 더러울 때 `--spec .agent-flow/spec.md`는 면제되지 않는다. (d) `--spec`이 미추적 symlink 자체이고 그것이
    유일한 더러움이어도 면제되지 않는다(경로 구성요소 `lstat`). 거부는 모두 잔류 0이다."""
    for name, spec in (("abs", None), ("dotdot", "./x/../" + SPEC_PATH)):
        rp = sh.setup(af_bin, tmp_path / name, files=PY)
        _agent_writes_spec(rp)
        path = str(rp.leader / SPEC_PATH) if spec is None else spec
        result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", path)
        assert result.returncode == 0, (name, result.stdout + result.stderr)

    # `link/..` is resolved by the words, and the bytes read are the judged file's: an (ignored) symlink under
    # `.agent-flow/` to a directory whose parent holds another spec changes nothing.
    rp = sh.setup(af_bin, tmp_path / "link", files=PY)
    _agent_writes_spec(rp)
    other = tmp_path / "elsewhere"
    sh.write(other / ".agent-flow" / "spec.md", "- S9: someone else's spec (verify: manual)\n")
    (other / "sub").mkdir()
    os.symlink(other / "sub", rp.leader / ".agent-flow" / "x")
    result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", ".agent-flow/x/../spec.md")
    assert result.returncode == 0, result.stdout + result.stderr
    baselined = sh.one(rp, sh.report(result)["run"], "spec.baselined")
    assert [i["spec_id"] for i in baselined["items"]] == ["S1", "S2"], baselined

    rp = sh.setup(af_bin, tmp_path / "other", files=PY)
    _agent_writes_spec(rp)
    sh.write(rp.leader / "notes.txt", "scratch\n")
    before = sh.residue(rp)
    refused = _refusal(_agent_starts(rp, "bugfix@1"), "dirty_leader")
    assert "notes.txt" in refused["message"] and SPEC_PATH in refused["message"], refused
    assert not {"retry", "ask", "next_command"} & set(refused), refused
    _no_residue(rp, before)

    rp = sh.setup(af_bin, tmp_path / "alias", files=PY)
    _agent_writes_spec(rp)
    sh.commit_all(rp, "the confirmed spec")
    os.symlink(SPEC_PATH, rp.leader / "alias")
    before = sh.residue(rp)
    refused = _refusal(_agent_starts(rp, "bugfix@1"), "dirty_leader")
    assert refused["message"].count("alias") >= 1 and not {"retry", "ask"} & set(refused), refused
    _no_residue(rp, before)

    rp = sh.setup(af_bin, tmp_path / "linkspec", files={**PY, "docs/real.md": sh.SPEC})
    os.symlink("docs/real.md", rp.leader / "spec-alias.md")
    before = sh.residue(rp)
    result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", "spec-alias.md")
    refused = _refusal(result, "dirty_leader")
    assert "spec-alias.md" in refused["message"] and not {"retry", "ask"} & set(refused), refused
    _no_residue(rp, before)


def test_committed_c0_spec_uses_lexical_path_in_step_zero_and_plan(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    sh.commit_all(rp, "the confirmed spec")
    assert not (rp.leader / "x").exists()
    result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", "./x/../" + SPEC_PATH)
    assert result.returncode == 0, result.stdout + result.stderr
    baselined = sh.one(rp, sh.report(result)["run"], "spec.baselined")
    assert [item["spec_id"] for item in baselined["items"]] == ["S1", "S2"], baselined
    assert "leader_dirty_exempt" not in baselined


def test_step_zero_rejects_a_symlink_at_the_fixed_c0_path(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path, files={**PY, "docs/real.md": sh.SPEC})
    spec = rp.leader / SPEC_PATH
    spec.parent.mkdir(exist_ok=True)
    spec.symlink_to("../docs/real.md")
    before = sh.residue(rp)
    result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", SPEC_PATH)
    _refusal(result, "spec_invalid")
    _no_residue(rp, before)
    _assert_unregistered(rp)


def test_flow_is_checked_like_a_route_file(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3(`--flow`는 `--composition` + 메모리 route와 같은 경로): `--flow`는 `--composition`·`--route`와
    함께 쓸 수 없고(rc 2 사용법 오류), `--reason` 없이도 쓸 수 없고 그 반대도 같다(잔류 0). `reason`이 512 B를 넘으면 `route_invalid`,
    비밀 모양이면 `secret_shaped`이고 둘 다 잔류 0이다; 표에 없는 id(버전 없는 `bugfix`)는 `route_not_in_table`이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    before = sh.residue(rp)
    for args in (("--composition", "bugfix@1", *_flow_args("bugfix@1")),
                 ("--route", "r.json", *_flow_args("bugfix@1")),
                 ("--flow", "bugfix@1", "--spec", SPEC_PATH),
                 ("--reason", "why", "--spec", SPEC_PATH)):
        result = sh.af(rp, "start", *args)
        assert result.returncode == 2 and "--flow" in result.stderr and not result.stdout, (args, result)
        _no_residue(rp, before)
    assert _refusal(_agent_starts(rp, "bugfix@1", "x" * 513), "route_invalid")["message"]
    _refusal(_agent_starts(rp, "bugfix@1", "token " + SECRET), "secret_shaped")
    _refusal(_agent_starts(rp, "bugfix"), "route_not_in_table")
    _no_residue(rp, before)
    _assert_unregistered(rp)


def test_the_brief_routing_table_is_one_line_per_entry(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3(`composition list --routing --brief`): 표 항목마다 한 줄 `<id>\\t<ends_in>\\t<use_when>`이고
    표 순서 그대로이며 그 밖의 출력이 없고 쓰기가 없다. `--routing`의 출력은 kit 자산 바이트 그대로다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    brief = sh.af(rp, "composition", "list", "--routing", "--brief")
    assert brief.returncode == 0 and brief.stderr == "", brief
    entries = _routing_entries(rp)
    assert brief.stdout.splitlines() == [f"{e['id']}\t{e['ends_in']}\t{e['use_when']}" for e in entries], brief.stdout
    assert brief.stdout.endswith("\n")
    assert sh.af(rp, "composition", "list", "--routing").stdout.encode() == ROUTING.read_bytes()
    _no_residue(rp, before)


# --- 2. a question: figure-out@1 ----------------------------------------------------------------------

def test_a_question_assembles_into_a_figure_out_run_that_ends_in_a_report(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3·§3.5 2: 질문·조사 요청은 `--flow figure-out@1`로 시작되고(rc 0, `route.recorded` choice
    `figure-out@1`, `selected_by: agent`), 라우팅 표에서 그 항목은 `ends_in: report`다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    result = _agent_starts(rp, "figure-out@1", "a question about how sessions expire; the answer is a report")
    assert result.returncode == 0, result.stdout + result.stderr
    run = sh.report(result)["run"]
    assert sh.one(rp, run, "route.recorded")["choice"] == "figure-out@1"
    assert sh.one(rp, run, "bundle.pinned")["graph"]["selected_by"] == "agent"
    [entry] = [e for e in _routing_entries(rp) if e["id"] == "figure-out@1"]
    assert entry["ends_in"] == "report", entry


# --- 3. the team pin wins ----------------------------------------------------------------------------

def test_a_team_pin_between_code_flows_hands_the_agent_the_retry(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3·§3.6 D6·S3: 팀이 `core-stage1@1`로 pin했는데 `--flow bugfix@1`이면(코드↔코드, 둘 다
    `ends_in: pr`) rc 2 `route_conflicts_team_pin`이고 보고에 `team_pin == {label: core-stage1@1, routable: true}`와 `retry`(argv 배열 —
    파싱된 Options에서 재구성: `--flow`는 pin으로, `--reason`·`--spec`은 그대로)가 있고 `next_command`는 없고 잔류 0이다. 에이전트는
    묻지 않고 그 argv를 그대로(셸 없이) 실행해 rc 0을 얻는다(`selected_by: agent`). 값이 `--flow`인 reason도 원문 그대로 남는다. 다른
    옵션(`--profile`·`--model`·`--budget`·`--no-approval`)도 충실히 남는다. `--composition bugfix@1`(route 없음)은
    `composition_conflicts_team_pin`이 같은 `team_pin`을 내지만 `retry`는 없다. 비밀 모양 값(reason, `--model`)이 argv 어디에든
    있으면 `retry`가 없고 비밀이 stdout·stderr에 되풀이되지 않는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, TEAM_PIN)
    _agent_writes_spec(rp)
    reason = "a defect (the team's reproduction test comes first)"
    before = sh.residue(rp)

    body = _refusal(sh.af(rp, "start", *_flow_args("bugfix@1", reason)), "route_conflicts_team_pin")
    assert body["team_pin"] == {"label": "core-stage1@1", "routable": True}, body
    assert "core-stage1@1" in body["message"] and "bugfix@1" in body["message"], body
    assert body["retry"] == ["af", "start", *_flow_args("core-stage1@1", reason)], body
    assert "next_command" not in body and "ask" not in body, body
    _no_residue(rp, before)

    odd = _refusal(sh.af(rp, "start", "--flow", "bugfix@1", "--reason", "--flow", "--spec", SPEC_PATH),
                   "route_conflicts_team_pin")
    assert odd["retry"] == ["af", "start", "--flow", "core-stage1@1", "--reason", "--flow", "--spec", SPEC_PATH], odd

    many = _refusal(sh.af(rp, "start", *_flow_args("bugfix@1"), "--profile", "python", "--model",
                          "worker=codex:gpt-6.1-sol", "--budget", "3", "--no-approval"),
                    "route_conflicts_team_pin")
    assert many["retry"] == ["af", "start", *_flow_args("core-stage1@1"), "--profile", "python", "--model",
                             "worker=codex:gpt-6.1-sol", "--budget", "3", "--no-approval"], many

    plain = _refusal(sh.af(rp, "start", "--spec", SPEC_PATH, "--composition", "bugfix@1"),
                     "composition_conflicts_team_pin")
    assert plain["team_pin"] == {"label": "core-stage1@1", "routable": True}, plain
    assert not {"retry", "ask", "next_command"} & set(plain), plain

    for args in (_flow_args("bugfix@1", "token " + SECRET),
                 (*_flow_args("bugfix@1"), "--model", "worker=codex:" + SECRET)):
        leaky = sh.af(rp, "start", *args)
        refused = _refusal(leaky, "route_conflicts_team_pin")
        assert not {"retry", "ask"} & set(refused), refused
        assert SECRET not in leaky.stdout + leaky.stderr
    _no_residue(rp, before)
    _assert_unregistered(rp)

    result = _run_argv(rp, body["retry"])
    assert result.returncode == 0, result.stdout + result.stderr
    run = sh.report(result)["run"]
    assert sh.one(rp, run, "route.recorded")["choice"] == "core-stage1@1"
    assert sh.one(rp, run, "route.recorded")["reason"] == reason
    assert sh.one(rp, run, "bundle.pinned")["graph"]["selected_by"] == "agent"


def test_the_odd_reason_survives_the_retry_and_is_recorded_as_given(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 S3: `--reason --flow`처럼 값이 플래그 모양이어도 `retry`로 실행하면 그 값 그대로
    `route.recorded.reason`에 남는다(원문 argv가 아니라 파싱된 Options에서 재구성한다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, TEAM_PIN)
    _agent_writes_spec(rp)
    body = _refusal(sh.af(rp, "start", "--flow", "bugfix@1", "--reason", "--flow", "--spec", SPEC_PATH),
                    "route_conflicts_team_pin")
    result = _run_argv(rp, body["retry"])
    assert result.returncode == 0, result.stdout + result.stderr
    assert sh.one(rp, sh.report(result)["run"], "route.recorded")["reason"] == "--flow"


def test_a_team_pin_between_a_code_flow_and_a_report_flow_is_a_question(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 D6(report↔code는 성질 P 밖이라 결과 종류가 바뀐다): 팀이 `core-stage1@1`(code)로
    pin했는데 `--flow figure-out@1`(report)이면 `retry`는 없고 `ask`가 있다 — choice 하나(`options` = `[<pin label>, "stop"]`, `recommended`
    = `"stop"`), `then` = 명령 목록 하나 — pin으로 바꾼 같은 start(argv, 원소 `{"answer_of": "c1"}`가 flow 값; 원래 flow의 start는 없다). 에이전트가 pin을 고르면 `then`을 그대로 실행해 rc 0이고,
    기본 답(`stop`)이면 아무것도 실행하지 않는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, TEAM_PIN)
    _agent_writes_spec(rp)
    before = sh.residue(rp)
    body = _refusal(_agent_starts(rp, "figure-out@1", "a question about sessions"), "route_conflicts_team_pin")
    assert body["team_pin"] == {"label": "core-stage1@1", "routable": True} and "retry" not in body, body
    ask = body["ask"]
    assert set(ask) == {"question", "choices", "then"}, ask
    assert ask["choices"] == [{"key": "c1", "label": "flow", "options": ["core-stage1@1", "stop"],
                               "recommended": "stop"}], ask
    assert ask["then"] == [["af", "start", "--flow", {"answer_of": "c1"}, "--reason", "a question about sessions",
                            "--spec", SPEC_PATH]], ask
    assert "figure-out@1" not in ask["then"][0], "the original flow start is not part of `then`"
    assert _answer(ask) is None
    _no_residue(rp, before)
    commands = _answer(ask, {"c1": "core-stage1@1"})
    assert commands == [["af", "start", "--flow", "core-stage1@1", "--reason", "a question about sessions", "--spec",
                         SPEC_PATH]]
    result = _run_commands(rp, commands)
    assert result.returncode == 0, result.stdout + result.stderr
    assert sh.one(rp, sh.report(result)["run"], "route.recorded")["choice"] == "core-stage1@1"

    # A secret-shaped value anywhere in `then` leaves the whole `ask` out.
    rp = sh.setup(af_bin, tmp_path / "leaky", files=PY)
    sh.team(rp, TEAM_PIN)
    _agent_writes_spec(rp)
    leaky = sh.af(rp, "start", *_flow_args("figure-out@1", "token " + SECRET))
    refused = _refusal(leaky, "route_conflicts_team_pin")
    assert not {"retry", "ask"} & set(refused) and SECRET not in leaky.stdout + leaky.stderr, refused
    _assert_unregistered(rp)


def test_a_path_pinned_team_graph_is_reported_as_not_routable(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3(`label`은 `routing::pin_label`과 같다, `routable`은 라우팅 표의 id일 때만 참): 팀이
    `{path, blob_digest}`로 그래프를 pin하면 `team_pin == {label: "the graph at <path>", routable: false}`이다 — `--flow` 경로와
    `--composition` 경로 모두, 둘 다 `retry`·`ask` 없음(이 pin은 흐름 id가 아니다). 잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, CUSTOM_PIN)
    _agent_writes_spec(rp)
    expected = {"label": "the graph at .agent-flow/compositions/ours.yaml", "routable": False}
    before = sh.residue(rp)
    routed = _refusal(sh.af(rp, "start", *_flow_args("bugfix@1")), "route_conflicts_team_pin")
    assert routed["team_pin"] == expected and not {"retry", "ask"} & set(routed), routed
    plain = _refusal(sh.af(rp, "start", "--spec", SPEC_PATH, "--composition", "bugfix@1"),
                     "composition_conflicts_team_pin")
    assert plain["team_pin"] == expected and not {"retry", "ask"} & set(plain), plain
    _no_residue(rp, before)


# --- 4. ambiguous stacks -------------------------------------------------------------------------------

def _ambiguous_flow(rp, answers: dict[str, str] | None = None) -> tuple[dict, subprocess.CompletedProcess[str]]:
    """The skill's step for an `ambiguous_stacks` refusal: the `ask`, then its `then` commands in order (the
    confirmation and the original start — nothing is run after them). Returns the refusal and the last result."""
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    commands = _answer(body["ask"], answers)
    assert [c[:2] for c in commands] == [["af", "stack"], ["af", "start"]], commands
    result = _run_commands(rp, commands)
    return body, result


def test_an_ambiguous_stack_hands_the_agent_the_question_and_the_command(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3·§3.4 K2·§3.6 B3·S2·§3.5 4: 같은 루트에 두 profile 신호(python + nextjs)가 있으면 rc 2
    `ambiguous_stacks`이고 보고의 `select_options`는 모호한 후보마다 하나인 `<profile>:<root>`(후보 순서)이며 `candidates`도 그대로 있고
    잔류 0이다. `ask`는 `{question, choices, then}` — 모호 루트마다 choice 하나(`key` c1, `label` = 루트, `options` = 그 루트의 후보,
    `recommended` = 그 루트 안에서 신호 최다·동수면 앞)이고 `then`은 명령 목록 `[["af","stack","confirm",
    "--from-detect","--each-root","--select",{"answer_of":"c1"}], <원래 start argv>]`다. 에이전트는 recommended로 치환해 목록을 한 번
    차례로 실행하면 rc 0이고(질문 재발 없음) 그 profile이 pin된다(`selected_by: staging`)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **NEXT_ROOT})
    _agent_writes_spec(rp)
    before = sh.residue(rp)
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    ambiguous = [c for c in body["candidates"] if c["confidence"] == "ambiguous" and c["profile"]]
    options = [f"{c['profile']}:{c['root']}" for c in ambiguous]
    assert len(ambiguous) == 2 and body["select_options"] == options, body
    assert {o.split(":")[0] for o in options} == {"python", "nextjs"}, body
    most = max(ambiguous, key=lambda c: len(c["signals"]))  # max keeps the first of equals
    ask = body["ask"]
    assert set(ask) == {"question", "choices", "then"} and "next_command" not in body, ask
    assert ask["choices"] == [{"key": "c1", "label": ".", "options": options,
                               "recommended": f"{most['profile']}:{most['root']}"}], ask
    assert ask["then"] == [["af", "stack", "confirm", "--from-detect", "--each-root", "--select", {"answer_of": "c1"}],
                           ["af", "start", *_flow_args("bugfix@1")]], ask
    _no_residue(rp, before)

    _, result = _ambiguous_flow(rp)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "ask" not in json.loads(result.stdout.splitlines()[0]), "the list is run once; no question comes back"
    stack = _stack_pin(rp, sh.report(result)["run"])
    profile, root = ask["choices"][0]["recommended"].split(":")
    assert (stack["profile"], stack["root"], stack["selected_by"]) == (profile, root, "staging"), stack


def test_a_confirmed_root_stays_pinned_when_another_root_is_ambiguous(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 B3(`af stack confirm`은 선택 집합 전체로 staging을 바꾼다): 루트 `.`는 python 하나로
    확정(exact)이고 루트 `web`만 모호하면 `ask`에 choice가 하나(label `web`)이고 `then`이 확정 후보의 `--select python:.`를 함께 담는다.
    `then`을 실행한 뒤 같은 start를 다시 부르면 두 스택이 모두 pin된다(확정 스택이 빠지지 않는다)."""
    files = {**PY, "web/pyproject.toml": "[project]\nname = \"w\"\n", "web/package.json": NEXT_ROOT["package.json"],
             "web/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files=files)
    _agent_writes_spec(rp)
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    [choice] = body["ask"]["choices"]
    assert choice["label"] == "web" and sorted(choice["options"]) == ["nextjs:web", "python:web"], choice
    assert body["ask"]["then"][0] == ["af", "stack", "confirm", "--from-detect", "--each-root", "--select", "python:.",
                                      "--select", {"answer_of": "c1"}], body["ask"]
    assert body["select_options"] == ["nextjs:web", "python:web"], body
    result = _run_commands(rp, _answer(body["ask"], {"c1": "python:web"}))
    assert result.returncode == 0, result.stdout + result.stderr
    pins = {(s["profile"], s["root"]) for s in _stack_pins(rp, sh.report(result)["run"])}
    assert pins == {("python", "."), ("python", "web")}, pins


def test_two_ambiguous_roots_are_two_choices_each_recommended_within_its_own_root(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 B3: 모호 루트가 둘이면 choice가 둘(`c1`·`c2`, 루트 순서)이고 각 `recommended`는 자기
    루트 안의 후보다(루트를 가로질러 계산하지 않는다). `then`의 `answer_of` c1·c2를 각각 채워 목록을 실행하면 두 루트
    모두 pin된다."""
    two = lambda root: {f"{root}/pyproject.toml": "[project]\nname = \"p\"\n",  # noqa: E731
                        f"{root}/package.json": NEXT_ROOT["package.json"], f"{root}/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files={"README.md": "x\n", **two("a"), **two("b")})
    _agent_writes_spec(rp)
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    choices = body["ask"]["choices"]
    assert [(c["key"], c["label"]) for c in choices] == [("c1", "a"), ("c2", "b")], choices
    for c in choices:
        assert c["recommended"] in c["options"] and all(o.endswith(f":{c['label']}") for o in c["options"]), c
    assert body["ask"]["then"][0] == ["af", "stack", "confirm", "--from-detect", "--each-root", "--select",
                                      {"answer_of": "c1"}, "--select", {"answer_of": "c2"}], body["ask"]
    _, result = _ambiguous_flow(rp, {"c1": "python:a", "c2": "python:b"})
    assert result.returncode == 0, result.stdout + result.stderr
    pins = {(s["profile"], s["root"]) for s in _stack_pins(rp, sh.report(result)["run"])}
    assert pins == {("python", "a"), ("python", "b")}, pins


def test_a_root_name_with_a_space_stays_one_argv_element(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 S2(`then`·`retry`는 argv 배열, 치환은 원소 단위): 루트 디렉터리 이름에 공백이 있어도
    (`my web`) `answer_of` c1은 `python:my web` 한 원소로 바뀌고 셸 없이 실행한 `af stack confirm`과 이어지는 start가 성공한다."""
    files = {"README.md": "x\n", "my web/pyproject.toml": "[project]\nname = \"p\"\n",
             "my web/package.json": NEXT_ROOT["package.json"], "my web/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files=files)
    _agent_writes_spec(rp)
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    assert body["ask"]["choices"][0]["label"] == "my web", body["ask"]
    commands = _answer(body["ask"], {"c1": "python:my web"})
    assert commands[0] == ["af", "stack", "confirm", "--from-detect", "--each-root", "--select", "python:my web"], commands
    result = _run_commands(rp, commands)
    assert result.returncode == 0, result.stdout + result.stderr
    assert (_stack_pin(rp, sh.report(result)["run"])["root"]) == "my web"


# --- 5. opt-in flows are never assembled automatically ------------------------------------------------

def test_opt_in_flows_are_never_chosen_automatically(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.3·§3.5 5·D3·§3.6 S1: opt-in 흐름(`parallel@1`·`orchestrate@1`)은 라우팅 표에 없다 —
    `--flow parallel@1`은 rc 2 `route_not_in_table`(잔류 0); `--composition parallel@1`(`--managed` 없음)은 rc 2 `managed_required`
    (잔류 0)다. 사용자가 명시하고 managed 비용 질문에 예라고 한 뒤의 명령 `af start --composition parallel@1 --managed --spec
    .agent-flow/spec.md`는 `managed_required`를 지나 rc 0으로 시작한다(`selected_by: explicit`, route 기록 없음; start는 유료 모델을
    부르지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    before = sh.residue(rp)
    ids = [e["id"] for e in _routing_entries(rp)]
    assert not [i for i in ids if i.split("@")[0] in ("parallel", "orchestrate")], ids
    assert not [line for line in sh.af(rp, "composition", "list", "--routing", "--brief").stdout.splitlines()
                if line.split("@")[0] in ("parallel", "orchestrate")]

    body = _refusal(_agent_starts(rp, "parallel@1"), "route_not_in_table")
    assert "parallel@1" in body["message"], body
    _no_residue(rp, before)

    plain = _refusal(sh.af(rp, "start", "--spec", SPEC_PATH, "--composition", "parallel@1"), "managed_required")
    assert "--managed" in plain["message"], plain
    _no_residue(rp, before)

    approved = sh.af(rp, "start", "--composition", "parallel@1", "--managed", "--spec", SPEC_PATH)
    assert approved.returncode == 0, approved.stdout + approved.stderr
    run = sh.report(approved)["run"]
    assert sh.one(rp, run, "bundle.pinned")["graph"]["selected_by"] == "explicit"
    assert not sh.of_type(rp, run, "route.recorded")


# --- D8: the start's dirty check and the C0 spec ---------------------------------------------------------

def test_a_start_whose_only_dirt_is_its_own_spec_file_needs_no_allow_dirty(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.6 D8(C0 절차와 `start` 더러움 검사의 연결 결함의 수정 가드): 설치가 `.agent-flow/spec.md`를
    추적 가능하게 두는 것은 팀이 명세를 커밋하게 한 의도이고, C0이 쓴 그 파일이 leader의 유일한 미커밋 파일이어도 `af start … --spec
    .agent-flow/spec.md`는 `--allow-dirty` 없이 첫 시도에 rc 0이다. 다른 더러운 파일이 하나라도 있으면 지금처럼 `dirty_leader`다
    (`test_the_spec_exemption_is_one_lexical_path_and_nothing_else`)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    result = sh.af(rp, "start", *_flow_args("bugfix@1"))
    assert result.returncode == 0, result.stdout + result.stderr


# --- r4: what the exemption is, and what it is not --------------------------------------------------------

MAIN_SPEC_BASELINED_KEYS = {"rev", "cause", "from", "artifact_path", "artifact_digest", "items", "assumptions",
                            "decision_sources"}


XY_CANDIDATES = ["??", " M", "M ", "MM", "A ", "AM"]


def test_the_exemption_is_derived_from_existing_records_and_adds_no_ledger_field(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 D·§3.8(원장 스키마 불변): 면제는 새 필드 없이 기존 레코드에서 도출된다 — genesis
    `leader.observed.status_paths == [".agent-flow/spec.md"]`이고, 원장에는 porcelain 코드 `xy`가 없으므로 허용 코드 후보(`??`, ` M`,
    `M `, `MM`, `A `, `AM`)마다 `sha256(canonical({path: xy + ":" + spec.baselined.artifact_digest}))`를 다시 계산하면 정확히 하나가
    `report_digest`와 같고 그것이 미추적 `??`다. 옛 reader(`deny_unknown_fields`)가 새 원장을 읽도록 `spec.baselined`의 키 집합은 main의
    필드 집합의 부분집합이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _agent_writes_spec(rp)
    result = _agent_starts(rp, "bugfix@1")
    assert result.returncode == 0, result.stdout + result.stderr
    run = sh.report(result)["run"]
    observed = sh.one(rp, run, "leader.observed")
    base = sh.one(rp, run, "spec.baselined")
    assert observed["status_paths"] == [SPEC_PATH], observed
    assert base["artifact_digest"] == hashlib.sha256((rp.leader / SPEC_PATH).read_bytes()).hexdigest()
    bound = [xy for xy in XY_CANDIDATES
             if hashlib.sha256(lf.canonical({SPEC_PATH: xy + ":" + base["artifact_digest"]})).hexdigest()
             == observed["report_digest"]]
    assert bound == ["??"], (bound, observed, base)
    assert set(base) <= MAIN_SPEC_BASELINED_KEYS, set(base) - MAIN_SPEC_BASELINED_KEYS
    # The procedure can tell the codes apart: for one digest the six candidates are six different reports.
    assert len({hashlib.sha256(lf.canonical({SPEC_PATH: xy + ":" + base["artifact_digest"]})).hexdigest()
                for xy in XY_CANDIDATES}) == len(XY_CANDIDATES)


@pytest.mark.parametrize("stage", (False, True), ids=("modified", "staged"))
def test_a_tracked_spec_edit_passes_the_dirty_check_and_becomes_the_baseline(af_bin: Path, tmp_path: Path,
                                                                            stage: bool):
    """원장 #162 — 유지(초기 SPEC 무승인 baseline) — 제안 auto-assemble §3.8·설계 §6(개정 2027-01-02, agentflow-desk#5168): 커밋된
    `.agent-flow/spec.md`를 고친(추적 수정 ` M`, 또는 `git add`로 staged `M `) leader는 더러움 검사를 지나고, 새로 만든 int workspace는 커밋된
    옛 spec 대신 명시한 `--spec` 바이트를 rev 1 baseline으로 쓴다. leader의 파일은 그대로다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.write(rp.leader / SPEC_PATH, "- S1: the change works (verify: manual)\n")
    sh.commit_all(rp, "an earlier spec")
    sh.write(rp.leader / SPEC_PATH, sh.SPEC)
    if stage:
        rp.git("add", SPEC_PATH)
    result = sh.af(rp, "start", *_flow_args("bugfix@1"))
    assert result.returncode == 0, result.stdout + result.stderr
    body = sh.report(result)
    assert (sh.ws_of(body) / SPEC_PATH).read_text() == sh.SPEC
    base = sh.one(rp, body["run"], "spec.baselined")
    assert base["artifact_digest"] == hashlib.sha256(sh.SPEC.encode()).hexdigest()
    assert (rp.leader / SPEC_PATH).read_text() == sh.SPEC


def test_an_oversize_spec_is_not_exempt(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.8(면제 쪽 읽기 상한 1 MiB): 유일한 더러움인 `.agent-flow/spec.md`가 1 MiB를 넘으면 면제하지
    않고 `dirty_leader`다(잔류 0). 상한 안쪽의 spec은 시작된다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.write(rp.leader / SPEC_PATH, sh.SPEC + "\n# " + "x" * (1024 * 1024) + "\n")
    before = sh.residue(rp)
    _refusal(sh.af(rp, "start", *_flow_args("bugfix@1")), "dirty_leader")
    _no_residue(rp, before)
    sh.write(rp.leader / SPEC_PATH, sh.SPEC + "\n# " + "x" * 400 + "\n")
    assert sh.af(rp, "start", *_flow_args("bugfix@1")).returncode == 0


def test_two_dirty_paths_that_collapse_in_a_lossy_name_are_two_paths(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 (B): git status의 원시 항목이 둘(`spec\\xff.md`와 `spec\\ufffd.md`)인데 경로를 lossy로 바꾸면 한 키로
    합쳐진다 — `--spec`이 그 유효한 쪽이어도 면제되지 않고 `dirty_leader`다(잔류 0). 원시 항목 수와 비UTF-8 여부는 snapshot의 메모리 사실이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    raw = Path(str(rp.leader)) / os.fsdecode(b"docs/spec\xff.md")
    good = rp.leader / "docs" / "spec\ufffd.md"
    try:
        sh.write(raw, sh.SPEC)
    except OSError:  # pragma: no cover - a filesystem that refuses raw names; the Rust unit test covers the parse
        return
    sh.write(good, sh.SPEC)
    before = sh.residue(rp)
    result = sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", "docs/spec\ufffd.md")
    _refusal(result, "dirty_leader")
    _no_residue(rp, before)


def test_only_the_fixed_c0_spec_path_is_exempt(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 (A): 면제 대상은 C0 고정 경로 `.agent-flow/spec.md` 하나다 — `.agent-flow/` 안의 다른 추적 파일
    (`project-skills/x/SKILL.md`)이나 `README.md`를 고쳐 `--spec`으로 줘도(그것만 더러워도) `dirty_leader`이고 잔류 0이다(추적 SKILL을
    고쳐 `--spec`으로 주면 overlay가 같은 미커밋 바이트를 pin하는 경로를 닫는다)."""
    skill = ".agent-flow/project-skills/x/SKILL.md"
    rp = sh.setup(af_bin, tmp_path, files={**PY, skill: sh.SPEC})
    sh.write(rp.leader / skill, sh.SPEC + "- S3: changed after the commit (verify: manual)\n")
    sh.write(rp.leader / "README.md", sh.SPEC)
    before = sh.residue(rp)
    both = _refusal(sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", skill), "dirty_leader")
    assert skill in both["message"] and "README.md" in both["message"], both
    rp.git("checkout", "--", "README.md")
    only_skill = _refusal(sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", skill),
                          "dirty_leader")
    assert skill in only_skill["message"], only_skill
    rp.git("checkout", "--", skill)
    sh.write(rp.leader / "README.md", sh.SPEC)
    only_readme = _refusal(sh.af(rp, "start", "--flow", "bugfix@1", "--reason", REASON, "--spec", "README.md"),
                           "dirty_leader")
    assert "README.md" in only_readme["message"], only_readme
    _no_residue(rp, before)


# --- r4: the guidance is argv lists, answered by objects --------------------------------------------------

def test_a_reason_that_looks_like_a_placeholder_stays_literal(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 (E)(치환 표지는 문자열이 아니라 객체 원소): reason이 정확히 `{c1}`이어도 `retry`와
    `ask.then`에 그 문자열 그대로 들어가고(표지는 `{"answer_of": "c1"}` 객체), 치환은 객체 원소만 바꾸며, 실행한 run의
    `route.recorded.reason`도 `{c1}` 그대로다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, TEAM_PIN)
    _agent_writes_spec(rp)
    body = _refusal(sh.af(rp, "start", *_flow_args("bugfix@1", "{c1}")), "route_conflicts_team_pin")
    assert body["retry"] == ["af", "start", *_flow_args("core-stage1@1", "{c1}")], body
    result = _run_argv(rp, body["retry"])
    assert result.returncode == 0, result.stdout + result.stderr
    assert sh.one(rp, sh.report(result)["run"], "route.recorded")["reason"] == "{c1}"

    other = sh.setup(af_bin, tmp_path / "ask", files=PY)
    sh.team(other, TEAM_PIN)
    _agent_writes_spec(other)
    asked = _refusal(sh.af(other, "start", *_flow_args("figure-out@1", "{c1}")), "route_conflicts_team_pin")
    [command] = asked["ask"]["then"]
    assert command == ["af", "start", "--flow", {"answer_of": "c1"}, "--reason", "{c1}", "--spec", SPEC_PATH], command
    [filled] = _answer(asked["ask"], {"c1": "core-stage1@1"})
    assert filled == ["af", "start", "--flow", "core-stage1@1", "--reason", "{c1}", "--spec", SPEC_PATH], filled
    done = _run_argv(other, filled)
    assert done.returncode == 0, done.stdout + done.stderr
    assert sh.one(other, sh.report(done)["run"], "route.recorded")["reason"] == "{c1}"


def _two_ambiguous_roots(af_bin: Path, tmp_path: Path):
    two = lambda root: {f"{root}/pyproject.toml": "[project]\nname = \"p\"\n",  # noqa: E731
                        f"{root}/package.json": NEXT_ROOT["package.json"], f"{root}/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files={"README.md": "x\n", **two("a"), **two("b")})
    _agent_writes_spec(rp)
    return rp


def _staging_bytes(rp) -> bytes | None:
    path = rp.common / "agent-flow" / "stacks-staging.json"
    return path.read_bytes() if path.exists() else None


def test_an_answer_for_the_wrong_root_is_refused_by_each_root_and_nothing_is_staged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 (E): `af stack confirm --from-detect --each-root`는 감지된 모든 루트가 정확히 한 번씩 선택돼야
    한다 — 두 모호 루트에서 c1(루트 a)의 답을 루트 b의 후보로 바꾸면 루트 a가 빠지고 b가 두 번이라 rc 2 `selector`이고 staging은 그대로이며,
    `then` 목록은 거기서 멈춰 start가 일어나지 않는다. 루트가 빠진 선택·같은 루트 중복 선택도 같다. `--each-root` 없는 기존 동작은 그대로다."""
    rp = _two_ambiguous_roots(af_bin, tmp_path)
    body = _refusal(_agent_starts(rp, "bugfix@1"), "ambiguous_stacks")
    before_residue, before_staging = sh.residue(rp), _staging_bytes(rp)
    commands = _answer(body["ask"], {"c1": "python:b", "c2": "nextjs:b"}, strict=False)  # a wrong answer, on purpose
    result = _run_commands(rp, commands)
    assert result.returncode == 2 and "selector" in result.stdout, result.stdout + result.stderr
    assert _staging_bytes(rp) == before_staging and sh.residue(rp) == before_residue

    confirm = ["stack", "confirm", "--from-detect", "--each-root"]
    for selects in (["python:a"], ["python:a", "nextjs:a", "python:b"], []):
        words = [w for s_ in selects for w in ("--select", s_)]
        refused = sh.af(rp, *confirm, *words)
        assert refused.returncode == 2 and (selects == [] or "selector" in refused.stdout), (selects, refused)
        assert _staging_bytes(rp) == before_staging, selects
    ok = sh.af(rp, *confirm, "--select", "python:a", "--select", "nextjs:b")
    assert ok.returncode == 0, ok.stdout + ok.stderr
    assert _staging_bytes(rp) != before_staging
    # Without the flag the old behaviour stands: one selected stack is enough.
    plain = sh.af(rp, "stack", "confirm", "--from-detect", "--select", "python:a")
    assert plain.returncode == 0, plain.stdout + plain.stderr


def test_a_secret_shaped_root_name_withholds_the_guidance_and_the_details(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.7 (E): 보고의 어떤 문자열이든(루트 이름이 후보·선택지·질문·메시지에 들어간다) 비밀 모양이면
    `ambiguous_stacks`는 rc 2 그대로이되 `ask`·`select_options`·`candidates`를 빼고 메시지는 "비밀 모양이라 세부를 생략"으로 바뀌며
    비밀은 stdout·stderr 어디에도 없다. 잔류 0."""
    two = {f"{SECRET}/pyproject.toml": "[project]\nname = \"p\"\n", f"{SECRET}/package.json": NEXT_ROOT["package.json"],
           f"{SECRET}/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files={"README.md": "x\n", **two})
    _agent_writes_spec(rp)
    before = sh.residue(rp)
    result = _agent_starts(rp, "bugfix@1")
    body = _refusal(result, "ambiguous_stacks")
    assert not {"ask", "select_options", "candidates"} & set(body), body
    assert "secret-shaped" in body["message"] and "withheld" in body["message"], body
    assert "fix the secret-shaped value in the repository or declaration and start again" in body["message"], body
    assert SECRET not in result.stdout + result.stderr
    _no_residue(rp, before)


def test_confirm_errors_never_echo_a_secret_shaped_value(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble §3.8: `af stack confirm --from-detect`의 모든 오류 보고(메시지·`candidates`·그 밖)는 `start`의 거부와
    같은 재귀 비밀 검사를 거친다 — 비밀 모양 루트 이름이 후보에 있으면(선택자 오류·모호 거부) 세부(candidates)를 빼고 값 없는 생략문
    ("… and confirm again")만 낸다. 비밀 모양 `--select` 값은 거부되고 어디에도 되풀이되지 않는다. staging은 그대로다."""
    two = {f"{SECRET}/pyproject.toml": "[project]\nname = \"p\"\n", f"{SECRET}/package.json": NEXT_ROOT["package.json"],
           f"{SECRET}/package-lock.json": "{}\n"}
    rp = sh.setup(af_bin, tmp_path, files={"README.md": "x\n", **two})
    before = _staging_bytes(rp)
    for args in (("--select", "python:elsewhere"), (), ("--each-root", "--select", "nextjs:nowhere"),
                 ("--select", "python:" + SECRET), ("--select", SECRET)):
        result = sh.af(rp, "stack", "confirm", "--from-detect", *args)
        assert result.returncode != 0, (args, result.stdout)
        assert SECRET not in result.stdout + result.stderr, (args, result.stdout, result.stderr)
        if result.stdout.strip().startswith("{"):
            body = json.loads(result.stdout.splitlines()[0])
            assert "candidates" not in body, (args, body)
            messages = " ".join(e["message"] for e in body["errors"])
            if "withheld" in messages:
                assert "fix the secret-shaped value in the repository or declaration and confirm again" in messages
    assert _staging_bytes(rp) == before


@pytest.mark.parametrize("where", ("team.yaml", "stacks.local.yaml"))
def test_a_secret_shaped_key_in_a_declaration_never_leaves_stack_confirm(af_bin: Path, tmp_path: Path, where: str):
    """원장 해당 없음 — 제안 auto-assemble §3.8·r6(Codex cx-auto4): `af stack confirm`의 오류 출력은 조립된 보고서만이 아니라 모든 반환 경로가
    한 경계에서 비밀 검사를 거친다 — `team.yaml`·`stacks.local.yaml`의 알 수 없는 키가 비밀 모양이면 스키마 오류가 그 키를 그대로 되풀이하던
    경로(`declarations(&h)?`)도 rc != 0이고 비밀은 stdout·stderr 어디에도 없으며 값 없는 생략문("withheld … and confirm again")이 있다.
    비밀이 없는 선언 오류는 그대로다(기존 시험)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    text = f"schema: 1\n{SECRET}: x\n"
    if where == "team.yaml":
        sh.team(rp, text)
    else:
        sh.write(rp.leader / ".agent-flow" / "stacks.local.yaml", text)
    before = _staging_bytes(rp)
    result = sh.af(rp, "stack", "confirm", "--from-detect")
    assert result.returncode != 0, result.stdout + result.stderr
    assert SECRET not in result.stdout + result.stderr, (result.stdout, result.stderr)
    assert "withheld" in result.stdout + result.stderr, (result.stdout, result.stderr)
    assert "fix the secret-shaped value in the repository or declaration and confirm again" in (
        result.stdout + result.stderr)
    assert _staging_bytes(rp) == before


def test_a_successful_confirm_with_a_secret_shaped_checkout_path_is_reported_as_applied(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 auto-assemble r6 후속(리뷰): rc 0 confirm이 비밀 모양 값을 담는 경로는 실제로 있다 — checkout 경로가 비밀 모양이면
    성공 보고의 `source_checkout`이 그것이다(ops의 id·스택 필드는 `secret_op`가 쓰기 전에 거부한다). 이때 경계는 이미 staging이 쓰였는데
    "refused"·rc 2로 거짓 보고하면 안 된다 — rc 0을 유지하고 `details_withheld`, 적용(staged) 사실, ops 개수, `af stack list`로 보라는 안내만
    값 없이 낸다. `--dry-run`이면 previewed이고 staged가 아니다."""
    rp = sh.setup(af_bin, tmp_path / SECRET, files=PY)
    preview = sh.af(rp, "stack", "confirm", "--from-detect", "--dry-run")
    body = json.loads(preview.stdout.splitlines()[0])
    assert preview.returncode == 0 and body["details_withheld"] is True and body["staged"] is False, preview
    assert "previewed" in body["message"] and SECRET not in preview.stdout + preview.stderr
    assert _staging_bytes(rp) is None
    result = sh.af(rp, "stack", "confirm", "--from-detect")
    body = json.loads(result.stdout.splitlines()[0])
    assert result.returncode == 0, result.stdout + result.stderr
    assert body["details_withheld"] is True and body["staged"] is True and body["ops_count"] == 1, body
    assert "applied" in body["message"] and "refused" not in result.stdout
    assert SECRET not in result.stdout + result.stderr
    assert _staging_bytes(rp) is not None, "the confirmation really was staged"
