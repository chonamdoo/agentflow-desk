"""Stack staging, list, check and the status card (design §6 `stack *`, §7.1; §20.2 PR 17; R15 r1 §2.3·§2.6·§4.2–§4.4).

`af stack confirm --from-detect [--select <profile>[:<root>]]… [--dry-run]`,
`af stack set <id> --profile <p> --root <path> [--provision-root <path>]
[--depends-on <id>]… [--gates-always] [--local] [--dry-run]` and
`af stack remove <id> [--dry-run]` are the staging layer: they append a
pending declaration to `<common>/agent-flow/stacks-staging.json` (CAS on the
declaration digest they previewed) and write nothing else — not the leader,
not the installation, not a run. The next `start` applies the staged
declaration to its own bundle only (`selected_by: staging`). `--dry-run`
prints the same `StackChange` JSON and writes nothing.

`af stack list [--run <id>] [--json]` shows the stacks the next `start`
would pin (or, with `--run`, the stacks that run pinned — never a rescan);
`af stack check` runs the V29–V31 checks over team ∪ local ∪ staging +
detection + catalogue and writes nothing.

The guards drive the installed binary of a fixture repository and read only
what it leaves on disk; nothing imports the implementation.
"""

from __future__ import annotations

import json
import subprocess
import threading
from pathlib import Path

import pytest

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
NEXT_ROOT = {"package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}
NEXT_WEB = {"web/package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}
STAGING_LOCK = "stacks-staging.lock"


def _stack(rp: bh.Repo, *args: str, cwd: Path | None = None, extra_env: dict | None = None):
    return sh.af(rp, "stack", *args, cwd=cwd, extra_env=extra_env)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def _staging_path(rp: bh.Repo) -> Path:
    return rp.common / "agent-flow" / "stacks-staging.json"


def _staging(rp: bh.Repo) -> list[dict]:
    path = _staging_path(rp)
    if not path.exists():
        return []
    doc = json.loads(path.read_text("utf-8"))
    assert doc["schema"] == 1
    return doc["entries"]


def _outside_staging(rp: bh.Repo) -> dict:
    """Everything a staging verb must not touch: the leader (with its git dir) and HOME, minus the staging pair."""
    state = ih.tree_state(rp.tmp, skip=("toolbin",))
    for name in ("stacks-staging.json", STAGING_LOCK):
        state.pop(f"leader/.git/agent-flow/{name}", None)
    return state


def _codes(body: dict) -> list[str]:
    return [b["code"] for b in body["banners"]]


def _pin(rp: bh.Repo, run: str) -> dict:
    return sh.one(rp, run, "bundle.pinned")["profile"]


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


def _row(rp: bh.Repo, run: str, cwd: Path | None = None) -> dict:
    status = sh.af(rp, "status", "--run", run, cwd=cwd)
    assert status.returncode == 0, status.stdout + status.stderr
    return {r["run"]: r for r in sh.report(status)["runs"]}[run]


def _declaration_digest(rp: bh.Repo) -> str:
    return _json(sh.af(rp, "decl", "stacks"))["declaration_digest"]


# --- staging verbs (A#9) ---------------------------------------------------------------


def test_stack_confirm_stages_without_writing_leader_and_next_start_pins_it(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(R15 A#9: 모호 탐지는 `af stack confirm --from-detect --select`로 staging 층에만 확정 → 다음 `start`가 `selected_by: staging`으로 pin; CAS·leader 쓰기 0).

    원장 #10 — 유지(확정 후보는 v1 분류 규칙의 탐지 결과에서만 고른다 — 탐지에 없는 profile은 선택할 수 없다).
    """
    rp = sh.setup(af_bin, tmp_path, files={**PY, **NEXT_ROOT})
    assert sh.refused(sh.start(rp))["refused"] == "ambiguous_stacks"
    before = _outside_staging(rp)

    # Without a selection an ambiguous detection is not confirmed: rc 2, candidates, nothing written.
    unselected = _stack(rp, "confirm", "--from-detect")
    body = _json(unselected, 2)
    assert {(c["root"], c["profile"]) for c in body["candidates"]} == {(".", "nextjs"), (".", "python")}
    assert "--select" in body["errors"][0]["message"]
    for bad in (["--select", "ruby"], ["--select", "python:web"], ["--select", "python", "--select", "python"]):
        assert _stack(rp, "confirm", "--from-detect", *bad).returncode == 2, bad
    assert _staging(rp) == [] and _outside_staging(rp) == before

    # The preview writes nothing and names the declaration digest it was computed on.
    digest = _declaration_digest(rp)
    preview = _json(_stack(rp, "confirm", "--from-detect", "--select", "python", "--dry-run"))
    assert preview["dry_run"] is True and preview["applies"] == "preview"
    assert preview["expected_declaration_digest"] == digest
    assert [(o["op"], o["id"], o["stack"]["profile"], o["stack"]["root"]) for o in preview["ops"]] == [
        ("set", "default", "python", ".")]
    assert [(s["id"], s["profile"], s["selected_by"]) for s in preview["after"]["stacks"]] == [
        ("default", "python", "staging")]
    assert preview["gates"]["after"]["required"] >= 1
    assert preview["treatment"] == "unchanged"
    assert preview["errors"] == []
    assert _staging(rp) == [] and _outside_staging(rp) == before

    staged = _json(_stack(rp, "confirm", "--from-detect", "--select", "python"))
    assert staged["dry_run"] is False and staged["applies"] == "staged"
    assert staged["staged"] == [1]
    [entry] = _staging(rp)
    assert entry["op"] == "set" and entry["id"] == "default" and entry["scope"] == "team"
    assert entry["expected_declaration_digest"] == digest
    assert entry["stack"] == {"id": "default", "profile": "python", "root": "."}
    assert _outside_staging(rp) == before  # leader, its git dir and HOME unchanged

    # The same confirmation again is a no-op (nothing appended).
    again = _json(_stack(rp, "confirm", "--from-detect", "--select", "python"))
    assert again["ops"] == [] and again["staged"] == []
    assert len(_staging(rp)) == 1

    started, _ = sh.ok_start(rp)
    [stack] = _pin(rp, started["run"])["stacks"]
    assert (stack["profile"], stack["root"], stack["selected_by"]) == ("python", ".", "staging")
    staged_banner = [b for b in started["banners"] if b["code"] == "W-STAGED"]
    assert len(staged_banner) == 1 and "af stack apply" in staged_banner[0]["text"]
    assert "W-P1" not in _codes(started)
    assert len(_staging(rp)) == 1  # start never consumes staging (apply is 1b)


def test_stack_set_and_remove_stage_one_declaration_each_and_refuse_what_start_would_refuse(af_bin: Path,
                                                                                          tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `stack set|remove`·R15 V29(이름·정규화 경로·symlink 구성요소·profile 존재·`depends_on`)·V30(1a 단일 스택): 거부는 rc 2·쓰기 0, 통과는 entry 1건."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, "services/api/pyproject.toml": "[project]\nname='a'\n"})
    (rp.leader / "linked").symlink_to(rp.leader / "services")
    before = _outside_staging(rp)
    refusals = {
        "missing profile": ["set", "default", "--root", "."],
        "missing root": ["set", "default", "--profile", "python"],
        "bad id": ["set", "Default", "--profile", "python", "--root", "."],
        "escaping root": ["set", "default", "--profile", "python", "--root", "../x"],
        "absolute root": ["set", "default", "--profile", "python", "--root", "/tmp"],
        "unnormalized root": ["set", "default", "--profile", "python", "--root", "services/./api"],
        "symlink root": ["set", "default", "--profile", "python", "--root", "linked/api"],
        "escaping provision root": ["set", "default", "--profile", "python", "--root", ".", "--provision-root", ".."],
        "unknown profile": ["set", "default", "--profile", "cobol", "--root", "."],
        "unknown dependency": ["set", "default", "--profile", "python", "--root", ".", "--depends-on", "web"],
        "self dependency": ["set", "default", "--profile", "python", "--root", ".", "--depends-on", "default"],
        "unknown option": ["set", "default", "--profile", "python", "--root", ".", "--force"],
        "remove unknown": ["remove", "web"],
        "remove without id": ["remove"],
    }
    for why, args in refusals.items():
        result = _stack(rp, *args)
        assert result.returncode == 2, (why, result.stdout, result.stderr)
        assert _staging(rp) == [], why
    assert _outside_staging(rp) == before

    first = _json(_stack(rp, "set", "api", "--profile", "python", "--root", "services/api", "--local"))
    assert first["staged"] == [1]
    [entry] = _staging(rp)
    assert entry["scope"] == "local" and entry["stack"] == {"id": "api", "profile": "python",
                                                            "root": "services/api"}
    # A second stack is staged too (1b lifts the 1a single-stack refusal, §32.x feat/1b-stack-verify).
    second = _json(_stack(rp, "set", "web", "--profile", "nextjs", "--root", "."))
    assert second["staged"] == [2] and not any(e["code"] == "multi_stack" for e in second.get("errors", []))
    assert len(_staging(rp)) == 2
    # Replacing the same id is one entry; removing a stack that is not the last one is allowed.
    _json(_stack(rp, "set", "api", "--profile", "python", "--root", "services/api", "--provision-root", ".",
                 "--gates-always"))
    removed = _json(_stack(rp, "remove", "api"))
    assert [(o["op"], o["id"]) for o in removed["ops"]] == [("remove", "api")]
    assert [e["op"] for e in _staging(rp)] == ["set", "set", "set", "remove"]
    assert _staging(rp)[2]["stack"] == {"id": "api", "profile": "python", "root": "services/api",
                                        "provision_root": ".", "gates_always": True}
    assert _outside_staging(rp) == before


def test_concurrent_staging_appends_chain_their_declaration_digests(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 staging 층 `expected_declaration_digest` CAS·R14 A#8: 동시 staging은 lock 아래 CAS — 이긴 entry마다 그 직전 선언의 digest를 담고, 진 호출은 rc 2 "changed since preview"·쓰기 0(조용한 덮어쓰기 없음)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    profiles = ["python", "node", "typescript", "generic", "nextjs", "spring"]  # distinct: none is a no-op
    results: list[subprocess.CompletedProcess[str]] = [None] * len(profiles)  # type: ignore[list-item]

    def run(i: int) -> None:
        results[i] = _stack(rp, "set", "default", "--profile", profiles[i], "--root", ".")

    threads = [threading.Thread(target=run, args=(i,)) for i in range(len(profiles))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    won = [r for r in results if r.returncode == 0]
    lost = [r for r in results if r.returncode != 0]
    assert won, [r.stderr for r in results]
    for r in lost:
        assert r.returncode == 2 and "changed since preview" in (r.stdout + r.stderr), r.stdout + r.stderr
    entries = _staging(rp)
    assert [e["seq"] for e in entries] == list(range(1, len(entries) + 1))
    assert len(entries) == len(won)

    # Replay the chain: the digest each entry names is the declaration digest before it.
    staging = _staging_path(rp)
    full = staging.read_bytes()
    for i, entry in enumerate(entries):
        prefix = {"schema": 1, "entries": entries[:i]}
        if i == 0:
            staging.unlink()
        else:
            staging.write_bytes(lf.canonical(prefix) + b"\n")
        assert entry["expected_declaration_digest"] == _declaration_digest(rp), i
    staging.write_bytes(full)


def test_damaged_staging_is_an_error_for_every_stack_verb_and_never_empty(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다"·설계 §5 INV-8 공유 입력: 손상된 `stacks-staging.json`은 list·check·confirm·set·remove 모두 rc 2(빈 staging으로 읽지 않음), 쓰기 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    path = sh.write(_staging_path(rp), "{\"schema\": 1, \"entries\": [")
    damaged = path.read_bytes()
    for args in (["list"], ["list", "--json"], ["check"], ["confirm", "--from-detect"],
                 ["set", "default", "--profile", "python", "--root", "."], ["remove", "default"]):
        result = _stack(rp, *args)
        assert result.returncode == 2, (args, result.stdout, result.stderr)
        assert "stacks-staging.json" in result.stdout + result.stderr, args
    assert path.read_bytes() == damaged
    assert sh.refused(sh.start(rp))["refused"] == "declaration"


def test_stack_staging_is_allowed_from_the_bound_int_ws_and_writes_only_the_runtime_root(af_bin: Path,
                                                                                         tmp_path: Path):
    """원장 #370 — 유지(staging 동사는 lifecycle 면제가 아니고 bound 자기 int ws cwd에서 허용, 쓰기는 runtime root뿐 — 진행 중 run의 pin은 불변).

    원장 #236 — 변경(run 중 스택 정정은 다음 run부터: 현 run의 `bundle.pinned.profile`·Decision 불변).
    """
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, result = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    bound = sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader)
    assert bound.returncode == 0, bound.stderr
    constants = json.loads(sh.af(rp, "boundary", "--dump-constants").stdout)
    assert "stack" not in constants["lifecycle_exempt"]
    command = "af stack set default --profile node --root ."
    assert bh.allowed(rp, bh.pre_bash(command, ws)), command
    ledger = sh.ledger_path(rp, run).read_bytes()
    ws_state = ih.tree_state(ws, skip=(".agent-flow-scratch",))
    staged = _json(_stack(rp, "set", "default", "--profile", "node", "--root", ".", cwd=ws))
    assert staged["staged"] == [1] and run in staged["active_runs"]
    assert sh.ledger_path(rp, run).read_bytes() == ledger
    assert ih.tree_state(ws, skip=(".agent-flow-scratch",)) == ws_state
    assert _row(rp, run)["stacks"] == [{"id": "default", "profile": "python", "root": ".", "selected_by": "auto"}]
    _abort(rp, run)
    nxt, _ = sh.ok_start(rp)
    [stack] = _pin(rp, nxt["run"])["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("node", "staging")


# --- team pin, detection and envelopes (#295·A#7) ----------------------------------------------


def test_team_pin_wins_over_detection_and_disagreement_is_a_banner_not_a_block(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·R15 K-P2·W-P2(#295 계보: host·탐지 힌트는 거부 입력이 아니다): 팀 pin이 탐지를 이기고 불일치는 배너·`disagreement` fact일 뿐 — `start`·`check`·staging 모두 차단하지 않는다; 팀이 staging을 열거하지 않으면 staging은 무시 + W-P5."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **NEXT_WEB})
    sh.team(rp, "schema: 1\nprofile: python\n")
    body, _ = sh.ok_start(rp)
    pin = _pin(rp, body["run"])
    [stack] = pin["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("python", "team")
    assert stack["disagreement"]["unpinned"] == ["web"]
    assert "W-P2" in _codes(body)
    card = _row(rp, body["run"])["stacks_card"]
    assert "default(python)" in card and "disagreement" in card
    _abort(rp, body["run"])

    check = _json(_stack(rp, "check"))
    assert check["ok"] is True and check["errors"] == []
    assert "W-P2" in [w["code"] for w in check["warnings"]]
    listed = _json(_stack(rp, "list", "--json"))
    assert listed["source"] == "next_start" and listed["error"] is None
    assert [(s["id"], s["profile"], s["selected_by"]) for s in listed["stacks"]] == [("default", "python", "team")]
    assert listed["stacks"][0]["disagreement"]["unpinned"] == ["web"]

    # Staging under a team pin that does not allow it: staged with a warning, ignored by start.
    staged = _json(_stack(rp, "set", "default", "--profile", "node", "--root", "."))
    assert staged["staged"] == [1]
    assert "W-P5" in [w["code"] for w in staged["warnings"]]
    assert [(s["profile"], s["selected_by"]) for s in staged["after"]["stacks"]] == [("python", "team")]
    nxt, _ = sh.ok_start(rp)
    [stack] = _pin(rp, nxt["run"])["stacks"]
    assert (stack["profile"], stack["ignored_overrides"]) == ("python", ["staging"])
    assert "W-P5" in _codes(nxt) and "W-STAGED" not in _codes(nxt)


def test_team_require_gates_refuse_cannot_be_lowered_by_cli(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R15 A#7·D-P6: 팀 envelope `require_gates: refuse`는 CLI로 낮출 수 없다 — `--allow-no-gates` 같은 옵션은 없고, env·비허용 override·staging·허용된 override 어느 것도 필수 gate 0 profile을 통과시키지 않는다(`start`·`check`·staging 모두 rc 2, 잔류 0)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\nprofile: generic\npolicy_envelope:\n  require_gates: refuse\n"
                "  stacks:\n    allow_override: [explicit, staging]\n")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "require_gates"
    assert sh.start(rp, "--allow-no-gates").returncode == 2
    assert sh.refused(sh.start(rp, extra_env={"AGENT_FLOW_PROFILE": "python"}))["refused"] == "require_gates"
    assert sh.refused(sh.start(rp, "--profile", "generic"))["refused"] == "require_gates"
    check = _json(_stack(rp, "check"), 2)
    assert [e["code"] for e in check["errors"]] == ["require_gates"]
    assert _stack(rp, "check", "--allow-no-gates").returncode == 2
    # A staged generic stack would be refused by the next start: refused now, nothing written.
    staged = _json(_stack(rp, "set", "default", "--profile", "generic", "--root", "."), 2)
    assert [e["code"] for e in staged["errors"]] == ["require_gates"]
    assert _staging(rp) == []
    assert sh.residue(rp) == before
    # An allowed override that brings gates satisfies the team rule; it does not lower it.
    body, _ = sh.ok_start(rp, "--profile", "python")
    pin = _pin(rp, body["run"])
    assert pin["policy"]["require_gates"] == "refuse"
    assert pin["stacks"][0]["overrides_team"] is True


def test_generic_fallback_zero_required_gates_shows_in_list_check_and_the_status_card(af_bin: Path,
                                                                                    tmp_path: Path):
    """원장 #147 — 유지(generic은 상시 카탈로그에 있고 fallback 선택은 `selected_by: fallback` + `require_gates_reason: unsupported_stack` — PR 17 표면: `stack list`·`check`의 W-P3 경고와 `status` 카드 한 줄; 차단 아님)."""
    rp = sh.setup(af_bin, tmp_path)
    listed = _json(_stack(rp, "list", "--json"))
    [stack] = listed["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("generic", "fallback")
    assert stack["gates"] == {"required": 0, "optional": 0}
    assert listed["policy"]["require_gates_reason"] == "unsupported_stack"
    check = _json(_stack(rp, "check"))
    assert check["ok"] is True
    assert "W-P3" in [w["code"] for w in check["warnings"]]
    body, _ = sh.ok_start(rp)
    card = _row(rp, body["run"])["stacks_card"]
    assert "default(generic)" in card and "fallback" in card
    assert "required gates 0 (unsupported_stack)" in card


# --- list --run and the status card (D-P9) -------------------------------------------------------


def test_status_card_shows_pinned_stacks_without_rescanning_the_tree(af_bin: Path, tmp_path: Path):
    """원장 #238 — 유지(status·완료 판정은 start가 pin한 profile만 쓴다) — R15 D-P9: `status` 카드와 `stack list --run`은 pin과 `unconfirmed`/`disagreement` 플래그만 보여주고 작업 트리를 다시 탐지하지 않는다(git `check-ignore` 호출 0, 새 매니페스트 무시, ledger 쓰기 0)."""
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    for root in (rp.leader, ws):
        sh.write(root / "web" / "package.json", "{\"dependencies\": {\"next\": \"14\"}}\n")
        sh.write(root / "pubspec.yaml", "name: app\n")
    ledger = sh.ledger_path(rp, run).read_bytes()
    log.write_text("", "utf-8")

    row = _row(rp, run)
    assert row["stacks_card"] == "stacks: default(python) auto · unconfirmed 1"
    listed = _json(_stack(rp, "list", "--run", run, "--json"))
    assert listed["source"] == "run" and listed["run"] == run
    assert [(s["id"], s["profile"], s["root"], s["selected_by"]) for s in listed["stacks"]] == [
        ("default", "python", ".", "auto")]
    assert listed["stacks"][0]["signals"] == ["pyproject.toml:pyproject.toml"]
    assert listed["stacks"][0]["affected"] is None  # no evidence.tree yet
    assert listed["effective_digest"] == _pin(rp, run)["effective_digest"]
    from_ws = _json(_stack(rp, "list", "--json", cwd=ws))
    assert from_ws["source"] == "run" and from_ws["run"] == run
    text = _stack(rp, "list", "--run", run)
    assert text.returncode == 0 and "default" in text.stdout and "python" in text.stdout
    assert [c for c in sh.git_log(log) if c["sub"] == "check-ignore"] == []
    assert sh.ledger_path(rp, run).read_bytes() == ledger


def test_stack_list_run_selector_follows_the_run_rules(af_bin: Path, tmp_path: Path):
    """원장 #370 — 유지(`--run`은 checkout을 지정할 수 있는 옵션 — 전체 UUIDv7만, 없는 run은 빈 run이 아니고, 다른 run의 int ws 안에서는 rc 2) — 설계 §6 `stack list [--run <id>]`."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    a, _ = sh.ok_start(rp)
    b, _ = sh.ok_start(rp)
    for bad in (["--run", a["run"][:8]], ["--run", lf.run_id(99)], ["--run"], ["--json", "--json"]):
        assert _stack(rp, "list", *bad).returncode == 2, bad
    foreign = _stack(rp, "list", "--run", b["run"], "--json", cwd=sh.ws_of(a))
    assert foreign.returncode == 2 and "not the run of this checkout" in foreign.stderr
    assert _json(_stack(rp, "list", "--run", a["run"], "--json", cwd=sh.ws_of(a)))["run"] == a["run"]
    # A damaged ledger is never an empty run.
    path = sh.ledger_path(rp, b["run"])
    path.write_bytes(path.read_bytes()[:-20])
    damaged = _stack(rp, "list", "--run", b["run"], "--json")
    assert damaged.returncode == 2 and damaged.stdout == ""


def test_stack_banners_are_full_on_a_new_pin_and_a_badge_when_repeated(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R15 r1 §2.3(R14 리뷰 #16)·W-P1–W-P5: 스택 배너는 처음 보는 pin·변경·불일치에만 크게(`size: full`), 같은 pin의 반복 run은 badge; 다른 run의 손상 ledger는 배너만 full로 만들 뿐 `start`를 막지 않는다(INV-8)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)

    def wp1(body: dict) -> dict:
        [b] = [b for b in body["banners"] if b["code"] == "W-P1"]
        return b

    first, _ = sh.ok_start(rp)
    assert wp1(first)["size"] == "full"
    _abort(rp, first["run"])
    second, _ = sh.ok_start(rp)
    assert wp1(second)["size"] == "badge"
    _abort(rp, second["run"])
    path = sh.ledger_path(rp, second["run"])
    path.write_bytes(path.read_bytes()[:-20])
    third, _ = sh.ok_start(rp)
    assert wp1(third)["size"] == "badge"  # the damaged run is skipped; the first run's pin repeats
    _abort(rp, third["run"])
    _json(_stack(rp, "set", "default", "--profile", "node", "--root", "."))
    fourth, _ = sh.ok_start(rp)
    [staged] = [b for b in fourth["banners"] if b["code"] == "W-STAGED"]
    assert staged["size"] == "full"
    assert all("size" in b for b in fourth["banners"] if b["code"].startswith("W-P") or b["code"] == "W-STAGED")


# --- the four flows (K-P10) --------------------------------------------------------------------


def test_stack_flows_first_install_ambiguous_colleague_clone_and_added_stack(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(R15 K-P10 네 흐름: 처음 설치 auto pin·모호 rc 2 → staging 확정 → pin·동료 clone의 선언 투영 동일·run 중 스택 추가는 다음 `start`부터).

    원장 #10 — 유지(탐지는 v1 분류 규칙: `pyproject.toml` → python, `next` 의존 → nextjs).
    """
    # (1) First install: one exact candidate is pinned `auto` with W-P1; status and list show it unconfirmed.
    one = sh.setup(af_bin, tmp_path / "one", files=PY)
    body, _ = sh.ok_start(one)
    [stack] = _pin(one, body["run"])["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("python", "auto")
    assert "W-P1" in _codes(body)
    assert "unconfirmed 1" in _row(one, body["run"])["stacks_card"]

    # (4) Added stack inside the run: the run's pin is unchanged; the next start pins both exact candidates
    # (1b, §32.x feat/1b-stack-verify) — here the nextjs stack's `npm test` gate has no lock, so `start`
    # refuses that stack (rc 2, residue 0) and the confirmation picks one.
    sh.write(sh.ws_of(body) / "web" / "package.json", NEXT_WEB["web/package.json"])
    sh.write(one.leader / "web" / "package.json", NEXT_WEB["web/package.json"])
    sh.commit_all(one, "web")
    assert _json(_stack(one, "list", "--run", body["run"], "--json"))["stacks"][0]["profile"] == "python"
    _abort(one, body["run"])
    before = sh.residue(one)
    refused = sh.refused(sh.start(one))
    assert refused["refused"] == "undeclared_project_tool" and "stack web:" in refused["message"]
    assert sh.residue(one) == before
    _json(_stack(one, "confirm", "--from-detect", "--select", "python:."))
    body, _ = sh.ok_start(one)
    [stack] = _pin(one, body["run"])["stacks"]
    assert (stack["profile"], stack["root"], stack["selected_by"]) == ("python", ".", "staging")

    # (2) Ambiguous: rc 2 names the confirmation command; confirming stages it; the next start pins it.
    amb = sh.setup(af_bin, tmp_path / "amb", files={**PY, **NEXT_ROOT})
    refused = sh.refused(sh.start(amb))
    assert refused["refused"] == "ambiguous_stacks"
    assert "af stack confirm --from-detect --select <profile>[:<root>]" in refused["message"]
    _json(_stack(amb, "confirm", "--from-detect", "--select", "nextjs"))
    body, _ = sh.ok_start(amb)
    [stack] = _pin(amb, body["run"])["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("nextjs", "staging")

    # (3) Colleague clone: the same team declaration gives the same declaration projection; the clone with
    # an env profile only gets W-P5.
    team = "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n"
    a = sh.setup(af_bin, tmp_path / "a", files={**PY, ".agent-flow/team.yaml": team})
    b = sh.setup(af_bin, tmp_path / "b", files={**PY, ".agent-flow/team.yaml": team})
    body_a, _ = sh.ok_start(a)
    body_b, _ = sh.ok_start(b, extra_env={"AGENT_FLOW_PROFILE": "node"})
    pin_a, pin_b = _pin(a, body_a["run"]), _pin(b, body_b["run"])
    assert pin_a["effective_digest"] == pin_b["effective_digest"]
    c = sh.setup(af_bin, tmp_path / "c", files={**PY, ".agent-flow/team.yaml": team})
    body_c, _ = sh.ok_start(c)
    assert lf.canonical(_pin(c, body_c["run"])["stacks"]) == lf.canonical(pin_a["stacks"])
    assert [c for c in _codes(body_a) if c.startswith("W-P")] == []
    assert [c for c in _codes(body_b) if c.startswith("W-P")] == ["W-P5"]
    assert "ignored env" in _row(b, body_b["run"])["stacks_card"]


# --- fix round 1 (v2.10.12 §32.12) ---------------------------------------------------------------

SECRET_ID = "sk-ant-api03abcdefghijkl"
SECRET_PATH = "ghp_" + "a" * 36
ALLOW_STAGING = "schema: 1\nprofile: python\npolicy_envelope:\n  stacks:\n    allow_override: [staging]\n"


def _no_panic(result: subprocess.CompletedProcess[str]) -> None:
    assert result.returncode >= 0 and "panicked" not in result.stderr, result.stdout + result.stderr


def _write_staging(rp: bh.Repo, entries: list[dict]) -> None:
    """A staging document as an earlier kit could have left it (the fixture, not a recovery step)."""
    full = []
    for i, e in enumerate(entries):
        full.append({"seq": i + 1, "scope": "team", "by": "human", "ts": "2026-10-28T00:00:00Z",
                     "expected_declaration_digest": "0" * 64, **e})
    sh.write(_staging_path(rp), (lf.canonical({"schema": 1, "entries": full}) + b"\n").decode("utf-8"))


def test_staging_that_selects_no_stack_is_refused_and_a_zero_state_recovers_with_stack_set(af_bin: Path,
                                                                                         tmp_path: Path):
    """원장 해당 없음 — 설계 v2.10.12 §32.12 스택 0개·INV-9·AGENTS.md "복구 명령은 모든 blocked 상태에서 통과": 마지막 스택을 지우는 staging은 (팀이 staging을 아직 열지 않아도) rc 2 `no_stacks`·쓰기 0; 이미 0개인 선언은 `start`·`check` rc 2 `no_stacks`, `list`는 그 거부를 보고(panic 없음), `af stack set`이 그 상태에서 통과해 복구한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, ALLOW_STAGING)
    before = _outside_staging(rp)
    for args in (["remove", "default", "--dry-run"], ["remove", "default"]):
        result = _stack(rp, *args)
        _no_panic(result)
        body = _json(result, 2)
        assert [e["code"] for e in body["errors"]] == ["no_stacks"], args
    assert _staging(rp) == [] and _outside_staging(rp) == before

    # A team that does not allow staging yet: the remove would select nothing once it opens.
    sh.team(rp, "schema: 1\nprofile: python\n")
    before = _outside_staging(rp)
    body = _json(_stack(rp, "remove", "default"), 2)
    assert [e["code"] for e in body["errors"]] == ["no_stacks"]
    assert _staging(rp) == [] and _outside_staging(rp) == before

    # The zero state an earlier kit could stage: every surface reports it, nothing panics.
    _write_staging(rp, [{"op": "remove", "id": "default", "stack": None}])
    sh.team(rp, ALLOW_STAGING)
    residue = sh.residue(rp)
    started = sh.start(rp)
    _no_panic(started)
    refused = sh.refused(started)
    assert refused["refused"] == "no_stacks" and "af stack set" in refused["message"]
    assert sh.residue(rp) == residue
    check = _stack(rp, "check")
    _no_panic(check)
    assert [e["code"] for e in _json(check, 2)["errors"]] == ["no_stacks"]
    listed = _stack(rp, "list", "--json")
    _no_panic(listed)
    assert _json(listed)["error"]["code"] == "no_stacks"
    # The recovery verb runs in that state and the next start pins its stack.
    recovered = _json(_stack(rp, "set", "default", "--profile", "python", "--root", "."))
    assert recovered["before"]["error"]["code"] == "no_stacks" and recovered["errors"] == []
    body, _ = sh.ok_start(rp)
    [stack] = _pin(rp, body["run"])["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("python", "staging")


def test_local_declarations_that_remove_every_stack_are_a_refusal_not_a_panic(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 v2.10.12 §32.12 스택 0개: `stacks.local.yaml`의 remove가 팀의 유일한 스택을 지우면 `start`·`check`는 rc 2 `no_stacks`(panic 없음), `af stack set`이 복구한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\nprofile: python\npolicy_envelope:\n  stacks:\n    allow_override: [local, staging]\n")
    sh.write(rp.leader / ".agent-flow" / "stacks.local.yaml", "remove: [default]\n")
    started = sh.start(rp)
    _no_panic(started)
    assert sh.refused(started)["refused"] == "no_stacks"
    check = _stack(rp, "check")
    _no_panic(check)
    assert [e["code"] for e in _json(check, 2)["errors"]] == ["no_stacks"]
    _json(_stack(rp, "set", "api", "--profile", "python", "--root", "."))
    body, _ = sh.ok_start(rp)
    assert [s["id"] for s in _pin(rp, body["run"])["stacks"]] == ["api"]


def test_staging_refuses_secret_shaped_free_strings_and_start_never_pins_them(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — AGENTS.md 자유 문자열 append 전 `secret_shaped()`·설계 §5·§13(d)·v2.10.12 §32.12: staging 동사의 id·profile·root·provision_root·depends_on·`--select`·remove id가 비밀 모양이면 rc 2·쓰기 0·출력에 원문 없음; 팀 선언의 비밀 모양 id는 `start`가 pin 전에 rc 2(ledger 0)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.write(rp.leader / SECRET_PATH / "pyproject.toml", "[project]\nname='s'\n")
    sh.commit_all(rp, "secret-shaped dir")
    before = _outside_staging(rp)
    cases = {
        "id": ["set", SECRET_ID, "--profile", "python", "--root", "."],
        "profile": ["set", "default", "--profile", SECRET_ID, "--root", "."],
        "root": ["set", "default", "--profile", "python", "--root", SECRET_PATH],
        "provision root": ["set", "default", "--profile", "python", "--root", ".", "--provision-root", SECRET_PATH],
        "depends on": ["set", "default", "--profile", "python", "--root", ".", "--depends-on", SECRET_ID],
        "selector": ["confirm", "--from-detect", "--select", f"python:{SECRET_PATH}"],
        "remove id": ["remove", SECRET_ID],
    }
    for why, args in cases.items():
        for dry in ([], ["--dry-run"]):
            result = _stack(rp, *args, *dry)
            assert result.returncode == 2, (why, result.stdout, result.stderr)
            assert SECRET_ID not in result.stdout + result.stderr, why
            assert SECRET_PATH not in result.stdout + result.stderr, why
            assert "secret" in (result.stdout + result.stderr).lower(), why
    assert _staging(rp) == [] and _outside_staging(rp) == before

    team = sh.setup(af_bin, tmp_path / "team", files={
        **PY, ".agent-flow/team.yaml": f"schema: 1\nstacks:\n  - {{id: {SECRET_ID}, profile: python, root: .}}\n"})
    residue = sh.residue(team)
    refused = sh.start(team)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert SECRET_ID not in refused.stdout + refused.stderr
    assert sh.residue(team) == residue


def test_staged_declarations_shadowed_by_env_or_a_team_pin_still_pass_v29(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 V29·v2.10.12 §32.12 가려진 staging 선언(Codex 2): env·팀 pin 때문에 이번 선택에 쓰이지 않는 staged 선언도 profile 존재·root 존재·`depends_on`을 검사받는다(rc 2·쓰기 0); `stack check`는 이미 staged된 위반을 오류로 보고하고, 그것을 고치는 `set`은 막히지 않는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    env = {"AGENT_FLOW_PROFILE": "python"}
    before = _outside_staging(rp)
    for args in (["set", "default", "--profile", "cobol", "--root", "."],
                 ["set", "default", "--profile", "python", "--root", "missing"],
                 ["set", "default", "--profile", "python", "--root", ".", "--depends-on", "web"]):
        result = _stack(rp, *args, extra_env=env)
        assert result.returncode == 2, (args, result.stdout, result.stderr)
    assert _staging(rp) == [] and _outside_staging(rp) == before

    team = sh.setup(af_bin, tmp_path / "team", files={**PY, ".agent-flow/team.yaml": "schema: 1\nprofile: python\n"})
    result = _stack(team, "set", "default", "--profile", "cobol", "--root", ".")
    assert result.returncode == 2, result.stdout + result.stderr
    assert _staging(team) == []

    # An invalid declaration an earlier kit staged under the env: check reports it; a fixing set passes.
    _write_staging(rp, [{"op": "set", "id": "default", "stack": {"id": "default", "profile": "cobol", "root": "."}}])
    check = _json(_stack(rp, "check", extra_env=env), 2)
    assert any("cobol" in e["message"] for e in check["errors"]), check
    fixed = _json(_stack(rp, "set", "default", "--profile", "python", "--root", ".", extra_env=env))
    assert fixed["staged"] == [2]
    assert _json(_stack(rp, "check", extra_env=env))["ok"] is True


def test_local_scope_switch_of_an_equal_declaration_is_a_new_entry(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R15 §2.6 `--local → scope: local`·v2.10.12 §32.12(Codex 4): no-op 판정은 내용과 `scope`를 함께 본다 — 같은 내용의 team↔local 전환은 새 entry, 같은 scope의 반복만 no-op."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    args = ["set", "default", "--profile", "python", "--root", "."]
    assert _json(_stack(rp, *args))["staged"] == [1]
    local = _json(_stack(rp, *args, "--local"))
    assert [(o["op"], o["scope"]) for o in local["ops"]] == [("set", "local")] and local["staged"] == [2]
    assert _json(_stack(rp, *args, "--local"))["ops"] == []
    back = _json(_stack(rp, *args))
    assert [(o["op"], o["scope"]) for o in back["ops"]] == [("set", "team")]
    assert [e["scope"] for e in _staging(rp)] == ["team", "local", "team"]


def test_confirm_detects_the_leader_and_reuses_the_id_of_an_equal_declaration(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 v2.10.12 §32.12(Opus N1·N2): `confirm --from-detect`는 `list`·`check`와 같은 leader 트리를 탐지한다(int ws의 미커밋 매니페스트는 후보 아님, `source_checkout`); root는 checkout의 디렉터리여야 한다; 팀 pin과 탐지가 같으면 확정은 op 0 — id를 바꾸지 않아 `effective_digest`가 동료 clone과 같다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    ws = sh.ws_of(body)
    sh.write(ws / "web" / "package.json", NEXT_WEB["web/package.json"])
    from_ws = _json(_stack(rp, "confirm", "--from-detect", "--select", "nextjs:web", cwd=ws), 2)
    assert from_ws["errors"][0]["code"] == "selector"
    assert from_ws["source_checkout"] == str(rp.leader.resolve())
    assert _staging(rp) == []
    ok = _json(_stack(rp, "confirm", "--from-detect", "--select", "python", "--dry-run", cwd=ws))
    assert ok["source_checkout"] == str(rp.leader.resolve())
    missing = _json(_stack(rp, "set", "default", "--profile", "python", "--root", "nowhere"), 2)
    assert "nowhere" in json.dumps(missing["errors"])
    assert _staging(rp) == []

    team = ("schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n"
            "policy_envelope:\n  stacks:\n    allow_override: [staging]\n")
    t = sh.setup(af_bin, tmp_path / "team", files={**PY, ".agent-flow/team.yaml": team})
    preview = _json(_stack(t, "confirm", "--from-detect", "--dry-run"))
    assert preview["ops"] == []
    assert [s["id"] for s in preview["after"]["stacks"]] == ["api"]


def test_confirm_never_stages_or_prints_a_secret_shaped_id_it_would_remove(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 v2.10.12 §32.12 비밀(재리뷰 Codex 1): `confirm --from-detect`가 기존 선언에서 만든 remove op의 id도 append·출력 전에 `secret_shaped()` — rc 2·쓰기 0·원문 출력 0."""
    team = (f"schema: 1\nstacks:\n  - {{id: {SECRET_ID}, profile: generic, root: .}}\n"
            "policy_envelope:\n  stacks:\n    allow_override: [staging]\n")
    rp = sh.setup(af_bin, tmp_path, files={**PY, ".agent-flow/team.yaml": team})
    before = _outside_staging(rp)
    for dry in ([], ["--dry-run"]):
        result = _stack(rp, "confirm", "--from-detect", *dry)
        assert result.returncode == 2, (dry, result.stdout, result.stderr)
        assert SECRET_ID not in result.stdout + result.stderr, dry
        assert "secret" in (result.stdout + result.stderr).lower(), dry
    assert _staging(rp) == [] and _outside_staging(rp) == before


def test_staged_declarations_shadowed_by_a_local_declaration_still_pass_v29(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 V29·v2.10.12 §32.12 가려진 staging 선언(재리뷰 Codex 2): `stacks.local.yaml`이 같은 id를 덮어도 staged 선언 자체는 profile 존재·root 존재를 검사받는다(rc 2·쓰기 0); `stack check`는 그 위반을 오류로 보고한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\nprofile: python\n")
    sh.write(rp.leader / ".agent-flow" / "stacks.local.yaml", "stacks:\n  - {id: default, profile: python, root: .}\n")
    before = _outside_staging(rp)
    for args in (["set", "default", "--profile", "cobol", "--root", "."],
                 ["set", "default", "--profile", "python", "--root", "missing"]):
        result = _stack(rp, *args)
        assert result.returncode == 2, (args, result.stdout, result.stderr)
    assert _staging(rp) == [] and _outside_staging(rp) == before
    _write_staging(rp, [{"op": "set", "id": "default", "stack": {"id": "default", "profile": "cobol", "root": "."}}])
    check = _json(_stack(rp, "check"), 2)
    assert any("cobol" in e["message"] for e in check["errors"]), check
