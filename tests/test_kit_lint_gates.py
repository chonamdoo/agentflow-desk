"""Kit-provided lint gates (design §32.x `feat/kit-lint-gates`; §9 evidence.verify, §7.1 profile, §13 (i)).

`lint:` in a profile (`diff-check`, `size-limits`, `secret-scan`) declares gates the `af` binary runs
itself on the pinned commit — no subprocess, no PATH, no network. They are judged on the lines the
run added (`integration_base_oid..sha`), recorded as ordinary gate receipts and counted by the
stack verdict exactly like a command gate. Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import re
import stat
from collections import Counter
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh

PASS = vh.gate_script("junit([('test_ok', 'passed')])\nprint('ok')")
FAIL = vh.gate_script("junit([('test_ok', 'failed')])\nraise SystemExit(1)")
GATES = [vh.gate("test", ["python3", "gate.py"])]
SECRET = "ghp_" + "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"
DIRTY = (
    b"ok\n"
    b"trail \n"
    b" \tmix\n"
    b"<<<<<<< HEAD\n"
    b"crlf\r\n"
    b"=======\n"
    b"no-eol"
)
DIRTY_FINDINGS = [
    ("dirty.txt", 2, "trailing_whitespace"),
    ("dirty.txt", 3, "space_before_tab"),
    ("dirty.txt", 4, "conflict_marker"),
    ("dirty.txt", 5, "crlf"),
    ("dirty.txt", 6, "conflict_marker"),
    ("dirty.txt", 7, "missing_final_newline"),
]
LINT_ALL = "lint:\n  diff-check: {}\n  size-limits:\n    max_line_length: 40\n  secret-scan: {}\n"
RECEIPT_KEYS = {
    "id", "argv", "required", "phase", "execution", "cwd", "junit_source", "exit_code", "signal",
    "timed_out", "tests", "cases", "stdout", "stderr", "network", "network_effective", "outcome",
    "reason", "builtin", "params", "base", "findings", "findings_count", "findings_truncated", "counts",
}


def _setup(af_bin: Path, tmp_path: Path, lint: str, *, gate_file: str = PASS, sub: str = "case",
           files: dict[str, str] | None = None):
    base = tmp_path / sub
    base.mkdir(parents=True, exist_ok=True)
    return vh.setup(af_bin, base, GATES, files={"gate.py": gate_file, **(files or {})},
                    judge_inputs=["gate.py"], profile_extra=lint)


def _verify(af_bin: Path, tmp_path: Path, lint: str, commit: dict, *, sub: str = "case", **kw):
    rp, body = _setup(af_bin, tmp_path, lint, sub=sub, **kw)
    vh.work(rp, body, commit)
    result = vh.cont(rp, body)
    return rp, body, result


def _gate(rp, body, gate_id: str) -> dict:
    return vh.gate_of(vh.receipt(rp, body), gate_id)


def _findings(gate: dict) -> list[tuple[str, int | None, str]]:
    return [(f["path"], f["line"], f["rule"]) for f in gate["findings"]]


def test_lint_gates_are_off_unless_a_profile_declares_them(af_bin, tmp_path: Path, repo: Path):
    """원장 #96 유지 — 설계 §32.x `feat/kit-lint-gates` 1, 원칙 6: lint gate는 profile `lint:` 선언이 있을 때만 돈다 — 배포 profile 어느 것도 선언하지 않고, 선언 없는 run은 더러운 줄·비밀 모양·긴 줄이 있어도 command gate만 돈다."""
    for catalog in sorted((repo / "assets" / "profiles").glob("*.yaml")):
        assert not [ln for ln in catalog.read_text("utf-8").splitlines() if ln.startswith("lint")], catalog.name
    rp, body = vh.setup(af_bin, tmp_path, GATES, files={"gate.py": PASS}, judge_inputs=["gate.py"])
    vh.work(rp, body, {"dirty.txt": DIRTY, "key.env": f"token = {SECRET}\n", "long.txt": "x" * 500 + "\n"})
    vh.cont(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    assert [g["id"] for g in vh.receipt(rp, body)["gates"]] == ["test"]
    assert not any(g["id"].startswith("lint.") for g in vh.receipt(rp, body)["gates"])


def test_diff_check_passes_clean_lines_and_reports_every_rule_with_path_and_line(af_bin, tmp_path: Path):
    """원장 #193 유지 — 설계 §32.x `feat/kit-lint-gates` 3: `diff-check`는 run diff의 추가 줄만 본다 — 깨끗하면 `green`(`lint_clean`), 아니면 규칙 다섯 개(후행 공백·space-before-tab·충돌 표지·CRLF·끝 개행 없음)가 `path:line`과 규칙 id로 기록되고 `fail`(`lint_findings`)이다."""
    rp, body, _ = _verify(af_bin, tmp_path, "lint:\n  diff-check: {}\n", {"clean.txt": "fine\n"}, sub="clean")
    gate = _gate(rp, body, "lint.diff-check")
    assert (gate["outcome"], gate["reason"], gate["findings"], gate["findings_count"]) == ("green", "lint_clean", [], 0)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"

    rp, body, _ = _verify(af_bin, tmp_path, "lint:\n  diff-check: {}\n", {"dirty.txt": DIRTY}, sub="dirty")
    gate = _gate(rp, body, "lint.diff-check")
    assert (gate["outcome"], gate["reason"], gate["required"]) == ("fail", "lint_findings", True)
    assert _findings(gate) == DIRTY_FINDINGS
    assert gate["findings_count"] == 6 and gate["findings_truncated"] is False
    assert gate["counts"] == {"conflict_marker": 2, "crlf": 1, "missing_final_newline": 1,
                              "space_before_tab": 1, "trailing_whitespace": 1}
    assert gate["stdout"].splitlines()[:3] == ["diff-check: 6 finding(s)", "dirty.txt:2: trailing_whitespace",
                                                "dirty.txt:3: space_before_tab"]
    assert gate["argv"] == [] and gate["network"] == "none" and gate["network_effective"] is None
    assert set(gate) == RECEIPT_KEYS


def test_only_lines_the_run_added_are_judged(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 2: 기반 커밋에 이미 있던 더러운 줄과 삭제된 줄은 판정하지 않는다 — `git diff --check`와 같은 뜻으로 `base..sha`의 추가 줄만이다."""
    legacy = {"legacy.txt": "old trail \nkeep\ngone \n"}
    rp, body = _setup(af_bin, tmp_path, "lint:\n  diff-check: {}\n", files=legacy)
    vh.work(rp, body, {"legacy.txt": "old trail \nkeep\nadded\n"})
    vh.cont(rp, body)
    gate = _gate(rp, body, "lint.diff-check")
    assert (gate["outcome"], gate["findings"]) == ("green", [])


def test_diff_check_runs_only_the_declared_rules_and_exclude_globs_drop_paths(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 1·3: `rules`로 고른 규칙만, `exclude` glob에 든 경로는 판정하지 않는다 — pin된 매개변수가 그대로 receipt `params`에 남는다."""
    lint = "lint:\n  diff-check:\n    rules: [crlf]\n    exclude: ['vendor/**']\n"
    rp, body, _ = _verify(af_bin, tmp_path, lint, {"dirty.txt": DIRTY, "vendor/x.txt": b"c\r\n"})
    gate = _gate(rp, body, "lint.diff-check")
    assert _findings(gate) == [("dirty.txt", 5, "crlf")]
    assert gate["params"] == {"required": True, "exclude": ["vendor/**"], "rules": ["crlf"]}
    assert gate["builtin"] == "diff-check"


def test_size_limits_report_each_declared_limit_and_never_an_undeclared_one(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 3: `size-limits`는 파일당 추가 줄·총 추가 줄·파일 줄 수·줄 길이를 선언된 것만 판정한다."""
    lint = ("lint:\n  size-limits:\n    max_added_lines_per_file: 3\n    max_added_lines_total: 5\n"
            "    max_file_lines: 4\n    max_line_length: 45\n")
    commit = {"big.txt": "a\nb\nc\nd\ne\n", "wide.txt": "x" * 46 + "\n", "ok.txt": "short\n"}
    rp, body, _ = _verify(af_bin, tmp_path, lint, commit)
    gate = _gate(rp, body, "lint.size-limits")
    got = {(p, line, rule) for p, line, rule in _findings(gate)}
    assert got == {("big.txt", None, "added_lines_per_file"), ("big.txt", None, "file_lines"),
                   ("wide.txt", 1, "line_length"), (None, None, "added_lines_total")}
    assert gate["outcome"] == "fail"
    only = "lint:\n  size-limits:\n    max_line_length: 45\n"
    rp, body, _ = _verify(af_bin, tmp_path, only, commit, sub="only")
    assert _findings(_gate(rp, body, "lint.size-limits")) == [("wide.txt", 1, "line_length")]


def test_secret_scan_names_path_line_and_rule_and_the_secret_text_reaches_no_record_or_output(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 3·5, §13(d): `secret-scan`은 `secret_shaped()`와 같은 규칙으로 추가 줄을 보고 `path:line`·규칙 id만 남긴다 — 걸린 원문은 ledger·receipt·run 디렉터리·`continue`/`status` 출력 어디에도 없다."""
    rp, body, result = _verify(af_bin, tmp_path, "lint:\n  secret-scan: {}\n",
                               {"app/key.env": f"name = x\ntoken = {SECRET}\n"})
    gate = _gate(rp, body, "lint.secret-scan")
    assert (gate["outcome"], gate["reason"]) == ("fail", "lint_findings")
    assert _findings(gate) == [("app/key.env", 2, "token_pattern")]
    outputs = [result.stdout, result.stderr]
    for args in (("status", "--run", body["run"]), ("status", "--summary", "--run", body["run"])):
        shown = sh.af(rp, *args)
        outputs += [shown.stdout, shown.stderr]
    needles = [SECRET, SECRET[4:], SECRET[:12]]
    for needle in needles:
        assert not any(needle in text for text in outputs), needle
    runtime = rp.common / "agent-flow"
    holders = [p for p in runtime.rglob("*") if p.is_file() and "worktrees" not in p.parts
               and not stat.S_ISLNK(p.lstat().st_mode)]
    assert any(p.name.endswith(".json") for p in holders)
    for path in holders:
        data = path.read_bytes()
        for needle in needles:
            assert needle.encode() not in data, (needle, str(path))


def test_a_required_lint_failure_blocks_the_run_like_a_failing_command_gate(af_bin, tmp_path: Path):
    """원장 #378 유지 — 설계 §32.x `feat/kit-lint-gates` 4·§9: 필수 lint gate의 `fail`은 필수 command gate의 `fail`과 같다 — 스택 결과 `fail`, 다음 결정은 review·done이 아니다. `required: false`는 기록만 하고 막지 않는다."""
    forged = {"lint-result.json": '{"id": "lint.diff-check", "outcome": "green"}\n',
              "verify/1.json": '{"gates": [{"id": "lint.diff-check", "outcome": "green"}]}\n'}
    rp, body, lint_fail = _verify(af_bin, tmp_path, "lint:\n  diff-check: {}\n", {"dirty.txt": DIRTY, **forged},
                                  sub="lint")
    rp2, body2, test_fail = _verify(af_bin, tmp_path, "lint:\n  diff-check: {}\n", {"clean.txt": "ok\n"},
                                    sub="cmd", gate_file=FAIL)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "fail"
    assert vh.results(rp2, body2)[-1]["payload"]["result"] == "fail"
    assert vh.decision(lint_fail) == vh.decision(test_fail)
    assert vh.decision(lint_fail)["decision"] not in {"done", "advance", "review"}
    assert sh.af(rp, "verify-done", "--run", body["run"]).returncode != 0

    optional = "lint:\n  diff-check:\n    required: false\n"
    rp, body, result = _verify(af_bin, tmp_path, optional, {"dirty.txt": DIRTY}, sub="optional")
    gate = _gate(rp, body, "lint.diff-check")
    assert (gate["outcome"], gate["required"]) == ("fail", False)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    assert vh.decision(result) == {"decision": "blocked", "reason": "review_unavailable"}


def test_observe_mode_records_the_finding_but_never_blocks(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 4, §9 K30 관찰 게이트: `mode: observe` lint gate는 결과를 receipt(`mode: observe`)와 `evidence.verify.observed`에 남기고 스택 판정은 `green`이다 — 측정부터 하는 팀의 경로."""
    lint = "lint:\n  diff-check:\n    mode: observe\n"
    rp, body, result = _verify(af_bin, tmp_path, lint, {"dirty.txt": DIRTY})
    gate = _gate(rp, body, "lint.diff-check")
    assert (gate["mode"], gate["outcome"], gate["required"], gate["flaky"]) == ("observe", "fail", False, None)
    assert _findings(gate) == DIRTY_FINDINGS
    final = vh.results(rp, body)[-1]["payload"]
    assert final["result"] == "green"
    assert final["observed"] == [{"gate": "lint.diff-check", "outcome": "fail", "flaky": None}]
    assert vh.decision(result) == {"decision": "blocked", "reason": "review_unavailable"}


def test_the_declared_parameters_are_pinned_at_start_and_a_later_edit_does_not_change_the_run(af_bin, tmp_path: Path):
    """원장 #96 유지·#236 변경(기존 처분 그대로) — 설계 §32.x `feat/kit-lint-gates` 6, §7.1·INV-2: lint 매개변수는 `start`가 bundle 사본으로 pin한다 — leader의 profile을 나중에 완화하거나 worker가 profile 파일을 커밋해도 이 run의 gate와 receipt `params`는 그대로다."""
    strict = "lint:\n  size-limits:\n    max_line_length: 45\n"
    rp, body = _setup(af_bin, tmp_path, strict)
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml(GATES, judge_inputs=["gate.py"], extra="lint:\n  size-limits:\n    max_line_length: 999\n"))
    vh.work(rp, body, {"wide.txt": "x" * 46 + "\n",
                       ".agent-flow/profiles/fixture.yaml": "id: fixture\n"})
    vh.cont(rp, body)
    gate = _gate(rp, body, "lint.size-limits")
    assert (gate["outcome"], _findings(gate)) == ("fail", [("wide.txt", 1, "line_length")])
    assert gate["params"] == {"required": True, "exclude": [], "max_line_length": 45}


def test_a_profile_with_unknown_lint_keys_is_refused_before_a_run_exists(af_bin, tmp_path: Path):
    """원장 #300·#325 유지 — 설계 §32.x `feat/kit-lint-gates` 1, G-P15: `lint:`는 닫힌 스키마다 — 모르는 종류·키·규칙·0 한계·limit 없는 size-limits는 `start` rc 2이고 run·claim 잔류가 없다."""
    bad = {
        "lint:\n  style: {}\n": "style",
        "lint:\n  diff-check: {command: [sh]}\n": "command",
        "lint:\n  diff-check: {rules: [tabs]}\n": "must be one of",
        "lint:\n  size-limits: {}\n": "at least one",
        "lint:\n  size-limits: {max_file_lines: 0}\n": "between",
        "lint:\n  secret-scan: {allow: [x]}\n": "allow",
    }
    for index, (lint, needle) in enumerate(bad.items()):
        base = tmp_path / f"bad{index}"
        base.mkdir()
        rp = sh.setup(af_bin, base, files={"gate.py": PASS})
        sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
                 vh.profile_yaml(GATES, judge_inputs=["gate.py"], extra=lint))
        started = sh.start(rp, "--profile", "fixture", "--spec", str(sh.spec_file(rp)))
        assert started.returncode == 2, (lint, started.stdout, started.stderr)
        assert needle in started.stdout + started.stderr, (lint, started.stderr)
        assert sh.residue(rp) == {"runs": [], "worktrees": [], "branches": []} or not sh.residue(rp)["runs"]


def test_verdicts_are_deterministic_across_the_rerun_and_need_no_network(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/kit-lint-gates` 2·6, INV-2: 같은 sha·같은 pin이면 receipt가 같다(`fail` 재실행이 같은 findings를 내며 flaky가 아니다) — 새 network namespace(인터페이스 없음) 아래에서도 판정이 같고 gate는 프로세스도 소켓도 만들지 않는다."""
    base = tmp_path / "net"
    base.mkdir()
    wrapper = base / "af-no-network"
    wrapper.write_text(f"#!/bin/sh\nexec unshare -rn {af_bin} \"$@\"\n", encoding="utf-8")
    wrapper.chmod(0o755)
    rp, body = _setup(af_bin, tmp_path, LINT_ALL, sub="net")
    vh.work(rp, body, {"dirty.txt": DIRTY, "key.env": f"token = {SECRET}\n"})
    vh.cont(rp, body, binary=wrapper)
    done = vh.results(rp, body)
    assert len(done) == 2 and done[-1]["payload"]["result"] == "fail"
    assert done[-1]["payload"].get("flaky") in (None, False)
    first, second = (vh.receipt(rp, body, rec["seq"]) for rec in done)
    for gate_id in ("lint.diff-check", "lint.size-limits", "lint.secret-scan"):
        a, b = vh.gate_of(first, gate_id), vh.gate_of(second, gate_id)
        assert a == b and a["outcome"] == "fail"
    assert _findings(vh.gate_of(first, "lint.secret-scan")) == [("key.env", 1, "token_pattern")]
    assert vh.gate_of(first, "test")["outcome"] == "green"


def test_the_gates_read_one_pinned_git_diff_and_never_run_git_diff_check(af_bin, tmp_path: Path):
    """원장 #57·#320 유지 — 설계 §32.x `feat/kit-lint-gates` 2, §13 (i)·(ii): lint gate의 외부 호출은 pin된 git의 고정 옵션 `diff -U0 … <base> <sha>` 읽기뿐이다(gate마다 한 번) — `git diff --check`를 부르지 않고, 선언 없는 run에는 그 읽기가 없다."""
    runs = {}
    for sub, extra in (("declared", LINT_ALL), ("plain", "")):
        wrapper, log = sh.git_wrapper(tmp_path / sub)
        base = tmp_path / sub
        rp, body = vh.setup(af_bin, base, GATES, files={"gate.py": PASS}, judge_inputs=["gate.py"],
                            install_args=("--toolchain", f"git={wrapper}"), profile_extra=extra)
        vh.work(rp, body, {"clean.txt": "fine\n"})
        vh.cont(rp, body)
        assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
        runs[sub] = (rp, body, [c["argv"] for c in sh.git_log(log)])
    rp, body, calls = runs["declared"]
    assert not [c for c in calls if "--check" in c.split()], calls

    def reads(argv: list[str]) -> Counter:
        shape = [re.sub(r"[0-9a-f]{40}", "OID", c.split(" diff ", 1)[-1]) for c in argv
                 if " diff " in f" {c} " and "-U0" in c.split()]
        return Counter(shape)

    extra = reads(calls) - reads(runs["plain"][2])
    assert sum(extra.values()) == 3 and len(extra) == 1, extra
    [shape] = extra
    assert shape == "-U0 --no-color --no-ext-diff --no-textconv --no-renames --ignore-submodules=none OID OID", shape


def test_an_unreadable_diff_is_an_error_with_a_fixed_reason_and_never_a_pass(af_bin, tmp_path: Path):
    """원장 #119·#127 유지 — 설계 §32.x `feat/kit-lint-gates` 4: gate가 입력(diff)을 읽지 못하면 `error`(`diff_unavailable`)이고 스택은 통과가 아니다 — git의 오류 문구는 receipt에 실리지 않는다."""
    wrapper, log = sh.git_wrapper(tmp_path)
    base = tmp_path / "pinned"
    base.mkdir()
    rp, body = vh.setup(af_bin, base, GATES, files={"gate.py": PASS}, judge_inputs=["gate.py"],
                        install_args=("--toolchain", f"git={wrapper}"),
                        profile_extra="lint:\n  secret-scan: {}\n")
    vh.work(rp, body, {"clean.txt": "fine\n"})
    sh.git_wrapper(tmp_path, fail="diff", stderr="fatal: boom-secret-marker")
    result = vh.cont(rp, body)
    gate = _gate(rp, body, "lint.secret-scan")
    assert (gate["outcome"], gate["reason"]) == ("error", "diff_unavailable")
    assert "findings" not in gate
    assert vh.results(rp, body)[-1]["payload"]["result"] != "green"
    assert vh.decision(result)["decision"] not in {"done", "advance", "review"}
    assert "boom-secret-marker" not in json.dumps(vh.receipt(rp, body))
