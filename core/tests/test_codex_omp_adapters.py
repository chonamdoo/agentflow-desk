"""Codex, OMP and Pi adapters and registrations (design §32.x
`feat/1b-codex-omp-adapters`; §8.2; multi r1 U2 (2)–(4), §3.3 rules 1–8).

Codex payloads under ``tests/fixtures/host/conformance/codex/`` were
captured from Codex CLI 0.165.0 against a local Responses stand-in (no model
call). OMP and Pi were not installed: their payloads are the generated
extension's shim contract, and nothing here claims a measurement of them.
Everything is black-box: the installed ``af`` and what it leaves on disk.
"""

from __future__ import annotations

import json
import shlex
import shutil
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import conformance_ld as cl
import host_cli as hc
import install_helpers as ih
import start_helpers as sh

HOSTS = ("codex", "omp", "pi")
FILES = {"claude": ".claude/settings.local.json", "codex": ".codex/hooks.json",
         "omp": ".omp/extensions/agent-flow-hooks.ts", "pi": ".pi/extensions/agent-flow-hooks.ts"}
PATTERNS = {"codex": "/.codex/hooks.json", "omp": "/.omp/extensions/agent-flow-hooks.ts",
            "pi": "/.pi/extensions/agent-flow-hooks.ts"}
CODEX_TRUST_NOTE = "codex: review and trust the agent-flow hooks in Codex (/hooks)"


def _fill(fixture: str, **values: str) -> dict:
    base = {"SESSION": cl.SESSION, "HOME": "/home/u", "CWD": "/repo", "COMMAND": "pytest -q", "STDOUT": "",
            "PATH": "README.md", "SOURCE": "startup"}
    return cl.payload(fixture, {**base, **values})


def _status(repo: bh.Repo) -> dict:
    result = ih.run(repo.binary, "status", cwd=repo.leader, home=repo.home)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout.splitlines()[0])


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, check=False)


# --- normalization (rules 1–8) ----------------------------------------------------------

def test_codex_adapter_normalizes_captured_payloads(af_bin: Path, tmp_path: Path):
    """원장 #196·#326 — 유지(exit code 부재는 0이 아니라 null; host 보고는 라우팅 전용) — 설계 §32.x `feat/1b-codex-omp-adapters` 실측 3: Codex 0.165.0의 셸 도구는 `Bash`이고 PostToolUse는 실패에도 발화하며 exit code를 싣지 않는다(`null`·`none`·`host_reported_success: null`); `tool_response` 문자열에서 접두어 줄만 뽑고, `apply_patch`는 patch 머리줄 경로의 편집이다."""
    pre = hc.normalize(af_bin, tmp_path, "codex", _fill("codex/pre_tool_use_bash.json", COMMAND="ls -la"))
    assert (pre["event"], pre["tool"], pre["command"]) == ("pre_tool", {"class": "command", "name_raw": "Bash"}, "ls -la")
    assert (pre["session_id"], pre["tool_use_id"], pre["cwd"]) == (cl.SESSION, "call_0", "/repo")
    assert pre["permission_mode"] == "bypassPermissions" and pre["transcript_path"].endswith(".jsonl")
    assert pre["unrecognized_payload"] is None and pre["host"] == "codex"

    lifecycle = "noise\nstatus_json: {\"run\": \"r\"}\nnext_command: af continue --worktree int-r\n"
    for stdout in (lifecycle, "1 failed\nExit code 7\n"):
        post = hc.normalize(af_bin, tmp_path, "codex", _fill("codex/post_tool_use.json", STDOUT=stdout))
        assert post["event"] == "post_tool" and post["tool"]["class"] == "command"
        assert (post["exit_code"], post["exit_source"], post["host_reported_success"]) == (None, "none", None)
    assert [line["prefix"] for line in
            hc.normalize(af_bin, tmp_path, "codex", _fill("codex/post_tool_use.json", STDOUT=lifecycle))["output_lines"]] \
        == ["status_json", "next_command"]

    patch = hc.normalize(af_bin, tmp_path, "codex", _fill("codex/pre_tool_use_apply_patch.json", PATH="/repo/x.py"))
    assert (patch["tool"]["class"], patch["command"], patch["paths"]) == ("edit", None, ["/repo/x.py"])

    start = hc.normalize(af_bin, tmp_path, "codex", _fill("codex/session_start.json", SOURCE="resume"))
    assert (start["event"], start["session_source"]) == ("session_start", "resume")
    for name in ("PostCompact", "SessionEnd", "PreModelRequest", "PermissionRequest"):
        other = hc.normalize(af_bin, tmp_path, "codex", {**_fill("codex/session_start.json"), "hook_event_name": name})
        assert other["event"] == "unknown" and other["unrecognized_payload"]["reason"] == "unknown_event", name


@pytest.mark.parametrize("host", ("omp", "pi"))
def test_omp_and_pi_adapters_normalize_shim_payloads(af_bin: Path, tmp_path: Path, host: str):
    """원장 #160 — 변경(running·timeout은 성공이 아니다는 유지; "명시 성공 = exit 0" 표기만 v2 성공 열 `host_reported_success: true`·exit `null`로 — K5·#326) — 설계 §32.x `feat/1b-codex-omp-adapters`: 생성 extension shim payload(미측정 fixture)는 `details.exitCode` 정수만 exit code이고, 끝난 비오류 결과는 host 성공 보고, 실행 중은 `null`, timeout·오류는 `false`다."""
    call = hc.normalize(af_bin, tmp_path, host, _fill(f"{host}/tool_call_bash.json", COMMAND="rm -rf /x"))
    assert (call["event"], call["tool"]["class"], call["command"], call["host"]) == ("pre_tool", "command", "rm -rf /x", host)
    write = hc.normalize(af_bin, tmp_path, host, _fill(f"{host}/tool_call_write.json", PATH="/repo/a.txt"))
    assert (write["tool"]["class"], write["paths"]) == ("write", ["/repo/a.txt"])
    ok = _fill(f"{host}/tool_result.json", STDOUT="status_json: {}\n")
    cases = [
        (ok, (None, "none", True)),
        (_fill(f"{host}/tool_result_exit7.json"), (7, "payload", False)),
        ({**ok, "details": {"async": {"state": "running"}}}, (None, "none", None)),
        ({**ok, "details": {"timedOut": True}}, (None, "none", False)),
        ({**ok, "details": {"exitCode": 0}}, (0, "payload", True)),
    ]
    for payload, want in cases:
        event = hc.normalize(af_bin, tmp_path, host, payload)
        assert (event["exit_code"], event["exit_source"], event["host_reported_success"]) == want, payload["details"]
    assert [l["prefix"] for l in hc.normalize(af_bin, tmp_path, host, ok)["output_lines"]] == ["status_json"]


# --- registration (U2 (2)–(4)) -----------------------------------------------------------

def _managed(leader: Path, file: str) -> list[str]:
    data = json.loads((leader / file).read_text("utf-8"))
    return [h["command"] for blocks in data.get("hooks", {}).values() for b in blocks for h in b.get("hooks", [])]


def test_install_registers_codex_omp_pi_machine_locally_and_untracked(af_bin: Path, tmp_path: Path):
    """원장 #50 — 유지(세 host native discovery 위치, OMP root 주입 금지) — 설계 §32.x `feat/1b-codex-omp-adapters` 등록 배치: `--hosts claude,codex,omp,pi`는 각 host의 기계 로컬 파일만 쓰고 `info/exclude`로 untracked를 보장하며, Codex 명령은 전부 설치 바이너리 + `--host codex`(PostToolUse 하나 — 실패에도 발화), OMP·Pi는 설치 바이너리를 부르는 생성 extension(바이트 digest 기록)이다. 재설치는 바이트를 바꾸지 않는다."""
    repo = sh.setup(af_bin, tmp_path)
    leader = repo.leader
    result = ih.ok_install(af_bin, leader, repo.home, "--hosts", "claude,codex,omp,pi")
    assert CODEX_TRUST_NOTE in result.stdout and "degraded" not in result.stdout
    kit = ih.kit_json(leader)
    assert kit["hooks"] == {"enabled": True, "hosts": ["claude", "codex", "omp", "pi"]}
    assert set(kit["host_registrations"]) == {"claude", "codex", "omp", "pi"}
    binary = str(ih.installed_binary(leader))
    for host, file in FILES.items():
        assert kit["host_registrations"][host]["file"] == file
        assert (leader / file).is_file()
    commands = _managed(leader, FILES["codex"])
    assert len(commands) == 9  # + comment-checker, stop-gate (§32.x feat/1b-hooks-3)
    for command in commands:
        words = shlex.split(command)
        assert words[0] == binary and words[1] == "hook" and words[-2:] == ["--host", "codex"], command
    events = json.loads((leader / FILES["codex"]).read_text())["hooks"]
    assert set(events) == {"PreToolUse", "PostToolUse", "SessionStart", "PreCompact", "Stop"}
    assert events["SessionStart"][0]["matcher"] == "compact|resume"
    for host in ("omp", "pi"):
        text = (leader / FILES[host]).read_text("utf-8")
        assert json.dumps(binary) in text and f'const HOST = "{host}";' in text
        assert kit["host_registrations"][host]["asset_sha256"] == ih.sha256(leader / FILES[host])
    exclude = ih.exclude_lines(leader)
    for pattern in PATTERNS.values():
        assert pattern in exclude
    assert _git(leader, "status", "--porcelain").stdout == ""
    for file in FILES.values():
        assert _git(leader, "check-ignore", "-q", file).returncode == 0, file
    before = {f: (leader / f).read_bytes() for f in FILES.values()}
    ih.ok_install(af_bin, leader, repo.home, "--hosts", "claude,codex,omp,pi")
    assert {f: (leader / f).read_bytes() for f in FILES.values()} == before
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}
    # A Claude-only install never touches the other hosts' places.
    other = sh.setup(af_bin, tmp_path / "default")
    for host in HOSTS:
        assert not (other.leader / FILES[host]).exists()


def test_codex_registration_merge_keeps_user_hooks(af_bin: Path, tmp_path: Path):
    """원장 #42 — 유지(사용자 hook·키 보존, managed 항목만 merge) — 설계 §32.x 등록 배치·U2 (5): `.codex/hooks.json`의 사용자 항목과 다른 키는 그대로 남고, managed 항목은 정확히 한 벌이며, 사용자가 덧붙인 비관리 항목은 integrity 위반이 아니다."""
    repo = sh.setup(af_bin, tmp_path)
    file = repo.leader / FILES["codex"]
    file.parent.mkdir()
    user = {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo mine"}]}]},
            "note": "kept"}
    file.write_text(json.dumps(user), encoding="utf-8")
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "codex")
    data = json.loads(file.read_text())
    assert data["note"] == "kept" and data["hooks"]["PreToolUse"][0] == user["hooks"]["PreToolUse"][0]
    assert sum("echo mine" in c for c in _managed(repo.leader, FILES["codex"])) == 1
    assert len([c for c in _managed(repo.leader, FILES["codex"]) if " hook " in c]) == 9
    once = file.read_bytes()
    ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "codex")
    assert file.read_bytes() == once
    data["hooks"].setdefault("Stop", []).append({"hooks": [{"type": "command", "command": "echo also-mine"}]})
    file.write_text(json.dumps(data), encoding="utf-8")
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}


def test_untrackable_host_registration_degrades_that_host_only(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x 거부·degraded(D-H16 §31 기본값 "degraded + 안내, 차단 없음"): 추적 중인 `.codex/hooks.json`, symlink인 `.omp`, 관리되지 않은 바이트의 Pi extension은 그 host만 등록 0으로 두고 install은 rc 0으로 계속하며 그 파일 바이트를 바꾸지 않는다."""
    repo = sh.setup(af_bin, tmp_path, files={".codex/hooks.json": "{}\n"})
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    (repo.leader / ".omp").symlink_to(elsewhere, target_is_directory=True)
    foreign = repo.leader / FILES["pi"]
    foreign.parent.mkdir(parents=True)
    foreign.write_text("export default function () {}\n", encoding="utf-8")
    result = ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "claude,codex,omp,pi")
    assert "degraded: codex — .codex/hooks.json is tracked by git" in result.stdout
    assert "degraded: omp — .omp is a symlink or not a directory" in result.stdout
    assert "degraded: pi — .pi/extensions/agent-flow-hooks.ts exists and is not the managed extension" in result.stdout
    kit = ih.kit_json(repo.leader)
    assert kit["hooks"]["hosts"] == ["claude"] and set(kit["host_registrations"]) == {"claude"}
    assert (repo.leader / ".codex/hooks.json").read_text() == "{}\n"
    assert foreign.read_text() == "export default function () {}\n"
    assert list(elsewhere.iterdir()) == []


def test_install_never_writes_codex_trust_or_home(af_bin: Path, tmp_path: Path):
    """원장 #44 — 유지(custom hook trust 등록 금지, HOME의 Codex 설정 불변, broad trust·trusted_hash 금지) — 설계 §32.x Codex trust: `--hosts codex` install은 `$HOME`·`$CODEX_HOME` 아래를 쓰지 않고 어떤 파일에도 trust 키를 남기지 않으며, trust는 사용자가 Codex에서 한다고 안내만 한다."""
    repo = sh.setup(af_bin, tmp_path)
    codex_home = repo.home / ".codex"
    codex_home.mkdir()
    (codex_home / "config.toml").write_bytes(b'model = "x"\n')
    before = ih.tree_state(repo.home)
    result = ih.ok_install(af_bin, repo.leader, repo.home, "--hosts", "codex",
                           extra_env={"CODEX_HOME": str(codex_home)})
    assert ih.tree_state(repo.home) == before
    assert CODEX_TRUST_NOTE in result.stdout
    for path in (repo.leader / ".codex").rglob("*"):
        if path.is_file():
            text = path.read_text("utf-8")
            assert "trusted_hash" not in text and "trust_level" not in text


# --- integrity (#295 isomorphism) ------------------------------------------------------

def _tamper(leader: Path, host: str) -> None:
    path = leader / FILES[host]
    if host in ("omp", "pi"):
        path.write_bytes(path.read_bytes() + b"// edited\n")
        return
    data = json.loads(path.read_text())
    for blocks in data["hooks"].values():
        for block in blocks:
            for hook in block["hooks"]:
                if " hook spool-command-run" in hook["command"]:
                    hook["command"] += " --extra"
    path.write_text(json.dumps(data), encoding="utf-8")


@pytest.mark.parametrize("host", ("claude", "codex", "omp", "pi"))
def test_registration_tampering_is_an_integrity_violation_on_every_host(af_bin: Path, tmp_path: Path, host: str):
    """원장 #295·#100·#103 — 유지(세 host 모두 같은 integrity 판정; 기록과 다르면 위반·자동 복구 없음; 복구 명령은 통과) — 설계 §32.x 3 host 등록 integrity 동형: 어느 host든 managed 항목·생성 extension 바이트가 기록과 다르거나 파일이 사라지면 `status`의 `hook_integrity`가 실패이고 그 host의 bind는 결속하지 않으며 `status`는 rc 0으로 계속 돈다."""
    repo, run = cl.setup(af_bin, tmp_path, host)
    assert _status(repo)["install"]["hook_integrity"] == {"state": "ok"}
    _tamper(repo.leader, host)
    integrity = _status(repo)["install"]["hook_integrity"]
    assert integrity["state"] == "failed" and any(FILES[host] in d for d in integrity["detail"]), integrity
    ctx = cl.context(repo, run)
    data = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": f"af continue --worktree {run.ws}",
                                              "CWD": str(run.path), "STDOUT": ctx["LIFECYCLE"] + ctx["RECEIPT_CONTINUE"]})
    cl.run_hook(repo, "bind-host-worktree", host, data, run.path)
    assert cl.live_count(repo, run) == 0
    (repo.leader / FILES[host]).unlink()
    integrity = _status(repo)["install"]["hook_integrity"]
    assert integrity["state"] == "failed" and any(FILES[host] in d for d in integrity["detail"]), integrity
    # The recovery verb still runs (status rc 0 above); repair is `af install` once the run ends.
    assert bh.af(repo, "status").returncode == 0


# --- the generated extension (#471) ------------------------------------------------------

DRIVER = r"""
const [, , target, calls] = process.argv;
const mod = await import(target);
const handlers = {};
const pi = { on(name, fn) { (handlers[name] = handlers[name] || []).push(fn); } };
mod.default(pi);
const out = { handlers: Object.keys(handlers).sort(), results: [] };
for (const [name, event, ctx] of JSON.parse(calls)) {
  const c = { cwd: ctx.cwd, sessionManager: { getSessionId() { return ctx.session; } } };
  out.results.push((await handlers[name][0](event, c)) ?? null);
}
process.stdout.write(JSON.stringify(out));
"""


def _node() -> str | None:
    return shutil.which("node") or next((p for p in ("/opt/node22/bin/node", "/usr/bin/node") if Path(p).exists()), None)


def _drive(node: str, tmp: Path, source: Path, home: Path, calls: list) -> dict:
    target = tmp / f"ext-{len(list(tmp.glob('ext-*.mjs')))}.mjs"
    shutil.copyfile(source, target)
    driver = tmp / "driver.mjs"
    driver.write_text(DRIVER, encoding="utf-8")
    result = subprocess.run([node, str(driver), target.as_uri(), json.dumps(calls)], capture_output=True, text=True,
                            env=ih.env(home), timeout=120, check=False)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


@pytest.mark.parametrize("host", ("omp", "pi"))
def test_omp_extension_is_kit_owned_and_shim_never_replaces_results(af_bin: Path, tmp_path: Path, host: str):
    """원장 #471·#467 — 유지(post hook exit 2를 도구 결과 교체·`isError`로 바꾸지 않는다) / #54·#162 — 유지(context·`before_agent_start` 처리기 없음) — 설계 §32.x OMP·Pi extension 생성: 생성 extension은 `tool_call`·`tool_result`만 잇고, 설치본 `af hook --host <h>`를 직접 불러 결속·spool에 닿으며, 차단은 `{block, reason}`, 결과 쪽 안내는 원래 content 뒤에 덧붙일 뿐 교체·`isError`가 없고, 바이너리를 못 부르면 판단 없음이다."""
    node = _node()
    if node is None:
        pytest.skip("node is not installed (the generated extension is driven by a stand-in host object)")
    repo, run = cl.setup(af_bin, tmp_path, host)
    source = repo.leader / FILES[host]
    leader_file = str(repo.leader / "README.md")
    owner = {"cwd": str(run.path), "session": cl.SESSION}
    other = {"cwd": str(run.path), "session": "sess-other"}

    def result(command: str, text: str, **extra) -> dict:
        return {"type": "tool_result", "toolName": "bash", "input": {"command": command},
                "content": [{"type": "text", "text": text}], "details": {"wallTimeMs": 3}, "isError": False, **extra}

    calls = [
        ["tool_result", result(f"af continue --worktree {run.ws}", bh.lifecycle_stdout(run)), owner],
        ["tool_result", result("pytest -q", "3 passed\n"), owner],
        ["tool_call", {"type": "tool_call", "toolName": "write", "input": {"path": leader_file, "content": "x"}}, owner],
        ["tool_result", result(f"af status --worktree {run.ws} | cat", bh.lifecycle_stdout(run)), other],
    ]
    out = _drive(node, tmp_path, source, repo.home, calls)
    assert out["handlers"] == ["tool_call", "tool_result"]
    bound, spooled, blocked, notice = out["results"]
    assert bound is None and spooled is None
    assert cl.live_count(repo, run) == 1
    # The shim runs bind before spool, so the binding `continue` is the first spooled command.
    records = bh.spool_records(run.path)
    assert [r["argv"][:2] for r in records] == [["af", "continue"], ["pytest", "-q"]]
    assert records[-1]["host"] == host
    assert records[-1]["host_reported_success"] is True and records[-1]["exit_code"] is None
    assert blocked["block"] is True and "[protected_path_literal]" in blocked["reason"]
    assert set(notice) == {"content"}
    assert notice["content"][0] == calls[3][1]["content"][0]
    assert "no binding was recorded" in notice["content"][1]["text"]
    # A shim that cannot run the binary makes no judgement (rule 5).
    broken = tmp_path / "broken.ts"
    broken.write_text(source.read_text().replace(json.dumps(str(ih.installed_binary(repo.leader))),
                                                 json.dumps(str(tmp_path / "missing-af"))), encoding="utf-8")
    assert _drive(node, tmp_path, broken, repo.home, calls[2:3])["results"] == [None]


# --- Codex output channel (measured: post exit 2 replaces the tool output) -------------

def test_codex_post_hooks_never_exit_2(af_bin: Path, tmp_path: Path):
    """원장 #471 — 유지(post hook 안내가 도구 결과를 지우지 않는다; Codex 실측 동형) — 설계 §32.x `decision_out`·실측 4: Codex PostToolUse exit 2는 모델이 받는 도구 출력을 교체하므로 Codex의 bind 실패·tripwire 정지 안내는 exit 0 + `additionalContext`이고, 같은 경우 Claude는 1a 그대로 exit 2 + stderr다."""
    repo, run = cl.setup(af_bin, tmp_path, "codex")
    ctx = cl.context(repo, run)
    wrapped = cl.payload("codex/post_tool_use.json", {**ctx, "COMMAND": f"af status --worktree {run.ws} | cat",
                                                      "CWD": str(run.path), "STDOUT": ctx["LIFECYCLE"]})
    result = cl.run_hook(repo, "bind-host-worktree", "codex", wrapped, run.path)
    assert result.returncode == 0 and result.stderr == ""
    context = json.loads(result.stdout)["hookSpecificOutput"]
    assert context["hookEventName"] == "PostToolUse" and "no binding was recorded" in context["additionalContext"]
    cl.bind_as(repo, run, "codex")
    (repo.leader / "README.md").write_text("changed by someone\n", encoding="utf-8")
    trip = cl.payload("codex/post_tool_use.json", {**ctx, "COMMAND": "echo hi", "CWD": str(run.path), "STDOUT": "hi\n"})
    result = cl.run_hook(repo, "worktree-tripwire", "codex", trip, run.path)
    assert result.returncode == 0 and result.stdout, result.stderr
    assert json.loads(result.stdout)["hookSpecificOutput"]["additionalContext"]

    claude_repo, claude_run = cl.setup(af_bin, tmp_path / "claude", "claude")
    cctx = cl.context(claude_repo, claude_run)
    cwrapped = cl.payload("claude/post_tool_use.json", {**cctx, "COMMAND": f"af status --worktree {claude_run.ws} | cat",
                                                        "CWD": str(claude_run.path), "STDOUT": cctx["LIFECYCLE"]})
    result = cl.run_hook(claude_repo, "bind-host-worktree", "claude", cwrapped, claude_run.path)
    assert result.returncode == 2 and result.stdout == "" and "no binding was recorded" in result.stderr


# --- receipt (#327) -----------------------------------------------------------------------

def test_lifecycle_success_receipt_gates_codex_binding(af_bin: Path, tmp_path: Path):
    """원장 #327 — 유지(exit code 없는 Codex PostToolUse는 lifecycle의 정상 종료 증거 없이 결속하지 않는다; v1 저장 receipt 파일 대신 그 호출의 stdout 줄) — 설계 §32.x receipt: rc 0 lifecycle 출력의 마지막 줄은 `continue_receipt:`(verb·run·exit 0)이고, Codex bind는 그 receipt가 실행한 동사·run과 맞을 때만 결속한다."""
    repo = sh.setup(af_bin, tmp_path, install_args=("--hosts", "codex"))
    body, _ = sh.ok_start(repo)
    run, ws, name = body["run"], sh.ws_of(body), body["ws"]["name"]
    status = sh.af(repo, "status", "--worktree", name, cwd=ws)
    assert status.returncode == 0
    last = status.stdout.rstrip("\n").splitlines()[-1]
    assert last.startswith("continue_receipt: ")
    assert json.loads(last.split(": ", 1)[1]) == {"schema": 1, "verb": "status", "run": run, "exit": 0}

    def bind(command: str, stdout: str) -> subprocess.CompletedProcess[str]:
        data = cl.payload("codex/post_tool_use.json", {"SESSION": cl.SESSION, "HOME": str(repo.home), "CWD": str(ws),
                                                       "COMMAND": command, "STDOUT": stdout})
        return cl.run_hook(repo, "bind-host-worktree", "codex", data, ws)

    command = f"af status --worktree {name}"
    without = status.stdout.replace(last + "\n", "")
    for stdout in (without, status.stdout.replace('"verb":"status"', '"verb":"continue"')):
        refused = bind(command, stdout)
        assert refused.returncode == 0 and "continue_receipt" in refused.stdout
        assert cl.live_count_run(repo, run) == 0
    assert bind(command, status.stdout).returncode == 0
    assert cl.live_count_run(repo, run) == 1


# --- rule 4 attribution (#328) -----------------------------------------------------------

def test_unregistered_host_flag_is_attributed_unknown(af_bin: Path, tmp_path: Path):
    """원장 #328 — 유지(recorder는 등록 host와 일치하는 정확한 `--host`만 관리 hook으로 인정; 다른 host 표시 기록은 어느 host 행에도 세지 않는다) — 설계 §32.x 규칙 4: Claude만 등록한 설치에서 `--host codex|omp|pi` 호출은 `unknown`으로 귀속돼 bind·spool·session hook이 아무것도 기록하지 않고(exit 0·stdout 0·stderr 진단 1줄), 판정기 guard는 그대로 차단한다."""
    repo, run = cl.setup(af_bin, tmp_path, "claude")
    bh.ok_bind(repo, run, cl.SESSION)
    before = (bh.spool_records(run.path), bh.bindings(repo))
    ctx = cl.context(repo, run)
    for host in HOSTS:
        post = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": "pytest -q", "CWD": str(run.path), "STDOUT": "ok\n"})
        for name in ("spool-command-run", "bind-host-worktree", "session-render", "session-compacting",
                     "worktree-tripwire", "comment-checker", "stop-gate"):
            result = cl.run_hook(repo, name, host, post, run.path)
            assert (result.returncode, result.stdout) == (0, ""), (host, name, result.stderr)
            assert "not registered by this installation" in result.stderr, (host, name)
    assert (bh.spool_records(run.path), bh.bindings(repo)) == before
    write = cl.payload("omp/tool_call_write.json", {**ctx, "PATH": str(repo.leader / "README.md"), "CWD": str(run.path)})
    guarded = cl.run_hook(repo, "guard-host-worktree", "omp", write, run.path)
    assert guarded.returncode == 2 and "[protected_path_literal]" in guarded.stderr


# --- usage (G-P11) ------------------------------------------------------------------------

def test_codex_transcript_usage_and_unobserved_omp_pi(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(host 세션 usage는 transcript 관측, 미관측은 null이지 0이 아니다) — 설계 §32.x usage(G-P11): Codex rollout의 `token_usage_record`를 응답 id로 중복 제거해 합하고(cached는 `cache_read`로 분리), 가격표에 없는 모델은 `usd: null`; OMP·Pi는 transcript 모양이 캡처되지 않아 `unobserved`다."""
    rollout = Path(__file__).parent / "fixtures" / "host" / "codex_rollout.jsonl"
    view = hc.transcript(af_bin, tmp_path, rollout, "2026-10-29T20:41:00Z", "2026-10-29T20:42:00Z", host="codex")
    usage = view["usage"]
    assert usage["status"] == "observed_from_transcript" and usage["messages"] == 2
    assert (usage["input_tokens"], usage["cache_read_input_tokens"], usage["cache_creation_input_tokens"],
            usage["output_tokens"]) == (16, 4, 0, 10)
    assert usage["model_observed"] == "mock-model" and usage["usd"] is None
    outside = hc.transcript(af_bin, tmp_path, rollout, "2026-10-29T21:00:00Z", "2026-10-29T22:00:00Z", host="codex")
    assert outside["usage"]["status"] == "unobserved" and outside["usage"]["input_tokens"] is None
    for host in ("omp", "pi"):
        other = hc.transcript(af_bin, tmp_path, rollout, "2026-10-29T20:41:00Z", "2026-10-29T20:42:00Z", host=host)
        assert other["usage"]["status"] == "unobserved" and other["usage"]["usd"] is None


def test_codex_session_marker_makes_the_caller_an_agent(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x 세션 marker·`start` `host_compat.host`: Codex 도구 env의 `CODEX_THREAD_ID`(실측)는 host 세션 관측이고, 등록된 host면 `host_compat.host`가 그 host다(등록 안 됐으면 등록 host 중 첫째)."""
    repo = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex"))
    body, _ = sh.ok_start(repo, extra_env={"CODEX_THREAD_ID": "thread-1"})
    compat = sh.one(repo, body["run"], "run.created")["host_compat"]
    assert (compat["host"], compat["observed"], compat["registered"]) == ("codex", "codex", True)
    only = sh.setup(af_bin, tmp_path / "claude-only")
    body, _ = sh.ok_start(only, extra_env={"CODEX_THREAD_ID": "thread-1"})
    compat = sh.one(only, body["run"], "run.created")["host_compat"]
    assert (compat["host"], compat["observed"]) == ("claude", "codex")
