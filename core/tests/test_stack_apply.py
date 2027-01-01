"""The stack application layer (design §32.x `feat/1b-stack-apply`, §6 `stack apply`; R15 r1 K-P7·§2.6·§4.3).

`af stack apply [--drop <seq>] [--dry-run]` is install grade: the leader
checkout only, never with an active run, never for a CI principal, under the
install lease. `apply` moves the staged stack entries (in `seq` order) into
`team.yaml.stacks[]` / `stacks.local.yaml` with line-level, byte-preserving
edits (or refuses), checks that the next `start` pins exactly what the
staging declared, consumes the staging and journals the transaction.
`--drop` removes one staged entry without applying it. An ambiguous
`af stack confirm --from-detect` without `--select` asks on a terminal (the
picker) and refuses deterministically everywhere else.

The guards drive the installed binary of a fixture repository and read only
what it leaves on disk; nothing imports the implementation.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import re
import select
import subprocess
import time
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import start_helpers as sh

HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
SVC = {"services/api/pyproject.toml": "[project]\nname = \"svc\"\n"}
NEXT_ROOT = {"package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}


def _stack(rp: bh.Repo, *args: str, cwd: Path | None = None, env: dict | None = None):
    return sh.af(rp, "stack", *args, cwd=cwd, extra_env=HOST if env is None else env)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def _staging(rp: bh.Repo) -> list[dict]:
    path = rp.common / "agent-flow" / "stacks-staging.json"
    return json.loads(path.read_text("utf-8"))["entries"] if path.exists() else []


def _journal(rp: bh.Repo) -> list[dict]:
    path = rp.common / "agent-flow" / "stacks.journal.jsonl"
    return [json.loads(line) for line in path.read_text("utf-8").splitlines()] if path.exists() else []


def _team(rp: bh.Repo) -> Path:
    return rp.leader / ".agent-flow" / "team.yaml"


def _local(rp: bh.Repo) -> Path:
    return rp.leader / ".agent-flow" / "stacks.local.yaml"


def _everything(rp: bh.Repo) -> dict:
    """The leader (with its git dir) and HOME — what a refused verb must leave as it was."""
    return ih.tree_state(rp.tmp, skip=("toolbin",))


def _pin(rp: bh.Repo, run: str) -> dict:
    return sh.one(rp, run, "bundle.pinned")["profile"]


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


def _codes(items: list[dict]) -> list[str]:
    return [i["code"] for i in items]


def _ids(side: dict) -> list[str]:
    return [s["id"] for s in side["stacks"]]


# --- install grade ----------------------------------------------------------------------------


def test_stack_apply_is_install_grade_and_refused_while_any_run_is_active(af_bin: Path, tmp_path: Path):
    """원장 #15 — 유지(linked worktree 안 설치 등급 동사는 rc 2) · #216 — 유지(활성 run이 하나라도 있으면 쓰기 0 거부) — 설계 §32.x `feat/1b-stack-apply`(설치 등급: leader cwd·lease·활성 run 0·CI 거부, `--dry-run`도 같은 거부·쓰기 0; journal `stacks.journal.jsonl` intent·committed, `by`는 관측값)·R15 r1 §4.3."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **SVC})
    _json(_stack(rp, "set", "api", "--profile", "python", "--root", "."))
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api"))
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    during = _everything(rp)
    for args in (("apply",), ("apply", "--dry-run"), ("apply", "--drop", "1")):
        refused = _stack(rp, *args)
        assert refused.returncode == 2, args
        assert "active" in (refused.stdout + refused.stderr), refused.stdout + refused.stderr
    assert _everything(rp) == during
    # Never from a linked checkout (the run's int ws), not even as a preview.
    inside = _stack(rp, "apply", "--dry-run", cwd=ws)
    assert inside.returncode == 2 and "leader" in (inside.stdout + inside.stderr), inside.stdout + inside.stderr
    _abort(rp, run)

    after_abort = _everything(rp)
    for env in ({}, {"CI": "true"}):  # no terminal and no host session = CI; CI is CI
        refused = _stack(rp, "apply", env=env)
        assert refused.returncode == 2 and "CI" in (refused.stdout + refused.stderr), refused.stdout + refused.stderr
    lock = rp.common / "agent-flow" / "install.lock"
    with open(lock, "a+") as held:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        leased = _stack(rp, "apply")
        assert leased.returncode == 2 and "lease" in (leased.stdout + leased.stderr), leased.stdout + leased.stderr
    assert _everything(rp) == after_abort and _journal(rp) == []

    preview = _json(_stack(rp, "apply", "--dry-run"))
    assert preview["change"] == "stack" and preview["verb"] == "apply"
    assert preview["dry_run"] is True and preview["applies"] == "preview"
    assert [(o["op"], o["id"], o["scope"]) for o in preview["ops"]] == [("set", "api", "team"), ("set", "svc", "team")]
    assert _ids(preview["after"]) == ["api", "svc"]
    assert _everything(rp) == after_abort

    done = _json(_stack(rp, "apply"))
    assert done["applies"] == "now" and done["consumed"] == [1, 2] and done["errors"] == []
    assert _staging(rp) == []
    assert "{id: svc, profile: python, root: services/api}" in _team(rp).read_text("utf-8")
    intent, committed = _journal(rp)
    assert intent["state"] == "intent" and committed["state"] == "committed"
    assert intent["txn"] == committed["txn"] == done["journal"]["txn"] == 1
    assert intent["op"] == "stack.apply" and intent["consumed"] == [1, 2]
    assert intent["by"] == {"principal": "human", "channel": "cli", "run": None, "session_id": None}
    assert intent["effective_digest"] == done["after"]["effective_digest"]
    team = next(s for s in intent["steps"] if s["path"] == ".agent-flow/team.yaml")
    assert team["before_digest"] is None
    assert team["after_digest"] == hashlib.sha256(_team(rp).read_bytes()).hexdigest()
    # The skill journal is not this one (§32.x: a separate file).
    assert not (rp.common / "agent-flow" / "skills.journal.jsonl").exists()


# --- byte-preserving edits --------------------------------------------------------------------

TEAM_COMMENTED = """# team pin — reviewed in PRs
schema: 1
stacks:
  # the api service
  - id: api
    profile: python
    root: .
  - {id: old, profile: python, root: services/old}  # retired soon
policy_envelope:
  stacks: {allow_override: [staging, local]}   # we stage
"""

LOCAL_COMMENTED = """# my overlay
schema: 1
stacks:
  - {id: extra, profile: python, root: services/extra}  # keep
"""


def test_stack_apply_edits_preserve_unrelated_team_yaml_bytes_and_comments(af_bin: Path, tmp_path: Path):
    """원장 #4 — 유지(사용자 선언을 묵시적으로 덮지 않는다) — 설계 §32.x `feat/1b-stack-apply`(바이트 보존 편집: 같은 id는 제자리 한 줄 교체, 새 id는 끝에, remove는 그 항목 줄만; local scope는 `stacks.local.yaml`; 팀 sugar `profile:`은 같은 뜻의 `stacks:` 목록으로 바뀐 뒤 편집; 그 밖의 주석·블록은 그대로)."""
    files = {**PY, **SVC}
    for name in ("old", "extra", "loc"):
        files[f"services/{name}/pyproject.toml"] = f"[project]\nname = \"{name}\"\n"
    rp = sh.setup(af_bin, tmp_path / "list", files=files)
    sh.team(rp, TEAM_COMMENTED)
    _local(rp).write_text(LOCAL_COMMENTED, encoding="utf-8")
    sh.commit_all(rp, "local")
    _json(_stack(rp, "set", "api", "--profile", "python", "--root", ".", "--gates-always"))
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api", "--depends-on", "api"))
    _json(_stack(rp, "remove", "old"))
    _json(_stack(rp, "set", "loc", "--profile", "python", "--root", "services/loc", "--local"))
    done = _json(_stack(rp, "apply"))
    assert done["consumed"] == [1, 2, 3, 4]
    assert _team(rp).read_text("utf-8") == """# team pin — reviewed in PRs
schema: 1
stacks:
  # the api service
  - {id: api, profile: python, root: ., gates_always: true}
  - {id: svc, profile: python, root: services/api, depends_on: [api]}
policy_envelope:
  stacks: {allow_override: [staging, local]}   # we stage
"""
    assert _local(rp).read_text("utf-8") == LOCAL_COMMENTED + "  - {id: loc, profile: python, root: services/loc}\n"
    assert {f["path"] for f in done["files"]} == {".agent-flow/team.yaml", ".agent-flow/stacks.local.yaml"}
    # Staging applied the local `loc` before the personal file's `extra`; the file appends it after:
    # the same stacks in another order — a warning, and the next start pins `after`.
    assert _ids(done["before"]) == ["api", "svc", "loc", "extra"]
    assert _ids(done["after"]) == ["api", "svc", "extra", "loc"]
    assert "W-STACK-ORDER" in _codes(done["warnings"])

    # The sugar line becomes the stacks list it stands for, then the list is edited.
    sugar = sh.setup(af_bin, tmp_path / "sugar", files={**PY, **SVC})
    sh.team(sugar, "schema: 1\nprofile: python  # the whole repo\n")
    _json(_stack(sugar, "set", "svc", "--profile", "python", "--root", "services/api"))
    done = _json(_stack(sugar, "apply"))
    assert _team(sugar).read_text("utf-8") == (
        "schema: 1\nstacks:  # the whole repo\n  - {id: default, profile: python, root: .}\n"
        "  - {id: svc, profile: python, root: services/api}\n")
    assert [(s["id"], s["selected_by"]) for s in done["after"]["stacks"]] == [("default", "team"), ("svc", "team")]


def test_stack_apply_converges_and_the_next_start_pins_what_it_reported(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(R15: 팀 선언이 정본 — apply 뒤 staging은 팀 선언이 되고 다음 `start`가 그것을 pin) — 설계 §32.x `feat/1b-stack-apply` 수렴 guard(기준 = staging을 선언으로 본 pin — 팀이 무시하던 staged entry도 적용; apply 두 번 = 둘째는 쓰기 0; 다음 `start`의 `effective_digest` = apply의 `after.effective_digest`, `selected_by: team`, `W-STAGED` 없음)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **SVC})
    sh.team(rp, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n")
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api"))
    # The team pin does not allow staging: the next start ignores it (W-P5) until it is applied.
    listed = _json(sh.af(rp, "stack", "list", "--json"))
    assert [s["id"] for s in listed["stacks"]] == ["api"]
    done = _json(_stack(rp, "apply"))
    assert _ids(done["before"]) == _ids(done["after"]) == ["api", "svc"]
    assert done["after"]["effective_digest"] == done["before"]["effective_digest"]
    assert [s["selected_by"] for s in done["after"]["stacks"]] == ["team", "team"]
    sh.commit_all(rp, "apply")

    settled = _everything(rp)
    lines = _journal(rp)
    again = _json(_stack(rp, "apply"))
    assert again["ops"] == [] and again["consumed"] == [] and again["files"] == []
    assert again["after"]["effective_digest"] == done["after"]["effective_digest"]
    assert _everything(rp) == settled and _journal(rp) == lines

    body, _ = sh.ok_start(rp)
    pin = _pin(rp, body["run"])
    assert pin["effective_digest"] == done["after"]["effective_digest"]
    assert [(s["id"], s["selected_by"]) for s in pin["stacks"]] == [("api", "team"), ("svc", "team")]
    assert not any(b["code"] in ("W-STAGED", "W-P5") for b in body["banners"])


def test_stack_apply_refuses_what_it_cannot_apply_exactly(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-apply`(자기 검증 `apply_mismatch`: 팀 pin이 `local`을 허용하지 않는데 `--local` entry → rc 2·쓰기 0·`--drop` 안내; `declaration_edit`: flow sequence `stacks: [{…}]`는 편집하지 않음; symlink 선언 파일은 따라 쓰지 않음)."""
    rp = sh.setup(af_bin, tmp_path / "scope", files={**PY, **SVC})
    sh.team(rp, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n")
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api", "--local"))
    before = _everything(rp)
    for args in (("apply",), ("apply", "--dry-run")):
        refused = _json(_stack(rp, *args), 2)
        assert "apply_mismatch" in _codes(refused["errors"]), refused
        assert "--drop" in refused["errors"][0]["message"]
        assert _ids(refused["before"]) == ["api", "svc"] and _ids(refused["after"]) == ["api"]
    assert _everything(rp) == before and _journal(rp) == []

    flow = sh.setup(af_bin, tmp_path / "flow", files={**PY, **SVC})
    sh.team(flow, "schema: 1\nstacks: [{id: api, profile: python, root: .}]\n")
    _json(_stack(flow, "set", "svc", "--profile", "python", "--root", "services/api"))
    before = _everything(flow)
    refused = _json(_stack(flow, "apply"), 2)
    assert _codes(refused["errors"]) == ["declaration_edit"], refused
    assert "edit it by hand" in refused["errors"][0]["message"]
    assert _everything(flow) == before

    link = sh.setup(af_bin, tmp_path / "link", files={**PY, **SVC})
    real = sh.write(link.tmp / "elsewhere.yaml", "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n")
    _team(link).parent.mkdir(parents=True, exist_ok=True)
    _team(link).symlink_to(real)
    sh.commit_all(link, "link")
    staged = _stack(link, "set", "svc", "--profile", "python", "--root", "services/api")
    before = _everything(link)
    refused = _stack(link, "apply")
    assert refused.returncode == 2, staged.stdout + refused.stdout + refused.stderr
    assert _everything(link) == before


def test_stack_apply_drop_removes_one_staged_entry_without_applying_it(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-apply` `--drop <seq>`(그 entry만 지우고 뒤 seq를 당긴다 — 다른 entry의 `expected_declaration_digest`·`by`·`ts`는 그대로; 없는 seq rc 2; 새 오류(`no_stacks`)를 만드는 drop은 거부; 선언 파일 쓰기 0; journal op `stack.drop`)."""
    rp = sh.setup(af_bin, tmp_path / "drop", files={**PY, **SVC})
    _json(_stack(rp, "set", "api", "--profile", "python", "--root", "."))
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api"))
    _json(_stack(rp, "set", "svc", "--profile", "python", "--root", "services/api", "--gates-always"))
    first, _, third = _staging(rp)
    before = _everything(rp)
    assert _json(_stack(rp, "apply", "--drop", "2", "--dry-run"))["ops"][0]["op"] == "drop"
    assert _everything(rp) == before
    assert _stack(rp, "apply", "--drop", "9").returncode == 2
    assert _everything(rp) == before
    done = _json(_stack(rp, "apply", "--drop", "2"))
    assert done["verb"] == "drop" and done["consumed"] == []
    kept = _staging(rp)
    assert [e["seq"] for e in kept] == [1, 2]
    assert kept[0] == first
    assert {k: v for k, v in kept[1].items() if k != "seq"} == {k: v for k, v in third.items() if k != "seq"}
    assert not _team(rp).exists() and not _local(rp).exists()
    assert [line["op"] for line in _journal(rp) if line["state"] == "intent"] == ["stack.drop"]

    # A drop that leaves only the removal of the last stack is a new error: refused, nothing written.
    zero = sh.setup(af_bin, tmp_path / "zero", files={**PY, **SVC})
    sh.team(zero, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n"
                  "policy_envelope:\n  stacks:\n    allow_override: [staging]\n")
    _json(_stack(zero, "set", "svc", "--profile", "python", "--root", "services/api"))
    _json(_stack(zero, "remove", "api"))
    before = _everything(zero)
    refused = _json(_stack(zero, "apply", "--drop", "1"), 2)
    assert "no_stacks" in _codes(refused["errors"]), refused
    assert _everything(zero) == before


# --- the picker and the four entry paths -------------------------------------------------------


def _on_terminal(rp: bh.Repo, args: list[str], answer: str | None, env: dict | None = None,
                 ) -> tuple[int, str, str]:
    """Run ``af stack <args>`` with stdin and stderr on a pseudo-terminal; type ``answer`` (a line)
    once the prompt is there (``None`` closes the input). Returns (rc, stdout, terminal text)."""
    master, slave = os.openpty()
    proc = subprocess.Popen([str(rp.binary), "stack", *args], cwd=rp.leader,
                            env=ih.env(rp.home, env or {}), stdin=slave, stderr=slave,
                            stdout=subprocess.PIPE)
    os.close(slave)
    seen = b""
    typed = False
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        ready, _, _ = select.select([master], [], [], 0.2)
        if ready:
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            seen += chunk
        if not typed and b"empty cancels" in seen:
            typed = True
            os.write(master, (answer + "\n").encode() if answer is not None else b"\x04")
        if proc.poll() is not None and not ready:
            break
    out = proc.stdout.read().decode() if proc.stdout else ""
    rc = proc.wait(timeout=60)
    os.close(master)
    return rc, out, seen.decode(errors="replace")


def _number(prompt: str, profile: str) -> str:
    found = re.search(rf"(\d+)\) {profile} +\.", prompt)
    assert found, prompt
    return found.group(1)


def test_stack_confirm_picker_needs_a_terminal_and_cancels_without_writing(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(모호 탐지는 확정 없이 rc 2·후보·잔류 0 — 비대화 경로의 거부는 1a 그대로) — 설계 §32.x `feat/1b-stack-apply` 선택기(stdin·stderr가 터미널이고 `CI`가 없을 때만 묻는다; 고른 번호는 `--select <profile>:<root>`와 같은 경로·같은 출력 + `picked`; 빈 줄·EOF·잘못된 번호는 rc 2·쓰기 0)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **NEXT_ROOT})
    before = _everything(rp)
    # Not a terminal: the 1a refusal, unchanged.
    piped = _json(_stack(rp, "confirm", "--from-detect", env={}), 2)
    assert _codes(piped["errors"]) == ["ambiguous_stacks"] and "--select" in piped["errors"][0]["message"]
    assert {(c["root"], c["profile"]) for c in piped["candidates"]} == {(".", "nextjs"), (".", "python")}
    assert "picked" not in piped
    # A terminal under CI does not ask either.
    rc, out, _ = _on_terminal(rp, ["confirm", "--from-detect"], "1", env={"CI": "true"})
    assert rc == 2 and _codes(json.loads(out)["errors"]) == ["ambiguous_stacks"]
    for answer in ("", None, "9", "1 1", "x"):
        rc, out, prompt = _on_terminal(rp, ["confirm", "--from-detect"], answer)
        assert rc == 2, (answer, out, prompt)
        assert "python" in prompt and "nextjs" in prompt
    assert _everything(rp) == before

    rc, out, prompt = _on_terminal(rp, ["confirm", "--from-detect", "--dry-run"], None)
    number = _number(prompt, "python")
    typed = _json(_stack(rp, "confirm", "--from-detect", "--select", "python:.", "--dry-run", env={}))
    rc, out, prompt = _on_terminal(rp, ["confirm", "--from-detect"], number)
    assert rc == 0, out + prompt
    picked = json.loads(out)
    assert picked["picked"] == ["python:."]
    assert picked["ops"] == typed["ops"] and picked["after"] == typed["after"]
    [entry] = _staging(rp)
    assert entry["op"] == "set" and entry["stack"] == {"id": "default", "profile": "python", "root": "."}


def test_four_entry_paths_resolve_to_the_same_stack_declaration_and_pin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 R15 K-P7(오탐지 수정 네 경로 — 대화의 staging `--select`·선택기·apply·파일 편집 — 는 같은 해석기로 수렴, 의미 동등)·§32.x `feat/1b-stack-apply` 수렴 guard: 넷 다 다음 `start`의 `effective_digest`가 같다."""
    digests = {}
    for path in ("staged", "picker", "applied", "hand"):
        rp = sh.setup(af_bin, tmp_path / path, files={**PY, **NEXT_ROOT})
        if path == "staged":
            _json(_stack(rp, "confirm", "--from-detect", "--select", "python:."))
        elif path == "picker":
            _, _, prompt = _on_terminal(rp, ["confirm", "--from-detect", "--dry-run"], None)
            rc, out, prompt = _on_terminal(rp, ["confirm", "--from-detect"], _number(prompt, "python"))
            assert rc == 0, out + prompt
        elif path == "applied":
            _json(_stack(rp, "confirm", "--from-detect", "--select", "python:."))
            _json(_stack(rp, "apply"))
            sh.commit_all(rp, "apply")
        else:
            sh.team(rp, "schema: 1\nstacks:\n  - {id: default, profile: python, root: .}\n")
        body, _ = sh.ok_start(rp)
        digests[path] = _pin(rp, body["run"])["effective_digest"]
    assert len(set(digests.values())) == 1, digests
